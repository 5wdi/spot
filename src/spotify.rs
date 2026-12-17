//! Spotify's own small player, shown inside spot's bottom bar.
//!
//! It is the same player websites use, opened from spot's website in a small
//! web view (WebView2, which is part of Windows 11). The music comes straight
//! from Spotify and follows its rules: people who aren't logged in to Spotify
//! hear a preview. Nothing is started until the first song is clicked.

use crate::picks::Pick;
use eframe::egui::{self, Rect};
use std::sync::mpsc::{channel, Receiver};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const PAGE: &str = "https://5wdi.github.io/spot/player.html";

enum Msg {
    Playing,
    Paused,
    Ended,
    Open(String),
}

#[derive(Default)]
pub struct Player {
    view: Option<(WebView, Receiver<Msg>)>,
    context: Option<WebContext>,
    list: Vec<Pick>,
    at: usize,
    /// a song was chosen that the web view hasn't been told about
    changed: bool,
    active: bool,
    playing: bool,
    /// where the player goes, set while the bottom bar is drawn
    spot: Option<Rect>,
    placed: Option<(i32, i32, u32, u32)>,
}

/// Windows Spotify opens to log in; they have to belong to the player to work.
fn is_login(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    host == "accounts.spotify.com" || ((host == "open.spotify.com" || host == "www.spotify.com") && path.contains("login"))
}

fn bounds(r: Rect, scale: f32) -> (i32, i32, u32, u32) {
    let px = |v: f32| (v * scale).round();
    (px(r.left()) as i32, px(r.top()) as i32, px(r.width()).max(1.0) as u32, px(r.height()).max(1.0) as u32)
}

fn wry_rect((x, y, w, h): (i32, i32, u32, u32)) -> wry::Rect {
    wry::Rect { position: wry::dpi::PhysicalPosition::new(x, y).into(), size: wry::dpi::PhysicalSize::new(w, h).into() }
}

impl Player {
    /// Plays a song from this list; the rest of the list follows.
    pub fn play(&mut self, list: Vec<Pick>, at: usize) {
        if at < list.len() {
            self.list = list;
            self.at = at;
            self.changed = true;
            self.active = true;
            self.playing = true;
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn current(&self) -> Option<&Pick> {
        self.list.get(self.at).filter(|_| self.active)
    }

    pub fn step(&mut self, by: isize) {
        if !self.list.is_empty() {
            self.at = (self.at as isize + by).rem_euclid(self.list.len() as isize) as usize;
            self.changed = true;
            self.playing = true;
        }
    }

    pub fn toggle(&mut self) {
        if let Some((v, _)) = &self.view {
            let _ = v.evaluate_script("player && player.togglePlay()");
        }
    }

    /// Stops the music and frees the web view.
    pub fn close(&mut self) {
        self.view = None;
        self.placed = None;
        self.active = false;
        self.playing = false;
    }

    pub fn place(&mut self, r: Rect) {
        self.spot = Some(r);
    }

    /// Call once per frame after the page is drawn. An error means this PC can't show the player.
    pub fn update(&mut self, ctx: &egui::Context, frame: &eframe::Frame) -> Result<(), String> {
        let mut ended = false;
        if let Some((_, rx)) = &self.view {
            for m in rx.try_iter() {
                match m {
                    Msg::Playing => self.playing = true,
                    Msg::Paused => self.playing = false,
                    Msg::Ended => ended = true,
                    Msg::Open(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
                }
            }
        }
        if ended && !self.changed {
            self.step(1);
        }
        if !self.active {
            return Ok(());
        }
        let (Some(place), Some(song)) = (self.spot, self.list.get(self.at)) else { return Ok(()) };
        let to = bounds(place, ctx.pixels_per_point());
        let url = format!("{PAGE}#{}", song.id());
        if let Some((view, _)) = &self.view {
            if self.changed {
                view.load_url(&url).map_err(|e| e.to_string())?; // only the part after # changes, so nothing reloads
            }
            if self.placed != Some(to) {
                let _ = view.set_bounds(wry_rect(to));
            }
            // a click anywhere else in spot gives the keyboard back to spot
            if ctx.input(|i| i.pointer.any_pressed()) {
                let _ = view.focus_parent();
            }
        } else {
            let (tx, rx) = channel();
            let (tx2, c, c2) = (tx.clone(), ctx.clone(), ctx.clone());
            let dir = crate::paths::data_local_dir().unwrap_or_else(std::env::temp_dir).join("spot").join("web");
            let context = self.context.get_or_insert_with(|| WebContext::new(Some(dir)));
            let view = WebViewBuilder::new_with_web_context(context)
                .with_url(&url)
                .with_autoplay(true)
                .with_focused(false)
                .with_background_color((8, 8, 10, 255))
                .with_bounds(wry_rect(to))
                .with_navigation_handler(|url| url.starts_with(PAGE) || url == "about:blank")
                .with_download_started_handler(|_, _| false)
                .with_new_window_req_handler(move |url, _| {
                    if is_login(&url) {
                        return NewWindowResponse::Allow;
                    }
                    if url.starts_with("https://") {
                        let _ = tx2.send(Msg::Open(url));
                        c2.request_repaint();
                    }
                    NewWindowResponse::Deny
                })
                .with_ipc_handler(move |m| {
                    let m = match m.body().as_str() {
                        "playing" => Msg::Playing,
                        "paused" => Msg::Paused,
                        "ended" => Msg::Ended,
                        _ => return,
                    };
                    let _ = tx.send(m);
                    c.request_repaint();
                })
                .build_as_child(frame)
                .map_err(|e| e.to_string())?;
            self.view = Some((view, rx));
        }
        self.placed = Some(to);
        self.changed = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_spotify_login_windows_open_inside() {
        assert!(is_login("https://accounts.spotify.com/en/login?continue=x"));
        assert!(is_login("https://open.spotify.com/login"));
        assert!(!is_login("https://open.spotify.com/track/6LxSe8YmdPxy095Ux6znaQ"));
        assert!(!is_login("https://accounts.spotify.com.evil.com/login"));
        assert!(!is_login("http://accounts.spotify.com/login"));
    }

    #[test]
    fn next_and_previous_go_around() {
        let list = crate::picks::Picks::new().list(false).to_vec();
        let n = list.len();
        let mut p = Player::default();
        p.play(list, n - 1);
        p.step(1);
        assert_eq!(p.at, 0);
        p.step(-1);
        assert_eq!(p.at, n - 1);
        p.close();
        assert!(p.current().is_none());
    }
}
