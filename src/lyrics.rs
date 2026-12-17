//! Lyrics, beside the songs or as a full page. Words come from, in order: a .lrc file next to the song,
//! the song file itself, what was found before, then LRCLIB (lrclib.net), a
//! free lyrics library. covers.rs gets them ready in the background.

use crate::{bold, fx, hue_color, icon_hit, paint_art, shared, theme, Action, SpotApp, Track, View};
use eframe::egui::{self, pos2, vec2, Align, Color32, ColorImage, CursorIcon, Pos2, Rect, Response, RichText, Sense, Stroke, TextureHandle, Ui};
use lofty::file::TaggedFileExt;
use lofty::tag::ItemKey;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Lyrics {
    /// (seconds, line); empty when the words have no timing
    pub synced: Vec<(f32, String)>,
    pub plain: String,
    #[serde(default)]
    pub instrumental: bool,
    #[serde(default)]
    pub online: bool,
}

impl Lyrics {
    fn is_empty(&self) -> bool {
        self.synced.is_empty() && self.plain.trim().is_empty() && !self.instrumental
    }
}

type Found = Result<Option<Lyrics>, String>;

#[derive(Default)]
pub struct State {
    /// the song shown: its file and name (the name can be corrected later)
    song: Option<(PathBuf, String, String)>,
    rx: Option<Receiver<Found>>,
    found: Option<Found>,
    shown_line: Option<usize>,
    shown_width: f32,
    scrolled: Option<Instant>,
}

#[cfg(test)]
impl State {
    pub fn shown_line_is(&self, i: usize) -> bool {
        self.shown_line == Some(i)
    }
}

// ---------------------------------------------------------------- finding

/// Reads "[mm:ss.xx] words" lines. Text without times becomes plain words.
pub fn parse(text: &str) -> Lyrics {
    let mut synced: Vec<(f32, String)> = vec![];
    let mut plain: Vec<&str> = vec![];
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut rest = line.trim();
        let mut times = vec![];
        let mut tag = false;
        while let Some((inside, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = time(inside) {
                times.push(t);
            } else if times.is_empty() && is_tag(inside) {
                tag = true; // [ar:...], [offset:...]
            } else {
                break; // "[Chorus]" is part of the words
            }
            rest = after.trim_start();
        }
        if tag && rest.is_empty() {
            continue;
        }
        for t in times {
            synced.push((t, rest.to_string()));
        }
        plain.push(rest);
    }
    synced.sort_by(|a, b| a.0.total_cmp(&b.0));
    Lyrics { synced, plain: plain.join("\n").trim().to_string(), ..Default::default() }
}

fn time(s: &str) -> Option<f32> {
    let (m, sec) = s.split_once(':')?;
    let m: u32 = m.trim().parse().ok()?;
    let sec: f32 = sec.trim().replace(':', ".").parse().ok()?;
    (sec.is_finite() && (0.0..60.0).contains(&sec)).then_some(m as f32 * 60.0 + sec)
}

fn is_tag(s: &str) -> bool {
    s.split_once(':').is_some_and(|(k, _)| !k.is_empty() && k.len() <= 8 && k.chars().all(|c| c.is_ascii_alphabetic()))
}

fn local(path: &Path) -> Option<Lyrics> {
    if let Ok(bytes) = std::fs::read(path.with_extension("lrc")) {
        let l = parse(&String::from_utf8_lossy(&bytes));
        if !l.is_empty() {
            return Some(l);
        }
    }
    let file = lofty::read_from_path(path).ok()?;
    let found = file.tags().iter().find_map(|t| t.get_string(&ItemKey::Lyrics).map(parse));
    found.filter(|l| !l.is_empty())
}

