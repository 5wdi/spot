//! spot's shared song list: the songs in songs.json on spot's website.
//!
//! Every copy of spot downloads that list, plus each song's official
//! 30-second preview and its cover, so the songs show up in everyone's
//! library. Full songs stay on the PC of whoever owns them: when a library
//! already has a song, its own file is used and the preview is skipped.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

pub const LIST_URL: &str = "https://5wdi.github.io/spot/songs.json";
const MAX_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// link to the song's official 30-second preview (M4A)
    pub preview: String,
    /// link to the cover image (JPEG or PNG)
    pub cover: String,
    /// page where the full song can be heard officially
    #[serde(default)]
    pub link: String,
}

pub fn dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("spot").join("shared")
}

fn stem(s: &Song) -> String {
    let raw = format!("{} - {}", s.artist, s.title);
    let clean: String = raw
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.()&'".contains(c) { c } else { '_' })
        .collect();
    clean.trim().trim_end_matches('.').chars().take(120).collect()
}

pub fn audio_path(s: &Song) -> PathBuf {
    dir().join(format!("{}.m4a", stem(s)))
}

pub fn cover_path(s: &Song) -> PathBuf {
    dir().join(format!("{}.jpg", stem(s)))
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") {
        return Err("only https links are allowed".into());
    }
    let resp = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .user_agent("spot-music-player")
        .build()
        .get(url)
        .call()
        .map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    resp.into_reader().take(MAX_BYTES).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

fn save(url: &str, dest: &PathBuf) -> bool {
    let Ok(bytes) = get(url) else { return false };
    if bytes.is_empty() {
        return false;
    }
    let part = dest.with_extension("part");
    std::fs::write(&part, &bytes).is_ok() && std::fs::rename(&part, dest).is_ok()
}

/// Gets the latest list (or the saved one when offline) and downloads any
/// songs that aren't on this PC yet. Returns the songs that are ready to play.
pub fn sync() -> Vec<Song> {
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    let saved = dir.join("songs.json");
    let list: Vec<Song> = match get(LIST_URL).ok().and_then(|b| serde_json::from_slice::<Vec<Song>>(&b).ok()) {
        Some(list) => {
            let _ = std::fs::write(&saved, serde_json::to_string_pretty(&list).unwrap_or_default());
            list
        }
        None => std::fs::read(&saved)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default(),
    };

    for s in &list {
        let audio = audio_path(s);
        if !audio.exists() {
            save(&s.preview, &audio);
        }
        let cover = cover_path(s);
        if !cover.exists() && !s.cover.is_empty() {
            save(&s.cover, &cover);
        }
    }

    // songs taken off the list disappear from everyone's spot too
    let keep: Vec<PathBuf> = list.iter().flat_map(|s| [audio_path(s), cover_path(s)]).collect();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
            if matches!(ext, "m4a" | "jpg" | "part") && !keep.contains(&p) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }

    list.into_iter().filter(|s| audio_path(s).exists()).collect()
}

/// Lowercase letters and digits only, without "(feat. …)" and the like.
fn norm(s: &str) -> String {
    let s = s.to_lowercase();
    let mut cut = s.len();
    for m in [" (", " [", " feat", " ft.", " - ", " & ", ", "] {
        if let Some(i) = s.find(m) {
            cut = cut.min(i);
        }
    }
    s[..cut].chars().filter(|c| c.is_alphanumeric()).collect()
}

/// True when a library song and a shared song are the same song.
pub fn same_song(title_a: &str, artist_a: &str, title_b: &str, artist_b: &str) -> bool {
    let (ta, tb) = (norm(title_a), norm(title_b));
    let (aa, ab) = (norm(artist_a), norm(artist_b));
    !ta.is_empty() && ta == tb && (aa.is_empty() || ab.is_empty() || aa.contains(&ab) || ab.contains(&aa))
}
