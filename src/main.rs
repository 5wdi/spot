// spot - a fast desktop music player written in Rust.
// Plays the music files on your computer (MP3, FLAC, WAV, OGG, M4A/AAC).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod chat;
mod community;
mod covers;
mod cui;
mod desktop;
mod discord;
mod fx;
mod holiday;
mod lyrics;
mod m4a;
mod names;
mod paths;
mod settings_ui;
mod shared;
mod theme;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, FontFamily, FontId, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, Ui,
};
use rand::seq::SliceRandom;
use rand::Rng;
use rodio::{Decoder, Sink, Source};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, UNIX_EPOCH};

const AUDIO_EXTS: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac"];


// ---------------------------------------------------------------- data

#[derive(Clone, Serialize, Deserialize)]
struct Track {
    path: PathBuf,
    title: String,
    artist: String,
    album: String,
    #[serde(default)]
    track_no: u32,
    duration: f32,
    added: u64,
    /// Image URI for the album cover: "file://..." or "https://..."
    #[serde(default)]
    cover: Option<String>,
    /// the file has no song info inside, so title and artist are a guess from this name
    #[serde(default)]
    guessed: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Playlist {
    name: String,
    tracks: Vec<PathBuf>,
}

fn default_volume() -> f32 {
    0.7
}

#[derive(Serialize, Deserialize)]
struct Library {
    #[serde(default)]
    folders: Vec<PathBuf>,
    #[serde(default)]
    tracks: Vec<Track>,
    #[serde(default)]
    playlists: Vec<Playlist>,
    #[serde(default)]
    liked: Vec<PathBuf>,
    #[serde(default = "default_volume")]
    volume: f32,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            folders: vec![],
            tracks: vec![],
            playlists: vec![],
            liked: vec![],
            volume: default_volume(),
        }
    }
}

fn config_path() -> PathBuf {
    crate::paths::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("spot")
        .join("library.json")
}

fn load_library() -> (Library, bool) {
    match std::fs::read_to_string(config_path()) {
        Ok(s) => (serde_json::from_str(&s).unwrap_or_default(), false),
        Err(_) => (Library::default(), true),
    }
}

struct Album {
    key: String,
    name: String,
    artist: String,
    tracks: Vec<usize>,
    added: u64,
    cover: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
enum View {
    Home,
    Search,
    Songs,
    Liked,
    Album(String),
    Playlist(usize),
    Community,
    Accept,
    Settings,
    Lyrics,
    Chat,
}

#[derive(Clone, Copy, PartialEq)]
enum Repeat {
    Off,
    All,
    One,
}

enum Action {
    Play { list: Vec<usize>, start: usize, src: View },
    ShufflePlay { list: Vec<usize>, src: View },
    TogglePause,
    Next,
    Prev,
    ToggleShuffle,
    CycleRepeat,
    ToggleLike(usize),
    AddToPlaylist(usize, usize),
    NewPlaylistWith(usize),
    RemoveFromPlaylist(usize, PathBuf),
    PlayNext(usize),
    Go(View),
    Back,
    NewPlaylist,
    DeletePlaylist(usize),
    AddFolder,
    RemoveFolder(usize),
    SortBy(usize),
    Rescan,
    Reveal(usize),
    ToggleMute,
    CommRefresh,
    PendRefresh,
    PlayCloud { pending: bool, start: usize },
    UploadPick,
    UploadSend,
    UploadCancel,
    Moderate(community::Song, bool),
    AdminOpen,
    AdminSave,
    AdminForget,
}

enum ScanMsg {
    Progress(usize),
    Done(Vec<Track>),
}

// ---------------------------------------------------------------- scanning

fn read_track(path: &Path) -> Track {
    use lofty::prelude::*;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let folder = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Unknown album".into());
    let added = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut t = Track {
        path: path.to_path_buf(),
        title: stem,
        artist: "Unknown artist".into(),
        album: folder,
        track_no: 0,
        duration: 0.0,
        added,
        cover: None,
        guessed: None,
    };
    let mut picture: Option<Vec<u8>> = None;
    let clean = |o: Option<std::borrow::Cow<str>>| {
        o.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    // Some downloaders write song info lofty refuses (a date like "20231004"), and then
    // nothing at all gets read. Without the info, at least get the length from the sound.
    let tagged = lofty::read_from_path(path).or_else(|_| {
        lofty::probe::Probe::open(path)?.options(lofty::config::ParseOptions::new().read_tags(false)).read()
    });
    if let Ok(tagged) = tagged {
        t.duration = tagged.properties().duration().as_secs_f32();
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(v) = clean(tag.title()) {
                t.title = v;
            }
            if let Some(v) = clean(tag.artist()) {
                t.artist = v;
            }
            if let Some(v) = clean(tag.album()) {
                t.album = v;
            }
            t.track_no = tag.track().unwrap_or(0);
            picture = tag.pictures().first().map(|p| p.data().to_vec());
        }
    }
    if !covers::known_artist(&t) {
        names::guess(&mut t);
    }
    t.cover = find_cover(path, &t.album, picture);
    t
}

fn covers_dir() -> PathBuf {
    crate::paths::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("spot")
        .join("covers")
}

/// Shrinks an image to a small JPEG thumbnail so many covers can be shown at once.
fn save_thumb(bytes: &[u8], dest: &Path) -> bool {
    match image::load_from_memory(bytes) {
        Ok(img) => {
            if let Some(d) = dest.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            img.thumbnail(320, 320)
                .to_rgb8()
                .save_with_format(dest, image::ImageFormat::Jpeg)
                .is_ok()
        }
        Err(_) => false,
    }
}

/// Cover art for a song: art built into the file, else an image in its folder.
fn find_cover(path: &Path, album: &str, picture: Option<Vec<u8>>) -> Option<String> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match &picture {
        // songs with their own picture always show exactly that one
        Some(bytes) => bytes.hash(&mut h),
        None => {
            album.to_lowercase().hash(&mut h);
            path.parent().hash(&mut h);
        }
    }
    let dest = covers_dir().join(format!("{:016x}.jpg", h.finish()));
    let uri = |p: &Path| Some(format!("file://{}", p.display()));
    if dest.exists() {
        return uri(&dest);
    }
    if let Some(bytes) = picture {
        if save_thumb(&bytes, &dest) {
            return uri(&dest);
        }
    }
    let dir = path.parent()?;
    for name in ["cover.jpg", "folder.jpg", "front.jpg", "albumart.jpg", "cover.png", "folder.png", "front.png"] {
        if let Ok(bytes) = std::fs::read(dir.join(name)) {
            if save_thumb(&bytes, &dest) {
                return uri(&dest);
            }
        }
    }
    None
}

/// Every song file in these folders, with its size and when it last changed.
fn song_files(folders: &[PathBuf]) -> Vec<(PathBuf, u64, u64)> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for folder in folders {
        for e in walkdir::WalkDir::new(folder).into_iter().filter_map(Result::ok) {
            let ok = e.file_type().is_file()
                && e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| AUDIO_EXTS.contains(&x.to_ascii_lowercase().as_str()));
            if ok && seen.insert(e.path().to_path_buf()) {
                let m = e.metadata().ok();
                let changed = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                out.push((e.path().to_path_buf(), m.map_or(0, |m| m.len()), changed.map_or(0, |d| d.as_secs())));
            }
        }
    }
    out.sort();
    out
}

/// Says so when songs are added to, changed in or removed from the folders.
/// Waits until the files stop changing, so a song isn't read half copied.
fn watch(folders: Vec<PathBuf>, tx: Sender<()>, ctx: egui::Context) {
    let mut known = song_files(&folders);
    let mut last = known.clone();
    loop {
        std::thread::sleep(Duration::from_secs(4));
        let now = song_files(&folders);
        if now == last && now != known {
            known = now.clone();
            if tx.send(()).is_err() {
                return; // the folder list changed, so a new watcher took over
            }
            ctx.request_repaint();
        }
        last = now;
    }
}

fn scan(folders: Vec<PathBuf>, old: HashMap<PathBuf, Track>, tx: Sender<ScanMsg>, ctx: egui::Context) {
    let mut out: Vec<Track> = Vec::new();
    for (path, _, changed) in song_files(&folders) {
        let t = match old.get(&path) {
            Some(t) if t.added == changed && t.duration > 0.0 => t.clone(),
            _ => read_track(&path),
        };
        out.push(t);
        if out.len() % 25 == 0 {
            let _ = tx.send(ScanMsg::Progress(out.len()));
            ctx.request_repaint();
        }
    }
    for t in &mut out {
        let guess = t.guessed.is_some();
        names::apply_saved(t);
        if guess && t.guessed.is_none() {
            t.cover = covers::cached(t).or(t.cover.take());
        }
        if t.cover.is_none() {
            t.cover = covers::cached(t);
        }
    }
    shared::remove_old_clips();
    let _ = tx.send(ScanMsg::Done(out));
    ctx.request_repaint();
}

/// Draws real album art if it's loaded, otherwise the generated color tile.
fn paint_art(ui: &Ui, p: &Painter, r: Rect, name: &str, rounding: f32, uri: Option<&str>) {
    if let Some(u) = uri {
        if let Ok(egui::load::TexturePoll::Ready { texture }) = ui.ctx().try_load_texture(
            u,
            egui::TextureOptions::LINEAR,
            egui::load::SizeHint::default(),
        ) {
            p.rect_filled(r, rounding, theme::card());
            egui::Image::from_texture(texture)
                .rounding(rounding)
                .paint_at(ui, r);
            return;
        }
    }
    paint_cover(p, r, name, rounding);
}

/// Which cover to show at `time` seconds, how far the next one has faded in
/// (0 to 1), and how long until something changes.
fn rotation(time: f64, count: usize) -> (usize, f32, f64) {
    const EACH: f64 = 4.0;
    const FADE: f64 = 0.5;
    let at = time.rem_euclid(EACH);
    let i = (time / EACH) as usize % count;
    let hold = EACH - FADE;
    if at < hold { (i, 0.0, hold - at) } else { (i, ((at - hold) / FADE) as f32, 0.0) }
}

/// Shows each cover in turn, fading from one to the next.
fn rotating_art(ui: &Ui, p: &Painter, r: Rect, name: &str, rounding: f32, arts: &[&str]) {
    let minimized = ui.input(|i| i.viewport().minimized.unwrap_or(false));
    if arts.len() < 2 || minimized || !ui.is_rect_visible(r) {
        return paint_art(ui, p, r, name, rounding, arts.first().copied());
    }
    let (i, fade, wait) = rotation(ui.input(|i| i.time), arts.len());
    paint_art(ui, p, r, name, rounding, Some(arts[i]));
    // asked for early, so it's loaded by the time it fades in
    let next = ui.ctx().try_load_texture(arts[(i + 1) % arts.len()], egui::TextureOptions::LINEAR, egui::load::SizeHint::default());
    if let (true, Ok(egui::load::TexturePoll::Ready { texture })) = (fade > 0.0, next) {
        let a = (fade * fade * (3.0 - 2.0 * fade) * 255.0) as u8;
        egui::Image::from_texture(texture).rounding(rounding).tint(Color32::from_white_alpha(a)).paint_at(ui, r);
    }
    // sleeps between fades, and 30 steps a second is smooth enough for one
    ui.ctx().request_repaint_after(Duration::from_secs_f64(wait.max(0.033)));
}

// ---------------------------------------------------------------- drawing helpers

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn hue_color(key: &str, s: f32, v: f32) -> Color32 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.to_lowercase().hash(&mut h);
    let hue = (h.finish() % 360) as f32 / 360.0;
    egui::ecolor::Hsva::new(hue, s, v, 1.0).into()
}

fn darken(c: Color32, f: f32) -> Color32 {
    Color32::from_rgb(
        (c.r() as f32 * f) as u8,
        (c.g() as f32 * f) as u8,
        (c.b() as f32 * f) as u8,
    )
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(|c| c.to_uppercase())
        .collect()
}

fn paint_cover(p: &Painter, r: Rect, name: &str, rounding: f32) {
    p.rect_filled(r, rounding, hue_color(name, 0.55, 0.55));
    // a darker diagonal band gives the tile some depth
    let tri = vec![r.right_top(), r.right_bottom(), r.left_bottom()];
    p.add(egui::Shape::convex_polygon(
        tri,
        Color32::from_black_alpha(45),
        Stroke::NONE,
    ));
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        initials(name),
        bold(r.height() * 0.36),
        Color32::from_white_alpha(215),
    );
}

fn liked_cover(p: &Painter, r: Rect, rounding: f32) {
    p.rect_filled(r, rounding, theme::accent());
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        "♥",
        FontId::proportional(r.height() * 0.45),
        theme::on_accent(),
    );
}