fn cache_file(t: &Track) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (t.title.to_lowercase(), t.artist.to_lowercase(), t.duration.round() as u32).hash(&mut h);
    crate::paths::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("spot")
        .join("lyrics")
        .join(format!("{:016x}.json", h.finish()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f32>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}

/// Times only fit when it's the same recording, not a 30-second preview.
fn same_length(h: &Hit, t: &Track) -> bool {
    h.duration.is_some_and(|d| (d - t.duration).abs() <= 3.0)
}

fn pick(hits: Vec<Hit>, t: &Track) -> Option<Lyrics> {
    let best = hits
        .into_iter()
        .filter(|h| {
            shared::same_song(
                h.track_name.as_deref().unwrap_or(""),
                h.artist_name.as_deref().unwrap_or(""),
                &t.title,
                &t.artist,
            )
        })
        .filter(|h| h.instrumental || h.plain_lyrics.is_some() || h.synced_lyrics.is_some())
        .enumerate()
        .max_by_key(|(i, h)| {
            let fits = same_length(h, t);
            (fits && h.synced_lyrics.is_some(), fits, !h.instrumental, -(*i as i64))
        })?
        .1;
    let mut l = best.synced_lyrics.as_deref().map(parse).unwrap_or_default();
    if !same_length(&best, t) {
        l.synced.clear();
    }
    if let Some(p) = best.plain_lyrics.as_ref().filter(|p| !p.trim().is_empty()) {
        l.plain = p.trim().to_string();
    }
    l.instrumental = best.instrumental;
    l.online = true;
    (!l.is_empty()).then_some(l)
}

fn ask(title: &str, artist: Option<&str>) -> Result<Vec<Hit>, String> {
    let req = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .user_agent("spot-music-player")
        .build()
        .get("https://lrclib.net/api/search")
        .query("track_name", title);
    let req = match artist {
        Some(a) => req.query("artist_name", a),
        None => req,
    };
    let text = req.call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn search(t: &Track) -> Found {
    let title = crate::covers::short_title(&t.title);
    if crate::covers::known_artist(t) {
        let artist = t.artist.split([';', '/']).next().unwrap_or("").trim();
        if let Some(l) = pick(ask(title, Some(artist))?, t) {
            return Ok(Some(l));
        }
    }
    // someone else's recording has the same words when title and length match
    let mut hits = ask(title, None)?;
    hits.retain(|h| same_length(h, t));
    let any = Track { artist: String::new(), ..t.clone() };
    Ok(pick(hits, &any))
}

/// Saves the words ahead of time. Returns whether LRCLIB was asked.
pub fn get_ready(t: &Track) -> Result<bool, String> {
    let cache = cache_file(t);
    let none = cache.with_extension("none");
    let recent = std::fs::metadata(&none)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(7 * 24 * 3600));
    if cache.exists() || recent || local(&t.path).is_some() {
        return Ok(false);
    }
    if find(t)?.is_none() {
        if let Some(dir) = cache.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&none, b"");
    }
    Ok(true)
}

/// "timed", "plain" or "none", for tests: never the words.
#[cfg(test)]
pub fn describe(t: &Track) -> &'static str {
    match find(t) {
        Ok(Some(l)) if !l.synced.is_empty() => "timed",
        Ok(Some(_)) => "plain",
        Ok(None) => "none",
        Err(_) => "error",
    }
}

fn find(t: &Track) -> Found {
    if let Some(l) = local(&t.path) {
        return Ok(Some(l));
    }
    let cache = cache_file(t);
    if let Some(l) = std::fs::read(&cache).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        return Ok(Some(l));
    }
    let found = search(t)?;
    if let Some(l) = &found {
        if let (Some(dir), Ok(json)) = (cache.parent(), serde_json::to_vec(l)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&cache, json);
        }
    }
    Ok(found)
}

// ---------------------------------------------------------------- look

/// White at this strength; the words sit on dark, blurred cover colors.
fn white(strength: f32) -> Color32 {
    // not from_white_alpha: that one comes out much brighter than asked
    let a = (strength.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_premultiplied(a, a, a, a)
}

fn message(ui: &mut Ui, title: &str, text: &str) {
    ui.add_space((ui.available_height() * 0.3).max(20.0));
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).font(bold(21.0)).color(white(1.0)));
        ui.add_space(6.0);
        ui.label(RichText::new(text).size(14.0).color(white(0.7)));
    });
}

/// The colors behind the words: the song's cover, blurred and darkened.
#[derive(Default)]
pub struct Backdrop {
    key: String,
    now: Option<TextureHandle>,
    before: Option<TextureHandle>,
    since: f64,
}

const SIDE: usize = 64;

