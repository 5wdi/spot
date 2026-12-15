//! Shows "Listening to spot" with the song on your Discord profile
//! (Discord Rich Presence). Talks to the Discord app on this PC only.

use discord_rich_presence::activity::{Activity, ActivityType, Assets, Timestamps};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Name of the picture uploaded in the Discord app's "Rich Presence > Art Assets".
pub const LOGO_KEY: &str = "spot";

#[derive(Clone, PartialEq, Debug)]
pub struct Now {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// seconds into the song
    pub pos: f32,
    pub duration: f32,
    pub paused: bool,
}

enum Msg {
    Set { app_id: String, now: Option<Now> },
}

pub struct Presence {
    tx: Sender<Msg>,
    /// what Discord was last told, and when
    last: Option<(String, Option<Now>, Instant)>,
}
fn clip(s: &str) -> String {
    // Discord wants 2..128 characters
    let mut s: String = s.chars().take(120).collect();
    while s.chars().count() < 2 {
        s.push(' ');
    }
    s
}

fn send(client: &mut DiscordIpcClient, now: &Option<Now>) -> bool {
    let Some(n) = now else {
        return client.clear_activity().is_ok();
    };
    let by = if n.artist.trim().is_empty() { "Unknown artist".to_string() } else { format!("by {}", n.artist) };
    let state = if n.paused { format!("{} (paused)", by) } else { by };
    let mut assets = Assets::new().large_image(LOGO_KEY).large_text(clip(if n.album.is_empty() { "spot" } else { &n.album }));
    if n.paused {
        assets = assets.small_text("Paused");
    }
    let mut a = Activity::new()
        .activity_type(ActivityType::Listening)
        .details(clip(&n.title))
        .state(clip(&state))
        .assets(assets);
    if !n.paused && n.duration > 1.0 {
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
        let start = now_ms - (n.pos * 1000.0) as i64;
        a = a.timestamps(Timestamps::new().start(start).end(start + (n.duration * 1000.0) as i64));
    }
    client.set_activity(a).is_ok()
}

impl Presence {
    pub fn start() -> Self {
        let (tx, rx) = channel::<Msg>();
        std::thread::spawn(move || {
            let mut client: Option<(String, DiscordIpcClient)> = None;
            let mut want: Option<(String, Option<Now>)> = None;
            let mut sent = true;
            loop {
                match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(Msg::Set { app_id, now }) => {
                        want = Some((app_id, now));
                        sent = false;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if sent {
                    continue;
                }
                let Some((id, now)) = &want else { continue };
                // switched off, or a different app id: drop the old connection
                if client.as_ref().map(|c| &c.0 != id).unwrap_or(false) || id.is_empty() {
                    if let Some((_, mut c)) = client.take() {
                        let _ = c.clear_activity();
                        let _ = c.close();
                    }
                }
                if id.is_empty() {
                    sent = true;
                    continue;
                }
                if client.is_none() {
                    let mut c = DiscordIpcClient::new(id);
                    if c.connect().is_ok() {
                        client = Some((id.clone(), c));
                    } else {
                        continue; // Discord isn't open; try again later
                    }
                }
                if let Some((_, c)) = client.as_mut() {
                    if send(c, now) {
                        sent = true;
                    } else {
                        client = None; // Discord closed; reconnect next time
                    }
                }
            }
        });
        Presence { tx, last: None }
    }

    /// Call every frame; only sends to Discord when something really changed.
    pub fn update(&mut self, app_id: &str, now: Option<Now>) {
        let changed = match &self.last {
            None => true,
            Some((id, old, at)) => {
                id != app_id
                    || match (old, &now) {
                        (Some(a), Some(b)) => {
                            // where the song should be if nobody touched it
                            let expect = if a.paused { a.pos } else { a.pos + at.elapsed().as_secs_f32() };
                            a.title != b.title || a.artist != b.artist || a.paused != b.paused || (b.pos - expect).abs() > 3.0
                        }
                        (None, None) => false,
                        _ => true,
                    }
            }
        };
        if changed {
            self.last = Some((app_id.to_string(), now.clone(), Instant::now()));
            let _ = self.tx.send(Msg::Set { app_id: app_id.to_string(), now });
        }
    }
}