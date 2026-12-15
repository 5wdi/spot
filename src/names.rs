//! Works out the song from a file name like "Bound 2 - Kanye West.mp3" when
//! the file has no song info inside. The name gives a first guess; covers.rs
//! then checks it against a music catalog and saves the right title, artist
//! and album in spot's cache. Music files are never changed.

use crate::{covers_dir, shared, Track};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

/// Words people add to file names that aren't part of the song.
const NOISE: &[&str] = &[
    "lyrics", "lyric", "official", "audio", "video", "visualizer", "clean", "explicit", "explicit version",
    "clean version", "hd", "hq", "4k", "with", "music", "version",
];
/// Copies of a song that aren't the song, unless the file name says so too.
const COPIES: &[&str] = &[
    "karaoke", "instrumental", "tribute", "made famous", "made popular", "originally performed", "in the style of",
    "cover", "remix", "sped up", "slowed", "nightcore", "8d", "live", "acoustic",
];

/// Removes "(Lyrics)", "[Official Video]" and so on, but keeps "(feat. …)".
fn without_noise(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest[open..].starts_with('(') { ')' } else { ']' };
        let Some(len) = rest[open..].find(close) else { break };
        let inside = rest[open + 1..open + len].to_lowercase();
        out.push_str(&rest[..open]);
        if !inside.split_whitespace().all(|w| NOISE.contains(&w)) {
            out.push_str(&rest[open..=open + len]);
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "01 - Song" and "3. Song" start with a track number; "9" and "99 Problems" don't.
fn without_number(s: &str) -> &str {
    let digits = s.chars().take_while(char::is_ascii_digit).count();
    let rest = &s[digits..];
    let numbered = (1..=3).contains(&digits) && (rest.starts_with(". ") || (s.starts_with('0') && rest.starts_with([' ', '-', '.'])));
    if numbered {
        rest.trim_start_matches([' ', '-', '.'])
    } else {
        s
    }
}

/// The parts of a name between dashes.
pub fn parts(name: &str) -> Vec<String> {
    let name = name.replace('_', " ").replace([
        '\u{2013}', // en dash
        '\u{2014}', // em dash
    ], "-");
    without_number(name.trim())
        .split(" - ")
        .map(without_noise)
        .filter(|p| !p.is_empty())
        .collect()
}

/// Fills in a first guess, "Title - Artist", for a song with no info inside.
pub fn guess(t: &mut Track) {
    t.guessed = Some(t.title.clone());
    let p = parts(&t.title);
    if let Some(title) = p.first() {
        t.title = title.clone();
    }
    if let Some(artist) = p.get(1) {
        t.artist = artist.clone();
    }
}

/// A song from a music catalog.
#[derive(Clone, Default, Debug)]
pub struct Match {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: String,
    pub duration: f32,
}

fn copies_in(s: &str) -> usize {
    let s = s.to_lowercase();
    COPIES.iter().filter(|w| s.contains(*w)).count()
}

/// The catalog song this file name means. Tries the parts as title and artist
/// in either order, and lets the song's length settle which version it is.
pub fn pick<'a>(hits: &'a [Match], name: &str, duration: f32) -> Option<&'a Match> {
    let p = parts(name);
    let close = |h: &Match| duration > 0.0 && (h.duration - duration).abs() <= 4.0;
    hits.iter()
        .filter(|h| !h.artist.is_empty())
        .enumerate()
        .filter_map(|(i, h)| {
            let mut best = None;
            for (a, title) in p.iter().enumerate() {
                for (b, artist) in p.iter().enumerate() {
                    if a != b && shared::same_song(title, artist, &h.title, &h.artist) {
                        let exact = shared::norm(artist) == shared::norm(&h.artist);
                        best = best.max(Some((exact, a < b)));
                    }
                }
            }
            let (exact, order) = best?;
            let copies = copies_in(&format!("{} {} {}", h.title, h.artist, h.album));
            let plain = copies <= copies_in(name);
            Some(((plain, exact, close(h), order, -(i as i64)), h))
        })
        .max_by_key(|(k, _)| *k)
        .map(|(_, h)| h)
}