/// Shrinks a picture to a small, soft, dark version that white words read well on.
fn soften(img: &ColorImage) -> ColorImage {
    let [w, h] = img.size;
    if w == 0 || h == 0 {
        return ColorImage::new([SIDE, SIDE], Color32::from_gray(24));
    }
    let mut px = vec![[0.0_f32; 3]; SIDE * SIDE];
    for (i, out) in px.iter_mut().enumerate() {
        let (x, y) = (i % SIDE, i / SIDE);
        for k in 0..16 {
            let sx = ((x as f32 + (k % 4) as f32 / 4.0) / SIDE as f32 * w as f32) as usize;
            let sy = ((y as f32 + (k / 4) as f32 / 4.0) / SIDE as f32 * h as f32) as usize;
            let c = img.pixels[sy.min(h - 1) * w + sx.min(w - 1)];
            for (o, v) in out.iter_mut().zip([c.r(), c.g(), c.b()]) {
                *o += v as f32 / 16.0;
            }
        }
    }
    const R: i32 = 8;
    for pass in 0..6 {
        let from = px.clone();
        for (i, out) in px.iter_mut().enumerate() {
            let (x, y) = ((i % SIDE) as i32, (i / SIDE) as i32);
            *out = [0.0; 3];
            for d in -R..=R {
                let (sx, sy) = if pass % 2 == 0 { (x + d, y) } else { (x, y + d) };
                let c = from[sy.clamp(0, SIDE as i32 - 1) as usize * SIDE + sx.clamp(0, SIDE as i32 - 1) as usize];
                for (o, v) in out.iter_mut().zip(c) {
                    *o += v / (2 * R + 1) as f32;
                }
            }
        }
    }
    let pixels = px
        .iter()
        .map(|c| {
            let light = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            let dim = (64.0 / light.max(1.0)).min(0.8);
            let f = |v: f32| ((light + (v - light) * 1.5) * dim + 8.0).clamp(0.0, 150.0) as u8;
            Color32::from_rgb(f(c[0]), f(c[1]), f(c[2]))
        })
        .collect();
    ColorImage { size: [SIDE, SIDE], pixels }
}

/// Two colors picked from the name, for songs without a cover.
fn made_up(name: &str) -> ColorImage {
    let (a, b) = (hue_color(name, 0.65, 0.65), hue_color(&format!("{name}."), 0.7, 0.4));
    let mut img = ColorImage::new([SIDE, SIDE], a);
    for (i, p) in img.pixels.iter_mut().enumerate() {
        if i % SIDE + i / SIDE > SIDE {
            *p = b;
        }
    }
    img
}

impl Backdrop {
    fn update(&mut self, ctx: &egui::Context, cover: Option<&str>, name: &str) {
        let key = cover.unwrap_or(name);
        if self.now.is_some() && self.key == key {
            return;
        }
        let small = match cover.map(|u| ctx.try_load_image(u, egui::load::SizeHint::default())) {
            Some(Ok(egui::load::ImagePoll::Pending { .. })) => return,
            Some(Ok(egui::load::ImagePoll::Ready { image })) => soften(&image),
            _ => soften(&made_up(name)),
        };
        self.before = self.now.take();
        self.now = Some(ctx.load_texture("lyrics-colors", small, egui::TextureOptions::LINEAR));
        self.key = key.to_string();
        self.since = ctx.input(|i| i.time);
    }

    fn paint(&mut self, ui: &Ui, rect: Rect) {
        let time = ui.input(|i| i.time);
        let mixed = if self.before.is_some() { ((time - self.since) / 0.8).clamp(0.0, 1.0) as f32 } else { 1.0 };
        ui.painter().rect_filled(rect, theme::rounding(), Color32::from_gray(22));
        // the colors drift around slowly
        let (a, b) = ((time * 0.17).sin() as f32, (time * 0.13).cos() as f32);
        let uv = Rect::from_min_size(pos2(0.15 + 0.15 * a, 0.15 + 0.15 * b), vec2(0.7, 0.7));
        for (tex, strength) in [(&self.before, 1.0), (&self.now, mixed)] {
            if let Some(t) = tex {
                egui::Image::from_texture(t).uv(uv).tint(white(strength)).rounding(theme::rounding()).paint_at(ui, rect);
            }
        }
        if mixed >= 1.0 {
            self.before = None;
        } else {
            ui.ctx().request_repaint();
        }
    }
}