fn vgradient(p: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut m = egui::Mesh::default();
    m.colored_vertex(rect.left_top(), top);
    m.colored_vertex(rect.right_top(), top);
    m.colored_vertex(rect.left_bottom(), bottom);
    m.colored_vertex(rect.right_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    p.add(egui::Shape::mesh(m));
}

#[derive(Clone, Copy)]
enum Icon {
    Play,
    Pause,
    Next,
    Prev,
}

fn paint_icon(p: &Painter, c: Pos2, s: f32, icon: Icon, color: Color32) {
    let tri = |pts: Vec<Pos2>| egui::Shape::convex_polygon(pts, color, Stroke::NONE);
    match icon {
        Icon::Play => {
            p.add(tri(vec![
                c + vec2(-0.38 * s, -0.5 * s),
                c + vec2(0.52 * s, 0.0),
                c + vec2(-0.38 * s, 0.5 * s),
            ]));
        }
        Icon::Pause => {
            let w = 0.28 * s;
            p.rect_filled(
                Rect::from_min_size(c + vec2(-0.4 * s, -0.48 * s), vec2(w, 0.96 * s)),
                1.0,
                color,
            );
            p.rect_filled(
                Rect::from_min_size(c + vec2(0.12 * s, -0.48 * s), vec2(w, 0.96 * s)),
                1.0,
                color,
            );
        }
        Icon::Next | Icon::Prev => {
            let d = if matches!(icon, Icon::Next) { 1.0 } else { -1.0 };
            p.add(tri(vec![
                c + vec2(-0.45 * s * d, -0.48 * s),
                c + vec2(0.3 * s * d, 0.0),
                c + vec2(-0.45 * s * d, 0.48 * s),
            ]));
            let bx = c.x + 0.32 * s * d;
            p.rect_filled(
                Rect::from_center_size(pos2(bx, c.y), vec2(0.16 * s, 0.96 * s)),
                1.0,
                color,
            );
        }
    }
}

fn fmt_time(secs: f32) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn fmt_total(secs: f32) -> String {
    let m = (secs / 60.0).round() as u64;
    if m >= 60 {
        format!("{} hr {} min", m / 60, m % 60)
    } else {
        format!("{} min", m)
    }
}

/// A thin, Spotify-style progress/volume bar. Returns the new fraction if the user interacted.
fn slider_bar(ui: &Ui, p: &Painter, rect: Rect, id: &str, frac: f32) -> (Response, Option<f32>) {
    let resp = ui
        .interact(rect, ui.id().with(id), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let mut f = frac.clamp(0.0, 1.0);
    let mut nf = None;
    if resp.dragged() || resp.clicked() || resp.drag_stopped() {
        if let Some(pos) = resp.interact_pointer_pos().or(ui.ctx().pointer_latest_pos()) {
            f = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            nf = Some(f);
        }
    }
    let big = fx::hover_if(ui, &resp, resp.hovered() || resp.dragged());
    let merry = holiday::showing();
    let high = if merry { 6.0 } else { 4.0 } + 2.0 * big;
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), high));
    p.rect_filled(track, high / 2.0, theme::faint());
    let fill = Rect::from_min_max(track.min, pos2(track.left() + track.width() * f, track.max.y));
    if merry {
        holiday::candy(p, fill);
    } else {
        p.rect_filled(fill, high / 2.0, fx::blend(theme::text(), theme::accent(), big));
    }
    if big > 0.01 {
        p.circle_filled(pos2(fill.right(), track.center().y), 7.5 * big, theme::text());
    }
    (resp, nf)
}

