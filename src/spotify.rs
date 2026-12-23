//! Reads what Spotify is playing from the Windows media controls.

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::core::{HSTRING, Result};

#[derive(Debug)]
pub struct Track {
    pub title: String,
    pub artist: String,
    /// For podcasts, the name of the show.
    pub album: String,
    pub number: i32,
    pub playing: bool,
    /// Seconds.
    pub position: f64,
    pub duration: f64,
}

impl Track {
    /// Spotify gives songs an artist and a track number. Episodes have neither.
    pub fn is_podcast(&self) -> bool {
        self.artist.is_empty()
            && self.number == 0
            && !self.album.is_empty()
            && !self.title.is_empty()
    }
}

const TICKS_PER_SECOND: f64 = 10_000_000.0;
const SECONDS_1601_TO_1970: f64 = 11_644_473_600.0;

pub fn read() -> Result<Option<Track>> {
    for session in Manager::RequestAsync()?.join()?.GetSessions()? {
        if !session
            .SourceAppUserModelId()?
            .to_string_lossy()
            .to_lowercase()
            .contains("spotify")
        {
            continue;
        }
        let media = session.TryGetMediaPropertiesAsync()?.join()?;
        let timeline = session.GetTimelineProperties()?;
        let playing = session.GetPlaybackInfo()?.PlaybackStatus()? == PlaybackStatus::Playing;
        let duration = (timeline.EndTime()?.duration - timeline.StartTime()?.duration) as f64
            / TICKS_PER_SECOND;
        let mut position = timeline.Position()?.duration as f64 / TICKS_PER_SECOND;

        // The reported position is only as fresh as the last update.
        let updated = timeline.LastUpdatedTime()?.universal_time as f64 / TICKS_PER_SECOND
            - SECONDS_1601_TO_1970;
        let age = crate::now_ms() as f64 / 1000.0 - updated;
        if playing && (0.0..43_200.0).contains(&age) {
            position += age;
        }
        if duration > 0.0 {
            position = position.min(duration);
        }

        let text = |s: HSTRING| s.to_string_lossy().trim().to_string();
        return Ok(Some(Track {
            title: text(media.Title()?),
            artist: text(media.Artist()?),
            album: text(media.AlbumTitle()?),
            number: media.TrackNumber()?,
            playing,
            position,
            duration,
        }));
    }
    Ok(None)
}