/// One thing in the list: a line, or a stretch of music without words.
struct Row {
    from: f32,
    to: f32,
    words: Option<String>,
}

fn rows(synced: &[(f32, String)], length: f32) -> Vec<Row> {
    let mut out = vec![];
    if let Some((at, _)) = synced.first().filter(|f| f.0 >= 4.0) {
        out.push(Row { from: 0.0, to: *at, words: None });
    }
    for (i, (at, line)) in synced.iter().enumerate() {
        let to = synced.get(i + 1).map_or(length.max(*at), |n| n.0);
        let line = line.trim();
        if !line.is_empty() && line != "♪" {
            out.push(Row { from: *at, to, words: Some(line.to_string()) });
        } else if to - at >= 3.0 {
            out.push(Row { from: *at, to, words: None });
        }
    }
    out
}

/// Room left and right of the words, for the glow and the hover box.
const PAD: f32 = 14.0;

struct Paint {
    now: bool,
    /// how bright the words should be when they aren't being sung
    rest: f32,
    /// the part of the window the words scroll in
    view: Rect,
    size: f32,
    pos: f32,
}

fn draw_row(ui: &mut Ui, i: usize, row: &Row, s: &Paint) -> Response {
    let wide = ui.available_width();
    let gap = s.size * 0.62;
    let galley = row.words.as_ref().map(|w| {
        ui.painter().layout(w.clone(), bold(s.size), Color32::PLACEHOLDER, (wide - PAD * 2.0 - 6.0).max(50.0))
    });
    let high = galley.as_ref().map_or(s.size, |g| g.size().y) + gap;
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, high), Sense::click());
    let id = ui.id().with(("line", i));
    let on = ui.ctx().animate_bool_with_time(id, s.now, 0.35);
    let rest = ui.ctx().animate_value_with_time(id.with("rest"), s.rest, 0.35);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    // words fade away towards the top and bottom
    let soft = (s.view.height() * 0.16).max(1.0);
    let edge = ((rect.top() + s.size - s.view.top()) / soft).min((s.view.bottom() - rect.center().y) / soft).clamp(0.0, 1.0);
    let mut strength = rest + (1.0 - rest) * on;
    if resp.hovered() {
        ui.painter().rect_filled(rect, 10.0, white(0.09 * edge));
        strength = strength.max(0.85);
    }
    let at = rect.min + vec2(PAD + 6.0 * on, gap / 2.0);
    match galley {
        Some(g) => {
            if on > 0.01 {
                // faint copies of the words in rings around them add up to a glow
                for (radius, much) in [(2.5_f32, 0.015_f32), (5.5, 0.009), (9.0, 0.005)] {
                    for step in 0..12 {
                        let a = step as f32 / 12.0 * std::f32::consts::TAU;
                        ui.painter().galley_with_override_text_color(at + vec2(a.cos(), a.sin()) * radius, g.clone(), white(much * on * edge));
                    }
                }
            }
            ui.painter().galley_with_override_text_color(at, g, white(strength * edge));
        }
        None => {
            // three dots that fill up until the singing starts
            let done = ((s.pos - row.from) / (row.to - row.from).max(0.1)).clamp(0.0, 1.0) * 3.0;
            let beat = if s.now { 1.0 + 0.1 * (s.pos * 3.0).sin() } else { 1.0 };
            for k in 0..3 {
                let full = if s.now { (done - k as f32).clamp(0.0, 1.0) } else { 0.0 };
                let c = pos2(at.x + s.size * (0.25 + 0.62 * k as f32), rect.center().y);
                ui.painter().circle_filled(c, s.size * 0.17 * beat, white((0.28 + 0.72 * full) * edge));
            }
        }
    }
    resp
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Bigger,
    Smaller,
    Close,
}

