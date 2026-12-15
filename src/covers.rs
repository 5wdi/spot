//! Finds covers, lyrics and missing song names as soon as spot sees a song.
//!
//! Looks songs up on Deezer's public search, then Apple's, and keeps a small
//! copy of the cover in spot's cache on this PC. Music files are never
//! changed. Only the title and artist (or the file name) are sent.

use crate::names::{self, Match};
use crate::{covers_dir, save_thumb, shared, Track};
use serde::Deserialize;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};

const API: &str = "https://itunes.apple.com";
/// Apple allows roughly 20 searches a minute.
const GAP: Duration = Duration::from_millis(3200);
static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
const RETRY_MISSING: Duration = Duration::from_secs(14 * 24 * 3600);

/// The song with what was found filled in.
pub type Found = Track;

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    results: Vec<Hit>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Hit {
    track_name: String,
    artist_name: String,
    collection_name: String,
    artist_id: u64,
    artwork_url100: String,
    track_time_millis: f32,
}

impl From<Hit> for Match {
    fn from(h: Hit) -> Match {
        Match {
            title: h.track_name,
            artist: h.artist_name,
            album: h.collection_name,
            art: h.artwork_url100.replace("100x100bb", "400x400bb"),
            duration: h.track_time_millis / 1000.0,
        }
    }
}