/// When the name doesn't give a known artist: the same title and the same length.
pub fn pick_by_length<'a>(hits: &'a [Match], title: &str, duration: f32) -> Option<&'a Match> {
    hits.iter().find(|h| {
        duration > 0.0
            && !h.artist.is_empty()
            && (h.duration - duration).abs() <= 2.0
            && shared::norm(&h.title) == shared::norm(title)
            && !shared::norm(title).is_empty()
            && copies_in(&format!("{} {}", h.title, h.artist)) <= copies_in(title)
    })
}

// ---------------------------------------------------------------- saved

#[derive(Serialize, Deserialize)]
struct Saved {
    title: String,
    artist: String,
    album: String,
}

fn file(name: &str, duration: f32) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (name.to_lowercase(), duration.round() as u32).hash(&mut h);
    covers_dir().join(format!("info-{:016x}.json", h.finish()))
}

/// Uses the song info found earlier. The song is then no longer a guess.
pub fn apply_saved(t: &mut Track) {
    let Some(name) = &t.guessed else { return };
    let saved = std::fs::read(file(name, t.duration)).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok());
    if let Some(s) = saved {
        t.title = s.title;
        t.artist = s.artist;
        t.album = s.album;
        t.guessed = None;
    }
}

/// Keeps what was found and puts it on the song.
pub fn save(t: &mut Track, m: &Match) {
    let Some(name) = t.guessed.take() else { return };
    t.title = m.title.clone();
    t.artist = m.artist.clone();
    if !m.album.is_empty() {
        t.album = m.album.clone();
    }
    let s = Saved { title: t.title.clone(), artist: t.artist.clone(), album: t.album.clone() };
    let _ = std::fs::create_dir_all(covers_dir());
    if let Ok(json) = serde_json::to_vec(&s) {
        let _ = std::fs::write(file(&name, t.duration), json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(title: &str, artist: &str, duration: f32) -> Match {
        Match { title: title.into(), artist: artist.into(), duration, ..Default::default() }
    }

    #[test]
    fn splits_names() {
        assert_eq!(parts("Bound 2 - Kanye West"), ["Bound 2", "Kanye West"]);
        assert_eq!(parts("OutKast - Hey Ya! (Lyrics) - 7clouds"), ["OutKast", "Hey Ya!", "7clouds"]);
        assert_eq!(parts("9 (Clean) - Drake - Anthony Lee 69"), ["9", "Drake", "Anthony Lee 69"]);
        assert_eq!(parts("Song (feat. Someone) [Official Video]"), ["Song (feat. Someone)"]);
        assert_eq!(parts("01 - Song - Artist"), ["Song", "Artist"]);
        assert_eq!(parts("3. Song"), ["Song"]);
        assert_eq!(parts("99 Problems"), ["99 Problems"]);
        assert_eq!(parts("Broken (name"), ["Broken (name"]);
    }

    #[test]
    fn picks_the_real_song() {
        let hits = [
            m("Song (Karaoke Version)", "Artist karaoke's band", 200.0),
            m("Song (Remix)", "Artist", 200.0),
            m("Song", "Artist", 260.0),
            m("Song", "Artist", 201.0),
        ];
        let h = pick(&hits, "Song - Artist", 200.0).unwrap();
        assert_eq!((h.title.as_str(), h.duration), ("Song", 201.0));
        // artist first, and an uploader's name at the end
        let h = pick(&hits, "Artist - Song (Lyrics) - uploader", 200.0).unwrap();
        assert_eq!(h.title, "Song");
        assert!(pick(&hits, "Song - Nobody", 200.0).is_none());
        assert_eq!(pick_by_length(&hits, "Song", 259.0).unwrap().duration, 260.0);
        assert!(pick_by_length(&hits, "Song", 100.0).is_none());
    }
}
