//! Live chat. Messages are kept on the same Supabase project as Community.
//!
//! People sign in with Discord in their browser; spot never sees a password.
//! The server sets each message's name and picture from Discord's sign-in and
//! refuses links, slurs and spam, so a changed copy of spot can't get around
//! it. The sign-in is saved encrypted for this Windows user only.

use crate::{bold, community, covers_dir, paint_art, paths, save_thumb, theme, SpotApp};
use eframe::egui::{self, pos2, vec2, Align, Align2, FontId, Layout, Rect, RichText, Sense, Ui};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Where the browser returns to after signing in. The same address has to be
/// in Supabase under Authentication > URL Configuration > Redirect URLs.
const PORT: u16 = 47813;
const MAX_LETTERS: usize = 300;
const SHOWN: usize = 100;

#[derive(Clone, Deserialize)]
pub struct Msg {
    id: i64,
    user_id: String,
    name: String,
    #[serde(default)]
    avatar: String,
    text: String,
    created_at: String,
}

#[derive(Clone, PartialEq)]
pub struct Me {
    id: String,
    name: String,
    avatar: String,
}

enum Cmd {
    SignIn,
    SignOut,
    Send(String),
    Delete(i64, String),
    Block(String, String, String),
}

enum Evt {
    Me(Option<Me>),
    OpenBrowser(String),
    /// the newest messages; `true` replaces everything shown
    Messages(bool, Vec<Msg>),
    Sent(Result<(), String>),
    Problem(Option<String>),
}

pub struct Chat {
    tx: Sender<Cmd>,
    rx: Receiver<Evt>,
    open: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    me: Option<Me>,
    signing_in: bool,
    messages: Vec<Msg>,
    loaded: bool,
    input: String,
    sending: bool,
    note: Option<String>,
    problem: Option<String>,
}

// ---------------------------------------------------------------- server

#[derive(Deserialize)]
struct Token {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    user: User,
}

#[derive(Deserialize)]
struct User {
    id: String,
    #[serde(default)]
    identities: Vec<Identity>,
}

#[derive(Deserialize)]
struct Identity {
    provider: String,
    #[serde(default)]
    identity_data: HashMap<String, serde_json::Value>,
}

struct Session {
    access: String,
    refresh: String,
    until: Instant,
    me: Me,
}

enum Fail {
    /// the server's own words, fit to show
    Refused(String),
    SignedOut,
    Offline,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).user_agent("spot-music-player").build()
}

fn fail(e: ureq::Error) -> Fail {
    match e {
        ureq::Error::Status(401, _) => Fail::SignedOut,
        ureq::Error::Status(_, r) => {
            let v: serde_json::Value = r.into_json().unwrap_or_default();
            let words = ["message", "msg", "error_description"].iter().find_map(|k| v.get(*k).and_then(|m| m.as_str()));
            Fail::Refused(words.unwrap_or("The chat server had a problem. Try again.").to_string())
        }
        ureq::Error::Transport(_) => Fail::Offline,
    }
}

impl From<Token> for Session {
    fn from(t: Token) -> Self {
        let data = t.user.identities.into_iter().find(|i| i.provider == "discord").map(|i| i.identity_data).unwrap_or_default();
        let get = |k: &str| data.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string);
        let name = get("full_name").or_else(|| get("name")).unwrap_or_else(|| "Discord user".into());
        Session {
            access: t.access_token,
            refresh: t.refresh_token,
            until: Instant::now() + Duration::from_secs(t.expires_in.saturating_sub(60)),
            me: Me { id: t.user.id, name: name.trim_end_matches("#0").to_string(), avatar: get("avatar_url").unwrap_or_default() },
        }
    }
}

fn token(kind: &str, body: serde_json::Value) -> Result<Session, Fail> {
    let r = agent()
        .post(&format!("{}/auth/v1/token?grant_type={}", community::server(), kind))
        .set("apikey", &community::public_key())
        .send_json(body)
        .map_err(fail)?;
    let t: Token = r.into_json().map_err(|_| Fail::Offline)?;
    let s = Session::from(t);
    save_login(Some(&s.refresh));
    Ok(s)
}

fn rest(s: &Session, method: &str, path: &str) -> ureq::Request {
    agent()
        .request(method, &format!("{}/rest/v1/{}", community::server(), path))
        .set("apikey", &community::public_key())
        .set("Authorization", &format!("Bearer {}", s.access))
}