/// Deezer's answer to a search.
#[derive(Default, Deserialize)]
#[serde(default)]
struct DeezerReply {
    data: Vec<DeezerHit>,
    error: Option<serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DeezerHit {
    title: String,
    duration: f32,
    artist: DeezerArtist,
    album: DeezerAlbum,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DeezerArtist {
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DeezerAlbum {
    title: String,
    cover_big: Option<String>,
}

fn deezer(words: &str) -> Result<Vec<Match>, String> {
    std::thread::sleep(Duration::from_millis(150)); // it allows 50 searches every 5 seconds
    let text = agent()
        .get("https://api.deezer.com/search")
        .query("limit", "25")
        .query("q", words)
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let reply: DeezerReply = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if let Some(e) = reply.error {
        return Err(e.to_string());
    }
    let to_match = |h: DeezerHit| Match {
        title: h.title,
        artist: h.artist.name,
        album: h.album.title,
        art: h.album.cover_big.unwrap_or_default(),
        duration: h.duration,
    };
    Ok(reply.data.into_iter().map(to_match).collect())
}

/// Works out which song a file name means.
fn identify(name: &str, duration: f32) -> Result<Option<Match>, String> {
    let p = names::parts(name);
    for pair in p.windows(2).take(2) {
        let words = format!("{} {}", pair[0], pair[1]);
        if let Some(m) = names::pick(&deezer(&words)?, name, duration) {
            return Ok(Some(m.clone()));
        }
    }
    if p.len() > 1 {
        let words = format!("{} {}", p[0], p[1]);
        let hits: Vec<Match> = search("/search", &[("entity", "song"), ("limit", "25"), ("term", &words)])?.into_iter().map(Match::from).collect();
        if let Some(m) = names::pick(&hits, name, duration) {
            return Ok(Some(m.clone()));
        }
    }
    // no known artist in the name: same title and same length
    for title in p.iter().take(2) {
        if let Some(m) = names::pick_by_length(&deezer(title)?, title, duration) {
            return Ok(Some(m.clone()));
        }
    }
    Ok(None)
}

pub fn known_artist(t: &Track) -> bool {
    !t.artist.trim().is_empty() && t.artist != "Unknown artist"
}

/// Each song gets its own cover file.
fn file(t: &Track) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (t.artist.to_lowercase(), t.title.to_lowercase(), t.album.to_lowercase()).hash(&mut h);
    covers_dir().join(format!("song-{:016x}.jpg", h.finish()))
}

/// The cover found for this song earlier, if there is one.
pub fn cached(t: &Track) -> Option<String> {
    let f = file(t);
    f.exists().then(|| format!("file://{}", f.display()))
}

fn looked_recently(t: &Track) -> bool {
    std::fs::metadata(file(t).with_extension("none"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .map(|age| age < RETRY_MISSING)
        .unwrap_or(false)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .user_agent("spot-music-player")
        .build()
}

fn search(path: &str, params: &[(&str, &str)]) -> Result<Vec<Hit>, String> {
    {
        // wait only if the last search was just now
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = *last {
            std::thread::sleep(GAP.saturating_sub(at.elapsed()));
        }
        *last = Some(Instant::now());
    }
    let mut req = agent().get(&format!("{}{}", API, path));
    for (k, v) in params {
        req = req.query(k, v);
    }
    let text = req.call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    serde_json::from_str::<Reply>(&text).map(|r| r.results).map_err(|e| e.to_string())
}

/// The matching song's artwork, preferring the same version and album.
fn best<'a>(hits: &'a [Hit], t: &Track) -> Option<&'a Hit> {
    let album = t.album.to_lowercase();
    hits.iter()
        .filter(|h| !h.artwork_url100.is_empty() && !h.artist_name.is_empty())
        .filter(|h| shared::same_song(&h.track_name, &h.artist_name, &t.title, &t.artist))
        .enumerate()
        .max_by_key(|(i, h)| {
            let same_title = h.track_name.eq_ignore_ascii_case(&t.title) as i64;
            let found = h.collection_name.to_lowercase();
            let same_album = (!album.is_empty() && (found.starts_with(&album) || album.starts_with(&found))) as i64;
            (same_album * 2 + same_title, -(*i as i64))
        })
        .map(|(_, h)| h)
}

/// The song title without "(feat. …)", "- Remaster" and so on.
pub fn short_title(t: &str) -> &str {
    let cut = [" (", " [", " - "].iter().filter_map(|m| t.find(m)).filter(|i| *i > 0).min();
    &t[..cut.unwrap_or(t.len())]
}

fn lookup(t: &Track) -> Result<Option<String>, String> {
    let artist = t.artist.split([';', '/']).next().unwrap_or("").trim();
    let term = format!("{} {}", artist, short_title(&t.title));
    let name = format!("{} - {}", t.title, artist);
    if let Some(m) = names::pick(&deezer(&term)?, &name, t.duration).filter(|m| !m.art.is_empty()) {
        return Ok(Some(m.art.clone()));
    }
    let hits = search("/search", &[("entity", "song"), ("limit", "25"), ("term", &term)])?;
    if let Some(h) = best(&hits, t) {
        return Ok(Some(h.artwork_url100.clone()));
    }
    // the search misses some songs, so also go through the artist's own
    let who = search("/search", &[("entity", "musicArtist"), ("limit", "5"), ("term", artist)])?;
    let Some(id) = who.iter().find(|h| h.artist_name.eq_ignore_ascii_case(artist)).map(|h| h.artist_id) else {
        return Ok(None);
    };
    let hits = search("/lookup", &[("entity", "song"), ("limit", "200"), ("id", &id.to_string())])?;
    Ok(best(&hits, t).map(|h| h.artwork_url100.clone()))
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let url = url.replace("100x100bb", "400x400bb");
    if !url.starts_with("https://") {
        return Err("only https links are allowed".into());
    }
    let resp = agent().get(&url).call().map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    resp.into_reader().take(5 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Puts a cover on the song, from the cache or by downloading it.
fn add_cover(t: &mut Track, art: Option<&str>) -> Result<(), String> {
    if let Some(uri) = cached(t) {
        t.cover = Some(uri);
        return Ok(());
    }
    let url = match art.filter(|a| !a.is_empty()) {
        Some(a) => Some(a.to_string()),
        None => lookup(t)?,
    };
    if let Some(url) = url {
        if save_thumb(&download(&url)?, &file(t)) {
            t.cover = cached(t);
        }
    }
    Ok(())
}

/// What the file name means, then the cover. True when something was found.
fn complete(t: &mut Track) -> Result<bool, String> {
    if let Some(name) = t.guessed.clone() {
        names::apply_saved(t); // the same song can be in the library twice
        if t.guessed.is_some() {
            let Some(m) = identify(&name, t.duration)? else { return Ok(false) };
            names::save(t, &m);
            t.cover = None; // not the folder's picture but the song's own
            // the name is worth showing even if its cover can't be downloaded
            let _ = add_cover(t, Some(&m.art));
            return Ok(true);
        }
    }
    add_cover(t, None)?;
    Ok(t.cover.is_some())
}

/// Goes through the library: first names and covers, then lyrics, so they're
/// there when the song is played. Sends each song as it's ready. Stops when
/// the library is scanned again (nobody is listening) or there's no internet.
pub fn find_missing(mut tracks: Vec<Track>, tx: Sender<Found>, refresh: impl Fn()) {
    let mut errors = 0;
    for t in &mut tracks {
        let needs = t.guessed.is_some() || (t.cover.is_none() && known_artist(t));
        if !needs || looked_recently(t) {
            continue;
        }
        match complete(t) {
            Ok(found) => {
                errors = 0;
                if !found {
                    let _ = std::fs::create_dir_all(covers_dir());
                    let _ = std::fs::write(file(t).with_extension("none"), b"");
                }
                if tx.send(t.clone()).is_err() {
                    return;
                }
                refresh();
            }
            Err(_) => {
                errors += 1;
                if errors >= 3 {
                    return; // offline or asked too often: try again next time spot opens
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    }
    errors = 0;
    for t in &tracks {
        match crate::lyrics::get_ready(t) {
            Ok(asked) => {
                errors = 0;
                if asked {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
            Err(_) => errors += 1,
        }
        // an unsent copy of the song tells whether anyone is still listening
        if errors >= 3 || tx.send(t.clone()).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with SPOT_TEST_DIR set to a music folder:
    /// cargo test --release covers -- --ignored --nocapture
    #[test]
    #[ignore]
    fn covers_for_folder() {
        let dir = std::env::var("SPOT_TEST_DIR").expect("SPOT_TEST_DIR");
        let mut tracks: Vec<Track> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "mp3"))
            .map(|p| crate::read_track(&p))
            .collect();
        println!("{} songs, {} have a cover already", tracks.len(), tracks.iter().filter(|t| t.cover.is_some()).count());
        // pretend the first few have no cover, to try the online search
        let forget = std::env::var("SPOT_TEST_FORGET").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
        for t in tracks.iter_mut().take(forget) {
            t.cover = None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        find_missing(tracks.clone(), tx, || ());
        for f in rx {
            if let Some(t) = tracks.iter_mut().find(|t| t.path == f.path) {
                *t = f;
            }
        }
        for t in &tracks {
            let file = t.path.file_stem().unwrap_or_default().to_string_lossy();
            println!("{file}\n   -> {} | {} | {} | cover {} | lyrics {}", t.title, t.artist, t.album, t.cover.is_some(), crate::lyrics::describe(t));
        }
        println!("without a cover: {}", tracks.iter().filter(|t| t.cover.is_none()).count());
    }
}
