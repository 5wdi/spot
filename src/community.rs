//! Community songs, stored on Supabase (see supabase-setup.sql).
//!
//! Everyone's spot uses the public key: it can upload songs into the private
//! "pending" area and list/play approved songs. Approving, rejecting and
//! removing need the project's secret key, which only the owner pastes into
//! their own spot (saved in %APPDATA%\spot\admin.json, never in the exe).

use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Fill these in from the Supabase project (Project URL and publishable key).
/// Both are meant to be public.
pub const SERVER_URL: &str = "https://ytztdhtkyqevaorvgshj.supabase.co";
pub const PUBLIC_KEY: &str = "sb_publishable_h-COe64HSxSZNITzv3HpDw_1WglAJfR";

/// The Community songs page. Off until supabase-setup.sql has been run on the
/// project; the chat works without it.
pub const SONGS_ON: bool = false;

pub const MAX_BYTES: u64 = 25 * 1024 * 1024;
pub const EXTS: &[&str] = &["mp3", "m4a", "flac", "wav", "ogg"];

/// Whether the live chat is part of spot. Off for now; `true` brings it all back.
pub const CHAT_ON: bool = false;

pub fn configured() -> bool {
    !server().is_empty() && !public_key().is_empty()
}

/// A pretend server for tests. Only works together with SPOT_HOME, so the
/// real library and sign-in are never used with it.
fn test_server() -> Option<String> {
    std::env::var_os("SPOT_HOME")?;
    std::env::var("SPOT_TEST_SERVER").ok().filter(|s| s.starts_with("http://127.0.0.1:"))
}

pub fn server() -> String {
    test_server().unwrap_or_else(|| SERVER_URL.trim_end_matches('/').to_string())
}

pub fn public_key() -> String {
    if test_server().is_some() { "test".into() } else { PUBLIC_KEY.to_string() }
}

/// Owner only: deletes rows, for example "chat?id=eq.5".
pub fn admin_delete(rows: &str, admin: &str) -> Result<(), String> {
    with_key(agent().delete(&format!("{}/rest/v1/{}", base(), rows)), admin).call().map_err(err)?;
    Ok(())
}

/// Owner only: adds a row, or leaves it when it's already there.
pub fn admin_insert(table: &str, row: serde_json::Value, admin: &str) -> Result<(), String> {
    with_key(agent().post(&format!("{}/rest/v1/{}", base(), table)), admin)
        .set("Prefer", "resolution=ignore-duplicates,return=minimal")
        .send_json(row)
        .map_err(err)?;
    Ok(())
}

#[derive(Clone, Deserialize)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub file: String,
    pub status: String,
}

impl Song {
    pub fn pending(&self) -> bool {
        self.status != "approved"
    }
    fn bucket(&self) -> &'static str {
        if self.pending() {
            "pending"
        } else {
            "songs"
        }
    }
    /// Where this song is kept on this PC once downloaded.
    pub fn local_path(&self) -> PathBuf {
        crate::paths::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("spot")
            .join("community")
            .join(self.bucket())
            .join(&self.file)
    }
}

fn base() -> String {
    server()
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(120))
        .user_agent("spot-music-player")
        .build()
}

fn with_key(req: ureq::Request, key: &str) -> ureq::Request {
    let req = req.set("apikey", key);
    // old-style keys are JWTs and also go in Authorization; new sb_ keys must not
    if key.starts_with("eyJ") {
        req.set("Authorization", &format!("Bearer {}", key))
    } else {
        req
    }
}

fn err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| {
                    ["message", "msg", "error"]
                        .iter()
                        .find_map(|k| v.get(*k).and_then(|m| m.as_str()).map(str::to_string))
                })
                .unwrap_or(body);
            match code {
                401 | 403 => format!("not allowed ({})", msg),
                413 => "the file is too big (25 MB max)".into(),
                _ => format!("server error {}: {}", code, msg),
            }
        }
        ureq::Error::Transport(_) => "couldn't reach the server. Check your internet.".into(),
    }
}