/// The newest messages, or only those after `after`. Oldest first.
fn fetch(s: &Session, after: Option<i64>) -> Result<Vec<Msg>, Fail> {
    let mut path = format!("chat?select=id,user_id,name,avatar,text,created_at&order=id.desc&limit={SHOWN}");
    if let Some(id) = after {
        path += &format!("&id=gt.{id}");
    }
    let mut v: Vec<Msg> = rest(s, "GET", &path).call().map_err(fail)?.into_json().map_err(|_| Fail::Offline)?;
    v.reverse();
    Ok(v)
}

fn send(s: &Session, text: &str) -> Result<(), Fail> {
    rest(s, "POST", "chat").set("Prefer", "return=minimal").send_json(serde_json::json!({ "text": text })).map_err(fail)?;
    Ok(())
}

// ---------------------------------------------------------------- sign-in

fn url_part(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn base64_url(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(ABC[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}

const DONE: &str = "<!doctype html><meta charset=utf-8><title>spot</title><body style=\"background:#08080a;color:#f2f2f6;font:20px system-ui;display:grid;place-items:center;height:95vh\"><p>";

/// Opens Discord's sign-in in the browser and waits for it to come back.
fn sign_in(open: impl Fn(String), cancel: &AtomicBool) -> Result<Session, Fail> {
    use sha2::Digest;
    let busy = |_| Fail::Refused("Couldn't start the sign-in. Close other copies of spot and try again.".into());
    let listener = TcpListener::bind(("127.0.0.1", PORT)).map_err(busy)?;
    listener.set_nonblocking(true).map_err(busy)?;
    // only this copy of spot knows the secret half, so a stolen link is useless
    let secret = base64_url(&rand::random::<[u8; 32]>());
    let public = base64_url(&sha2::Sha256::digest(secret.as_bytes()));
    open(format!(
        "{}/auth/v1/authorize?provider=discord&redirect_to={}&code_challenge={}&code_challenge_method=s256",
        community::server(),
        url_part(&format!("http://127.0.0.1:{PORT}/")),
        public
    ));
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(300) && !cancel.load(Ordering::Relaxed) {
        let Ok((mut c, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(150));
            continue;
        };
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_secs(3)));
        let mut buf = [0u8; 4096];
        let n = c.read(&mut buf).unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]).to_string();
        let query = head.split_whitespace().nth(1).and_then(|p| p.strip_prefix("/?")).unwrap_or("").to_string();
        let value = |k: &str| query.split('&').find_map(|p| p.split_once('=').filter(|x| x.0 == k).map(|x| x.1.to_string()));
        let mut reply = |status: &str, text: &str| {
            let body = if text.is_empty() { String::new() } else { format!("{DONE}{text}</p>") };
            let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        };
        if let Some(code) = value("code").filter(|c| c.chars().all(|x| x.is_ascii_alphanumeric() || x == '-')) {
            reply("200 OK", "You're signed in. You can close this and go back to spot.");
            return token("pkce", serde_json::json!({ "auth_code": code, "code_verifier": secret }));
        } else if value("error").is_some() {
            reply("200 OK", "The sign-in was cancelled. You can close this and go back to spot.");
            return Err(Fail::Refused("The Discord sign-in was cancelled.".into()));
        }
        reply("404 Not Found", "");
    }
    Err(Fail::Refused(if cancel.load(Ordering::Relaxed) { String::new() } else { "The sign-in took too long. Try again.".into() }))
}

fn login_file() -> PathBuf {
    paths::config_dir().unwrap_or_else(std::env::temp_dir).join("spot").join("chat.dat")
}

fn save_login(refresh: Option<&str>) {
    let f = login_file();
    match refresh.and_then(|r| secret::lock(r.as_bytes())) {
        Some(b) => {
            if let Some(d) = f.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, b);
        }
        None => {
            let _ = std::fs::remove_file(f);
        }
    }
}

fn load_login() -> Option<String> {
    String::from_utf8(secret::unlock(&std::fs::read(login_file()).ok()?)?).ok()
}

