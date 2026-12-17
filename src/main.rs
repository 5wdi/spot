// spot - a fast desktop music player written in Rust.
// Plays the music files on your computer (MP3, FLAC, WAV, OGG, M4A/AAC).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod chat;
mod community;
mod covers;
mod cui;
mod discord;
mod lyrics;
mod m4a;
mod names;
mod paths;
mod picks;
mod settings_ui;
mod shared;
mod spotify;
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
    if let Ok(tagged) = lofty::read_from_path(path) {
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
    let active = resp.hovered() || resp.dragged();
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 4.0));
    p.rect_filled(track, 2.0, theme::faint());
    let fill = Rect::from_min_max(track.min, pos2(track.left() + track.width() * f, track.max.y));
    p.rect_filled(fill, 2.0, if active { theme::accent() } else { theme::text() });
    if active {
        p.circle_filled(pos2(fill.right(), track.center().y), 6.0, theme::text());
    }
    (resp, nf)
}

fn icon_hit(ui: &Ui, rect: Rect, id: &str) -> Response {
    ui.interact(rect, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}

fn glyph_toggle(ui: &Ui, p: &Painter, c: Pos2, glyph: &str, on: bool, id: &str, tip: &str) -> Response {
    let r = icon_hit(ui, Rect::from_center_size(c, vec2(30.0, 30.0)), id).on_hover_text(tip);
    let color = if on {
        theme::accent()
    } else if r.hovered() {
        theme::text()
    } else {
        theme::subtle()
    };
    p.text(c, Align2::CENTER_CENTER, glyph, FontId::proportional(17.0), color);
    if on {
        p.circle_filled(c + vec2(0.0, 14.0), 2.0, theme::accent());
    }
    r
}

fn nav_item(ui: &mut Ui, icon: &str, label: &str, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 6.0, theme::card());
    } else if resp.hovered() {
        p.rect_filled(rect, 6.0, theme::row_hover());
    }
    let color = if selected || resp.hovered() { theme::text() } else { theme::subtle() };
    p.text(
        pos2(rect.left() + 22.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(16.0),
        if selected { theme::accent() } else { color },
    );
    let clip = p.with_clip_rect(Rect::from_min_max(
        pos2(rect.left() + 40.0, rect.top()),
        pos2(rect.right() - 6.0, rect.bottom()),
    ));
    clip.text(
        pos2(rect.left() + 44.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if selected { bold(15.0) } else { FontId::proportional(15.0) },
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
    show_album: bool,
}

fn cols(r: Rect) -> Cols {
    let w = r.width();
    let show_album = w > 640.0;
    let cover = r.left() + 50.0;
    let heart = r.right() - 90.0;
    let album = if show_album { r.left() + w * 0.55 } else { heart };
    Cols {
        num: r.left() + 24.0,
        cover,
        title: cover + 54.0,
        title_end: album - 18.0,
        album,
        album_end: heart - 22.0,
        heart,
        dur: r.right() - 20.0,
        show_album,
    }
}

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
    let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let c = cols(hr);
    let p = ui.painter().clone();
    let small = FontId::proportional(13.0);
    p.text(pos2(c.num, hr.center().y), Align2::CENTER_CENTER, "#", small.clone(), theme::subtle());
    p.text(pos2(c.cover, hr.center().y), Align2::LEFT_CENTER, "Title", small.clone(), theme::subtle());
    if c.show_album {
        p.text(pos2(c.album, hr.center().y), Align2::LEFT_CENTER, "Album", small.clone(), theme::subtle());
    }
    p.text(pos2(c.dur, hr.center().y), Align2::RIGHT_CENTER, "Time", small, theme::subtle());
    p.hline(hr.x_range(), hr.bottom(), Stroke::new(1.0_f32, theme::row_hover()));
    ui.add_space(8.0);

    if list.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Nothing here yet").font(bold(20.0)).color(theme::text()));
            ui.label(
                RichText::new("Right-click any song to like it or add it to a playlist.")
                    .color(theme::subtle()),
            );
        });
        return;
    }

    let time = ui.input(|i| i.time);
    let row_h = 56.0;
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show_rows(ui, row_h, list.len(), |ui, range| {
            for i in range {
                let ti = list[i];
                let t = &lib.tracks[ti];
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                let c = cols(rect);
                let p = ui.painter().clone();
                let hovered = resp.hovered();
                let is_cur = now == Some(&t.path);
                let cy = rect.center().y;
                if hovered {
                    p.rect_filled(rect, 6.0, theme::row_hover());
                }

                // number / play button / equalizer
                let num_c = pos2(c.num, cy);
                if hovered {
                    let icon = if is_cur && playing { Icon::Pause } else { Icon::Play };
                    paint_icon(&p, num_c, 12.0, icon, theme::text());
                    let nr = ui.interact(
                        Rect::from_center_size(num_c, vec2(30.0, 30.0)),
                        resp.id.with("num"),
                        Sense::click(),
                    );
                    if nr.clicked() {
                        if is_cur {
                            acts.push(Action::TogglePause);
                        } else {
                            acts.push(Action::Play { list: list.to_vec(), start: i, src: src.clone() });
                        }
                    }
                } else if is_cur && playing {
                    for k in 0..3 {
                        let h = 4.0 + 8.0 * (((time * 7.0 + k as f64 * 1.7).sin() * 0.5 + 0.5) as f32);
                        let x = c.num - 6.0 + k as f32 * 5.0;
                        p.rect_filled(
                            Rect::from_min_max(pos2(x, cy + 7.0 - h), pos2(x + 3.0, cy + 7.0)),
                            1.0,
                            theme::accent(),
                        );
                    }
                } else {
                    p.text(
                        num_c,
                        Align2::CENTER_CENTER,
                        (i + 1).to_string(),
                        FontId::proportional(14.0),
                        if is_cur { theme::accent() } else { theme::subtle() },
                    );
                }

                let cover = Rect::from_min_size(pos2(c.cover, cy - 20.0), vec2(40.0, 40.0));
                paint_art(ui, &p, cover, &t.album, 4.0, t.cover.as_deref());

                let tp = p.with_clip_rect(Rect::from_min_max(
                    pos2(c.title, rect.top()),
                    pos2(c.title_end, rect.bottom()),
                ));
                tp.text(
                    pos2(c.title, cy - 9.0),
                    Align2::LEFT_CENTER,
                    &t.title,
                    FontId::proportional(15.0),
                    if is_cur { theme::accent() } else { theme::text() },
                );
                tp.text(
                    pos2(c.title, cy + 11.0),
                    Align2::LEFT_CENTER,
                    &t.artist,
                    FontId::proportional(13.0),
                    theme::subtle(),
                );
                if c.show_album {
                    let ap = p.with_clip_rect(Rect::from_min_max(
                        pos2(c.album, rect.top()),
                        pos2(c.album_end, rect.bottom()),
                    ));
                    ap.text(
                        pos2(c.album, cy),
                        Align2::LEFT_CENTER,
                        &t.album,
                        FontId::proportional(14.0),
                        theme::subtle(),
                    );
                }

                let liked = lib.liked.contains(&t.path);
                if liked || hovered {
                    let hr = ui
                        .interact(
                            Rect::from_center_size(pos2(c.heart, cy), vec2(28.0, 28.0)),
                            resp.id.with("heart"),
                            Sense::click(),
                        )
                        .on_hover_text(if liked { "Remove from Liked songs" } else { "Save to Liked songs" });
                    let color = if liked {
                        theme::accent()
                    } else if hr.hovered() {
                        theme::text()
                    } else {
                        theme::subtle()
                    };
                    p.text(pos2(c.heart, cy), Align2::CENTER_CENTER, "♥", FontId::proportional(17.0), color);
                    if hr.clicked() {
                        acts.push(Action::ToggleLike(ti));
                    }
                }
                p.text(
                    pos2(c.dur, cy),
                    Align2::RIGHT_CENTER,
                    fmt_time(t.duration),
                    FontId::proportional(13.0),
                    theme::subtle(),
                );

                if resp.double_clicked() {
                    acts.push(Action::Play { list: list.to_vec(), start: i, src: src.clone() });
                }
                resp.context_menu(|ui| {
                    ui.set_min_width(200.0);
                    if ui.button("▶  Play").clicked() {
                        acts.push(Action::Play { list: list.to_vec(), start: i, src: src.clone() });
                        ui.close_menu();
                    }
                    if ui.button("⤵  Play next").clicked() {
                        acts.push(Action::PlayNext(ti));
                        ui.close_menu();
                    }
                    let like_label = if liked { "♥  Remove from Liked songs" } else { "♥  Save to Liked songs" };
                    if ui.button(like_label).clicked() {
                        acts.push(Action::ToggleLike(ti));
                        ui.close_menu();
                    }
                    ui.menu_button("+  Add to playlist", |ui| {
                        if ui.button("New playlist").clicked() {
                            acts.push(Action::NewPlaylistWith(ti));
                            ui.close_menu();
                        }
                        if !lib.playlists.is_empty() {
                            ui.separator();
                        }
                        for (pi, pl) in lib.playlists.iter().enumerate() {
                            if ui.button(&pl.name).clicked() {
                                acts.push(Action::AddToPlaylist(ti, pi));
                                ui.close_menu();
                            }
                        }
                    });
                    if let Some(pi) = playlist {
                        if ui.button("✖  Remove from this playlist").clicked() {
                            acts.push(Action::RemoveFromPlaylist(pi, t.path.clone()));
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("💿  Go to album").clicked() {
                        acts.push(Action::Go(View::Album(t.album.to_lowercase())));
                        ui.close_menu();
                    }
                    if ui.button("📁  Show in folder").clicked() {
                        acts.push(Action::Reveal(ti));
                        ui.close_menu();
                    }
                });
            }
        });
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
    chat: chat::Chat,
    picks: picks::Picks,
    spotify: spotify::Player,
}

impl SpotApp {
    fn new(cc: &eframe::CreationContext) -> Self {
        let settings = theme::load();
        theme::apply_font(&cc.egui_ctx, &settings.font);
        theme::apply(&cc.egui_ctx, &settings);
        egui_extras::install_image_loaders(&cc.egui_ctx);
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
            ctx: cc.egui_ctx.clone(),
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
            chat: chat::Chat::start(&cc.egui_ctx),
            picks: picks::Picks::new(),
            spotify: Default::default(),
            applied: Some(settings.clone()),
            settings,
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
        self.sorted = sorted;
        self.picks.match_library(&self.lib.tracks);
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
        self.spotify.close(); // one song at a time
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
        let result = (|| -> Result<Sink, String> {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            // read the whole song first, so a busy disk or OneDrive can't make it skip
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let sink = output.sink();
            sink.set_volume(vol);
            if ext == "m4a" || ext == "aac" || ext == "mp4" {
                // M4A/AAC goes through spot's own reader
                sink.append(m4a::M4aSource::new(bytes, &ext)?);
            } else {
                // a bad or unusual file must never crash spot: treat a decoder panic as an error
                let src = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Decoder::new(Cursor::new(bytes))))
                    .map_err(|_| "this file couldn't be decoded".to_string())?
                    .map_err(|e| e.to_string())?;
                sink.append(src.convert_samples::<f32>());
            }
            Ok(sink)
        })();
        match result {
            Ok(s) => {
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
        if self.spotify.active() {
            self.spotify.toggle();
            return;
        }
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
            if at.elapsed() > Duration::from_secs(5) {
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
            Action::Next if self.spotify.active() => self.spotify.step(1),
            Action::Prev if self.spotify.active() => self.spotify.step(-1),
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
        ui.add_space(14.0);
        let (logo, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let c = pos2(logo.left() + 22.0, logo.center().y);
        egui::Image::new(egui::include_image!("../assets/logo.png"))
            .tint(theme::text())
            .paint_at(ui, Rect::from_center_size(c, vec2(40.0, 40.0)));
        let p = ui.painter();
        p.text(pos2(logo.left() + 44.0, logo.center().y), Align2::LEFT_CENTER, "spot", bold(26.0), theme::text());
        ui.add_space(14.0);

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
            let sel = self.view == v;
            if nav_item(ui, icon, label, sel).clicked() {
                acts.push(Action::Go(v));
            }
        }
        if nav_item(ui, "⚙", "Settings", self.view == View::Settings).clicked() {
            acts.push(Action::Go(View::Settings));
        }
        if community::SONGS_ON && self.admin.is_some() {
            let n = match &self.pend { Some(Ok(v)) if !v.is_empty() => format!("Accept songs ({})", v.len()), _ => "Accept songs".into() };
            if nav_item(ui, "✔", &n, self.view == View::Accept).clicked() {
                acts.push(Action::Go(View::Accept));
            }
        }

        if self.settings.show_playlists {
        ui.add_space(14.0);
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        ui.painter().text(
            pos2(hr.left() + 10.0, hr.center().y),
            Align2::LEFT_CENTER,
            "YOUR PLAYLISTS",
            bold(12.0),
            theme::subtle(),
        );
        let plus = Rect::from_center_size(pos2(hr.right() - 18.0, hr.center().y), vec2(26.0, 26.0));
        let pr = icon_hit(ui, plus, "newpl").on_hover_text("Create playlist");
        if pr.hovered() {
            ui.painter().circle_filled(plus.center(), 13.0, theme::card());
        }
        ui.painter().text(plus.center(), Align2::CENTER_CENTER, "+", FontId::proportional(20.0), if pr.hovered() { theme::text() } else { theme::subtle() });
        if pr.clicked() {
            acts.push(Action::NewPlaylist);
        }

        let list_h = (ui.available_height() - 96.0).max(40.0);
        egui::ScrollArea::vertical()
            .max_height(list_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if self.lib.playlists.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("  Press + to make your first playlist").color(theme::faint()));
                }
                for (i, pl) in self.lib.playlists.iter().enumerate() {
                    let sel = self.view == View::Playlist(i);
                    let r = nav_item(ui, "≡", &pl.name, sel);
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

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(12.0);
            let status = if self.scan_rx.is_some() {
                format!("Scanning… {} songs found", self.scan_count)
            } else {
                format!("{} songs · {} folder(s)", self.lib.tracks.len(), self.lib.folders.len())
            };
            ui.label(RichText::new(format!("  {}", status)).color(theme::faint()).size(12.0));
            ui.add_space(4.0);
            let b = egui::Button::new(RichText::new("+  Add music folder").color(theme::text()))
                .min_size(vec2(ui.available_width(), 36.0));
            if ui.add(b).clicked() {
                acts.push(Action::AddFolder);
            }
        });
    }

    fn ui_player(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        if self.spotify.active() {
            self.ui_spotify_player(ui, acts);
            return;
        }
        let full = ui.max_rect();
        let p = ui.painter().clone();
        let cy = full.center().y;

        // ---- now playing (left)
        if let Some(t) = self.now_info() {
            let local = self.now_track();
            let (title, album) = (t.title.clone(), t.album.clone());
            let artist = if self.loading.is_some() { "Loading…".to_string() } else { t.artist.clone() };
            let liked = self.lib.liked.contains(&t.path);
            let cover = Rect::from_min_size(pos2(full.left() + 12.0, cy - 28.0), vec2(56.0, 56.0));
            paint_art(ui, &p, cover, &album, 6.0, t.cover.as_deref());
            let tx = cover.right() + 14.0;
            let maxw = (full.width() * 0.28 - 120.0).max(60.0);
            let clip = Rect::from_min_max(pos2(tx, full.top()), pos2(tx + maxw, full.bottom()));
            let cp = p.with_clip_rect(clip);
            let tr = cp.text(pos2(tx, cy - 10.0), Align2::LEFT_CENTER, &title, FontId::proportional(15.0), theme::text());
            cp.text(pos2(tx, cy + 11.0), Align2::LEFT_CENTER, &artist, FontId::proportional(13.0), theme::subtle());
            if icon_hit(ui, tr.intersect(clip), "np_title").on_hover_text("Go to album").clicked() {
                if local.is_some() {
                    acts.push(Action::Go(View::Album(album.to_lowercase())));
                }
            }
            let hc = pos2(tr.right().min(clip.right()) + 22.0, cy - 10.0);
            let hr = icon_hit(ui, Rect::from_center_size(hc, vec2(26.0, 26.0)), "np_heart");
            if let Some(ti) = local {
                let col = if liked { theme::accent() } else if hr.hovered() { theme::text() } else { theme::subtle() };
                p.text(hc, Align2::CENTER_CENTER, "♥", FontId::proportional(17.0), col);
                if hr.clicked() {
                    acts.push(Action::ToggleLike(ti));
                }
            }
        } else if let Some((msg, _)) = &self.status {
            p.text(pos2(full.left() + 16.0, cy), Align2::LEFT_CENTER, msg, FontId::proportional(13.0), theme::subtle());
        }

        // ---- transport (center)
        let cx = full.center().x;
        let ctrl_y = full.top() + 30.0;
        let has = self.now.is_some() || !self.sorted.is_empty();
        let playing = self.is_playing();
        let pr_rect = Rect::from_center_size(pos2(cx, ctrl_y), vec2(36.0, 36.0));
        let pr = icon_hit(ui, pr_rect, "pp").on_hover_text(if playing { "Pause (Space)" } else { "Play (Space)" });
        p.circle_filled(pr_rect.center(), if pr.hovered() { 18.5 } else { 17.0 }, if has { theme::text() } else { theme::faint() });
        paint_icon(&p, pr_rect.center(), 13.0, if playing { Icon::Pause } else { Icon::Play }, theme::bg());
        if pr.clicked() {
            acts.push(Action::TogglePause);
        }
        for (dx, icon, id) in [(-50.0, Icon::Prev, "prev"), (50.0, Icon::Next, "next")] {
            let r = Rect::from_center_size(pos2(cx + dx, ctrl_y), vec2(30.0, 30.0));
            let resp = icon_hit(ui, r, id);
            paint_icon(&p, r.center(), 13.0, icon, if resp.hovered() { theme::text() } else { theme::subtle() });
            if resp.clicked() {
                acts.push(if dx < 0.0 { Action::Prev } else { Action::Next });
            }
        }
        if glyph_toggle(ui, &p, pos2(cx - 100.0, ctrl_y), "🔀", self.shuffle, "shuf", "Shuffle").clicked() {
            acts.push(Action::ToggleShuffle);
        }
        let (rg, tip) = match self.repeat {
            Repeat::Off => ("🔁", "Repeat"),
            Repeat::All => ("🔁", "Repeat all"),
            Repeat::One => ("🔂", "Repeat one"),
        };
        if glyph_toggle(ui, &p, pos2(cx + 100.0, ctrl_y), rg, self.repeat != Repeat::Off, "rep", tip).clicked() {
            acts.push(Action::CycleRepeat);
        }

        // ---- seek bar
        let dur = self.now_info().map(|t| t.duration).unwrap_or(0.0);
        let pos = self.position();
        let bw = (full.width() * 0.38).clamp(200.0, 640.0);
        let bar = Rect::from_center_size(pos2(cx, full.top() + 66.0), vec2(bw, 14.0));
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
        p.text(pos2(bar.left() - 10.0, bar.center().y), Align2::RIGHT_CENTER, fmt_time(shown * dur), FontId::proportional(12.0), theme::subtle());
        p.text(pos2(bar.right() + 10.0, bar.center().y), Align2::LEFT_CENTER, fmt_time(dur), FontId::proportional(12.0), theme::subtle());

        // ---- volume (right)
        let vb = Rect::from_min_size(pos2(full.right() - 140.0, cy - 7.0), vec2(116.0, 14.0));
        let (vr, vf) = slider_bar(ui, &p, vb, "vol", self.lib.volume);
        if let Some(f) = vf {
            self.set_volume(f);
            self.pre_mute = None;
        }
        if vr.drag_stopped() || vr.clicked() {
            self.dirty = true;
        }
        let vc = pos2(vb.left() - 22.0, cy);
        let vol_icon = if self.lib.volume <= 0.001 {
            "🔇"
        } else if self.lib.volume < 0.5 {
            "🔉"
        } else {
            "🔊"
        };
        let mr = icon_hit(ui, Rect::from_center_size(vc, vec2(26.0, 26.0)), "mute").on_hover_text("Mute");
        p.text(vc, Align2::CENTER_CENTER, vol_icon, FontId::proportional(16.0), if mr.hovered() { theme::text() } else { theme::subtle() });
        if mr.clicked() {
            acts.push(Action::ToggleMute);
        }

        // ---- lyrics
        let open = self.view == View::Lyrics;
        let lc = pos2(vc.x - 44.0, cy);
        let lr = icon_hit(ui, Rect::from_center_size(lc, vec2(48.0, 26.0)), "lyrics")
            .on_hover_text(if open { "Close lyrics" } else { "Show lyrics" });
        let col = if open { theme::accent() } else if lr.hovered() { theme::text() } else { theme::subtle() };
        p.text(lc, Align2::CENTER_CENTER, "Lyrics", FontId::proportional(13.0), col);
        if lr.clicked() {
            acts.push(if open && !self.back.is_empty() { Action::Back } else { Action::Go(View::Lyrics) });
        }
    }

    fn ui_topbar(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let p = ui.painter().clone();
        let c = pos2(bar.left() + 32.0, bar.center().y);
        let can = !self.back.is_empty();
        let r = icon_hit(ui, Rect::from_center_size(c, vec2(32.0, 32.0)), "back").on_hover_text("Go back");
        p.circle_filled(c, 16.0, theme::bg());
        let col = if can { if r.hovered() { theme::text() } else { theme::subtle() } } else { theme::faint() };
        p.line_segment([c + vec2(3.0, -6.0), c + vec2(-3.0, 0.0)], Stroke::new(2.0_f32, col));
        p.line_segment([c + vec2(-3.0, 0.0), c + vec2(3.0, 6.0)], Stroke::new(2.0_f32, col));
        if r.clicked() && can {
            acts.push(Action::Back);
        }
        if self.now.is_some() {
            if let Some((msg, _)) = &self.status {
                let tr = Rect::from_min_max(pos2(bar.right() - 420.0, bar.top() + 12.0), pos2(bar.right() - 16.0, bar.bottom() - 12.0));
                let galley_w = msg.len() as f32 * 7.5 + 28.0;
                let pill = Rect::from_min_max(pos2((tr.right() - galley_w).max(tr.left()), tr.top()), tr.max);
                p.rect_filled(pill, 14.0, theme::accent());
                p.with_clip_rect(pill).text(pill.center(), Align2::CENTER_CENTER, msg, FontId::proportional(13.0), theme::text());
            }
        }
    }

    fn ui_home(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(24.0, 4.0)).show(ui, |ui| {
                ui.label(RichText::new("Welcome back").font(bold(32.0)).color(theme::text()));
                ui.add_space(16.0);

                if self.lib.tracks.is_empty() {
                    if self.scan_rx.is_some() {
                        ui.label(RichText::new(format!("Scanning your music… {} songs found", self.scan_count)).color(theme::subtle()).size(16.0));
                        ui.spinner();
                    } else {
                        egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(28.0).show(ui, |ui| {
                            ui.set_max_width(560.0);
                            ui.label(RichText::new("Your library is empty").font(bold(22.0)).color(theme::text()));
                            ui.add_space(6.0);
                            ui.label(RichText::new("spot plays the music files saved on this computer: MP3, FLAC, WAV, OGG and M4A. Pick a folder that has music in it and spot finds every song inside, including in subfolders.").color(theme::subtle()).size(15.0));
                            ui.add_space(16.0);
                            let b = egui::Button::new(RichText::new("Add music folder").font(bold(15.0)).color(theme::on_accent()))
                                .fill(theme::accent())
                                .rounding(20.0)
                                .min_size(vec2(180.0, 40.0));
                            if ui.add(b).clicked() {
                                acts.push(Action::AddFolder);
                            }
                        });
                    }
                    self.ui_folders(ui, acts);
                    ui.add_space(28.0);
                    self.ui_picks(ui, acts);
                    return;
                }

                // shortcut cards
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                    if shortcut_card(ui, "Liked songs", true).clicked() {
                        acts.push(Action::Go(View::Liked));
                    }
                    if shortcut_card(ui, "All songs", false).clicked() {
                        acts.push(Action::Go(View::Songs));
                    }
                    for (i, pl) in self.lib.playlists.iter().enumerate().take(6) {
                        if shortcut_card(ui, &pl.name, false).clicked() {
                            acts.push(Action::Go(View::Playlist(i)));
                        }
                    }
                });

                ui.add_space(28.0);
                self.ui_picks(ui, acts);
                ui.label(RichText::new("Your albums").font(bold(22.0)).color(theme::text()));
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for a in &self.albums {
                        let (open, play) = album_tile(ui, a);
                        if play {
                            acts.push(Action::Play { list: a.tracks.clone(), start: 0, src: View::Album(a.key.clone()) });
                        } else if open {
                            acts.push(Action::Go(View::Album(a.key.clone())));
                        }
                    }
                });
                ui.add_space(24.0);
                self.ui_folders(ui, acts);
                ui.add_space(24.0);
            });
        });
    }

    /// Songs that open in Spotify (or play from the person's own files).
    fn ui_picks(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        if !self.settings.show_picks {
            return;
        }
        match self.picks.ui(ui, &self.lib.tracks) {
            Some(picks::Pressed::Link(url)) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            Some(picks::Pressed::Own(path)) => {
                if let Some(&i) = self.by_path.get(&path) {
                    acts.push(Action::Play { list: vec![i], start: 0, src: View::Home });
                }
            }
            Some(picks::Pressed::Play(top50, at)) => {
                if self.is_playing() {
                    self.toggle_pause();
                }
                self.spotify.play(self.picks.list(top50).to_vec(), at);
            }
            None => {}
        }
    }

    /// The bottom bar while a song plays in Spotify's player, which covers the middle of it.
    fn ui_spotify_player(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        let full = ui.max_rect();
        let cy = full.center().y;
        let p = ui.painter().clone();
        for (icon, x, id, tip) in [(Icon::Prev, 30.0, "sp_prev", "Previous song"), (Icon::Next, 72.0, "sp_next", "Next song")] {
            let c = pos2(full.left() + x, cy);
            let r = icon_hit(ui, Rect::from_center_size(c, vec2(36.0, 36.0)), id).on_hover_text(tip);
            paint_icon(&p, c, 15.0, icon, if r.hovered() { theme::text() } else { theme::subtle() });
            if r.clicked() {
                acts.push(if id == "sp_next" { Action::Next } else { Action::Prev });
            }
        }
        let c = pos2(full.right() - 34.0, cy);
        let x = icon_hit(ui, Rect::from_center_size(c, vec2(40.0, 40.0)), "sp_close").on_hover_text("Close Spotify's player");
        let s = Stroke::new(2.0_f32, if x.hovered() { theme::text() } else { theme::subtle() });
        p.line_segment([c + vec2(-6.0, -6.0), c + vec2(6.0, 6.0)], s);
        p.line_segment([c + vec2(6.0, -6.0), c + vec2(-6.0, 6.0)], s);
        if x.clicked() {
            self.spotify.close();
            return;
        }
        // Spotify's player is 80 high
        let w = (full.width() - 200.0).min(820.0);
        self.spotify.place(Rect::from_center_size(full.center(), vec2(w, 80.0)));
    }

    fn ui_folders(&self, ui: &mut Ui, acts: &mut Vec<Action>) {
        ui.add_space(24.0);
        ui.label(RichText::new("Music folders").font(bold(18.0)).color(theme::text()));
        ui.add_space(6.0);
        for (i, f) in self.lib.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}", f.display())).color(theme::subtle()));
                if ui.small_button("Remove").clicked() {
                    acts.push(Action::RemoveFolder(i));
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("+  Add folder").clicked() {
                acts.push(Action::AddFolder);
            }
            if !self.lib.folders.is_empty() && ui.button("⟳ Rescan").clicked() {
                acts.push(Action::Rescan);
            }
        });
    }

    fn ui_search(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        egui::Frame::none().inner_margin(egui::Margin::symmetric(24.0, 4.0)).show(ui, |ui| {
            let te = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("🔍  What do you want to listen to?")
                    .font(FontId::proportional(17.0))
                    .desired_width(460.0)
                    .margin(vec2(16.0, 10.0)),
            );
            if self.focus_search {
                te.request_focus();
                self.focus_search = false;
            }
            ui.add_space(18.0);
            let q = self.search.trim().to_lowercase();
            if q.is_empty() {
                ui.label(RichText::new("Search your songs by title, artist or album.").color(theme::subtle()).size(15.0));
                return;
            }
            let words: Vec<&str> = q.split_whitespace().collect();
            let results: Vec<usize> = self
                .sorted
                .iter()
                .copied()
                .filter(|&i| words.iter().all(|w| self.search_keys[i].contains(w)))
                .collect();
            ui.label(RichText::new(format!("Songs ({})", results.len())).font(bold(20.0)).color(theme::text()));
            ui.add_space(8.0);
            let now = self.now.clone();
            track_table(ui, &self.lib, now.as_ref(), self.is_playing(), &results, None, &View::Search, acts);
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
        let total: f32 = list.iter().map(|&i| self.lib.tracks[i].duration).sum();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
        let p = ui.painter().clone();
        let base = if liked_art { theme::accent() } else { hue_color(&title, 0.5, 0.5) };
        vgradient(&p, rect, darken(base, 0.75), theme::panel_fill());
        let cover = Rect::from_min_size(pos2(rect.left() + 24.0, rect.bottom() - 196.0), vec2(176.0, 176.0));
        p.rect_filled(cover.translate(vec2(0.0, 6.0)), 8.0, Color32::from_black_alpha(70));
        if liked_art {
            liked_cover(&p, cover, 6.0);
        } else if kind == "LIBRARY" {
            // songs from one album can each have their own copy of its cover
            let (mut files, mut albums) = (HashSet::new(), HashSet::new());
            let arts: Vec<&str> = list
                .iter()
                .map(|&i| &self.lib.tracks[i])
                .filter_map(|t| Some((t, t.cover.as_deref()?)))
                .filter(|(t, c)| files.insert(*c) && albums.insert((t.artist.as_str(), t.album.as_str())))
                .map(|(_, c)| c)
                .collect();
            rotating_art(ui, &p, cover, &title, 6.0, &arts);
        } else {
            let art = list.iter().find_map(|&i| self.lib.tracks[i].cover.clone());
            paint_art(ui, &p, cover, &title, 6.0, art.as_deref());
        }
        let tx = cover.right() + 26.0;
        p.text(pos2(tx, cover.top() + 40.0), Align2::LEFT_BOTTOM, kind, bold(13.0), theme::text());
        let tsize = if title.chars().count() > 22 { 34.0 } else { 54.0 };
        let title_rect = Rect::from_min_max(pos2(tx, cover.top() + 44.0), pos2(rect.right() - 24.0, cover.top() + 44.0 + tsize * 1.3));
        if let Some(pi) = playlist {
            let r = ui.put(
                title_rect,
                egui::TextEdit::singleline(&mut self.lib.playlists[pi].name)
                    .font(bold(tsize))
                    .text_color(theme::text())
                    .frame(false),
            );
            if r.changed() {
                self.dirty = true;
            }
            r.on_hover_text("Click to rename");
        } else {
            p.with_clip_rect(title_rect).text(title_rect.left_center(), Align2::LEFT_CENTER, &title, bold(tsize), theme::text());
        }
        let sub = format!(
            "{}{} song{} · {}",
            subtitle_prefix,
            list.len(),
            if list.len() == 1 { "" } else { "s" },
            fmt_total(total)
        );
        p.text(pos2(tx, cover.bottom() - 6.0), Align2::LEFT_BOTTOM, sub, FontId::proportional(14.0), theme::text());

        // action row
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
        let pc = pos2(row.left() + 24.0 + 28.0, row.center().y);
        let this_playing = self.queue_src.as_ref() == Some(&self.view) && self.is_playing();
        let pr = icon_hit(ui, Rect::from_center_size(pc, vec2(56.0, 56.0)), "bigplay");
        p.circle_filled(pc, if pr.hovered() { 29.0 } else { 28.0 }, if list.is_empty() { theme::faint() } else { theme::accent() });
        paint_icon(&p, pc, 20.0, if this_playing { Icon::Pause } else { Icon::Play }, theme::on_accent());
        if pr.clicked() && !list.is_empty() {
            if self.queue_src.as_ref() == Some(&self.view) && self.now.is_some() {
                acts.push(Action::TogglePause);
            } else {
                acts.push(Action::Play { list: list.clone(), start: 0, src: self.view.clone() });
            }
        }
        let sc = pos2(pc.x + 62.0, pc.y);
        let sr = icon_hit(ui, Rect::from_center_size(sc, vec2(40.0, 40.0)), "bigshuf").on_hover_text("Shuffle play");
        p.text(sc, Align2::CENTER_CENTER, "🔀", FontId::proportional(24.0), if sr.hovered() { theme::text() } else { theme::subtle() });
        if sr.clicked() && !list.is_empty() {
            acts.push(Action::ShufflePlay { list: list.clone(), src: self.view.clone() });
        }
        if let Some(pi) = playlist {
            let dc = pos2(sc.x + 52.0, pc.y);
            let dr = icon_hit(ui, Rect::from_center_size(dc, vec2(40.0, 40.0)), "delpl").on_hover_text("Delete playlist (right-click)");
            p.text(dc, Align2::CENTER_CENTER, "🗑", FontId::proportional(20.0), if dr.hovered() { theme::text() } else { theme::subtle() });
            dr.context_menu(|ui| {
                if ui.button("Delete this playlist").clicked() {
                    acts.push(Action::DeletePlaylist(pi));
                    ui.close_menu();
                }
            });
        }

        egui::Frame::none().inner_margin(egui::Margin::symmetric(16.0, 0.0)).show(ui, |ui| {
            let now = self.now.clone();
            let view = self.view.clone();
            track_table(ui, &self.lib, now.as_ref(), self.is_playing(), &list, playlist, &view, acts);
        });
    }

    fn ui_main(&mut self, ui: &mut Ui, acts: &mut Vec<Action>) {
        self.ui_topbar(ui, acts);
        match self.view.clone() {
            View::Home => self.ui_home(ui, acts),
            View::Search => self.ui_search(ui, acts),
            View::Songs => {
                let list = self.sorted.clone();
                self.list_page(ui, acts, "LIBRARY", "All songs".into(), false, list, None, String::new());
            }
            View::Liked => {
                let list: Vec<usize> = self.lib.liked.iter().filter_map(|x| self.by_path.get(x).copied()).collect();
                self.list_page(ui, acts, "PLAYLIST", "Liked songs".into(), true, list, None, String::new());
            }
            View::Album(key) => {
                if let Some(a) = self.albums.iter().find(|a| a.key == key) {
                    let (name, artist, list) = (a.name.clone(), a.artist.clone(), a.tracks.clone());
                    self.list_page(ui, acts, "ALBUM", name, false, list, None, format!("{} · ", artist));
                } else {
                    self.view = View::Home;
                }
            }
            View::Playlist(i) => {
                if let Some(pl) = self.lib.playlists.get(i) {
                    let list: Vec<usize> = pl.tracks.iter().filter_map(|x| self.by_path.get(x).copied()).collect();
                    let name = pl.name.clone();
                    self.list_page(ui, acts, "PLAYLIST", name, false, list, Some(i), String::new());
                } else {
                    self.view = View::Home;
                }
            }
            View::Community => self.ui_community(ui, acts),
            View::Accept => self.ui_accept(ui, acts),
            View::Settings => self.ui_settings(ui),
            View::Lyrics => self.ui_lyrics(ui),
            View::Chat => self.ui_chat(ui),
        }
    }
}

