//! The lyrics page. Words come from, in order: a .lrc file next to the song,
//! the song file itself, what was found before, then LRCLIB (lrclib.net), a
//! free lyrics library. covers.rs gets them ready in the background.

use crate::{bold, shared, theme, SpotApp, Track};
use eframe::egui::{self, vec2, Align, Color32, CursorIcon, FontId, Response, RichText, Sense, Ui};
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
    scrolled: Option<Instant>,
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

// ---------------------------------------------------------------- page

fn message(ui: &mut Ui, title: &str, text: &str) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).font(bold(22.0)).color(theme::text()));
        ui.add_space(6.0);
        ui.label(RichText::new(text).size(14.0).color(theme::subtle()));
    });
}

/// Room around the words, so the glow isn't cut off at the edge.
const GLOW_ROOM: f32 = 16.0;

/// One clickable line; the one being sung gets a soft glow that fades in.
fn glow_line(ui: &mut Ui, i: usize, words: &str, font: FontId, color: Color32, now: bool) -> Response {
    let glow = ui.ctx().animate_bool_with_time(ui.id().with(("glow", i)), now, 0.35);
    let width = (ui.available_width() - GLOW_ROOM * 2.0).max(50.0);
    let galley = ui.painter().layout(words.to_string(), font, color, width);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y), Sense::click());
    if !ui.is_rect_visible(rect.expand(GLOW_ROOM)) {
        return resp;
    }
    let at = rect.min + vec2(GLOW_ROOM, 0.0);
    if now && glow > 0.0 {
        // faint copies of the words in rings around them add up to a blur
        for (radius, strength) in [(2.0_f32, 0.07_f32), (4.5, 0.045), (7.5, 0.028), (11.0, 0.016)] {
            let tint = theme::accent().gamma_multiply(strength * glow);
            for step in 0..16 {
                let a = step as f32 / 16.0 * std::f32::consts::TAU;
                ui.painter().galley_with_override_text_color(at + vec2(a.cos(), a.sin()) * radius, galley.clone(), tint);
            }
        }
    }
    ui.painter().galley(at, galley, color);
    resp
}

impl SpotApp {
    pub(crate) fn ui_lyrics(&mut self, ui: &mut Ui) {
        let Some(t) = self.now_info() else {
            message(ui, "Lyrics", "Play a song to see its lyrics here.");
            return;
        };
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

        egui::Frame::none().inner_margin(egui::Margin::symmetric(28.0, 0.0)).show(ui, |ui| {
            ui.label(RichText::new(&t.title).font(bold(28.0)).color(theme::text()));
            ui.label(RichText::new(&t.artist).size(14.0).color(theme::subtle()));
            ui.add_space(12.0);
            let found = match &self.lyrics.found {
                None => return message(ui, "Looking for lyrics…", ""),
                Some(Err(_)) => {
                    message(ui, "Couldn't reach the lyrics library", "Check your internet connection.");
                    ui.add_space(12.0);
                    let again = ui.vertical_centered(|ui| ui.button("Try again").clicked()).inner;
                    if again {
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

            let pos = self.position();
            let current = found.synced.iter().rposition(|(at, _)| *at <= pos + 0.1);
            let follow = self.lyrics.scrolled.map_or(true, |at| at.elapsed() > Duration::from_secs(4));
            let moved = follow && self.lyrics.shown_line != current;
            let mut seek = None;
            let out = egui::ScrollArea::vertical().id_salt(&t.path).auto_shrink(false).show(ui, |ui| {
                if found.synced.is_empty() {
                    for line in found.plain.lines() {
                        ui.label(RichText::new(line).size(19.0).color(theme::text()));
                        ui.add_space(4.0);
                    }
                } else {
                    for (i, (at, line)) in found.synced.iter().enumerate() {
                        let now = current == Some(i);
                        let color = if now {
                            theme::accent()
                        } else if current.is_some_and(|c| i < c) {
                            theme::faint()
                        } else {
                            theme::subtle()
                        };
                        let words = if line.is_empty() { "♪" } else { line };
                        let font = if now { bold(24.0) } else { FontId::proportional(21.0) };
                        let r = glow_line(ui, i, words, font, color, now).on_hover_cursor(CursorIcon::PointingHand);
                        if now && moved {
                            r.scroll_to_me(Some(Align::Center));
                        }
                        if r.clicked() {
                            seek = Some(*at);
                        }
                        ui.add_space(8.0);
                    }
                }
                ui.add_space(20.0);
                if found.online {
                    ui.label(RichText::new("Lyrics from LRCLIB").size(12.0).color(theme::faint()));
                }
                ui.allocate_space(vec2(1.0, 60.0));
            });
            if moved {
                self.lyrics.shown_line = current;
            }
            // let people scroll by hand without being pulled back right away
            let wheel = ui.input(|i| i.raw_scroll_delta.y != 0.0) && ui.rect_contains_pointer(out.inner_rect);
            if wheel {
                self.lyrics.scrolled = Some(Instant::now());
            }
            if let Some(at) = seek {
                self.lyrics.scrolled = None;
                self.seek_to(at);
            }
        });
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