/// Windows' own encryption, tied to this Windows user.
#[cfg(windows)]
mod secret {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    type Crypt = unsafe extern "system" fn(*const Blob, *const c_void, *const c_void, *const c_void, *const c_void, u32, *mut Blob) -> i32;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(i: *const Blob, d: *const c_void, e: *const c_void, r: *const c_void, p: *const c_void, f: u32, o: *mut Blob) -> i32;
        fn CryptUnprotectData(i: *const Blob, d: *const c_void, e: *const c_void, r: *const c_void, p: *const c_void, f: u32, o: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(p: *mut c_void) -> *mut c_void;
    }

    fn run(f: Crypt, bytes: &[u8]) -> Option<Vec<u8>> {
        const NO_PROMPT: u32 = 1;
        let input = Blob { len: bytes.len() as u32, data: bytes.as_ptr() as *mut u8 };
        let mut out = Blob { len: 0, data: null_mut() };
        unsafe {
            if f(&input, null(), null(), null(), null(), NO_PROMPT, &mut out) == 0 || out.data.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(out.data, out.len as usize).to_vec();
            LocalFree(out.data as *mut c_void);
            Some(v)
        }
    }

    pub fn lock(b: &[u8]) -> Option<Vec<u8>> {
        run(CryptProtectData, b)
    }
    pub fn unlock(b: &[u8]) -> Option<Vec<u8>> {
        run(CryptUnprotectData, b)
    }
}