fn mark_button(ui: &Ui, c: Pos2, mark: Mark, tip: &str) -> bool {
    let r = icon_hit(ui, Rect::from_center_size(c, vec2(32.0, 32.0)), tip).on_hover_text(tip);
    let p = ui.painter();
    p.circle_filled(c, 15.0, white(if r.hovered() { 0.24 } else { 0.12 }));
    let line = Stroke::new(1.8_f32, white(0.95));
    if mark == Mark::Close {
        p.line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], line);
        p.line_segment([c + vec2(4.5, -4.5), c + vec2(-4.5, 4.5)], line);
    } else {
        // two corners, pointing out or in
        for s in [1.0_f32, -1.0] {
            let (out, long) = if mark == Mark::Bigger { (5.5_f32, -5.0_f32) } else { (1.5, 5.0) };
            let corner = c + vec2(out, -out) * s;
            let back = long * s;
            p.line_segment([corner, corner + vec2(back, 0.0)], line);
            p.line_segment([corner, corner + vec2(0.0, -back)], line);
        }
    }
    r.clicked()
}

/// One line of text that ends in "…" when it doesn't fit.
fn one_line(ui: &mut Ui, text: RichText) {
    ui.add(egui::Label::new(text).truncate().selectable(false));
}

/// The part the words scroll in. It has its own name, so they stay where they
/// are while the panel around them slides open.
fn words_ui(ui: &Ui, rect: Rect, page: bool) -> Ui {
    let mut words = Ui::new(ui.ctx().clone(), ui.layer_id(), egui::Id::new(("lyrics words", page)), egui::UiBuilder::new().max_rect(rect));
    words.set_clip_rect(rect.intersect(ui.clip_rect()));
    words.set_opacity(ui.opacity());
    words
}

impl SpotApp {
    /// Whether the window is wide enough for songs and lyrics side by side.
    pub(crate) fn lyrics_fit(&self) -> bool {
        self.ctx.screen_rect().width() - self.settings.sidebar_width >= 640.0
    }

    /// Whether lyrics are open, beside the songs or as a full page.
    pub(crate) fn lyrics_shown(&self) -> bool {
        self.view == View::Lyrics || (self.settings.lyrics_open && self.lyrics_fit())
    }

    /// The Lyrics button: opens them beside the songs, or closes them.
    pub(crate) fn toggle_lyrics(&mut self) {
        if self.lyrics_shown() {
            self.settings.lyrics_open = false;
            self.leave_lyrics_page();
        } else if self.lyrics_fit() {
            self.settings.lyrics_open = true;
        } else {
            self.apply(Action::Go(View::Lyrics));
        }
    }

    fn leave_lyrics_page(&mut self) {
        if self.view == View::Lyrics {
            self.view = self.back.pop().unwrap_or(View::Home);
        }
    }

