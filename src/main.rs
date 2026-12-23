#![windows_subsystem = "windows"]

mod cover;
mod discord;
mod spotify;
mod tray;

use cover::Covers;
use discord::Discord;
use serde_json::{Value, json};
use spotify::Track;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const POLL: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(10);
/// Discord allows 5 updates per 20 seconds.
const MIN_SEND_GAP: Duration = Duration::from_secs(5);

/// First line of the tray menu.
static STATUS: Mutex<String> = Mutex::new(String::new());

fn set_status(text: impl Into<String>) {
    *STATUS.lock().unwrap() = text.into();
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Clone)]
struct Presence {
    title: String,
    show: String,
    cover: Option<String>,
    start_ms: i64,
    length_ms: i64,
}

impl Presence {
    fn new(t: &Track, cover: Option<String>, now_ms: i64) -> Self {
        Presence {
            title: t.title.clone(),
            show: t.album.clone(),
            cover,
            start_ms: now_ms - (t.position * 1000.0) as i64,
            length_ms: (t.duration * 1000.0) as i64,
        }
    }

    /// Discord advances the time bar itself, so only a new episode, a new cover or a seek counts as a change.
    fn same_as(&self, other: &Presence) -> bool {
        self.title == other.title
            && self.show == other.show
            && self.cover == other.cover
            && (self.start_ms - other.start_ms).abs() < 4000
    }

    fn activity(&self, user_id: &str) -> Value {
        let mut activity = json!({
            "name": "Spotify",
            "type": 2,                // Listening
            "status_display_type": 1, // show `state` in the member list
            "details": fit(&self.title),
            "state": fit(&self.show),
            "timestamps": { "start": self.start_ms },
            // Discord draws the Spotify icon next to the name only for party IDs of this form.
            "party": { "id": format!("spotify:{user_id}") },
        });
        if self.length_ms > 0 {
            activity["timestamps"]["end"] = json!(self.start_ms + self.length_ms);
        }
        if let Some(url) = &self.cover {
            activity["assets"] = json!({ "large_image": url });
        }
        activity
    }
}

/// Discord rejects text shorter than 2 or longer than 128 UTF-16 units.
fn fit(s: &str) -> String {
    match s.encode_utf16().count() {
        0 | 1 => format!("{s} \u{200b}"),
        2..=128 => s.to_string(),
        _ => {
            let mut used = 0;
            let head: String = s
                .chars()
                .take_while(|c| {
                    used += c.len_utf16();
                    used < 128
                })
                .collect();
            head + "…"
        }
    }
}

#[derive(Default)]
struct Worker {
    covers: Covers,
    discord: Option<Discord>,
    shown: Option<Presence>,
    last_send: Option<Instant>,
    retry_at: Option<Instant>,
}

impl Worker {
    fn run(mut self, stop: Receiver<()>) {
        loop {
            if let Err(e) = self.step() {
                self.disconnect();
                self.retry_at = Some(Instant::now() + RETRY);
                set_status(e);
            }
            if stop.recv_timeout(POLL) != Err(RecvTimeoutError::Timeout) {
                break;
            }
        }
        self.clear();
    }

    fn step(&mut self) -> Result<(), String> {
        let Some(track) = spotify::read()
            .map_err(|e| e.message())?
            .filter(|t| t.playing)
        else {
            self.clear();
            set_status("Nothing playing");
            return Ok(());
        };
        if !track.is_podcast() {
            self.clear();
            set_status("Music, shown by Discord itself");
            return Ok(());
        }

        if self.discord.as_ref().is_some_and(|d| !d.alive()) {
            self.disconnect();
        }
        let presence = Presence::new(&track, self.covers.find(&track), now_ms());
        if self.discord.is_some() {
            set_status(format!("Podcast: {}", presence.show));
        }
        if self.shown.as_ref().is_some_and(|s| presence.same_as(s))
            || self.last_send.is_some_and(|t| t.elapsed() < MIN_SEND_GAP)
            || (self.discord.is_none() && self.retry_at.is_some_and(|t| Instant::now() < t))
        {
            return Ok(());
        }

        let discord = match &mut self.discord {
            Some(d) => d,
            none => none.insert(Discord::connect()?),
        };
        self.last_send = Some(Instant::now());
        discord.set_activity(presence.activity(&discord.user_id))?;
        set_status(format!("Podcast: {}", presence.show));
        self.shown = Some(presence);
        Ok(())
    }

    fn clear(&mut self) {
        if let Some(d) = &mut self.discord {
            let _ = d.set_activity(Value::Null); // disconnecting clears it anyway
        }
        self.disconnect();
    }

    fn disconnect(&mut self) {
        self.discord = None;
        self.shown = None;
    }
}

fn main() {
    tray::run(|stop| Worker::default().run(stop));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, album: &str, number: i32) -> Track {
        Track {
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            number,
            playing: true,
            position: 0.0,
            duration: 3600.0,
        }
    }

    #[test]
    fn tells_podcasts_from_music() {
        assert!(track("Episode 1", "", "Some Show", 0).is_podcast());
        assert!(!track("Song", "Artist", "Album", 3).is_podcast());
        assert!(!track("Local file", "Artist", "Album", 0).is_podcast());
        assert!(!track("Untagged file", "", "", 0).is_podcast());
        assert!(!track("", "", "", 0).is_podcast());
    }

    #[test]
    fn text_fits_discord_limits() {
        assert_eq!(fit("Episode"), "Episode");
        assert!(fit("A").encode_utf16().count() >= 2);
        assert_eq!(fit(&"x".repeat(300)).encode_utf16().count(), 128);
        assert!(fit(&"🎙".repeat(300)).encode_utf16().count() <= 128);
    }

    #[test]
    fn resends_only_after_a_seek() {
        let mut t = track("Episode 1", "", "Some Show", 0);
        t.position = 600.0;
        let sent = Presence::new(&t, None, 1_000_000);
        t.position = 602.0;
        assert!(Presence::new(&t, None, 1_002_000).same_as(&sent));
        t.position = 900.0;
        assert!(!Presence::new(&t, None, 1_004_000).same_as(&sent));
    }

    #[test]
    fn time_bar_spans_the_episode() {
        let times = &Presence::new(&track("Episode 1", "", "Some Show", 0), None, 1_000_000)
            .activity("1")["timestamps"];
        assert_eq!(
            times["end"].as_i64().unwrap() - times["start"].as_i64().unwrap(),
            3_600_000
        );
    }

    /// Needs Spotify and Discord running: cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live() {
        let track = spotify::read().unwrap().expect("Spotify is not playing");
        println!("{track:?}\npodcast: {}", track.is_podcast());
        let mut discord = Discord::connect().unwrap();
        if track.is_podcast() {
            let cover = Covers::default().find(&track);
            println!(
                "{:#}",
                discord
                    .set_activity(Presence::new(&track, cover, now_ms()).activity(&discord.user_id))
                    .unwrap()
            );
        }
    }
}