#[cfg(not(windows))]
mod secret {
    // nowhere safe to keep it, so people sign in again each time
    pub fn lock(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn unlock(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

// ---------------------------------------------------------------- worker

/// Does the waiting, so the window never freezes.
fn worker(rx: Receiver<Cmd>, tx: Sender<Evt>, open: Arc<AtomicBool>, cancel: Arc<AtomicBool>, ctx: egui::Context) {
    let say = |e: Evt| {
        let ok = tx.send(e).is_ok();
        ctx.request_repaint();
        ok
    };
    let mut refresh = load_login();
    let mut session: Option<Session> = None;
    let mut last: Option<i64> = None;
    let mut full_at = Instant::now();
    let mut pictures = HashSet::new();
    loop {
        let cmd = match rx.recv_timeout(Duration::from_millis(if open.load(Ordering::Relaxed) { 2500 } else { 1000 })) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let is_open = open.load(Ordering::Relaxed);
        if cmd.is_none() && !is_open {
            continue;
        }
        if matches!(cmd, Some(Cmd::SignIn)) {
            cancel.store(false, Ordering::Relaxed);
            match sign_in(|url| { say(Evt::OpenBrowser(url)); }, &cancel) {
                Ok(s) => {
                    say(Evt::Me(Some(s.me.clone())));
                    session = Some(s);
                    last = None;
                }
                Err(e) => {
                    say(Evt::Me(None));
                    say(Evt::Problem(Some(match e {
                        Fail::Refused(m) => m,
                        _ => "Couldn't reach the chat server. Check your internet.".into(),
                    })));
                    continue;
                }
            }
        }
        if matches!(cmd, Some(Cmd::SignOut)) {
            if let Some(s) = session.take() {
                let _ = agent()
                    .post(&format!("{}/auth/v1/logout?scope=local", community::server()))
                    .set("apikey", &community::public_key())
                    .set("Authorization", &format!("Bearer {}", s.access))
                    .call();
            }
            save_login(None);
            refresh = None;
            say(Evt::Me(None));
            continue;
        }
        // a new pass from the saved sign-in, when there's none or it ran out
        if session.as_ref().map_or(true, |s| s.until <= Instant::now()) {
            let Some(r) = session.as_ref().map(|s| s.refresh.clone()).or(refresh.clone()) else {
                continue;
            };
            match token("refresh_token", serde_json::json!({ "refresh_token": r })) {
                Ok(s) => {
                    say(Evt::Me(Some(s.me.clone())));
                    session = Some(s);
                }
                Err(Fail::Offline) => {
                    say(Evt::Problem(Some("Can't reach the chat right now. Trying again…".into())));
                    if matches!(cmd, Some(Cmd::Send(_))) {
                        say(Evt::Sent(Err("Not sent: no connection.".into())));
                    }
                    continue;
                }
                Err(_) => {
                    session = None;
                    refresh = None;
                    save_login(None);
                    say(Evt::Me(None));
                    continue;
                }
            }
        }
        let Some(s) = session.as_mut() else { continue };
        refresh = Some(s.refresh.clone());
        let mut full = last.is_none() || full_at.elapsed() > Duration::from_secs(30);
        match cmd {
            Some(Cmd::Send(text)) => {
                let r = send(s, &text).map_err(|e| match e {
                    Fail::Refused(m) => m,
                    Fail::SignedOut => "Not sent. Try again.".into(),
                    Fail::Offline => "Not sent: no connection.".into(),
                });
                say(Evt::Sent(r));
            }
            Some(Cmd::Delete(id, key)) => {
                let r = community::admin_delete(&format!("chat?id=eq.{id}"), &key);
                say(Evt::Problem(r.err()));
                full = true;
            }
            Some(Cmd::Block(user, name, key)) => {
                let r = community::admin_insert("chat_blocked", serde_json::json!({ "user_id": user, "name": name }), &key)
                    .and_then(|_| community::admin_delete(&format!("chat?user_id=eq.{}", url_part(&user)), &key));
                say(Evt::Problem(r.err()));
                full = true;
            }
            _ => {}
        }
        // only what's new each time; everything now and then, so deleted messages go away
        match fetch(s, if full { None } else { last }) {
            Ok(list) => {
                if full {
                    full_at = Instant::now();
                }
                if let Some(m) = list.last() {
                    last = Some(m.id);
                } else if full {
                    last = Some(0);
                }
                for url in list.iter().map(|m| m.avatar.clone()).chain([s.me.avatar.clone()]) {
                    if pictures.insert(url.clone()) {
                        get_picture(&url);
                    }
                }
                if !say(Evt::Messages(full, list)) {
                    return;
                }
                say(Evt::Problem(None));
            }
            Err(Fail::SignedOut) => s.until = Instant::now(), // the pass ran out: get a new one next time
            Err(Fail::Refused(m)) => {
                say(Evt::Problem(Some(m)));
            }
            Err(Fail::Offline) => {
                say(Evt::Problem(Some("Can't reach the chat right now. Trying again…".into())));
            }
        }
    }
}

// ---------------------------------------------------------------- pictures

const PICTURES: &str = "https://cdn.discordapp.com/";

fn picture_file(url: &str) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    covers_dir().with_file_name("avatars").join(format!("{:016x}.jpg", h.finish()))
}

/// Saves someone's Discord picture. Only ever asks Discord for it.
fn get_picture(url: &str) {
    let file = picture_file(url);
    if !url.starts_with(PICTURES) || file.exists() {
        return;
    }
    let small = format!("{}?size=80", url.split('?').next().unwrap_or(url).replace(".gif", ".png"));
    if let Ok(r) = agent().get(&small).call() {
        let mut b = vec![];
        if r.into_reader().take(2 * 1024 * 1024).read_to_end(&mut b).is_ok() {
            save_thumb(&b, &file);
        }
    }
}

// ---------------------------------------------------------------- page

/// "2026-12-15T13:05:00.1+00:00" (always UTC) as seconds since 1970.
fn seconds(t: &str) -> Option<i64> {
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (y2, m2) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y2 * 365 + y2 / 4 - y2 / 100 + y2 / 400 + (m2 * 153 + 2) / 5 + d - 1 - 719468;
    Some(days * 86400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?)
}

fn ago(t: &str) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    match seconds(t).map(|s| now - s) {
        None => String::new(),
        Some(s) if s < 60 => "now".into(),
        Some(s) if s < 3600 => format!("{} min ago", s / 60),
        Some(s) if s < 86400 => format!("{} h ago", s / 3600),
        Some(s) => format!("{} d ago", s / 86400),
    }
}

fn avatar(ui: &Ui, r: Rect, name: &str, url: &str) {
    let f = picture_file(url);
    let uri = (!url.is_empty() && f.exists()).then(|| format!("file://{}", f.display()));
    paint_art(ui, ui.painter(), r, name, r.width() / 2.0, uri.as_deref());
}

impl Chat {
    pub fn start(ctx: &egui::Context) -> Self {
        let (tx, crx) = channel();
        let (etx, rx) = channel();
        let (open, cancel) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        if community::CHAT_ON && community::configured() {
            let (o, c, ctx) = (open.clone(), cancel.clone(), ctx.clone());
            std::thread::spawn(move || worker(crx, etx, o, c, ctx));
        }
        Chat {
            tx,
            rx,
            open,
            cancel,
            me: None,
            signing_in: false,
            messages: vec![],
            loaded: false,
            input: String::new(),
            sending: false,
            note: None,
            problem: None,
        }
    }

