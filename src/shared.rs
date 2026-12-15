//! Telling whether two songs are the same, and cleaning up after older
//! versions of spot, which added 30-second clips to everyone's library.

use std::path::PathBuf;

/// Where older versions kept the clips.
pub fn old_clips_dir() -> PathBuf {
    crate::paths::data_local_dir().unwrap_or_else(std::env::temp_dir).join("spot").join("shared")
}

/// Deletes the clips. Only touches files those versions made.
pub fn remove_old_clips() {
    let dir = old_clips_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for p in entries.flatten().map(|e| e.path()) {
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
        if matches!(ext, "m4a" | "jpg" | "part") || p.ends_with("songs.json") {
            let _ = std::fs::remove_file(&p);
        }
    }
    let _ = std::fs::remove_dir(&dir); // only works once it's empty
}

/// Lowercase letters and digits only, without "(feat. …)" and the like.
pub fn norm(s: &str) -> String {
    let s = s.to_lowercase();
    let mut cut = s.len();
    for m in [" (", " [", " feat", " ft.", " - ", " & ", ", "] {
        if let Some(i) = s.find(m) {
            cut = cut.min(i);
        }
    }
    s[..cut].chars().filter(|c| c.is_alphanumeric()).collect()
}

/// True when two songs are the same song, ignoring case and extras.
pub fn same_song(title_a: &str, artist_a: &str, title_b: &str, artist_b: &str) -> bool {
    let (ta, tb) = (norm(title_a), norm(title_b));
    let (aa, ab) = (norm(artist_a), norm(artist_b));
    !ta.is_empty() && ta == tb && (aa.is_empty() || ab.is_empty() || aa.contains(&ab) || ab.contains(&aa))
}
