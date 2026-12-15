//! Finds the right cover for songs that don't have one in the file.
//!
//! Looks the song up by artist and title on Apple's public iTunes search and
//! keeps a small copy of its cover in spot's cache on this PC. Music files are
//! never changed. Only the artist and title are sent.

use crate::{covers_dir, save_thumb, shared, Track};
use serde::Deserialize;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime};

const API: &str = "https://itunes.apple.com";
/// Apple allows roughly 20 searches a minute.
const GAP: Duration = Duration::from_millis(3200);
const RETRY_MISSING: Duration = Duration::from_secs(14 * 24 * 3600);

pub type Found = (PathBuf, Option<String>);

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
    std::thread::sleep(GAP);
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

/// Finds covers one at a time and sends each as it's ready. Stops when the
/// library is scanned again (nobody is listening) or the search can't be reached.
pub fn find_missing(tracks: Vec<Track>, tx: Sender<Found>, refresh: impl Fn()) {
    let mut errors = 0;
    for t in tracks {
        if t.cover.is_some() || !known_artist(&t) || looked_recently(&t) {
            continue;
        }
        // the same song can be in the library twice
        let mut uri = cached(&t);
        if uri.is_none() {
            let got = lookup(&t).and_then(|u| u.map(|u| download(&u)).transpose());
            match got {
                Ok(Some(bytes)) => {
                    errors = 0;
                    if save_thumb(&bytes, &file(&t)) {
                        uri = cached(&t);
                    }
                }
                Ok(None) => {
                    errors = 0;
                    let _ = std::fs::create_dir_all(covers_dir());
                    let _ = std::fs::write(file(&t).with_extension("none"), b"");
                }
                Err(_) => {
                    errors += 1;
                    if errors >= 3 {
                        return; // offline or asked too often: try again next time spot opens
                    }
                    std::thread::sleep(Duration::from_secs(20));
                }
            }
        }
        if tx.send((t.path, uri)).is_err() {
            return;
        }
        refresh();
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
        for (path, uri) in rx {
            if let Some(t) = tracks.iter_mut().find(|t| t.path == path) {
                t.cover = uri;
            }
        }
        for t in &tracks {
            println!("{} | {} | {} | {}", t.title, t.artist, t.album, t.cover.as_deref().unwrap_or("NONE"));
        }
        println!("without a cover: {}", tracks.iter().filter(|t| t.cover.is_none()).count());
    }
}
