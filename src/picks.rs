//! "Songs we like" and Spotify's Top 50 on the Home page.
//!
//! spot has no files for these songs. A cover plays the song in Spotify's own
//! player inside spot (spotify.rs), or plays the person's own copy if the song
//! is in their music folders. The small button opens it in Spotify. The list lives on spot's
//! website, so it can change without a new version.

use crate::{bold, covers_dir, paint_art, save_thumb, shared, theme, Track};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, FontId, Painter, Pos2, Rect, RichText, Sense, Stroke, Ui};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const LIST: &str = "https://5wdi.github.io/spot/picks.json";
const TOP_50: &str = "https://open.spotify.com/playlist/37i9dQZEVXbMDoHDwVN2tF";
/// The list this version came with, for when the website can't be reached.
const BUILT_IN: &str = include_str!("../docs/picks.json");
const SPOTIFY_GREEN: Color32 = Color32::from_rgb(30, 215, 96);

#[derive(Clone, Deserialize)]
pub struct Pick {
    id: String,
    pub title: String,
    pub artist: String,
    art: String,
}

impl Pick {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Only real Spotify ids and Spotify's own picture servers are used.
    fn ok(&self) -> bool {
        self.id.len() == 22
            && self.id.chars().all(|c| c.is_ascii_alphanumeric())
            && self.art.strip_prefix("https://").and_then(|r| r.split('/').next()).is_some_and(|host| host == "i.scdn.co" || host.ends_with(".spotifycdn.com"))
    }

    pub fn link(&self) -> String {
        format!("https://open.spotify.com/track/{}", self.id)
    }

    fn file(&self) -> PathBuf {
        covers_dir().join(format!("pick-{}.jpg", self.id))
    }
}

#[derive(Clone, Default, Deserialize)]
pub struct Lists {
    #[serde(default)]
    date: String,
    #[serde(default)]
    picks: Vec<Pick>,
    #[serde(default)]
    top50: Vec<Pick>,
}

fn parse(text: &str) -> Option<Lists> {
    let mut l: Lists = serde_json::from_str(text).ok()?;
    l.picks.retain(Pick::ok);
    l.top50.retain(Pick::ok);
    (!l.picks.is_empty()).then_some(l)
}

enum Msg {
    Lists(Lists),
    Art(String),
}

pub struct Picks {
    lists: Lists,
    /// songs whose cover is saved on this PC
    art: HashSet<String>,
    /// picks this person has in their own folders
    owned: HashMap<String, PathBuf>,
    rx: Option<Receiver<Msg>>,
}

/// What was clicked.
pub enum Pressed {
    Own(PathBuf),
    /// play this one in Spotify's player: (is it in the Top 50, which one)
    Play(bool, usize),
    Link(String),
}

impl Picks {
    pub fn new() -> Self {
        Picks { lists: parse(BUILT_IN).unwrap_or_default(), art: HashSet::new(), owned: HashMap::new(), rx: None }
    }

    pub fn list(&self, top50: bool) -> &[Pick] {
        if top50 { &self.lists.top50 } else { &self.lists.picks }
    }