fn shortcut_card(ui: &mut Ui, name: &str, liked: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(280.0, 64.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    p.rect_filled(rect, 6.0, if resp.hovered() { theme::card_hover() } else { theme::card() });
    let cover = Rect::from_min_size(rect.min, vec2(64.0, 64.0));
    if liked {
        liked_cover(p, cover, 6.0);
    } else {
        paint_cover(p, cover, name, 6.0);
    }
    p.with_clip_rect(Rect::from_min_max(pos2(cover.right() + 12.0, rect.top()), pos2(rect.right() - 10.0, rect.bottom())))
        .text(pos2(cover.right() + 16.0, rect.center().y), Align2::LEFT_CENTER, name, bold(15.0), theme::text());
    resp
}

/// Returns (open album, play album).
fn album_tile(ui: &mut Ui, a: &Album) -> (bool, bool) {
    tile(ui, &a.name, &format!("{} · {} songs", a.artist, a.tracks.len()), a.cover.as_deref())
}

/// Returns (open, play).
fn tile(ui: &mut Ui, name: &str, sub: &str, art: Option<&str>) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(180.0, 240.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter().clone();
    let hovered = resp.hovered();
    if hovered {
        p.rect_filled(rect, 8.0, theme::row_hover());
    }
    let cover = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(156.0, 156.0));
    paint_art(ui, &p, cover, name, 6.0, art);
    let mut play = false;
    if hovered {
        let c = cover.right_bottom() - vec2(28.0, 28.0);
        let pr = ui.interact(Rect::from_center_size(c, vec2(46.0, 46.0)), resp.id.with("play"), Sense::click());
        p.circle_filled(c + vec2(0.0, 2.0), 23.0, Color32::from_black_alpha(90));
        p.circle_filled(c, if pr.hovered() { 24.0 } else { 22.0 }, theme::accent());
        paint_icon(&p, c, 16.0, Icon::Play, theme::on_accent());
        play = pr.clicked();
    }
    let clip = p.with_clip_rect(Rect::from_min_max(pos2(cover.left(), cover.bottom()), pos2(cover.right(), rect.bottom())));
    clip.text(pos2(cover.left(), cover.bottom() + 22.0), Align2::LEFT_CENTER, name, bold(15.0), theme::text());
    clip.text(
        pos2(cover.left(), cover.bottom() + 44.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(13.0),
        theme::subtle(),
    );
    (resp.clicked(), play)
}


impl eframe::App for SpotApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.poll_scan();
        self.poll_cloud();
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        self.chat.poll(ctx, self.view == View::Chat && !minimized);
        self.tick();
        let rp = if self.settings.discord && self.loading.is_none() && !self.spotify.active() {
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
        let st = self.settings.clone();
        let player = if st.player_top { egui::TopBottomPanel::top("player") } else { egui::TopBottomPanel::bottom("player") };
        player
            .exact_height(92.0)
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
                        self.ui_sidebar(ui, &mut acts);
                    });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::back_fill()).inner_margin(if st.sidebar_right { egui::Margin { left: 8.0, right: 0.0, top: top_gap, bottom: bottom_gap } } else { egui::Margin { left: 0.0, right: 8.0, top: top_gap, bottom: bottom_gap } }))
            .show(ctx, |ui| {
                egui::Frame::none().fill(theme::panel_fill()).rounding(theme::rounding()).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.set_clip_rect(ui.max_rect());
                    self.ui_main(ui, &mut acts);
                });
            });

        for a in acts {
            self.apply(a);
        }
        if self.spotify.update(ctx, frame).is_err() {
            // no web view on this PC: open the song in Spotify instead
            let link = self.spotify.current().map(|p| p.link());
            self.spotify.close();
            if let Some(url) = link {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
        }
        if self.dirty {
            self.save();
        }
        if self.is_playing() || self.loading.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.status.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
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
    eframe::run_native("spot", options, Box::new(|cc| Ok(Box::new(SpotApp::new(cc)))))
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