    /// The panel beside the songs.
    pub(crate) fn lyrics_panel(&mut self, ctx: &egui::Context, top: f32, bottom: f32) {
        let fits = self.lyrics_fit() && self.view != View::Lyrics;
        let open = fx::toggle(ctx, egui::Id::new("lyrics open"), self.settings.lyrics_open && fits, 0.28);
        if open <= 0.0 || !fits {
            return;
        }
        let swapped = self.settings.sidebar_right;
        let most = (ctx.screen_rect().width() - self.settings.sidebar_width - 400.0).clamp(300.0, 700.0);
        if open < 1.0 {
            // sliding in or out: the panel is drawn at its full width and only part of it shows
            let wide = self.settings.lyrics_width.min(most);
            let side = if swapped { egui::SidePanel::left("lyrics moving") } else { egui::SidePanel::right("lyrics moving") };
            side.resizable(false).show_separator_line(false).exact_width(wide * open).frame(egui::Frame::none().fill(theme::back_fill())).show(ctx, |ui| {
                let part = ui.max_rect();
                let left = if swapped { part.right() - wide } else { part.left() };
                let whole = Rect::from_min_max(pos2(left + if swapped { 8.0 } else { 0.0 }, part.top() + top), pos2(left + wide - 8.0, part.bottom() - bottom));
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(whole));
                ui.set_clip_rect(part);
                ui.set_opacity(open);
                self.ui_lyrics(&mut ui, whole, false);
            });
            return;
        }
        let side = if swapped { egui::SidePanel::left("lyrics") } else { egui::SidePanel::right("lyrics") };
        let shown = side
            .resizable(true)
            .show_separator_line(false)
            .default_width(self.settings.lyrics_width)
            .width_range(300.0..=most)
            .frame(egui::Frame::none().fill(theme::back_fill()).inner_margin(egui::Margin { left: if swapped { 8.0 } else { 0.0 }, right: 8.0, top, bottom }))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                ui.set_min_size(rect.size());
                self.ui_lyrics(ui, rect, false);
            });
        // remember the width once someone drags the edge
        let wide = shown.response.rect.width();
        if ctx.input(|i| i.pointer.any_down()) && (wide - self.settings.lyrics_width).abs() > 1.0 {
            self.settings.lyrics_width = wide;
        }
    }

    /// The colors behind the full page; drawn before the rest of it.
    pub(crate) fn lyrics_backdrop(&mut self, ui: &Ui, rect: Rect) {
        let t = self.now_info();
        let (cover, name) = t.as_ref().map_or((None, "spot"), |t| (t.cover.as_deref(), t.album.as_str()));
        self.lyrics_back.update(ui.ctx(), cover, name);
        self.lyrics_back.paint(ui, rect);
        if self.is_playing() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    fn lyrics_buttons(&mut self, ui: &Ui, right_top: Pos2, page: bool) {
        let c = right_top + vec2(-32.0, 32.0);
        if mark_button(ui, c, Mark::Close, "Close lyrics") {
            self.settings.lyrics_open = false;
            self.leave_lyrics_page();
        }
        let c = c - vec2(38.0, 0.0);
        if !page {
            if mark_button(ui, c, Mark::Bigger, "Make lyrics bigger") {
                self.apply(Action::Go(View::Lyrics));
            }
        } else if self.lyrics_fit() && mark_button(ui, c, Mark::Smaller, "Show beside your songs") {
            self.settings.lyrics_open = true;
            self.leave_lyrics_page();
        }
    }

    /// Lyrics in this part of the window: the panel, or the full page.
    pub(crate) fn ui_lyrics(&mut self, ui: &mut Ui, rect: Rect, page: bool) {
        if !page {
            self.lyrics_backdrop(ui, rect);
        }
        let top = ui.ctx().screen_rect().top().max(if page { ui.max_rect().top() } else { rect.top() });
        self.lyrics_buttons(ui, pos2(rect.right(), top), page);
        let Some(t) = self.now_info() else {
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect.shrink(20.0)), |ui| message(ui, "Lyrics", "Play a song to see its lyrics here."));
            return;
        };
        self.find_words(&t);
        let big = page && rect.width() > 820.0;
        if big {
            let side = (rect.height() * 0.6).min(rect.width() * 0.34).min(440.0);
            let left = rect.left() + rect.width() * 0.05;
            let art = Rect::from_min_size(pos2(left, rect.center().y - side * 0.62), vec2(side, side));
            for k in 0..4 {
                let grow = 3.0 + k as f32 * 5.0;
                ui.painter().rect_filled(art.expand(grow).translate(vec2(0.0, 8.0)), 14.0 + grow, Color32::from_black_alpha(18));
            }
            paint_art(ui, &ui.painter().clone(), art, &t.album, 14.0, t.cover.as_deref());
            let below = Rect::from_min_size(art.left_bottom() + vec2(0.0, 22.0), vec2(side, 70.0));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(below), |ui| {
                one_line(ui, RichText::new(&t.title).font(bold(26.0)).color(white(1.0)));
                one_line(ui, RichText::new(&t.artist).size(16.0).color(white(0.7)));
            });
            let words = Rect::from_min_max(pos2(art.right() + rect.width() * 0.05, rect.top()), rect.max - vec2(24.0, 0.0));
            self.ui_words(&mut words_ui(ui, words, true), &t, (words.width() / 17.0).clamp(26.0, 40.0));
        } else {
            let y = if page { rect.top() + 4.0 } else { rect.top() + 16.0 };
            let art = Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(54.0, 54.0));
            paint_art(ui, &ui.painter().clone(), art, &t.album, 8.0, t.cover.as_deref());
            let end = if page { rect.right() - 16.0 } else { rect.right() - 94.0 };
            let name = Rect::from_min_max(pos2(art.right() + 12.0, art.top() + 5.0), pos2(end, art.bottom()));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(name), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                one_line(ui, RichText::new(&t.title).font(bold(17.0)).color(white(1.0)));
                one_line(ui, RichText::new(&t.artist).size(13.5).color(white(0.7)));
            });
            let words = Rect::from_min_max(pos2(rect.left() + 4.0, art.bottom() + 8.0), rect.max - vec2(8.0, 2.0));
            self.ui_words(&mut words_ui(ui, words, page), &t, (words.width() / 15.5).clamp(20.0, 30.0));
        }
    }

    /// Looks for the words when a new song starts.
    fn find_words(&mut self, t: &Track) {
        let key = (t.path.clone(), t.title.clone(), t.artist.clone());
        if self.lyrics.song.as_ref() != Some(&key) && self.loading.is_none() {
            let (tx, rx) = channel();
            let (song, ctx) = (t.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(find(&song));
                ctx.request_repaint();
            });
            self.lyrics = State { song: Some(key), rx: Some(rx), ..Default::default() };
        }
        if let Some(f) = self.lyrics.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.lyrics.found = Some(f);
            self.lyrics.rx = None;
        }
    }

    fn ui_words(&mut self, ui: &mut Ui, t: &Track, size: f32) {
        let found = match &self.lyrics.found {
            None => return message(ui, "Looking for lyrics…", ""),
            Some(Err(_)) => {
                message(ui, "Couldn't reach the lyrics library", "Check your internet connection.");
                ui.add_space(12.0);
                if ui.vertical_centered(|ui| ui.button("Try again").clicked()).inner {
                    self.lyrics = State::default();
                }
                return;
            }
            Some(Ok(None)) => {
                return message(ui, "No lyrics found", "You can add your own: put a .lrc file with the same name next to the song.")
            }
            Some(Ok(Some(l))) => l.clone(),
        };
        if found.instrumental && found.plain.is_empty() && found.synced.is_empty() {
            return message(ui, "♪ Instrumental", "This song has no words.");
        }

        let view = ui.max_rect();
        let list = rows(&found.synced, t.duration);
        let pos = self.position();
        let current = list.iter().rposition(|r| r.from <= pos + 0.1);
        let follow = self.lyrics.scrolled.map_or(true, |at| at.elapsed() > Duration::from_secs(4));
        let resized = (self.lyrics.shown_width - view.width()).abs() > 0.5;
        let moved = follow && (self.lyrics.shown_line != current || resized);
        let mut seek = None;
        let out = egui::ScrollArea::vertical()
            .id_salt(&t.path)
            .auto_shrink(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if list.is_empty() {
                    ui.add_space(12.0);
                    egui::Frame::none().inner_margin(egui::Margin::symmetric(PAD, 0.0)).show(ui, |ui| {
                        for line in found.plain.lines() {
                            ui.label(RichText::new(line).font(bold(size * 0.8)).color(white(0.92)));
                            ui.add_space(size * 0.35);
                        }
                    });
                    ui.add_space(24.0);
                } else {
                    ui.add_space(view.height() * 0.36);
                    for (i, row) in list.iter().enumerate() {
                        let now = current == Some(i);
                        let rest = if !follow {
                            0.75
                        } else if current.is_some_and(|c| i < c) {
                            0.3
                        } else if current.map_or(0, |c| c + 1) == i {
                            0.6
                        } else {
                            0.44
                        };
                        let r = draw_row(ui, i, row, &Paint { now, rest, view, size, pos }).on_hover_cursor(CursorIcon::PointingHand);
                        if now && moved {
                            // a bit above the middle, so more of what's next shows
                            let to = Rect::from_min_max(r.rect.min, r.rect.max + vec2(0.0, view.height() * 0.16));
                            let how = if resized { egui::style::ScrollAnimation::none() } else { egui::style::ScrollAnimation::duration(0.5) };
                            ui.scroll_to_rect_animation(to, Some(Align::Center), how);
                        }
                        if r.clicked() {
                            seek = Some(row.from);
                        }
                    }
                    ui.add_space(view.height() * 0.4);
                }
                if found.online {
                    ui.horizontal(|ui| {
                        ui.add_space(PAD);
                        ui.label(RichText::new("Lyrics from LRCLIB").size(12.0).color(white(0.5)));
                    });
                }
                ui.add_space(40.0);
            });
        if moved {
            self.lyrics.shown_line = current;
            self.lyrics.shown_width = view.width();
        }
        // let people scroll by hand without being pulled back right away
        if ui.input(|i| i.raw_scroll_delta.y != 0.0) && ui.rect_contains_pointer(out.inner_rect) {
            self.lyrics.scrolled = Some(Instant::now());
        }
        if !follow {
            self.lyrics.shown_line = None; // go back to the song afterwards
        }
        if let Some(at) = seek {
            self.lyrics.scrolled = None;
            self.seek_to(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, duration: f32) -> Track {
        Track { path: "x.mp3".into(), title: title.into(), artist: artist.into(), album: String::new(), track_no: 0, duration, added: 0, cover: None, guessed: None }
    }

    #[test]
    fn reads_timed_lines() {
        let l = parse("[ar:Someone]\n[00:12.50]first made-up line\n[00:20.00][01:05.25]repeated line\n[00:30]\n[Chorus]\n");
        let at: Vec<f32> = l.synced.iter().map(|x| x.0).collect();
        assert_eq!(at, [12.5, 20.0, 30.0, 65.25]);
        assert_eq!(l.synced[0].1, "first made-up line");
        assert_eq!(l.synced[2].1, "");
        assert!(l.plain.contains("[Chorus]") && !l.plain.contains("Someone"));
        assert!(parse("just words\nno times").synced.is_empty());
    }

    #[test]
    fn music_without_words_gets_dots() {
        let l = parse("[00:10.00]one\n[00:14.00]\n[00:15.00]two\n[00:18.00]\n[00:30.00]three\n");
        let r = rows(&l.synced, 40.0);
        let is: Vec<(f32, f32, bool)> = r.iter().map(|r| (r.from, r.to, r.words.is_some())).collect();
        // before the singing and the long break, but not the one-second pause
        assert_eq!(is, [(0.0, 10.0, false), (10.0, 14.0, true), (15.0, 18.0, true), (18.0, 30.0, false), (30.0, 40.0, true)]);
    }

    #[test]
    fn white_words_always_read_well() {
        for c in [Color32::WHITE, Color32::from_rgb(255, 230, 0), Color32::BLACK, Color32::from_rgb(0, 255, 120)] {
            let img = soften(&ColorImage::new([300, 200], c));
            assert!(img.pixels.iter().all(|p| 0.299 * p.r() as f32 + 0.587 * p.g() as f32 + 0.114 * p.b() as f32 <= 95.0), "{c:?} {:?}", img.pixels[0]);
        }
    }

    #[test]
    fn previews_get_words_without_times() {
        let hits = || -> Vec<Hit> {
            serde_json::from_str(
                r#"[{"trackName":"Other","artistName":"A","duration":200,"plainLyrics":"wrong","syncedLyrics":null,"instrumental":false},
                    {"trackName":"Song","artistName":"A","duration":200,"plainLyrics":"made up","syncedLyrics":"[00:01.00]made up","instrumental":false}]"#,
            )
            .unwrap()
        };
        let full = pick(hits(), &track("Song", "A", 201.0)).unwrap();
        assert_eq!((full.synced.len(), full.plain.as_str()), (1, "made up"));
        let preview = pick(hits(), &track("Song", "A", 30.0)).unwrap();
        assert_eq!((preview.synced.len(), preview.plain.as_str()), (0, "made up"));
        assert!(pick(hits(), &track("Missing", "A", 200.0)).is_none());
    }

    /// Looks up your own library and prints only counts, never the words.
    /// Run: cargo test --release library_lookup -- --ignored --nocapture
    #[test]
    #[ignore]
    fn library_lookup() {
        let (lib, _) = crate::load_library();
        let (mut timed, mut plain, mut none, mut errors) = (0, 0, 0, 0);
        for t in lib.tracks.iter().take(15) {
            match search(t) {
                Ok(Some(l)) if !l.synced.is_empty() => timed += 1,
                Ok(Some(_)) => plain += 1,
                Ok(None) => none += 1,
                Err(_) => errors += 1,
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        println!("timed {timed}, plain {plain}, none {none}, errors {errors}");
    }
}