fn icon_hit(ui: &Ui, rect: Rect, id: &str) -> Response {
    ui.interact(rect, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}

/// A soft round light behind a small button while the mouse is on it.
fn button_glow(ui: &Ui, p: &Painter, r: &Response, size: f32) -> f32 {
    let h = fx::hover(ui, r);
    let pressed = fx::press(ui, r);
    if h > 0.01 {
        p.circle_filled(r.rect.center(), size * (0.8 + 0.2 * h - 0.12 * pressed), theme::text().gamma_multiply(0.10 * h + 0.06 * pressed));
    }
    h
}

fn glyph_toggle(ui: &Ui, p: &Painter, c: Pos2, glyph: &str, on: bool, id: &str, tip: &str) -> Response {
    let r = icon_hit(ui, Rect::from_center_size(c, vec2(36.0, 36.0)), id).on_hover_text(tip);
    let h = button_glow(ui, p, &r, 18.0);
    let lit = fx::toggle(ui.ctx(), r.id.with("on"), on, 0.2);
    p.text(c, Align2::CENTER_CENTER, glyph, FontId::proportional(17.0), fx::blend(fx::blend(theme::subtle(), theme::text(), h), theme::accent(), lit));
    if lit > 0.01 {
        p.circle_filled(c + vec2(0.0, 15.0), 2.2 * lit, theme::accent());
    }
    r
}

/// A heart that sends out a ring when something gets liked.
fn heart(ui: &Ui, p: &Painter, c: Pos2, liked: bool, hover: f32, id: egui::Id) {
    let lit = fx::toggle(ui.ctx(), id.with("liked"), liked, 0.4);
    if liked && lit < 1.0 {
        p.circle_stroke(c, 6.0 + 15.0 * lit, Stroke::new(2.5 * (1.0 - lit), theme::accent()));
    }
    p.text(c, Align2::CENTER_CENTER, "♥", FontId::proportional(18.0), fx::blend(fx::blend(theme::subtle(), theme::text(), hover), theme::accent(), lit));
}

/// `lit` draws the selected background too; the main tabs share one that slides.
fn nav_item(ui: &mut Ui, icon: &str, label: &str, selected: bool, lit: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = fx::hover(ui, &resp);
    let on = fx::toggle(ui.ctx(), resp.id.with("on"), selected, 0.2);
    let p = ui.painter();
    if lit && on > 0.01 {
        p.rect_filled(rect, 9.0, theme::card().gamma_multiply(on));
    }
    if !selected && h > 0.01 {
        p.rect_filled(rect, 9.0, theme::row_hover().gamma_multiply(h));
    }
    let color = fx::blend(theme::subtle(), theme::text(), h.max(on));
    p.text(pos2(rect.left() + 26.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(18.0), fx::blend(color, theme::accent(), on));
    let clip = p.with_clip_rect(Rect::from_min_max(pos2(rect.left() + 44.0, rect.top()), pos2(rect.right() - 8.0, rect.bottom())).intersect(ui.clip_rect()));
    clip.text(
        pos2(rect.left() + 50.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if selected { bold(15.5) } else { FontId::proportional(15.5) },
        color,
    );
    resp
}

struct Cols {
    num: f32,
    cover: f32,
    title: f32,
    title_end: f32,
    album: f32,
    album_end: f32,
    heart: f32,
    dur: f32,
    dots: f32,
    show_album: bool,
    /// lyrics are open in a small window: no numbers, and the heart is in the menu
    narrow: bool,
}

fn cols(r: Rect) -> Cols {
    let w = r.width();
    let show_album = w > 700.0;
    let narrow = w < 470.0;
    let cover = r.left() + if narrow { 8.0 } else { 56.0 };
    let heart = if narrow { r.right() - 92.0 } else { r.right() - 128.0 };
    let album = if show_album { r.left() + w * 0.54 } else { heart };
    Cols {
        num: r.left() + 28.0,
        cover,
        title: cover + 62.0,
        title_end: album - 22.0,
        album,
        album_end: heart - 26.0,
        heart,
        dur: r.right() - 54.0,
        dots: r.right() - 26.0,
        show_album,
        narrow,
    }
}

/// Everything that can be done with one song: the ⋯ button and right-click.
#[allow(clippy::too_many_arguments)]
fn song_menu(ui: &mut Ui, lib: &Library, ti: usize, liked: bool, playlist: Option<usize>, list: &[usize], at: usize, src: &View, acts: &mut Vec<Action>) {
    ui.set_min_width(220.0);
    ui.spacing_mut().item_spacing.y = 4.0;
    let t = &lib.tracks[ti];
    let mut pick = |ui: &mut Ui, label: &str, a: Action| {
        if ui.button(label).clicked() {
            acts.push(a);
            ui.close_menu();
        }
    };
    pick(ui, "▶  Play", Action::Play { list: list.to_vec(), start: at, src: src.clone() });
    pick(ui, "⤵  Play next", Action::PlayNext(ti));
    pick(ui, if liked { "♥  Remove from Liked songs" } else { "♥  Save to Liked songs" }, Action::ToggleLike(ti));
    ui.menu_button("+  Add to playlist", |ui| {
        pick(ui, "New playlist", Action::NewPlaylistWith(ti));
        if !lib.playlists.is_empty() {
            ui.separator();
        }
        for (pi, pl) in lib.playlists.iter().enumerate() {
            pick(ui, &pl.name, Action::AddToPlaylist(ti, pi));
        }
    });
    if let Some(pi) = playlist {
        pick(ui, "✖  Remove from this playlist", Action::RemoveFromPlaylist(pi, t.path.clone()));
    }
    ui.separator();
    pick(ui, "💿  Go to album", Action::Go(View::Album(t.album.to_lowercase())));
    pick(ui, "📁  Show in folder", Action::Reveal(ti));
}

/// The songs of a page. Goes inside a scroll area; only the rows in sight are drawn.
#[allow(clippy::too_many_arguments)]
fn track_table(
    ui: &mut Ui,
    lib: &Library,
    now: Option<&PathBuf>,
    playing: bool,
    list: &[usize],
    playlist: Option<usize>,
    src: &View,
    acts: &mut Vec<Action>,
) {
    if list.is_empty() {
        ui.add_space(44.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Nothing here yet").font(bold(22.0)).color(theme::text()));
            ui.add_space(6.0);
            ui.label(RichText::new("Click ⋯ next to any song to like it or add it to a playlist.").size(15.0).color(theme::subtle()));
        });
        return;
    }
    let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let c = cols(hr);
    let p = ui.painter().clone();
    let small = FontId::proportional(13.0);
    if !c.narrow {
        p.text(pos2(c.num, hr.center().y), Align2::CENTER_CENTER, "#", small.clone(), theme::subtle());
    }
    p.text(pos2(c.cover, hr.center().y), Align2::LEFT_CENTER, "Title", small.clone(), theme::subtle());
    if c.show_album {
        p.text(pos2(c.album, hr.center().y), Align2::LEFT_CENTER, "Album", small.clone(), theme::subtle());
    }
    p.text(pos2(c.dur, hr.center().y), Align2::RIGHT_CENTER, "Time", small, theme::subtle());
    p.hline(hr.x_range(), hr.bottom(), Stroke::new(1.0_f32, theme::row_hover()));
    ui.add_space(8.0);

    let row_h = 66.0;
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h * list.len() as f32), Sense::hover());
    let seen = ui.clip_rect();
    let first = ((seen.top() - all.top()) / row_h).floor().max(0.0) as usize;
    let last = (((seen.bottom() - all.top()) / row_h).ceil().max(0.0) as usize).min(list.len());
    let time = ui.input(|i| i.time);
    for i in first..last {
        let ti = list[i];
        let t = &lib.tracks[ti];
        let rect = Rect::from_min_size(all.min + vec2(0.0, i as f32 * row_h), vec2(all.width(), row_h)).shrink2(vec2(0.0, 1.0));
        let resp = ui.interact(rect, ui.id().with(("row", i)), Sense::click());
        let c = cols(rect);
        // stays on while the mouse is over the row's own small buttons
        let h = fx::hover_if(ui, &resp, resp.contains_pointer());
        let is_cur = now == Some(&t.path);
        let cy = rect.center().y;
        if h > 0.01 {
            p.rect_filled(rect, 10.0, theme::row_hover().gamma_multiply(h));
        }

        // cover, with a play button on it
        let cover = Rect::from_min_size(pos2(c.cover, cy - 24.0), vec2(48.0, 48.0));
        paint_art(ui, &p, cover, &t.album, 7.0, t.cover.as_deref());
        let dance = is_cur && playing;
        let shade = h.max(if dance && c.narrow { 1.0 } else { 0.0 });
        if shade > 0.01 {
            p.rect_filled(cover, 7.0, Color32::from_black_alpha((130.0 * shade) as u8));
        }
        if h > 0.01 {
            let icon = if dance { Icon::Pause } else { Icon::Play };
            paint_icon(&p, cover.center(), 9.0 + 7.0 * h, icon, Color32::WHITE.gamma_multiply(h));
        }
        let pr = ui.interact(cover, resp.id.with("play"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let play = || Action::Play { list: list.to_vec(), start: i, src: src.clone() };
        if pr.clicked() {
            acts.push(if is_cur { Action::TogglePause } else { play() });
        }
        let bars_at = if c.narrow { cover.center().x } else { c.num };
        if dance && (!c.narrow || h < 0.5) {
            for k in 0..3 {
                let tall = 4.0 + 10.0 * (((time * 7.0 + k as f64 * 1.7).sin() * 0.5 + 0.5) as f32);
                let x = bars_at - 7.0 + k as f32 * 5.0;
                p.rect_filled(Rect::from_min_max(pos2(x, cy + 8.0 - tall), pos2(x + 3.5, cy + 8.0)), 1.5, if c.narrow { Color32::WHITE } else { theme::accent() });
            }
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        } else if !c.narrow {
            p.text(pos2(c.num, cy), Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(14.5), if is_cur { theme::accent() } else { theme::subtle() });
        }

        let part = |from: f32, to: f32| p.with_clip_rect(Rect::from_min_max(pos2(from, rect.top()), pos2(to, rect.bottom())).intersect(seen));
        let tp = part(c.title, c.title_end);
        tp.text(pos2(c.title, cy - 10.0), Align2::LEFT_CENTER, &t.title, FontId::proportional(16.0), if is_cur { theme::accent() } else { theme::text() });
        tp.text(pos2(c.title, cy + 12.0), Align2::LEFT_CENTER, &t.artist, FontId::proportional(13.5), theme::subtle());
        if c.show_album {
            part(c.album, c.album_end).text(pos2(c.album, cy), Align2::LEFT_CENTER, &t.album, FontId::proportional(14.5), theme::subtle());
        }

        let liked = lib.liked.contains(&t.path);
        if !c.narrow && (liked || h > 0.01) {
            let at = Rect::from_center_size(pos2(c.heart, cy), vec2(34.0, 34.0));
            let r = ui
                .interact(at, resp.id.with("heart"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if liked { "Remove from Liked songs" } else { "Save to Liked songs" });
            let mut hp = p.clone();
            hp.multiply_opacity(if liked { 1.0 } else { h });
            heart(ui, &hp, at.center(), liked, fx::hover(ui, &r), egui::Id::new(("heart", &t.path)));
            if r.clicked() {
                acts.push(Action::ToggleLike(ti));
            }
        }
        p.text(pos2(c.dur, cy), Align2::RIGHT_CENTER, fmt_time(t.duration), FontId::proportional(13.5), theme::subtle());

        // the same menu as a right-click, where everyone can find it
        let spot = Rect::from_center_size(pos2(c.dots, cy), vec2(34.0, 34.0));
        let mut dots = ui.new_child(egui::UiBuilder::new().id_salt(("dots", i)).max_rect(spot).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
        dots.spacing_mut().button_padding = egui::Vec2::ZERO;
        let face = RichText::new("⋯").font(bold(19.0)).color(fx::blend(theme::subtle(), theme::text(), h));
        egui::menu::menu_custom_button(&mut dots, egui::Button::new(face).frame(false).min_size(spot.size()), |ui| {
            song_menu(ui, lib, ti, liked, playlist, list, i, src, acts);
        });

        if resp.double_clicked() {
            acts.push(play());
        }
        resp.context_menu(|ui| song_menu(ui, lib, ti, liked, playlist, list, i, src, acts));
    }
}

// ---------------------------------------------------------------- app

struct SpotApp {
    lib: Library,
    audio: Option<audio::Output>,
    sink: Option<Sink>,
    now: Option<PathBuf>,
    paused: bool,
    queue: Vec<PathBuf>,
    qpos: usize,
    queue_src: Option<View>,
    shuffle: bool,
    repeat: Repeat,
    view: View,
    back: Vec<View>,
    search: String,
    focus_search: bool,
    by_path: HashMap<PathBuf, usize>,
    sorted: Vec<usize>,
    albums: Vec<Album>,
    /// the last songs that were added, newest first
    newest: Vec<usize>,
    search_keys: Vec<String>,
    scan_rx: Option<Receiver<ScanMsg>>,
    /// covers found online for songs that had none
    cover_rx: Option<Receiver<covers::Found>>,
    /// tells when songs are added to the folders while spot is open
    watch_rx: Option<(Vec<PathBuf>, Receiver<()>)>,
    scan_count: usize,
    seek_preview: Option<f32>,
    status: Option<(String, Instant)>,
    dirty: bool,
    shown_title: Option<PathBuf>,
    fail_streak: usize,
    pre_mute: Option<f32>,
    ctx: egui::Context,
    // community
    net_tx: Sender<cui::CMsg>,
    net_rx: Receiver<cui::CMsg>,
    cloud: HashMap<PathBuf, community::Song>,
    cloud_tracks: HashMap<PathBuf, Track>,
    comm: Option<Result<Vec<community::Song>, String>>,
    comm_loading: bool,
    pend: Option<Result<Vec<community::Song>, String>>,
    pend_loading: bool,
    busy: HashSet<String>,
    fetching: HashSet<PathBuf>,
    loading: Option<PathBuf>,
    admin: Option<String>,
    admin_open: bool,
    admin_input: String,
    admin_checking: bool,
    up: Option<cui::Upload>,
    // look and layout
    settings: theme::Settings,
    applied: Option<theme::Settings>,
    applied_font: String,
    settings_unsaved: bool,
    presence: discord::Presence,
    lyrics: lyrics::State,
    lyrics_back: lyrics::Backdrop,
    chat: chat::Chat,
    // movement
    /// the page that's open, and how far it has opened
    page_of: View,
    page: fx::Opening,
    page_tint: Color32,
    cover_colors: HashMap<String, Color32>,
    /// where the clicked cover was: it flies from there to its place on the new page
    fly: Option<Rect>,
    fly_next: Option<Rect>,
    song_in: fx::Opening,
    song_of: Option<PathBuf>,
    /// colors on their way from one theme to the next
    look: fx::Opening,
    look_from: theme::Colors,
    look_now: theme::Colors,
    look_goal: theme::Colors,
    settings_tab: usize,
    /// moves only while someone is looking, so the snow waits for them
    snow_time: f64,
    last_frame: f64,
}

impl SpotApp {
    fn new(ctx: &egui::Context) -> Self {
        let settings = theme::load();
        theme::apply_font(ctx, &settings.font);
        let look = settings.look();
        theme::apply(ctx, &settings, look);
        holiday::set(settings.merry());
        egui_extras::install_image_loaders(ctx);
        let (mut lib, first_run) = load_library();
        let clips = shared::old_clips_dir();
        lib.tracks.retain(|t| !t.path.starts_with(&clips));
        if first_run {
            if let Some(music) = dirs::audio_dir() {
                if music.exists() {
                    lib.folders.push(music);
                }
            }
        }
        let (net_tx, net_rx) = channel();
        let mut app = Self {
            lib,
            audio: audio::Output::open(),
            sink: None,
            now: None,
            paused: true,
            queue: vec![],
            qpos: 0,
            queue_src: None,
            shuffle: false,
            repeat: Repeat::Off,
            view: View::Home,
            back: vec![],
            search: String::new(),
            focus_search: false,
            by_path: HashMap::new(),
            sorted: vec![],
            albums: vec![],
            newest: vec![],
            search_keys: vec![],
            scan_rx: None,
            cover_rx: None,
            watch_rx: None,
            scan_count: 0,
            seek_preview: None,
            status: None,
            dirty: first_run,
            shown_title: None,
            fail_streak: 0,
            pre_mute: None,
            ctx: ctx.clone(),
            net_tx,
            net_rx,
            cloud: HashMap::new(),
            cloud_tracks: HashMap::new(),
            comm: None,
            comm_loading: false,
            pend: None,
            pend_loading: false,
            busy: HashSet::new(),
            fetching: HashSet::new(),
            loading: None,
            admin: community::load_admin().filter(|_| community::configured()),
            admin_open: false,
            admin_input: String::new(),
            admin_checking: false,
            up: None,
            applied_font: settings.font.clone(),
            settings_unsaved: false,
            presence: discord::Presence::start(),
            lyrics: Default::default(),
            lyrics_back: Default::default(),
            chat: chat::Chat::start(ctx),
            applied: Some(settings.clone()),
            settings,
            page_of: View::Home,
            page: fx::Opening::start(),
            page_tint: theme::panel(),
            cover_colors: HashMap::new(),
            fly: None,
            fly_next: None,
            song_in: fx::Opening::start(),
            song_of: None,
            look: fx::Opening::start(),
            look_from: look,
            look_now: look,
            look_goal: look,
            settings_tab: 0,
            snow_time: 0.0,
            last_frame: 0.0,
        };
        app.rebuild();
        if app.audio.is_none() {
            app.toast("No audio output device found");
        }
        app.start_scan(true);
        app
    }

    fn save(&mut self) {
        let path = config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string(&self.lib) {
            let _ = std::fs::write(path, s);
        }
        self.dirty = false;
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    fn rebuild(&mut self) {
        let t = &self.lib.tracks;
        self.by_path = t.iter().enumerate().map(|(i, x)| (x.path.clone(), i)).collect();
        let mut sorted: Vec<usize> = (0..t.len()).collect();
        sorted.sort_by_cached_key(|&i| {
            let x = &t[i];
            (
                x.artist.to_lowercase(),
                x.album.to_lowercase(),
                x.track_no,
                x.title.to_lowercase(),
            )
        });
        self.search_keys = t
            .iter()
            .map(|x| format!("{} {} {}", x.title, x.artist, x.album).to_lowercase())
            .collect();
        let mut map: BTreeMap<String, Album> = BTreeMap::new();
        for &i in &sorted {
            let x = &t[i];
            let key = x.album.to_lowercase();
            let a = map.entry(key.clone()).or_insert_with(|| Album {
                key,
                name: x.album.clone(),
                artist: x.artist.clone(),
                tracks: vec![],
                added: 0,
                cover: None,
            });
            if a.artist != x.artist {
                a.artist = "Various artists".into();
            }
            if a.cover.is_none() {
                a.cover = x.cover.clone();
            }
            a.tracks.push(i);
            a.added = a.added.max(x.added);
        }
        let mut albums: Vec<Album> = map.into_values().collect();
        for a in &mut albums {
            a.tracks
                .sort_by_cached_key(|&i| (t[i].track_no, t[i].title.to_lowercase()));
        }
        albums.sort_by(|a, b| b.added.cmp(&a.added));
        self.albums = albums;
        let mut newest = sorted.clone();
        newest.sort_by_key(|&i| std::cmp::Reverse(t[i].added));
        // "sorted" is by artist; the other orders build on it
        match self.settings.sort {
            1 => sorted.sort_by_cached_key(|&i| t[i].title.to_lowercase()),
            2 => sorted.sort_by_cached_key(|&i| (t[i].album.to_lowercase(), t[i].track_no)),
            3 => sorted.clone_from(&newest),
            4 => sorted.sort_by(|&a, &b| t[b].duration.total_cmp(&t[a].duration)),
            _ => {}
        }
        newest.truncate(16);
        self.newest = newest;
        self.sorted = sorted;
    }

    /// `fresh` reads every file again instead of only new and changed ones.
    fn start_scan(&mut self, fresh: bool) {
        let (tx, rx) = channel();
        let folders = self.lib.folders.clone();
        let ctx = self.ctx.clone();
        if self.watch_rx.as_ref().map(|w| &w.0) != Some(&folders) {
            let (wtx, wrx) = channel();
            let (f, c) = (folders.clone(), ctx.clone());
            std::thread::spawn(move || watch(f, wtx, c));
            self.watch_rx = Some((folders.clone(), wrx));
        }
        let old = if fresh { HashMap::new() } else { self.lib.tracks.iter().map(|t| (t.path.clone(), t.clone())).collect() };
        std::thread::spawn(move || scan(folders, old, tx, ctx));
        self.scan_rx = Some(rx);
        self.scan_count = 0;
    }

    fn poll_scan(&mut self) {
        let changed = self.watch_rx.as_ref().is_some_and(|w| w.1.try_iter().count() > 0);
        if changed {
            self.start_scan(false);
        }
        let mut done = None;
        if let Some(rx) = &self.scan_rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    ScanMsg::Progress(n) => self.scan_count = n,
                    ScanMsg::Done(t) => done = Some(t),
                }
            }
        }
        if let Some(tracks) = done {
            self.scan_rx = None;
            let n = tracks.len();
            self.lib.tracks = tracks;
            self.rebuild();
            self.dirty = true;
            if n > 0 {
                self.toast(format!("Library updated: {} songs", n));
            }
            self.cover_rx = None; // stops a search that's still running
            let songs = self.lib.tracks.clone();
            if self.settings.find_covers && !songs.is_empty() {
                let (tx, rx) = channel();
                let ctx = self.ctx.clone();
                std::thread::spawn(move || covers::find_missing(songs, tx, || ctx.request_repaint()));
                self.cover_rx = Some(rx);
            }
        }
        if !self.settings.find_covers {
            self.cover_rx = None;
        }
        let found: Vec<covers::Found> = self.cover_rx.iter().flat_map(|rx| rx.try_iter()).collect();
        let mut changed = false;
        for f in found {
            if let Some(t) = self.lib.tracks.iter_mut().find(|t| t.path == f.path) {
                if t.title == f.title && t.artist == f.artist && t.cover == f.cover {
                    continue;
                }
                if self.now.as_ref() == Some(&f.path) {
                    self.shown_title = None; // show the new name in the window title
                }
                *t = f;
                changed = true;
            }
        }
        if changed {
            self.rebuild();
            self.dirty = true;
        }
    }

    // ---------------- playback

    fn is_playing(&self) -> bool {
        self.sink.is_some() && !self.paused
    }

    fn position(&self) -> f32 {
        #[cfg(test)]
        if let Some(at) = pictures::AT.get() {
            return at;
        }
        self.sink.as_ref().map(|s| s.get_pos().as_secs_f32()).unwrap_or(0.0)
    }

    fn now_track(&self) -> Option<usize> {
        self.now.as_ref().and_then(|p| self.by_path.get(p).copied())
    }

    /// Song info for any path: a library song or a free-music stream.
    fn info(&self, p: &PathBuf) -> Option<Track> {
        if let Some(&i) = self.by_path.get(p) {
            return Some(self.lib.tracks[i].clone());
        }
        self.cloud_info(p)
    }

    fn now_info(&self) -> Option<Track> {
        self.now.as_ref().and_then(|p| self.info(p))
    }

    fn start_queue(&mut self, list: Vec<usize>, start: usize, src: Option<View>) {
        let q: Vec<PathBuf> = list.iter().map(|&i| self.lib.tracks[i].path.clone()).collect();
        self.start_queue_paths(q, start, src);
    }

    fn start_queue_paths(&mut self, mut q: Vec<PathBuf>, start: usize, src: Option<View>) {
        if q.is_empty() {
            return;
        }
        let mut pos = start.min(q.len() - 1);
        if self.shuffle {
            let first = q.remove(pos);
            q.shuffle(&mut rand::thread_rng());
            q.insert(0, first);
            pos = 0;
        }
        self.queue = q;
        self.qpos = pos;
        self.queue_src = src;
        self.fail_streak = 0;
        self.play_current();
    }

    fn play_current(&mut self) {
        let Some(path) = self.queue.get(self.qpos).cloned() else {
            return;
        };
        self.sink = None;
        self.now = Some(path.clone());
        self.paused = true;
        // community song that isn't downloaded yet: fetch it, then play
        if self.ensure_cloud(&path) {
            self.loading = Some(path);
            return;
        }
        self.loading = None;
        let vol = self.lib.volume.powi(2);
        let Some(output) = &self.audio else {
            self.toast("No audio output device found");
            return;
        };
        let result = (|| -> Result<(Sink, Option<Duration>), String> {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            // read the whole song first, so a busy disk or OneDrive can't make it skip
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let sink = output.sink();
            sink.set_volume(vol);
            let mut length = None;
            if ext == "m4a" || ext == "aac" || ext == "mp4" {
                // M4A/AAC goes through spot's own reader
                sink.append(m4a::M4aSource::new(bytes, &ext)?);
            } else {
                // a bad or unusual file must never crash spot: treat a decoder panic as an error
                let src = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Decoder::new(Cursor::new(bytes))))
                    .map_err(|_| "this file couldn't be decoded".to_string())?
                    .map_err(|e| e.to_string())?;
                length = src.total_duration();
                sink.append(src.convert_samples::<f32>());
            }
            Ok((sink, length))
        })();
        match result {
            Ok((s, length)) => {
                // the file's info had no length: take it from the sound, so the time and lyrics work
                if let (Some(len), Some(i)) = (length, self.by_path.get(&path).copied()) {
                    if self.lib.tracks[i].duration <= 0.0 {
                        self.lib.tracks[i].duration = len.as_secs_f32();
                    }
                }
                self.sink = Some(s);
                self.paused = false;
                self.fail_streak = 0;
                // get the next community song ready ahead of time
                if let Some(next) = self.queue.get(self.qpos + 1).cloned() {
                    self.ensure_cloud(&next);
                }
            }
            Err(e) => {
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.toast(format!("Couldn't play {}: {}", name, e));
                self.fail_streak += 1;
                if self.fail_streak < self.queue.len().min(25) {
                    self.advance(false);
                }
            }
        }
    }

    fn advance(&mut self, auto: bool) {
        if self.queue.is_empty() {
            return;
        }
        if auto && self.repeat == Repeat::One {
            self.play_current();
        } else if self.qpos + 1 < self.queue.len() {
            self.qpos += 1;
            self.play_current();
        } else if self.repeat != Repeat::Off {
            self.qpos = 0;
            self.play_current();
        } else if auto {
            // end of queue: stop, keep the last song shown
            self.sink = None;
            self.paused = true;
        }
    }

    fn prev(&mut self) {
        if self.position() > 3.0 || self.qpos == 0 {
            self.seek_to(0.0);
            if self.sink.is_none() && self.now.is_some() {
                self.play_current();
            }
        } else {
            self.qpos -= 1;
            self.play_current();
        }
    }

    fn seek_to(&mut self, secs: f32) {
        if let Some(s) = &self.sink {
            let _ = s.try_seek(Duration::from_secs_f32(secs.max(0.0)));
        }
    }

    fn set_volume(&mut self, v: f32) {
        self.lib.volume = v.clamp(0.0, 1.0);
        if let Some(s) = &self.sink {
            s.set_volume(self.lib.volume.powi(2));
        }
    }

    fn toggle_pause(&mut self) {
        if let Some(s) = &self.sink {
            if self.paused {
                s.play();
                self.paused = false;
            } else {
                s.pause();
                self.paused = true;
            }
        } else if self.now.is_some() && !self.queue.is_empty() {
            self.play_current();
        } else if !self.sorted.is_empty() {
            self.start_queue(self.sorted.clone(), 0, Some(View::Songs));
        }
    }

    fn tick(&mut self) {
        let ended = self.sink.as_ref().map(|s| !self.paused && s.empty()).unwrap_or(false);
        if ended {
            self.advance(true);
        }
        if self.shown_title != self.now {
            self.shown_title = self.now.clone();
            let title = match self.now_info() {
                Some(t) => format!("{} · {} — spot", t.title, t.artist),
                None => "spot".into(),
            };
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        if let Some((_, at)) = &self.status {
            if at.elapsed().as_secs_f32() > TOAST_SECS {
                self.status = None;
            }
        }
    }


    fn apply(&mut self, a: Action) {
        match a {
            Action::Play { list, start, src } => self.start_queue(list, start, Some(src)),
            Action::ShufflePlay { list, src } => {
                if !list.is_empty() {
                    self.shuffle = true;
                    let s = rand::thread_rng().gen_range(0..list.len());
                    self.start_queue(list, s, Some(src));
                }
            }
            Action::TogglePause => self.toggle_pause(),
            Action::Next => self.advance(false),
            Action::Prev => self.prev(),
            Action::ToggleShuffle => {
                self.shuffle = !self.shuffle;
                if self.shuffle && self.qpos + 1 < self.queue.len() {
                    self.queue[self.qpos + 1..].shuffle(&mut rand::thread_rng());
                }
            }
            Action::CycleRepeat => {
                self.repeat = match self.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            }
            Action::ToggleLike(ti) => {
                let p = self.lib.tracks[ti].path.clone();
                if let Some(pos) = self.lib.liked.iter().position(|x| *x == p) {
                    self.lib.liked.remove(pos);
                    self.toast("Removed from Liked songs");
                } else {
                    self.lib.liked.insert(0, p);
                    self.toast("Added to Liked songs");
                }
                self.dirty = true;
            }
            Action::AddToPlaylist(ti, pi) => {
                let p = self.lib.tracks[ti].path.clone();
                if let Some(pl) = self.lib.playlists.get_mut(pi) {
                    pl.tracks.push(p);
                    let msg = format!("Added to {}", pl.name);
                    self.toast(msg);
                    self.dirty = true;
                }
            }
            Action::NewPlaylistWith(ti) => {
                let name = format!("My playlist #{}", self.lib.playlists.len() + 1);
                self.lib.playlists.push(Playlist {
                    name: name.clone(),
                    tracks: vec![self.lib.tracks[ti].path.clone()],
                });
                self.toast(format!("Added to {}", name));
                self.dirty = true;
            }
            Action::RemoveFromPlaylist(pi, path) => {
                if let Some(pl) = self.lib.playlists.get_mut(pi) {
                    if let Some(pos) = pl.tracks.iter().position(|x| *x == path) {
                        pl.tracks.remove(pos);
                        self.dirty = true;
                    }
                }
            }
            Action::PlayNext(ti) => {
                if self.queue.is_empty() {
                    self.start_queue(vec![ti], 0, None);
                } else {
                    let p = self.lib.tracks[ti].path.clone();
                    self.queue.insert(self.qpos + 1, p);
                    self.toast("Playing next");
                }
            }
            Action::Go(v) => {
                if v != self.view {
                    if v == View::Search {
                        self.focus_search = true;
                    }
                    let old = std::mem::replace(&mut self.view, v);
                    self.back.push(old);
                    if self.back.len() > 50 {
                        self.back.remove(0);
                    }
                }
            }
            Action::Back => {
                if let Some(v) = self.back.pop() {
                    self.view = v;
                }
            }
            Action::NewPlaylist => {
                let name = format!("My playlist #{}", self.lib.playlists.len() + 1);
                self.lib.playlists.push(Playlist { name, tracks: vec![] });
                self.dirty = true;
                let i = self.lib.playlists.len() - 1;
                self.apply(Action::Go(View::Playlist(i)));
            }
            Action::DeletePlaylist(i) => {
                if i < self.lib.playlists.len() {
                    let pl = self.lib.playlists.remove(i);
                    self.toast(format!("Deleted {}", pl.name));
                    self.back.clear();
                    if matches!(self.view, View::Playlist(_)) {
                        self.view = View::Home;
                    }
                    if matches!(self.queue_src, Some(View::Playlist(_))) {
                        self.queue_src = None;
                    }
                    self.dirty = true;
                }
            }
            Action::AddFolder => {
                if let Some(dir) = rfd::FileDialog::new().set_title("Add a music folder").pick_folder() {
                    if !self.lib.folders.contains(&dir) {
                        self.lib.folders.push(dir);
                        self.dirty = true;
                    }
                    self.start_scan(false);
                }
            }
            Action::RemoveFolder(i) => {
                if i < self.lib.folders.len() {
                    self.lib.folders.remove(i);
                    self.dirty = true;
                    self.start_scan(false);
                }
            }
            Action::SortBy(i) => {
                self.settings.sort = i;
                self.rebuild();
            }
            Action::Rescan => self.start_scan(true),
            Action::Reveal(ti) => {
                let p = &self.lib.tracks[ti].path;
                let _ = std::process::Command::new("explorer")
                    .arg(format!("/select,{}", p.display()))
                    .spawn();
            }
            Action::ToggleMute => {
                if let Some(v) = self.pre_mute.take() {
                    self.set_volume(v);
                } else {
                    self.pre_mute = Some(self.lib.volume);
                    self.set_volume(0.0);
                }
            }
            other => self.apply_cloud(other),
        }
    }

    // ---------------- UI

    fn ui_sidebar(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(12.0);
        let (logo, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
        let mark = Rect::from_center_size(pos2(logo.left() + 26.0, logo.center().y), vec2(42.0, 42.0));
        egui::Image::new(egui::include_image!("../assets/logo.png")).tint(theme::text()).paint_at(ui, mark);
        ui.painter().text(pos2(logo.left() + 52.0, logo.center().y), Align2::LEFT_CENTER, "spot", bold(27.0), theme::text());
        if self.settings.merry() {
            holiday::hat(ui.painter(), mark);
        }
        ui.add_space(16.0);

        let mut tabs: Vec<(&str, String, View)> = vec![];
        for tab in self.settings.tabs.iter().filter(|t| t.shown) {
            let Some(&(id, icon, label)) = theme::TABS.iter().find(|x| x.0 == tab.id) else { continue };
            let v = match id {
                "home" => View::Home,
                "search" => View::Search,
                "songs" => View::Songs,
                "liked" => View::Liked,
                "chat" if !community::CHAT_ON || !community::configured() => continue,
                "chat" => View::Chat,
                _ => View::Community,
            };
            tabs.push((icon, label.into(), v));
        }
        tabs.push(("⚙", "Settings".into(), View::Settings));
        if community::SONGS_ON && self.admin.is_some() {
            let n = match &self.pend { Some(Ok(v)) if !v.is_empty() => format!("Accept songs ({})", v.len()), _ => "Accept songs".into() };
            tabs.push(("✔", n, View::Accept));
        }
        // one background for all tabs, which slides to the one that's open
        let pill = ui.painter().add(egui::Shape::Noop);
        let mut open = None;
        for (icon, label, v) in tabs {
            let sel = self.view == v;
            let r = nav_item(ui, icon, &label, sel, false);
            if sel {
                open = Some(r.rect);
            }
            if r.clicked() {
                acts.push(Action::Go(v));
            }
        }
        if let Some(r) = open {
            let y = fx::glide(ui.ctx(), egui::Id::new("tab pill"), r.top() - logo.top());
            let r = Rect::from_min_size(pos2(r.left(), logo.top() + y), r.size());
            let line = Rect::from_min_size(r.left_center() + vec2(4.0, -9.0), vec2(3.5, 18.0));
            ui.painter().set(pill, egui::Shape::Vec(vec![egui::Shape::rect_filled(r, 9.0, theme::card()), egui::Shape::rect_filled(line, 2.0, theme::accent())]));
        }

        if self.settings.show_playlists {
            ui.add_space(20.0);
            let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            ui.painter().text(pos2(hr.left() + 12.0, hr.center().y), Align2::LEFT_CENTER, "Your playlists", bold(14.0), theme::subtle());
            let plus = Rect::from_center_size(pos2(hr.right() - 20.0, hr.center().y), vec2(32.0, 32.0));
            let pr = icon_hit(ui, plus, "newpl").on_hover_text("Make a new playlist");
            let h = button_glow(ui, ui.painter(), &pr, 16.0);
            ui.painter().text(plus.center(), Align2::CENTER_CENTER, "+", FontId::proportional(22.0), fx::blend(theme::subtle(), theme::text(), h));
            if pr.clicked() {
                acts.push(Action::NewPlaylist);
            }

            let list_h = (ui.available_height() - 104.0).max(40.0);
            egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
                if self.lib.playlists.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("   Press + to make your first one").color(theme::subtle()));
                }
                for (i, pl) in self.lib.playlists.iter().enumerate() {
                    let r = nav_item(ui, "≡", &pl.name, self.view == View::Playlist(i), true);
                    if r.clicked() {
                        acts.push(Action::Go(View::Playlist(i)));
                    }
                    r.context_menu(|ui| {
                        if ui.button("▶  Play").clicked() {
                            let list: Vec<usize> = pl.tracks.iter().filter_map(|x| self.by_path.get(x).copied()).collect();
                            acts.push(Action::Play { list, start: 0, src: View::Playlist(i) });
                            ui.close_menu();
                        }
                        if ui.button("🗑  Delete playlist").clicked() {
                            acts.push(Action::DeletePlaylist(i));
                            ui.close_menu();
                        }
                    });
                }
            });
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            let n = self.lib.tracks.len();
            let status = if self.scan_rx.is_some() {
                format!("Looking for music… {} songs", self.scan_count)
            } else {
                format!("{} song{} on this PC", n, if n == 1 { "" } else { "s" })
            };
            ui.label(RichText::new(status).color(theme::subtle()).size(12.5));
            ui.add_space(6.0);
            let b = egui::Button::new(RichText::new("+  Add music folder").size(15.0).color(theme::text()))
                .rounding(10.0)
                .min_size(vec2(ui.available_width(), 42.0));
            if ui.add(b).clicked() {
                acts.push(Action::AddFolder);
            }
        });
    }

    fn ui_player(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let mut full = ui.max_rect();
        let p = ui.painter().clone();
        if self.settings.merry() {
            self.snow_behind(&p, full);
            holiday::bank(&p, full);
            full.min.y += 8.0;
        }
        let cy = full.center().y;

        // ---- now playing (left)
        if let Some(t) = self.now_info() {
            let local = self.now_track();
            let (title, album) = (t.title.clone(), t.album.clone());
            let artist = if self.loading.is_some() { "Loading…".to_string() } else { t.artist.clone() };
            let liked = self.lib.liked.contains(&t.path);
            let came = self.song_in.out();
            let cover = Rect::from_min_size(pos2(full.left() + 18.0, cy - 32.0), vec2(64.0, 64.0));
            let shown = Rect::from_center_size(cover.center(), cover.size() * (0.75 + 0.25 * self.song_in.pop()));
            paint_art(ui, &p, shown, &album, 9.0, t.cover.as_deref());
            let tx = cover.right() + 16.0;
            let maxw = (full.width() * 0.28 - 130.0).max(60.0);
            let clip = Rect::from_min_max(pos2(tx, full.top()), pos2(tx + maxw, full.bottom()));
            let mut cp = p.with_clip_rect(clip);
            cp.multiply_opacity(came);
            let slide = 16.0 * (1.0 - came);
            let tr = cp.text(pos2(tx + slide, cy - 11.0), Align2::LEFT_CENTER, &title, bold(15.5), theme::text());
            cp.text(pos2(tx + slide, cy + 12.0), Align2::LEFT_CENTER, &artist, FontId::proportional(13.5), theme::subtle());
            if icon_hit(ui, tr.intersect(clip), "np_title").on_hover_text("Go to album").clicked() && local.is_some() {
                acts.push(Action::Go(View::Album(album.to_lowercase())));
            }
            let hc = pos2((tr.right() - slide).min(clip.right()) + 24.0, cy - 10.0);
            if let Some(ti) = local {
                let hr = icon_hit(ui, Rect::from_center_size(hc, vec2(32.0, 32.0)), "np_heart")
                    .on_hover_text(if liked { "Remove from Liked songs" } else { "Save to Liked songs" });
                let h = button_glow(ui, &p, &hr, 16.0);
                heart(ui, &p, hc, liked, h, egui::Id::new(("np heart", &t.path)));
                if hr.clicked() {
                    acts.push(Action::ToggleLike(ti));
                }
            }
        }

        // ---- transport (center)
        let cx = full.center().x;
        let ctrl_y = full.top() + 34.0;
        let has = self.now.is_some() || !self.sorted.is_empty();
        let playing = self.is_playing();
        let pr = icon_hit(ui, Rect::from_center_size(pos2(cx, ctrl_y), vec2(44.0, 44.0)), "pp").on_hover_text(if playing { "Pause (Space)" } else { "Play (Space)" });
        let (h, pressed) = (fx::hover(ui, &pr), fx::press(ui, &pr));
        p.circle_filled(pos2(cx, ctrl_y), 20.0 + 1.8 * h - 2.6 * pressed, if has { theme::text() } else { theme::faint() });
        // play turns into pause: one shrinks while the other grows
        let turn = fx::toggle(ui.ctx(), egui::Id::new("pp turn"), playing, 0.16);
        let (icon, size) = if turn > 0.5 { (Icon::Pause, turn * 2.0 - 1.0) } else { (Icon::Play, 1.0 - turn * 2.0) };
        paint_icon(&p, pos2(cx, ctrl_y), 15.0 * (0.4 + 0.6 * size), icon, theme::bg());
        if pr.clicked() {
            acts.push(Action::TogglePause);
        }
        for (dx, icon, id, tip) in [(-56.0_f32, Icon::Prev, "prev", "Previous song"), (56.0, Icon::Next, "next", "Next song")] {
            let r = Rect::from_center_size(pos2(cx + dx, ctrl_y), vec2(38.0, 38.0));
            let resp = icon_hit(ui, r, id).on_hover_text(tip);
            let h = button_glow(ui, &p, &resp, 19.0);
            let push = 3.0 * fx::press(ui, &resp) * dx.signum();
            paint_icon(&p, r.center() + vec2(push, 0.0), 14.0, icon, fx::blend(theme::subtle(), theme::text(), h));
            if resp.clicked() {
                acts.push(if dx < 0.0 { Action::Prev } else { Action::Next });
            }
        }
        if glyph_toggle(ui, &p, pos2(cx - 108.0, ctrl_y), "🔀", self.shuffle, "shuf", "Shuffle").clicked() {
            acts.push(Action::ToggleShuffle);
        }
        let (rg, tip) = match self.repeat {
            Repeat::Off => ("🔁", "Repeat"),
            Repeat::All => ("🔁", "Repeat all"),
            Repeat::One => ("🔂", "Repeat one"),
        };
        if glyph_toggle(ui, &p, pos2(cx + 108.0, ctrl_y), rg, self.repeat != Repeat::Off, "rep", tip).clicked() {
            acts.push(Action::CycleRepeat);
        }

        // ---- seek bar
        let dur = self.now_info().map(|t| t.duration).unwrap_or(0.0);
        let pos = self.position();
        let bw = (full.width() * 0.36).clamp(200.0, 640.0);
        let bar = Rect::from_center_size(pos2(cx, full.top() + 76.0), vec2(bw, 18.0));
        let frac = self
            .seek_preview
            .unwrap_or(if dur > 0.0 { pos / dur } else { 0.0 });
        let (resp, nf) = slider_bar(ui, &p, bar, "seek", frac);
        let mut shown = frac;
        if resp.dragged() {
            self.seek_preview = nf;
            shown = nf.unwrap_or(frac);
        }
        if resp.drag_stopped() || resp.clicked() {
            if let Some(f) = nf.or(self.seek_preview) {
                self.seek_to(f * dur);
                shown = f;
            }
            self.seek_preview = None;
        }
        p.text(pos2(bar.left() - 12.0, bar.center().y), Align2::RIGHT_CENTER, fmt_time(shown * dur), FontId::proportional(12.5), theme::subtle());
        p.text(pos2(bar.right() + 12.0, bar.center().y), Align2::LEFT_CENTER, fmt_time(dur), FontId::proportional(12.5), theme::subtle());

        // ---- volume (right)
        let vb = Rect::from_min_size(pos2(full.right() - 136.0, cy - 9.0), vec2(114.0, 18.0));
        let (vr, vf) = slider_bar(ui, &p, vb, "vol", self.lib.volume);
        if let Some(f) = vf {
            self.set_volume(f);
            self.pre_mute = None;
        }
        if vr.drag_stopped() || vr.clicked() {
            self.dirty = true;
        }
        let vc = pos2(vb.left() - 24.0, cy);
        let vol_icon = if self.lib.volume <= 0.001 {
            "🔇"
        } else if self.lib.volume < 0.5 {
            "🔉"
        } else {
            "🔊"
        };
        let mr = icon_hit(ui, Rect::from_center_size(vc, vec2(34.0, 34.0)), "mute").on_hover_text("Mute");
        let h = button_glow(ui, &p, &mr, 17.0);
        p.text(vc, Align2::CENTER_CENTER, vol_icon, FontId::proportional(17.0), fx::blend(theme::subtle(), theme::text(), h));
        if mr.clicked() {
            acts.push(Action::ToggleMute);
        }

        // ---- lyrics
        let open = self.lyrics_shown();
        let lb = Rect::from_center_size(pos2(vc.x - 62.0, cy), vec2(74.0, 34.0));
        let lr = icon_hit(ui, lb, "lyrics").on_hover_text(if open { "Close lyrics" } else { "Show lyrics next to your songs" });
        let (h, on) = (fx::hover(ui, &lr), fx::toggle(ui.ctx(), egui::Id::new("lyrics on"), open, 0.2));
        p.rect_filled(lb.shrink(1.5 * fx::press(ui, &lr)), 17.0, fx::blend(fx::blend(theme::card(), theme::card_hover(), h), theme::accent(), on));
        p.text(lb.center(), Align2::CENTER_CENTER, "Lyrics", bold(13.5), fx::blend(theme::text(), theme::on_accent(), on));
        if lr.clicked() {
            self.toggle_lyrics();
        }
    }

    /// The bar above every page: back, and a search box that's always there.
    fn ui_topbar(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let page = self.view == View::Lyrics; // its own buttons go here
        let hung = self.settings.merry() && self.settings.snow && !page;
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), if hung { 86.0 } else { 68.0 }), Sense::hover());
        let p = ui.painter().clone();
        if hung {
            holiday::lights(&p, bar.shrink2(vec2(theme::rounding(), 0.0)), self.snow_time);
        }
        let c = pos2(bar.left() + 42.0, bar.bottom() - 32.0);
        let can = !self.back.is_empty();
        let r = icon_hit(ui, Rect::from_center_size(c, vec2(40.0, 40.0)), "back").on_hover_text("Go back");
        let h = if can { fx::hover(ui, &r) } else { 0.0 };
        p.circle_filled(c, 19.0 - 1.5 * fx::press(ui, &r), fx::blend(theme::bg(), theme::card(), h));
        let col = if can { fx::blend(theme::subtle(), theme::text(), h) } else { theme::faint() };
        let tip = c + vec2(-3.0 - 1.5 * h, 0.0);
        p.line_segment([tip + vec2(6.0, -6.0), tip], Stroke::new(2.0_f32, col));
        p.line_segment([tip, tip + vec2(6.0, 6.0)], Stroke::new(2.0_f32, col));
        if r.clicked() && can {
            acts.push(Action::Back);
        }
        if page {
            return;
        }

        let left = c.x + 34.0;
        let pill = Rect::from_min_size(pos2(left, c.y - 21.0), vec2((bar.right() - 24.0 - left).min(460.0), 42.0));
        let id = egui::Id::new("top search");
        let focused = ui.memory(|m| m.has_focus(id));
        let whole = ui.interact(pill, id.with("box"), Sense::click()).on_hover_cursor(CursorIcon::Text);
        let lit = fx::toggle(ui.ctx(), id.with("lit"), focused, 0.16);
        let h = fx::hover_if(ui, &whole, whole.contains_pointer());
        p.rect_filled(pill, 21.0, fx::blend(theme::field(), theme::card(), h.max(lit) * 0.7));
        p.rect_stroke(pill, 21.0, Stroke::new(1.0 + 0.8 * lit, fx::blend(theme::card_hover(), theme::accent(), lit)));
        p.text(pos2(pill.left() + 24.0, pill.center().y), Align2::CENTER_CENTER, "🔍", FontId::proportional(16.0), fx::blend(theme::subtle(), theme::text(), lit));
        let words = Rect::from_min_max(pos2(pill.left() + 42.0, pill.center().y - 13.0), pos2(pill.right() - 44.0, pill.center().y + 13.0));
        let mut inner = ui.new_child(egui::UiBuilder::new().id_salt("top search").max_rect(words));
        let te = inner.add(
            egui::TextEdit::singleline(&mut self.search)
                .id(id)
                .hint_text(RichText::new("Search your songs").color(theme::subtle()))
                .font(FontId::proportional(16.0))
                .text_color(theme::text())
                .desired_width(words.width())
                .frame(false),
        );
        if self.focus_search || whole.clicked() {
            te.request_focus();
            self.focus_search = false;
        }
        if !self.search.is_empty() {
            let x = pos2(pill.right() - 24.0, pill.center().y);
            let xr = icon_hit(ui, Rect::from_center_size(x, vec2(32.0, 32.0)), "clear search").on_hover_text("Clear");
            let line = Stroke::new(1.8_f32, fx::blend(theme::subtle(), theme::text(), button_glow(ui, &p, &xr, 15.0)));
            p.line_segment([x + vec2(-4.5, -4.5), x + vec2(4.5, 4.5)], line);
            p.line_segment([x + vec2(4.5, -4.5), x + vec2(-4.5, 4.5)], line);
            if xr.clicked() {
                self.search.clear();
                te.request_focus();
            }
        }
        if te.gained_focus() || te.changed() {
            acts.push(Action::Go(View::Search));
        }
    }

    /// The message that slides up above the player for a few seconds.
    fn ui_toast(&self, ctx: &egui::Context, page: Rect) {
        let Some((msg, at)) = &self.status else { return };
        let age = at.elapsed().as_secs_f32();
        let show = if fx::on() { (age / 0.25).min((TOAST_SECS - age) / 0.3).clamp(0.0, 1.0) } else { 1.0 };
        let show = egui::emath::easing::cubic_out(show);
        let mut p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("toast")));
        p.set_opacity(show);
        let words = p.layout_no_wrap(msg.clone(), bold(14.5), theme::on_accent());
        let size = words.size() + vec2(44.0, 22.0);
        let pill = Rect::from_center_size(pos2(page.center().x, page.bottom() - 44.0 + 26.0 * (1.0 - show)), size);
        p.rect_filled(pill.translate(vec2(0.0, 4.0)), size.y / 2.0, Color32::from_black_alpha(70));
        p.rect_filled(pill, size.y / 2.0, theme::accent());
        p.galley(pill.center() - words.size() / 2.0, words, theme::on_accent());
        if show < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((TOAST_SECS - 0.3 - age).max(0.02)));
        }
    }

    /// Christmas snow inside this box.
    fn snow_behind(&self, p: &Painter, r: Rect) {
        if self.settings.merry() && self.settings.snow {
            holiday::snow(&p.with_clip_rect(r.intersect(p.clip_rect())), self.ctx.screen_rect(), self.snow_time);
        }
    }

    fn ui_home(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(PAGE, 8.0)).show(ui, |ui| {
                ui.label(RichText::new("Welcome back").font(bold(36.0)).color(theme::text()));
                ui.add_space(22.0);

                if holiday::season() && !self.settings.christmas && !self.settings.christmas_hidden {
                    ui.ctx().request_repaint_after(Duration::from_millis(33));
                    let time = ui.input(|i| i.time);
                    match holiday::card(ui, false, true, time) {
                        holiday::Pick::Switch => {
                            self.settings.christmas = true;
                            self.toast("Merry Christmas! You can turn it off in Settings");
                        }
                        holiday::Pick::Hide => self.settings.christmas_hidden = true,
                        holiday::Pick::Nothing => {}
                    }
                    ui.add_space(28.0);
                }

                if self.lib.tracks.is_empty() {
                    if self.scan_rx.is_some() {
                        ui.label(RichText::new(format!("Looking for your music… {} songs found", self.scan_count)).color(theme::subtle()).size(16.0));
                        ui.add_space(8.0);
                        ui.spinner();
                    } else {
                        egui::Frame::none().fill(theme::card()).rounding(16.0).inner_margin(32.0).show(ui, |ui| {
                            ui.set_max_width(560.0);
                            ui.label(RichText::new("Add your music").font(bold(24.0)).color(theme::text()));
                            ui.add_space(8.0);
                            ui.label(RichText::new("spot plays the music files saved on this computer: MP3, FLAC, WAV, OGG and M4A. Pick a folder that has music in it and spot finds every song inside, including in subfolders.").color(theme::subtle()).size(15.5));
                            ui.add_space(20.0);
                            let b = egui::Button::new(RichText::new("Add music folder").font(bold(16.0)).color(theme::on_accent()))
                                .fill(theme::accent())
                                .rounding(23.0)
                                .min_size(vec2(200.0, 46.0));
                            if ui.add(b).clicked() {
                                acts.push(Action::AddFolder);
                            }
                        });
                    }
                    ui.add_space(28.0);
                    ui_folders(ui, &self.lib, acts);
                    return;
                }

                // ways in: liked songs, everything, playlists
                let mut fly = None;
                let lists = self.lib.playlists.len().min(7);
                grid(ui, 2 + lists, 270.0, 14.0, |_| 76.0, |ui, w, i| {
                    let (name, view, art) = match i {
                        0 => ("Liked songs", View::Liked, None),
                        1 => ("All songs", View::Songs, self.albums.iter().find_map(|a| a.cover.as_deref())),
                        n => {
                            let pl = &self.lib.playlists[n - 2];
                            let art = pl.tracks.iter().find_map(|t| self.lib.tracks[*self.by_path.get(t)?].cover.as_deref());
                            (pl.name.as_str(), View::Playlist(n - 2), art)
                        }
                    };
                    let (r, cover) = shortcut_card(ui, w, name, i == 0, art);
                    if r.clicked() {
                        fly = Some(cover);
                        acts.push(Action::Go(view));
                    }
                });

                heading(ui, "New in your library");
                let fit = (((ui.available_width() + GAP) / (TILE + GAP)) as usize).max(1);
                let newest = &self.newest[..self.newest.len().min(fit)];
                grid(ui, newest.len(), TILE, GAP, |w| w + TILE_TEXT, |ui, w, i| {
                    let t = &self.lib.tracks[newest[i]];
                    let r = tile(ui, w, &t.title, &t.artist, &t.album, t.cover.as_deref());
                    if r.open || r.play {
                        acts.push(Action::Play { list: newest.to_vec(), start: i, src: View::Home });
                    }
                });

                heading(ui, "Your albums");
                grid(ui, self.albums.len(), TILE, GAP, |w| w + TILE_TEXT, |ui, w, i| {
                    let a = &self.albums[i];
                    let n = a.tracks.len();
                    let r = tile(ui, w, &a.name, &format!("{} · {} song{}", a.artist, n, if n == 1 { "" } else { "s" }), &a.name, a.cover.as_deref());
                    if r.play {
                        acts.push(Action::Play { list: a.tracks.clone(), start: 0, src: View::Album(a.key.clone()) });
                    } else if r.open {
                        fly = Some(r.cover);
                        acts.push(Action::Go(View::Album(a.key.clone())));
                    }
                });
                ui.add_space(40.0);
                if fly.is_some() {
                    self.fly_next = fly;
                }
            });
        });
    }

    fn ui_search(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let q = self.search.trim().to_lowercase();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(PAGE, 8.0)).show(ui, |ui| {
                let middle = |ui: &mut Ui, title: &str, text: &str| {
                    ui.add_space(70.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(title).font(bold(28.0)).color(theme::text()));
                        ui.add_space(8.0);
                        ui.label(RichText::new(text).color(theme::subtle()).size(16.0));
                    });
                };
                if q.is_empty() {
                    return middle(ui, "What do you want to hear?", "Type a song, artist or album in the box above.");
                }
                let words: Vec<&str> = q.split_whitespace().collect();
                let results: Vec<usize> = self
                    .sorted
                    .iter()
                    .copied()
                    .filter(|&i| words.iter().all(|w| self.search_keys[i].contains(w)))
                    .collect();
                let albums: Vec<&Album> = self
                    .albums
                    .iter()
                    .filter(|a| {
                        let key = format!("{} {}", a.key, a.artist.to_lowercase());
                        words.iter().all(|w| key.contains(w))
                    })
                    .take(6)
                    .collect();
                if results.is_empty() && albums.is_empty() {
                    return middle(ui, "No songs found", "Check the spelling, or try just one word.");
                }
                let mut fly = None;
                if !albums.is_empty() {
                    ui.label(RichText::new("Albums").font(bold(24.0)).color(theme::text()));
                    ui.add_space(12.0);
                    grid(ui, albums.len(), 270.0, 14.0, |_| 76.0, |ui, w, i| {
                        let (r, cover) = shortcut_card(ui, w, &albums[i].name, false, albums[i].cover.as_deref());
                        if r.clicked() {
                            fly = Some(cover);
                            acts.push(Action::Go(View::Album(albums[i].key.clone())));
                        }
                    });
                    ui.add_space(32.0);
                }
                ui.label(RichText::new(format!("Songs ({})", results.len())).font(bold(24.0)).color(theme::text()));
                ui.add_space(8.0);
                track_table(ui, &self.lib, self.now.as_ref(), self.is_playing(), &results, None, &View::Search, acts);
                ui.add_space(24.0);
                if fly.is_some() {
                    self.fly_next = fly;
                }
            });
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn list_page(
        &mut self,
        ui: &mut Ui,
        acts: &mut Vec<Action>,
        kind: &str,
        title: String,
        liked_art: bool,
        list: Vec<usize>,
        playlist: Option<usize>,
        subtitle_prefix: String,
    ) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let total: f32 = list.iter().map(|&i| self.lib.tracks[i].duration).sum();
            let narrow = ui.available_width() < 560.0; // lyrics are open in a small window
            let side = if narrow { 120.0 } else { 190.0 };
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), side + 24.0), Sense::hover());
            let p = ui.painter().clone();
            let cover = Rect::from_min_size(pos2(rect.left() + PAGE, rect.bottom() - 8.0 - side), vec2(side, side));
            let tx = cover.right() + if narrow { 20.0 } else { 30.0 };
            let ky = cover.top() + if narrow { 26.0 } else { 46.0 };
            p.text(pos2(tx, ky), Align2::LEFT_BOTTOM, kind, FontId::proportional(14.5), theme::subtle());
            let tsize = if narrow { 30.0 } else if title.chars().count() > 18 { 38.0 } else { 56.0 };
            let title_rect = Rect::from_min_max(pos2(tx, ky + 4.0), pos2(rect.right() - 24.0, ky + 4.0 + tsize * 1.3));
            if let Some(pi) = playlist {
                let mut name = ui.new_child(egui::UiBuilder::new().id_salt("list name").max_rect(title_rect));
                let r = name.add(
                    egui::TextEdit::singleline(&mut self.lib.playlists[pi].name)
                        .font(bold(tsize))
                        .text_color(theme::text())
                        .desired_width(title_rect.width())
                        .frame(false),
                );
                if r.changed() {
                    self.dirty = true;
                }
                r.on_hover_text("Click to rename");
            } else {
                p.with_clip_rect(title_rect.intersect(ui.clip_rect())).text(title_rect.left_center(), Align2::LEFT_CENTER, &title, bold(tsize), theme::text());
            }
            let sub = format!(
                "{}{} song{} · {}",
                subtitle_prefix,
                list.len(),
                if list.len() == 1 { "" } else { "s" },
                fmt_total(total)
            );
            p.with_clip_rect(Rect::from_min_max(pos2(tx, cover.top()), rect.max - vec2(16.0, 0.0)).intersect(ui.clip_rect()))
                .text(pos2(tx, cover.bottom() - 6.0), Align2::LEFT_BOTTOM, sub, FontId::proportional(15.0), theme::text());

            // action row
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
            let pc = pos2(row.left() + PAGE + 29.0, row.center().y);
            let this_playing = self.queue_src.as_ref() == Some(&self.view) && self.is_playing();
            let pr = icon_hit(ui, Rect::from_center_size(pc, vec2(58.0, 58.0)), "bigplay").on_hover_text(if this_playing { "Pause" } else { "Play all" });
            let size = 29.0 + 2.0 * fx::hover(ui, &pr) - 3.0 * fx::press(ui, &pr);
            p.circle_filled(pc, size, if list.is_empty() { theme::faint() } else { theme::accent() });
            paint_icon(&p, pc, size * 0.72, if this_playing { Icon::Pause } else { Icon::Play }, theme::on_accent());
            if pr.clicked() && !list.is_empty() {
                if self.queue_src.as_ref() == Some(&self.view) && self.now.is_some() {
                    acts.push(Action::TogglePause);
                } else {
                    acts.push(Action::Play { list: list.clone(), start: 0, src: self.view.clone() });
                }
            }
            let sc = pos2(pc.x + 66.0, pc.y);
            let sr = icon_hit(ui, Rect::from_center_size(sc, vec2(46.0, 46.0)), "bigshuf").on_hover_text("Play in random order");
            let h = button_glow(ui, &p, &sr, 23.0);
            p.text(sc, Align2::CENTER_CENTER, "🔀", FontId::proportional(24.0), fx::blend(theme::subtle(), theme::text(), h));
            if sr.clicked() && !list.is_empty() {
                acts.push(Action::ShufflePlay { list: list.clone(), src: self.view.clone() });
            }
            if let Some(pi) = playlist {
                let at = Rect::from_center_size(pos2(sc.x + 56.0, pc.y), vec2(46.0, 46.0));
                let mut bin = ui.new_child(egui::UiBuilder::new().id_salt("delete list").max_rect(at).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
                let face = egui::Button::new(RichText::new("🗑").size(20.0).color(theme::subtle())).frame(false);
                egui::menu::menu_custom_button(&mut bin, face, |ui| {
                    if ui.button("Delete this playlist").clicked() {
                        acts.push(Action::DeletePlaylist(pi));
                        ui.close_menu();
                    }
                })
                .response
                .on_hover_text("Delete playlist");
            }
            if self.view == View::Songs && !list.is_empty() {
                let at = Rect::from_min_max(pos2(row.right() - PAGE - 170.0, pc.y - 19.0), pos2(row.right() - PAGE, pc.y + 19.0));
                let mut sort = ui.new_child(egui::UiBuilder::new().id_salt("sort").max_rect(at).layout(egui::Layout::right_to_left(egui::Align::Center)));
                let face = egui::Button::new(RichText::new(format!("Sort: {}  ▾", theme::SORTS[self.settings.sort])).size(14.5)).rounding(19.0).min_size(vec2(0.0, 38.0));
                egui::menu::menu_custom_button(&mut sort, face, |ui| {
                    ui.set_min_width(140.0);
                    for (i, name) in theme::SORTS.iter().enumerate() {
                        if ui.selectable_label(self.settings.sort == i, *name).clicked() {
                            acts.push(Action::SortBy(i));
                            ui.close_menu();
                        }
                    }
                });
            }

            egui::Frame::none().inner_margin(egui::Margin::symmetric(if narrow { 12.0 } else { PAGE - 12.0 }, 0.0)).show(ui, |ui| {
                track_table(ui, &self.lib, self.now.as_ref(), self.is_playing(), &list, playlist, &self.view, acts);
            });
            ui.add_space(24.0);

            // the cover comes last: while the page opens it flies here from where it was clicked
            let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("cover").max_rect(cover));
            let mut at = cover;
            if let Some(from) = self.fly {
                ui.set_opacity(1.0);
                at = fx::between(from, cover, self.page.out());
            }
            let p = ui.painter().clone();
            for k in 0..4 {
                let grow = 1.0 + k as f32 * 4.0;
                p.rect_filled(at.expand(grow).translate(vec2(0.0, 6.0)), 10.0 + grow, Color32::from_black_alpha(22));
            }
            if liked_art {
                liked_cover(&p, at, 10.0);
            } else if kind == "Library" {
                // songs from one album can each have their own copy of its cover
                let (mut files, mut albums) = (HashSet::new(), HashSet::new());
                let arts: Vec<&str> = list
                    .iter()
                    .map(|&i| &self.lib.tracks[i])
                    .filter_map(|t| Some((t, t.cover.as_deref()?)))
                    .filter(|(t, c)| files.insert(*c) && albums.insert((t.artist.as_str(), t.album.as_str())))
                    .map(|(_, c)| c)
                    .collect();
                rotating_art(&ui, &p, at, &title, 10.0, &arts);
            } else {
                let art = list.iter().find_map(|&i| self.lib.tracks[i].cover.as_deref());
                paint_art(&ui, &p, at, &title, 10.0, art);
            }
        });
    }

    /// The color at the top of a page, from its cover.
    fn page_color(&mut self) -> Color32 {
        let (name, cover) = match &self.view {
            View::Liked => return fx::blend(theme::panel(), theme::accent(), 0.45),
            View::Songs => ("All songs", self.albums.iter().find_map(|a| a.cover.as_deref())),
            View::Album(key) => match self.albums.iter().find(|a| &a.key == key) {
                Some(a) => (a.name.as_str(), a.cover.as_deref()),
                None => return theme::panel(),
            },
            View::Playlist(i) => match self.lib.playlists.get(*i) {
                Some(pl) => (pl.name.as_str(), pl.tracks.iter().find_map(|t| self.lib.tracks[*self.by_path.get(t)?].cover.as_deref())),
                None => return theme::panel(),
            },
            View::Home => return fx::blend(theme::panel(), theme::accent(), 0.16),
            _ => return theme::panel(),
        };
        let mut color = hue_color(name, 0.5, 0.5);
        if let Some(u) = cover {
            if let Some(c) = self.cover_colors.get(u) {
                color = *c;
            } else if let Ok(egui::load::ImagePoll::Ready { image }) = self.ctx.try_load_image(u, egui::load::SizeHint::default()) {
                color = main_color(&image);
                self.cover_colors.insert(u.to_string(), color);
            }
        }
        fx::blend(theme::panel(), color, 0.5)
    }

    fn ui_main(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let all = ui.max_rect();
        // the color at the top changes gradually from page to page
        let goal = self.page_color();
        self.page_tint = if fx::on() && self.look.done() {
            let next = fx::blend(self.page_tint, goal, 1.0 - (-fx::step(&self.ctx) * 9.0).exp());
            if next == self.page_tint { goal } else { next }
        } else {
            goal
        };
        if self.page_tint != goal {
            self.ctx.request_repaint();
        }
        if self.view == View::Lyrics {
            ui.set_opacity(self.page.out());
            self.lyrics_backdrop(ui, all);
            self.ui_topbar(ui, acts);
            let rect = ui.available_rect_before_wrap();
            self.ui_lyrics(ui, rect, true);
            return;
        }
        let r = theme::rounding();
        let top = Rect::from_min_size(all.min, vec2(all.width(), 340.0_f32.min(all.height())));
        ui.painter().rect_filled(top, egui::Rounding { nw: r, ne: r, sw: 0.0, se: 0.0 }, self.page_tint);
        vgradient(ui.painter(), top, Color32::TRANSPARENT, theme::panel());
        self.snow_behind(ui.painter(), all);
        self.ui_topbar(ui, acts);

        // pages fade in while sliding up a little
        let rect = ui.available_rect_before_wrap();
        let e = self.page.out();
        let place = Rect::from_min_max(rect.min + vec2(0.0, ((1.0 - e) * 26.0).round()), rect.max);
        let salt = format!("{:?}", self.view);
        ui.allocate_new_ui(egui::UiBuilder::new().id_salt(salt).max_rect(place), |ui| {
            ui.set_opacity(e);
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            self.ui_page(ui, acts);
        });
    }

    fn ui_page(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        match self.view.clone() {
            View::Home => self.ui_home(ui, acts),
            View::Search => self.ui_search(ui, acts),
            View::Songs => {
                let list = self.sorted.clone();
                self.list_page(ui, acts, "Library", "All songs".into(), false, list, None, String::new());
            }
            View::Liked => {
                let list: Vec<usize> = self.lib.liked.iter().filter_map(|x| self.by_path.get(x).copied()).collect();
                self.list_page(ui, acts, "Playlist", "Liked songs".into(), true, list, None, String::new());
            }
            View::Album(key) => {
                if let Some(a) = self.albums.iter().find(|a| a.key == key) {
                    let (name, artist, list) = (a.name.clone(), a.artist.clone(), a.tracks.clone());
                    self.list_page(ui, acts, "Album", name, false, list, None, format!("{} · ", artist));
                } else {
                    self.view = View::Home;
                }
            }
            View::Playlist(i) => {
                if let Some(pl) = self.lib.playlists.get(i) {
                    let list: Vec<usize> = pl.tracks.iter().filter_map(|x| self.by_path.get(x).copied()).collect();
                    let name = pl.name.clone();
                    self.list_page(ui, acts, "Playlist", name, false, list, Some(i), String::new());
                } else {
                    self.view = View::Home;
                }
            }
            View::Community => self.ui_community(ui, acts),
            View::Accept => self.ui_accept(ui, acts),
            View::Settings => self.ui_settings(ui, acts),
            View::Lyrics => {}
            View::Chat => self.ui_chat(ui),
        }
    }
}