    /// `open`: the page is on screen. Nothing is downloaded while it isn't.
    pub fn poll(&mut self, ctx: &egui::Context, open: bool) {
        self.open.store(open, Ordering::Relaxed);
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Evt::Me(me) => {
                    self.signing_in = false;
                    if me.is_none() {
                        self.messages.clear();
                        self.loaded = false;
                    }
                    self.sending &= me.is_some();
                    self.me = me;
                }
                Evt::OpenBrowser(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
                Evt::Messages(full, list) => {
                    if full {
                        self.messages = list;
                    } else {
                        self.messages.extend(list);
                        let extra = self.messages.len().saturating_sub(SHOWN);
                        self.messages.drain(..extra);
                    }
                    self.loaded = true;
                }
                Evt::Sent(r) => {
                    self.sending = false;
                    match r {
                        Ok(()) => {
                            self.input.clear();
                            self.note = None;
                        }
                        Err(e) => self.note = Some(e),
                    }
                }
                Evt::Problem(p) => self.problem = p.filter(|p| !p.is_empty()),
            }
        }
    }
}

impl SpotApp {
    pub(crate) fn ui_chat(&mut self, ui: &mut Ui) {
        let admin = self.admin.clone();
        let c = &mut self.chat;
        egui::Frame::none().inner_margin(egui::Margin { left: 24.0, right: 24.0, top: 4.0, bottom: 14.0 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Live chat").font(bold(30.0)).color(theme::text()));
                if let Some(me) = &c.me {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Sign out").clicked() {
                            let _ = c.tx.send(Cmd::SignOut);
                        }
                        ui.label(RichText::new(&me.name).color(theme::subtle()));
                        let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                        avatar(ui, r, &me.name, &me.avatar);
                    });
                }
            });
            ui.add_space(8.0);

            if c.me.is_none() {
                egui::Frame::none().fill(theme::card()).rounding(12.0).inner_margin(24.0).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.label(RichText::new("Talk with other people using spot").font(bold(20.0)).color(theme::text()));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Sign in with Discord to join. Your Discord username and picture are shown next to your messages. \
                             Discord also gives the chat's owner your email, which is never shown in the chat. \
                             Links and slurs aren't allowed. Don't share private things like your address or passwords.",
                        )
                        .size(15.0)
                        .color(theme::subtle()),
                    );
                    ui.add_space(14.0);
                    if c.signing_in {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Finish signing in with your browser…").color(theme::subtle()));
                            if ui.button("Cancel").clicked() {
                                c.cancel.store(true, Ordering::Relaxed);
                            }
                        });
                    } else {
                        let b = egui::Button::new(RichText::new("Sign in with Discord").font(bold(15.0)).color(theme::on_accent()))
                            .fill(theme::accent())
                            .rounding(20.0)
                            .min_size(vec2(210.0, 40.0));
                        if ui.add(b).clicked() {
                            c.signing_in = true;
                            c.problem = None;
                            let _ = c.tx.send(Cmd::SignIn);
                        }
                    }
                });
                if let Some(p) = &c.problem {
                    ui.add_space(10.0);
                    ui.label(RichText::new(p).color(theme::subtle()));
                }
                return;
            }

            let list_h = (ui.available_height() - 72.0).max(80.0);
            egui::ScrollArea::vertical().id_salt("chat").max_height(list_h).min_scrolled_height(list_h).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                if !c.loaded {
                    ui.spinner();
                } else if c.messages.is_empty() {
                    ui.label(RichText::new("No messages yet. Say hi!").size(15.0).color(theme::subtle()));
                }
                for m in &c.messages {
                    message(ui, m, c.me.as_ref(), admin.as_deref(), &c.tx);
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut c.input)
                    .hint_text("Say something…")
                    .char_limit(MAX_LETTERS)
                    .font(FontId::proportional(15.0))
                    .margin(egui::Margin::symmetric(12.0, 9.0))
                    .desired_width(ui.available_width() - 108.0);
                let r = ui.add(edit);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ready = !c.sending && !c.input.trim().is_empty();
                let b = egui::Button::new(RichText::new("Send").font(bold(14.0)).color(theme::on_accent())).fill(theme::accent()).min_size(vec2(72.0, 36.0));
                if (ui.add_enabled(ready, b).clicked() || enter) && ready {
                    c.sending = true;
                    c.note = None;
                    let _ = c.tx.send(Cmd::Send(c.input.trim().to_string()));
                }
                if enter {
                    r.request_focus();
                }
            });
            if let Some(n) = c.note.as_ref().or(c.problem.as_ref()) {
                ui.label(RichText::new(n).size(13.0).color(theme::accent()));
            }
        });
    }
}