fn mime(file: &str) -> &'static str {
    match file.rsplit('.').next().unwrap_or("") {
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

fn new_id() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{:02x}", x)).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Approved songs (anyone), or pending ones (owner's secret key only).
pub fn list(pending: bool, admin: Option<&str>) -> Result<Vec<Song>, String> {
    let status = if pending { "pending" } else { "approved" };
    let url = format!(
        "{}/rest/v1/songs?select=id,title,artist,file,status&status=eq.{}&order=created_at.desc",
        base(),
        status
    );
    let resp = with_key(agent().get(&url), admin.unwrap_or(&public_key())).call().map_err(err)?;
    resp.into_json::<Vec<Song>>().map_err(|e| e.to_string())
}

/// Sends a song for approval. It stays private until the owner accepts it.
pub fn upload(path: &Path, title: &str, artist: &str) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| EXTS.contains(&e.as_str()))
        .ok_or("only MP3, M4A, FLAC, WAV and OGG files can be uploaded")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("the file is too big (25 MB max)".into());
    }
    let id = new_id();
    let file = format!("{}.{}", id, ext);
    let url = format!("{}/storage/v1/object/pending/{}", base(), file);
    with_key(agent().post(&url), &public_key())
        .set("Content-Type", mime(&file))
        .send_bytes(&bytes)
        .map_err(err)?;
    with_key(agent().post(&format!("{}/rest/v1/songs", base())), &public_key())
        .set("Prefer", "return=minimal")
        .send_json(serde_json::json!({ "id": id, "title": title, "artist": artist, "file": file }))
        .map_err(err)?;
    Ok(())
}

fn get_bytes(req: ureq::Request) -> Result<Vec<u8>, String> {
    let resp = req.call().map_err(err)?;
    let mut buf = Vec::new();
    resp.into_reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Downloads a song to this PC (once) so it can be played.
pub fn fetch(song: &Song, admin: Option<&str>) -> Result<PathBuf, String> {
    let dest = song.local_path();
    if dest.exists() {
        return Ok(dest);
    }
    let bytes = if song.pending() {
        let key = admin.ok_or("only the owner can play songs waiting for approval")?;
        get_bytes(with_key(agent().get(&format!("{}/storage/v1/object/pending/{}", base(), song.file)), key))?
    } else {
        get_bytes(agent().get(&format!("{}/storage/v1/object/public/songs/{}", base(), song.file)))?
    };
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = dest.with_extension("part");
    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Owner only: makes a pending song public.
pub fn approve(song: &Song, admin: &str) -> Result<(), String> {
    let bytes = get_bytes(with_key(
        agent().get(&format!("{}/storage/v1/object/pending/{}", base(), song.file)),
        admin,
    ))?;
    with_key(agent().post(&format!("{}/storage/v1/object/songs/{}", base(), song.file)), admin)
        .set("Content-Type", mime(&song.file))
        .set("x-upsert", "true")
        .send_bytes(&bytes)
        .map_err(err)?;
    with_key(agent().request("PATCH", &format!("{}/rest/v1/songs?id=eq.{}", base(), song.id)), admin)
        .set("Prefer", "return=minimal")
        .send_json(serde_json::json!({ "status": "approved" }))
        .map_err(err)?;
    let _ = with_key(agent().delete(&format!("{}/storage/v1/object/pending/{}", base(), song.file)), admin).call();
    Ok(())
}

/// Owner only: deletes a song (pending or public) from the server.
pub fn remove(song: &Song, admin: &str) -> Result<(), String> {
    with_key(agent().delete(&format!("{}/rest/v1/songs?id=eq.{}", base(), song.id)), admin)
        .call()
        .map_err(err)?;
    let _ = with_key(
        agent().delete(&format!("{}/storage/v1/object/{}/{}", base(), song.bucket(), song.file)),
        admin,
    )
    .call();
    Ok(())
}

/// Checks a secret key really works before saving it.
pub fn check_admin(key: &str) -> Result<(), String> {
    // only the secret key can read who's blocked from the chat
    with_key(agent().get(&format!("{}/rest/v1/chat_blocked?select=user_id&limit=1", base())), key).call().map_err(err)?;
    Ok(())
}

fn admin_path() -> PathBuf {
    crate::paths::config_dir().unwrap_or_else(std::env::temp_dir).join("spot").join("admin.json")
}

pub fn load_admin() -> Option<String> {
    let s = std::fs::read_to_string(admin_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    v.get("key").and_then(|k| k.as_str()).map(str::to_string)
}

pub fn save_admin(key: &str) {
    let p = admin_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, serde_json::json!({ "key": key }).to_string());
}

pub fn forget_admin() {
    let _ = std::fs::remove_file(admin_path());
}