/// The space left and right of every page.
const PAGE: f32 = 32.0;
const TILE: f32 = 178.0;
const GAP: f32 = 12.0;
/// the part of a tile below its cover
const TILE_TEXT: f32 = 60.0;
const TOAST_SECS: f32 = 5.0;

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(36.0);
    ui.label(RichText::new(text).font(bold(24.0)).color(theme::text()));
    ui.add_space(12.0);
}

/// Boxes of one size that fill the width evenly. Rows out of sight are skipped.
fn grid(ui: &mut Ui, count: usize, least: f32, gap: f32, high: impl Fn(f32) -> f32, mut draw: impl FnMut(&mut Ui, f32, usize)) {
    let wide = ui.available_width();
    // rounded, so tiles stay close to their size instead of growing up to twice as big
    let per = (((wide + gap) / (least + gap)).round() as usize).max(1);
    let w = ((wide + gap) / per as f32 - gap).floor();
    let h = high(w);
    let lines = count.div_ceil(per);
    if lines == 0 {
        return;
    }
    let (all, _) = ui.allocate_exact_size(vec2(wide, lines as f32 * (h + gap) - gap), Sense::hover());
    for i in 0..count {
        let at = Rect::from_min_size(all.min + vec2((i % per) as f32 * (w + gap), (i / per) as f32 * (h + gap)), vec2(w, h));
        if ui.is_rect_visible(at) {
            draw(&mut ui.new_child(egui::UiBuilder::new().id_salt(("grid", i)).max_rect(at)), w, i);
        }
    }
}