    /// Gets the newest list and the covers, in the background.
    fn start(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let (mut lists, ctx) = (self.lists.clone(), ctx.clone());
        std::thread::spawn(move || {
            let web = ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(10))
                .timeout_read(Duration::from_secs(20))
                .user_agent("spot-music-player")
                .build();
            let text = web.get(LIST).call().ok().and_then(|r| r.into_string().ok());
            if let Some(new) = text.as_deref().and_then(parse) {
                lists = new.clone();
                let _ = tx.send(Msg::Lists(new));
                ctx.request_repaint();
            }
            for p in lists.picks.iter().chain(&lists.top50) {
                let file = p.file();
                if !file.exists() {
                    let mut bytes = vec![];
                    let Ok(r) = web.get(&p.art).call() else { continue };
                    if r.into_reader().take(3_000_000).read_to_end(&mut bytes).is_err() {
                        continue;
                    }
                    // saved under another name first, so a half-written cover is never shown
                    let part = file.with_extension("part");
                    if !save_thumb(&bytes, &part) || std::fs::rename(&part, &file).is_err() {
                        continue;
                    }
                }
                if tx.send(Msg::Art(p.id.clone())).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
    }

    /// Notes which of these songs are in the library already.
    pub fn match_library(&mut self, tracks: &[Track]) {
        let mut by_title: HashMap<String, Vec<&Track>> = HashMap::new();
        for t in tracks {
            by_title.entry(shared::norm(&t.title)).or_default().push(t);
        }
        self.owned.clear();
        for p in self.lists.picks.iter().chain(&self.lists.top50) {
            let same = by_title.get(&shared::norm(&p.title)).and_then(|l| l.iter().find(|t| shared::same_song(&t.title, &t.artist, &p.title, &p.artist)));
            if let Some(t) = same {
                self.owned.insert(p.id.clone(), t.path.clone());
            }
        }
    }

    /// Both rows. Returns what was clicked.
    pub fn ui(&mut self, ui: &mut Ui, tracks: &[Track]) -> Option<Pressed> {
        if self.rx.is_none() {
            self.start(ui.ctx());
        }
        let mut new_list = false;
        for m in self.rx.iter().flat_map(|rx| rx.try_iter()) {
            match m {
                Msg::Lists(l) => {
                    self.lists = l;
                    new_list = true;
                }
                Msg::Art(id) => {
                    self.art.insert(id);
                }
            }
        }
        if new_list {
            self.match_library(tracks);
        }
        let first = self.row(ui, "Songs we like", None, &self.lists.picks, false);
        let second = self.row(ui, "Spotify Top 50", Some(&self.lists.date), &self.lists.top50, true);
        first.or(second)
    }

    fn row(&self, ui: &mut Ui, title: &str, date: Option<&str>, list: &[Pick], numbers: bool) -> Option<Pressed> {
        if list.is_empty() {
            return None;
        }
        let mut pressed = None;
        let id = ui.id().with(("picks", title));
        let mut go: Option<f32> = ui.data(|d| d.get_temp(id));
        let mut step = 0.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).font(bold(22.0)).color(theme::text()));
            if let Some(date) = date {
                ui.add_space(6.0);
                if ui.link(RichText::new("See today's").size(13.0)).on_hover_text(format!("This list is from {date}. Opens the newest one in Spotify.")).clicked() {
                    pressed = Some(Pressed::Link(TOP_50.into()));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                for (arrow, by) in [("▶", 1.0), ("◀", -1.0)] {
                    if ui.add(egui::Button::new(RichText::new(arrow).size(12.0)).rounding(14.0).min_size(vec2(28.0, 28.0))).clicked() {
                        step = by;
                    }
                }
            });
        });
        ui.add_space(4.0);
        let mut area = egui::ScrollArea::horizontal().id_salt(id).auto_shrink([false, true]);
        if let Some(to) = go {
            let now: f32 = ui.data(|d| d.get_temp(id.with("at"))).unwrap_or(0.0);
            let next = now + (to - now) * (ui.input(|i| i.stable_dt).min(0.05) * 12.0).min(1.0);
            let done = (to - next).abs() < 1.0;
            area = area.horizontal_scroll_offset(if done { to } else { next });
            go = (!done).then_some(to);
            ui.ctx().request_repaint();
        }
        let out = area.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (i, p) in list.iter().enumerate() {
                    if let Some(x) = self.card(ui, p, i, numbers) {
                        pressed = Some(x);
                    }
                }
            });
            ui.add_space(10.0);
        });
        let at = out.state.offset.x;
        if step != 0.0 {
            let end = (out.content_size.x - out.inner_rect.width()).max(0.0);
            go = Some((at + step * out.inner_rect.width() * 0.8).clamp(0.0, end));
            ui.ctx().request_repaint();
        }
        ui.data_mut(|d| {
            d.insert_temp(id.with("at"), at);
            match go {
                Some(to) => d.insert_temp(id, to),
                None => d.remove::<f32>(id),
            }
        });
        ui.add_space(20.0);
        pressed
    }

    fn card(&self, ui: &mut Ui, p: &Pick, i: usize, top50: bool) -> Option<Pressed> {
        let (rect, resp) = ui.allocate_exact_size(vec2(152.0, 196.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let own = self.owned.get(&p.id);
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let painter = ui.painter().clone();
        if resp.hovered() {
            painter.rect_filled(rect, 8.0, theme::row_hover());
        }
        let cover = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(136.0, 136.0));
        let uri = self.art.contains(&p.id).then(|| format!("file://{}", p.file().display()));
        paint_art(ui, &painter, cover, &p.title, 6.0, uri.as_deref());

        // the tiny Spotify button, bottom left of the cover
        let c = button_center(cover);
        let b = ui
            .interact(Rect::from_center_size(c, vec2(24.0, 24.0)), resp.id.with("spotify"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Open in Spotify");
        spotify_dot(&painter, c, if b.hovered() { 10.0 } else { 8.5 });

        let clip = painter.with_clip_rect(Rect::from_min_max(pos2(cover.left(), cover.bottom()), pos2(cover.right(), rect.bottom())).intersect(painter.clip_rect()));
        let title = if top50 { format!("{}. {}", i + 1, p.title) } else { p.title.clone() };
        clip.text(pos2(cover.left(), cover.bottom() + 16.0), Align2::LEFT_CENTER, title, bold(13.5), theme::text());
        clip.text(pos2(cover.left(), cover.bottom() + 34.0), Align2::LEFT_CENTER, &p.artist, FontId::proportional(12.0), theme::subtle());

        if b.clicked() {
            return Some(Pressed::Link(p.link()));
        }
        let what = if own.is_some() { "Plays your copy" } else { "Plays here, from Spotify" };
        let clicked = resp.clicked();
        if !b.hovered() {
            resp.on_hover_text(format!("{}\n{}\n{what}", p.title, p.artist));
        }
        clicked.then(|| own.map_or(Pressed::Play(top50, i), |path| Pressed::Own(path.clone())))
    }
}

fn button_center(cover: Rect) -> Pos2 {
    cover.left_bottom() + vec2(13.0, -13.0)
}

/// A small green circle with three curved lines.
fn spotify_dot(p: &Painter, c: Pos2, r: f32) {
    p.circle_filled(c, r + 1.5, Color32::from_black_alpha(120));
    p.circle_filled(c, r, SPOTIFY_GREEN);
    for (y, w, t) in [(-0.34, 0.60, 0.19), (0.02, 0.50, 0.16), (0.34, 0.40, 0.13)] {
        let at = |x: f32| c + vec2(x * w * r, (y + x * x * 0.14 + x * 0.05) * r);
        p.add(egui::Shape::line((0..=8).map(|i| at(i as f32 / 4.0 - 1.0)).collect(), Stroke::new(t * r, Color32::BLACK)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str) -> Track {
        Track { path: PathBuf::from(format!("C:/music/{title}.mp3")), title: title.into(), artist: artist.into(), album: String::new(), track_no: 0, duration: 200.0, added: 0, cover: None, guessed: None }
    }

    #[test]
    fn the_list_that_comes_with_spot_is_complete() {
        let l = parse(BUILT_IN).unwrap();
        assert_eq!((l.picks.len(), l.top50.len()), (24, 50));
        assert!(!l.date.is_empty());
    }

    #[test]
    fn odd_links_are_left_out() {
        let one = |id: &str, art: &str| format!(r#"{{"id":"{id}","title":"a","artist":"b","art":"{art}"}}"#);
        let good = one("1C7KSXR2GVxknex6I4ANco", "https://image-cdn-fa.spotifycdn.com/image/x");
        let bad = [
            one("../../evil/aaaaaaaaaaaa", "https://i.scdn.co/image/x"),
            one("1C7KSXR2GVxknex6I4ANco", "https://example.com/x"),
            one("1C7KSXR2GVxknex6I4ANco", "http://i.scdn.co/x"),
            one("1C7KSXR2GVxknex6I4ANco", "https://evilspotifycdn.com/x"),
        ];
        let l = parse(&format!(r#"{{"picks":[{good},{}]}}"#, bad.join(","))).unwrap();
        assert_eq!(l.picks.len(), 1);
        assert!(parse("<html>").is_none());
    }

    #[test]
    fn finds_songs_people_already_have() {
        let mut p = Picks::new();
        p.match_library(&[track("Timeless", "The Weeknd"), track("Headlines", "Somebody Else"), track("Hey Ya!", "OutKast")]);
        let mut have: Vec<&str> = p.lists.picks.iter().filter(|x| p.owned.contains_key(&x.id)).map(|x| x.title.as_str()).collect();
        have.sort();
        assert_eq!(have, ["Hey Ya!", "Timeless (feat Playboi Carti)"]);
    }

    /// Clicks in a pretend window: the small button opens Spotify, the cover plays the person's own copy.
    #[test]
    fn button_and_cover_do_the_right_thing() {
        let mut p = Picks::new();
        let mine = p.lists.picks[0].clone();
        p.match_library(&[track(&mine.title, &mine.artist)]);
        let (_tx, rx) = channel();
        p.rx = Some(rx); // stay offline
        let ctx = egui::Context::default();
        ctx.set_fonts({
            let mut f = egui::FontDefinitions::default();
            let list = f.families[&egui::FontFamily::Proportional].clone();
            f.families.insert(egui::FontFamily::Name("bold".into()), list);
            f
        });
        let click = |cover: Rect, at: Pos2| {
            let mut got = None;
            for down in [None, None, Some(true), Some(false)] {
                let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
                input.events.push(egui::Event::PointerMoved(at));
                if let Some(pressed) = down {
                    input.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
                }
                let _ = ctx.run(input, |ctx| {
                    egui::Area::new("t".into()).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
                        if let Some(x) = p.card(ui, &mine, 0, false) {
                            got = Some(x);
                        }
                    });
                });
            }
            assert!(cover.contains(at));
            got
        };
        let cover = Rect::from_min_size(pos2(8.0, 8.0), vec2(136.0, 136.0));
        assert!(matches!(click(cover, button_center(cover)), Some(Pressed::Link(l)) if l.ends_with(&mine.id)));
        assert!(matches!(click(cover, cover.center()), Some(Pressed::Own(_))));
        p.owned.clear();
        let cover_again = {
            let mut got = None;
            for down in [None, Some(true), Some(false)] {
                let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
                input.events.push(egui::Event::PointerMoved(cover.center()));
                if let Some(pressed) = down {
                    input.events.push(egui::Event::PointerButton { pos: cover.center(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
                }
                let _ = ctx.run(input, |ctx| {
                    egui::Area::new("t".into()).fixed_pos(Pos2::ZERO).show(ctx, |ui| got = p.card(ui, &mine, 0, false).or(got.take()));
                });
            }
            got
        };
        assert!(matches!(cover_again, Some(Pressed::Play(false, 0))));
        let mut p2 = p;
        // and the whole page draws, with nothing clicked
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| assert!(p2.ui(ui, &[]).is_none()));
        });
    }
}