fn message(ui: &mut Ui, m: &Msg, me: Option<&Me>, admin: Option<&str>, tx: &Sender<Cmd>) {
    const PIC: f32 = 38.0;
    let mine = me.is_some_and(|me| me.id == m.user_id);
    let width = (ui.available_width() - PIC - 34.0).max(80.0);
    let words = ui.painter().layout(m.text.clone(), FontId::proportional(15.0), theme::text(), width);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), (words.size().y + 32.0).max(PIC + 12.0)), Sense::click());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter().clone();
    if resp.hovered() {
        p.rect_filled(rect, 6.0, theme::row_hover());
    }
    avatar(ui, Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(PIC, PIC)), &m.name, &m.avatar);
    let x = rect.left() + PIC + 18.0;
    let name = p.text(pos2(x, rect.top() + 14.0), Align2::LEFT_CENTER, &m.name, bold(14.0), if mine { theme::accent() } else { theme::text() });
    p.text(pos2(name.right() + 8.0, rect.top() + 14.0), Align2::LEFT_CENTER, ago(&m.created_at), FontId::proportional(12.0), theme::faint());
    p.galley(pos2(x, rect.top() + 25.0), words, theme::text());
    resp.context_menu(|ui| {
        if ui.button("Copy message").clicked() {
            ui.output_mut(|o| o.copied_text = m.text.clone());
            ui.close_menu();
        }
        let Some(key) = admin else { return };
        ui.separator();
        if ui.button("Delete message").clicked() {
            let _ = tx.send(Cmd::Delete(m.id, key.to_string()));
            ui.close_menu();
        }
        if !mine && ui.button(format!("Block {} and delete their messages", m.name)).clicked() {
            let _ = tx.send(Cmd::Block(m.user_id.clone(), m.name.clone(), key.to_string()));
            ui.close_menu();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        use sha2::Digest;
        // the example from the PKCE standard (RFC 7636)
        let c = base64_url(&sha2::Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        assert_eq!(c, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(seconds("1970-01-01T00:00:00+00:00"), Some(0));
        assert_eq!(seconds("2026-12-15T13:05:09.25+00:00"), Some(1797339909));
        assert_eq!(seconds("bad"), None);
        assert_eq!(url_part("http://127.0.0.1:1/"), "http%3A%2F%2F127.0.0.1%3A1%2F");
        let locked = secret::lock(b"made-up").unwrap();
        assert!(!locked.windows(7).any(|w| w == b"made-up"));
        assert_eq!(secret::unlock(&locked).unwrap(), b"made-up");
    }

    /// Needs the pretend server: signs in, sends and reads a message.
    #[test]
    #[ignore]
    fn against_pretend_server() {
        let quit = AtomicBool::new(false);
        let browser = |url: String| {
            std::thread::spawn(move || println!("browser shows: {}", agent().get(&url).call().unwrap().into_string().unwrap().contains("signed in")));
        };
        let Ok(s) = sign_in(browser, &quit) else { panic!("sign-in failed") };
        println!("signed in as {}", s.me.name);
        assert!(send(&s, "hello from the test").is_ok());
        assert!(matches!(send(&s, "refuse me"), Err(Fail::Refused(m)) if m == "Made-up refusal."));
        let all = fetch(&s, None).ok().unwrap();
        assert_eq!(all.last().unwrap().text, "hello from the test");
        assert!(fetch(&s, Some(all.last().unwrap().id)).ok().unwrap().is_empty());
        assert_eq!(load_login().as_deref(), Some(s.refresh.as_str()));
    }
}