/// The folders spot looks in.
fn ui_folders(ui: &mut Ui, lib: &Library, acts: &mut Vec<Action>) {
    for (i, f) in lib.folders.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui.button("Remove").on_hover_text("spot stops looking here. Your files stay where they are.").clicked() {
                acts.push(Action::RemoveFolder(i));
            }
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(format!("{}", f.display())).size(15.0).color(theme::text())).truncate());
        });
        ui.add_space(4.0);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("+  Add folder").clicked() {
            acts.push(Action::AddFolder);
        }
        if !lib.folders.is_empty() && ui.button("⟳  Look for new songs").clicked() {
            acts.push(Action::Rescan);
        }
    });
}

/// The average color of a picture, made a bit stronger.
fn main_color(img: &egui::ColorImage) -> Color32 {
    let step = (img.pixels.len() / 800).max(1);
    let mut sum = [0.0_f32; 3];
    let mut n = 0.0_f32;
    for c in img.pixels.iter().step_by(step) {
        for (s, v) in sum.iter_mut().zip([c.r(), c.g(), c.b()]) {
            *s += v as f32;
        }
        n += 1.0;
    }
    let avg = sum.map(|s| s / n.max(1.0));
    let gray = (avg[0] + avg[1] + avg[2]) / 3.0;
    let [r, g, b] = avg.map(|v| (gray + (v - gray) * 1.6).clamp(0.0, 215.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// A wide card with a small cover. Also returns where the cover is.
fn shortcut_card(ui: &mut Ui, w: f32, name: &str, liked: bool, art: Option<&str>) -> (Response, Rect) {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 76.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let (h, pressed) = (fx::hover(ui, &resp), fx::press(ui, &resp));
    let rect = rect.shrink(1.5 * pressed).translate(vec2(0.0, -2.0 * h));
    let p = ui.painter();
    p.rect_filled(rect, 11.0, fx::blend(theme::card(), theme::card_hover(), h));
    let cover = Rect::from_min_size(rect.min + vec2(9.0, 9.0), vec2(rect.height() - 18.0, rect.height() - 18.0));
    if liked {
        liked_cover(p, cover, 8.0);
    } else {
        paint_art(ui, p, cover, name, 8.0, art);
    }
    p.with_clip_rect(Rect::from_min_max(pos2(cover.right() + 12.0, rect.top()), pos2(rect.right() - 12.0, rect.bottom())).intersect(ui.clip_rect()))
        .text(pos2(cover.right() + 16.0, rect.center().y), Align2::LEFT_CENTER, name, bold(16.0), theme::text());
    (resp, cover)
}

struct Tile {
    open: bool,
    play: bool,
    cover: Rect,
}

/// A big cover with a name under it. `made_up` picks the color when there's no cover.
fn tile(ui: &mut Ui, w: f32, name: &str, sub: &str, made_up: &str, art: Option<&str>) -> Tile {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, w + TILE_TEXT), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter().clone();
    let h = fx::hover_if(ui, &resp, resp.contains_pointer());
    let pressed = fx::press(ui, &resp);
    if h > 0.01 {
        p.rect_filled(rect, 14.0, theme::row_hover().gamma_multiply(h));
    }
    let cover = Rect::from_min_size(rect.min + vec2(10.0, 10.0 - 3.0 * h), vec2(w - 20.0, w - 20.0)).shrink(2.0 * pressed);
    if h > 0.01 {
        p.rect_filled(cover.expand(2.0).translate(vec2(0.0, 6.0)), 13.0, Color32::from_black_alpha((60.0 * h) as u8));
    }
    paint_art(ui, &p, cover, made_up, 11.0, art);
    let mut play = false;
    if h > 0.01 {
        let c = cover.right_bottom() - vec2(32.0, 32.0 - 8.0 * (1.0 - h));
        let pr = ui
            .interact(Rect::from_center_size(c, vec2(50.0, 50.0)), resp.id.with("play"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let size = 24.0 * (0.6 + 0.4 * h) + 2.0 * fx::hover(ui, &pr);
        p.circle_filled(c + vec2(0.0, 3.0), size, Color32::from_black_alpha((90.0 * h) as u8));
        p.circle_filled(c, size, theme::accent().gamma_multiply(h));
        paint_icon(&p, c, size * 0.7, Icon::Play, theme::on_accent().gamma_multiply(h));
        play = pr.clicked();
    }
    let x = rect.left() + 12.0;
    let clip = p.with_clip_rect(Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - 12.0, rect.bottom())).intersect(ui.clip_rect()));
    clip.text(pos2(x, rect.bottom() - 43.0), Align2::LEFT_CENTER, name, bold(15.5), theme::text());
    clip.text(pos2(x, rect.bottom() - 21.0), Align2::LEFT_CENTER, sub, FontId::proportional(13.5), theme::subtle());
    Tile { open: resp.clicked(), play, cover }
}

impl eframe::App for SpotApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.draw(ctx);
    }
}

