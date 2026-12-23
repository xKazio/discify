//! Finds the image of the current episode.
//!
//! The media controls don't expose the episode ID, but Spotify keeps recently played IDs in small
//! files on disk. Its public oEmbed endpoint turns an ID into a title and an image, no login needed.

use crate::spotify::Track;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

const MAX_TRIES: u32 = 8;

#[derive(Default)]
pub struct Covers {
    /// Episode ID -> (normalized title, image URL)
    episodes: HashMap<String, (String, String)>,
    /// Title and show the fields below belong to.
    current: (String, String),
    found: Option<String>,
    tries: u32,
    next_try: Option<Instant>,
}

impl Covers {
    pub fn find(&mut self, t: &Track) -> Option<String> {
        if self.current.0 != t.title || self.current.1 != t.album {
            self.current = (t.title.clone(), t.album.clone());
            (self.found, self.tries, self.next_try) = (None, 0, None);
        }
        // Spotify may write the files a moment after playback starts, so retry with growing gaps.
        if self.found.is_none()
            && self.tries < MAX_TRIES
            && self.next_try.is_none_or(|at| Instant::now() >= at)
        {
            self.tries += 1;
            self.next_try = Some(Instant::now() + Duration::from_secs(2 * self.tries as u64));
            self.found = recent_episodes()
                .iter()
                .find_map(|id| self.image_if_title_matches(id, &t.title));
        }
        self.found.clone()
    }

    fn image_if_title_matches(&mut self, id: &str, title: &str) -> Option<String> {
        if !self.episodes.contains_key(id) {
            let path = format!("/oembed?url=https%3A%2F%2Fopen.spotify.com%2Fepisode%2F{id}");
            let json: Value =
                serde_json::from_slice(&https_get("open.spotify.com", &path).ok()?).ok()?;
            let url = json["thumbnail_url"]
                .as_str()
                .filter(|u| u.starts_with("https://") && u.len() <= 256)?;
            if self.episodes.len() >= 100 {
                self.episodes.clear();
            }
            self.episodes.insert(
                id.to_string(),
                (normalize(json["title"].as_str()?), url.to_string()),
            );
        }
        let (known, url) = &self.episodes[id];
        (*known == normalize(title)).then(|| url.clone())
    }
}

fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn recent_episodes() -> Vec<String> {
    let mut ids = Vec::new();
    let users = std::env::var_os("LOCALAPPDATA").map(|p| Path::new(&p).join(r"Spotify\Users"));
    for user in users
        .and_then(|p| std::fs::read_dir(p).ok())
        .into_iter()
        .flatten()
        .flatten()
    {
        for name in [
            "list_player_mft_state",
            "list_player_play_request",
            "list_player_play_history",
        ] {
            let mut head = Vec::new(); // the history starts with the newest entries
            if let Ok(f) = File::open(user.path().join(name)) {
                _ = f.take(4096).read_to_end(&mut head);
            }
            for id in episode_ids(&head) {
                if ids.len() < 6 && !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
    ids
}

fn episode_ids(data: &[u8]) -> Vec<String> {
    const PREFIX: &[u8] = b"spotify:episode:";
    const ID_LEN: usize = 22;
    data.windows(PREFIX.len() + ID_LEN)
        .filter_map(|w| w.strip_prefix(PREFIX))
        .filter(|id| id.iter().all(u8::is_ascii_alphanumeric))
        .map(|id| String::from_utf8_lossy(id).into_owned())
        .collect()
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self> {
        if h.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Handle(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { _ = WinHttpCloseHandle(self.0) }
    }
}

fn https_get(host: &str, path: &str) -> Result<Vec<u8>> {
    let none = PCWSTR::null();
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("discify"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            none,
            none,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 8000)?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            none,
            none,
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, null_mut())?;
        let mut body = Vec::new();
        let mut chunk = [0u8; 8192];
        while body.len() < 1 << 20 {
            let mut n = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut n,
            )?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n as usize]);
        }
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_episode_ids_in_binary_data() {
        let data = b"\x0a&spotify:episode:0123456789abcdefABCDEF\x12spotify:track:0123456789abcdefABCDEF spotify:episode:short";
        assert_eq!(episode_ids(data), ["0123456789abcdefABCDEF"]);
    }
}