impl SpotApp {
    /// Everything in the window, once per frame.
    fn draw(&mut self, ctx: &egui::Context) {
        self.poll_scan();
        self.poll_cloud();
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.chat.poll(ctx, self.view == View::Chat && !minimized);
        self.tick();
        let rp = if self.settings.discord && self.loading.is_none() {
            self.now_info().map(|t| discord::Now {
                title: t.title,
                artist: t.artist,
                album: t.album,
                pos: self.position(),
                duration: t.duration,
                paused: !self.is_playing(),
            })
        } else {
            None
        };
        let app_id = if !self.settings.discord {
            String::new()
        } else if self.settings.discord_app_id.is_empty() {
            theme::DISCORD_APP_ID.to_string()
        } else {
            self.settings.discord_app_id.clone()
        };
        self.presence.update(&app_id, rp);

        let mut acts: Vec<Action> = vec![];
        if ctx.input(|i| i.key_pressed(egui::Key::Space)) && ctx.memory(|m| m.focused().is_none()) {
            acts.push(Action::TogglePause);
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            acts.push(Action::Go(View::Search));
            self.focus_search = true;
        }
        // hidden owner shortcut
        if ctx.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::A)) {
            acts.push(Action::AdminOpen);
        }
        self.ui_admin_window(ctx, &mut acts);

        self.apply_settings(ctx);
        self.move_along(ctx, minimized);
        let st = self.settings.clone();
        let player = if st.player_top { egui::TopBottomPanel::top("player") } else { egui::TopBottomPanel::bottom("player") };
        player
            .exact_height(if st.merry() { 108.0 } else { 100.0 })
            .frame(egui::Frame::none().fill(theme::player_fill()))
            .show(ctx, |ui| self.ui_player(ui, &mut acts));

        let side = if st.sidebar_right { egui::SidePanel::right("side") } else { egui::SidePanel::left("side") };
        let top_gap = if st.player_top { 0.0 } else { 8.0 };
        let bottom_gap = if st.player_top { 8.0 } else { 0.0 };
        side
            .resizable(false)
            .exact_width(st.sidebar_width)
            .frame(egui::Frame::none().fill(theme::back_fill()).inner_margin(egui::Margin { left: 8.0, right: 8.0, top: 0.0, bottom: 0.0 }))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(theme::sidebar_fill())
                    .rounding(theme::rounding())
                    .inner_margin(10.0)
                    .outer_margin(egui::Margin { left: 0.0, right: 0.0, top: top_gap, bottom: bottom_gap })
                    .show(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        self.snow_behind(ui.painter(), ui.max_rect().expand(10.0));
                        self.ui_sidebar(ui, &mut acts);
                    });
            });

        self.lyrics_panel(ctx, top_gap, bottom_gap);

        let mut page = ctx.screen_rect();
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::back_fill()).inner_margin(if st.sidebar_right { egui::Margin { left: 8.0, right: 0.0, top: top_gap, bottom: bottom_gap } } else { egui::Margin { left: 0.0, right: 8.0, top: top_gap, bottom: bottom_gap } }))
            .show(ctx, |ui| {
                egui::Frame::none().fill(theme::panel_fill()).rounding(theme::rounding()).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    page = ui.max_rect();
                    ui.set_clip_rect(page);
                    self.ui_main(ui, &mut acts);
                });
            });

        self.ui_toast(ctx, page);

        for a in acts {
            self.apply(a);
        }
        if self.view != self.page_of {
            self.page_of = self.view.clone();
            self.page = fx::Opening::start();
            self.fly = self.fly_next.filter(|_| fx::on());
            ctx.request_repaint();
        }
        self.fly_next = None;
        if self.dirty {
            self.save();
        }
        if self.is_playing() || self.loading.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Moves everything that's on its way somewhere one frame further.
    fn move_along(&mut self, ctx: &egui::Context, minimized: bool) {
        self.page.tick(ctx, if self.fly.is_some() { 0.42 } else { 0.3 });
        if self.page.done() {
            self.fly = None;
        }
        if self.song_of != self.now {
            self.song_of = self.now.clone();
            self.song_in = fx::Opening::start();
        }
        self.song_in.tick(ctx, 0.4);
        let (time, focused) = ctx.input(|i| (i.time, i.focused));
        if self.settings.merry() && self.settings.snow && focused && !minimized {
            self.snow_time += (time - self.last_frame).clamp(0.0, 0.1);
            ctx.request_repaint();
        }
        self.last_frame = time;
    }

    /// Puts spot's icon on the desktop the first time, and keeps it pointing at
    /// the newest spot that was opened.
    fn desktop_icon(&mut self) {
        // the Store spot is opened from Start; Windows moves its file on every update
        if desktop::store_app() {
            return;
        }
        let (Some(link), Ok(exe)) = (desktop::link(), std::env::current_exe()) else { return };
        let name = exe.display().to_string();
        if self.settings.desktop_icon && desktop::wanted(&self.settings.icon_for, &name, link.exists()) {
            let first = self.settings.icon_for.is_empty();
            if desktop::make(&link, &exe) {
                self.settings.icon_for = name;
                if first {
                    self.toast("spot is on your desktop now");
                }
            }
        }
    }

    /// The "Icon on the desktop" switch in Settings.
    fn switch_desktop_icon(&mut self) {
        let Some(link) = desktop::link() else { return };
        if desktop::store_app() {
            return;
        }
        if self.settings.desktop_icon {
            self.settings.icon_for.clear();
            self.desktop_icon();
        } else if link.exists() {
            let gone = std::fs::remove_file(&link).is_ok();
            self.toast(if gone { "Removed the icon from your desktop" } else { "Couldn't remove the icon" });
        }
    }
}

fn window_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .map(|i| i.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(1, 1));
    let (width, height) = img.dimensions();
    egui::IconData { rgba: img.into_raw(), width, height }
}

fn main() -> eframe::Result<()> {
    audio::full_speed_in_background();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("spot")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(std::sync::Arc::new(window_icon())),
        ..Default::default()
    };
    eframe::run_native("spot", options, Box::new(|cc| {
        let mut app = SpotApp::new(&cc.egui_ctx);
        // trying out a build with SPOT_HOME leaves the real desktop alone
        if std::env::var_os("SPOT_HOME").is_none() {
            app.desktop_icon();
        }
        Ok(Box::new(app))
    }))
}

#[cfg(test)]
mod pictures;

#[cfg(test)]
mod reading_tests {
    /// An MP3 with a date written the way some downloaders do ("20231004")
    /// still gets its length, so the time, seeking and lyrics work.
    #[test]
    fn odd_song_info_still_gets_a_length() {
        let text = |id: &[u8], v: &[u8]| {
            let mut f = id.to_vec();
            f.extend_from_slice(&((v.len() + 2) as u32).to_be_bytes());
            f.extend_from_slice(&[0, 0, 3]);
            f.extend_from_slice(v);
            f.push(0);
            f
        };
        let mut frames = text(b"TDRC", b"20231004");
        frames.extend(text(b"TIT2", b"Joe (Lyrics) - AJR"));
        let n = frames.len() as u32;
        let mut file = b"ID3\x04\x00\x00".to_vec();
        file.extend_from_slice(&[(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
        file.extend(frames);
        // ten seconds of silent 128 kbps, 44.1 kHz frames
        for _ in 0..383 {
            let mut f = vec![0u8; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
            file.extend(f);
        }
        let dir = std::env::temp_dir().join(format!("spot-odd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("086. AJR - Joe.mp3");
        std::fs::write(&path, file).unwrap();
        assert!(lofty::read_from_path(&path).is_err(), "lofty has learned to read these; the fallback can go");
        let t = super::read_track(&path);
        assert!((t.duration - 10.0).abs() < 0.5, "length {}", t.duration);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod rotation_tests {
    #[test]
    fn every_cover_gets_a_turn() {
        let shown: Vec<usize> = (0..6).map(|n| super::rotation(n as f64 * 4.0 + 1.0, 5).0).collect();
        assert_eq!(shown, [0, 1, 2, 3, 4, 0]);
        assert_eq!(super::rotation(1.0, 5).1, 0.0);
        assert!(super::rotation(3.95, 5).1 > 0.8);
    }
}
