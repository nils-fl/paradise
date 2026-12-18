//! Channel table, song details from the Radio Paradise API, and saved settings.

use serde::Deserialize;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub struct Channel {
    pub id: u32,
    pub name: &'static str,
    pub aac: &'static str,
    pub flac: &'static str,
}

/// Channel ids from `api/list_chan`; stream names verified against stream.radioparadise.com.
pub const CHANNELS: &[Channel] = &[
    Channel { id: 0, name: "Main Mix", aac: "aac-320", flac: "flac" },
    Channel { id: 1, name: "Mellow Mix", aac: "mellow-320", flac: "mellow-flac" },
    Channel { id: 2, name: "Rock Mix", aac: "rock-320", flac: "rock-flac" },
    Channel { id: 3, name: "Global Mix", aac: "global-320", flac: "global-flac" },
    Channel { id: 5, name: "Beyond…", aac: "beyond-320", flac: "beyond-flac" },
    Channel { id: 9, name: "Velvet", aac: "velvet-320", flac: "velvet-flac" },
    Channel { id: 13, name: "ParaSoul", aac: "parasoul-320", flac: "parasoul-flac" },
    Channel { id: 42, name: "Serenity", aac: "serenity", flac: "serenity-flac" },
    Channel { id: 945, name: "KFAT", aac: "kfat-320", flac: "kfat-flac" },
];

pub fn stream_url(idx: usize, flac: bool) -> String {
    let c = &CHANNELS[idx];
    format!("https://stream.radioparadise.com/{}", if flac { c.flac } else { c.aac })
}

#[derive(Debug, Clone, Default)]
pub struct NowPlaying {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub year: String,
    /// Medium-size cover: the Now Playing widget shows art small, so the large one is wasted.
    pub cover: String,
    /// When the song started in what you hear (best estimate), if known.
    pub start: Option<SystemTime>,
    pub duration: Option<Duration>,
    /// RP's song id, needed to rate it; from the API only.
    pub song_id: Option<u32>,
    /// Your own rating 1–10, when signed in and rated.
    pub user_rating: Option<u8>,
    /// Listeners' average rating.
    pub avg_rating: Option<f64>,
}

impl NowPlaying {
    /// From the stream's "Artist - Title".
    pub fn from_stream_title(s: &str, cover: &str) -> Self {
        let (artist, title) = s.split_once(" - ").unwrap_or(("", s));
        let cover = cover.replace("http://", "https://").replace("/covers/l/", "/covers/m/");
        NowPlaying { artist: artist.into(), title: title.into(), cover, ..Default::default() }
    }

    /// (elapsed, duration), with elapsed clamped to the song.
    pub fn progress(&self) -> Option<(Duration, Duration)> {
        let (start, duration) = (self.start?, self.duration?);
        let elapsed = SystemTime::now().duration_since(start).unwrap_or_default();
        Some((elapsed.min(duration), duration))
    }

    pub fn same_song(&self, other: &NowPlaying) -> bool {
        self.artist.eq_ignore_ascii_case(&other.artist) && self.title.eq_ignore_ascii_case(&other.title)
    }
}

#[derive(Deserialize)]
struct ApiList {
    song: Vec<ApiSong>,
    #[serde(default)]
    cover_base_url: String,
}

#[derive(Deserialize)]
struct ApiSong {
    #[serde(default)]
    song_id: String,
    /// Your rating when the request carries your login cookie; null otherwise.
    #[serde(default)]
    rating: serde_json::Value,
    #[serde(default)]
    listener_rating: Option<f64>,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    album: String,
    #[serde(default)]
    year: String,
    #[serde(default)]
    cover_med: String,
    /// Milliseconds, as a string.
    #[serde(default)]
    duration: String,
    /// Scheduled start, Unix milliseconds.
    #[serde(default)]
    play_time: u64,
}

/// A 1–10 rating from JSON that may hold a number, a numeric string or null.
pub fn rating_value(v: &serde_json::Value) -> Option<u8> {
    let n = match v {
        serde_json::Value::Number(n) => n.as_f64()?,
        serde_json::Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    (1.0..=10.0).contains(&n).then_some(n.round() as u8)
}

/// What the channel is playing now according to the API. `start` is the API's schedule, which
/// runs a few seconds off from the audio; the caller corrects it. With your login cookie the
/// answer includes your own rating.
pub fn fetch(chan: u32, cookie: Option<&str>) -> Result<NowPlaying, Box<dyn std::error::Error>> {
    let url = format!(
        "https://api.radioparadise.com/api/nowplaying_list_v2022?chan={chan}&list_num=1"
    );
    let mut req = crate::player::HTTP.get(&url);
    if let Some(c) = cookie {
        req = req.header("Cookie", c);
    }
    let body = req.call()?.into_body().read_to_string()?;
    parse(&body)
}

fn parse(body: &str) -> Result<NowPlaying, Box<dyn std::error::Error>> {
    let list: ApiList = serde_json::from_str(body)?;
    let s = list.song.into_iter().next().ok_or("empty playlist")?;
    Ok(NowPlaying {
        cover: if s.cover_med.is_empty() { s.cover_med } else { list.cover_base_url + &s.cover_med },
        artist: s.artist,
        title: s.title,
        album: s.album,
        year: s.year,
        start: (s.play_time > 0).then(|| UNIX_EPOCH + Duration::from_millis(s.play_time)),
        duration: s.duration.parse().ok().map(Duration::from_millis),
        song_id: s.song_id.parse().ok(),
        user_rating: rating_value(&s.rating),
        avg_rating: s.listener_rating,
    })
}

/// Settings kept between launches.
#[derive(Default)]
pub struct Saved {
    pub channel: usize,
    pub playing: bool,
    pub flac: bool,
}

/// `~/Library/Application Support/Paradise`. Moves over the folder from when the app was
/// called rp, so settings and sign-in survive the rename.
pub fn support_dir() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    let base = PathBuf::from(home).join("Library/Application Support");
    let dir = base.join("Paradise");
    let old = base.join("rp");
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

fn state_file() -> PathBuf {
    support_dir().join("state")
}

impl Saved {
    pub fn load() -> Saved {
        let text = std::fs::read_to_string(state_file()).unwrap_or_default();
        let mut s = Saved::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("channel", v)) => {
                    s.channel = v.parse().ok().filter(|&i| i < CHANNELS.len()).unwrap_or(0)
                }
                Some(("playing", v)) => s.playing = v == "1",
                Some(("flac", v)) => s.flac = v == "1",
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let path = state_file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let b = |v: bool| if v { 1 } else { 0 };
        let text =
            format!("channel={}\nplaying={}\nflac={}\n", self.channel, b(self.playing), b(self.flac));
        let _ = std::fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"song":[{"event":"2960581","song_id":"54078","play_time":1797595071148,
        "rating":RATING,"cover_med":"covers/m/23672.jpg","album":"Solamente - Single",
        "artist":"Manu Chao","duration":"179171","listener_rating":6.4,
        "title":"Solamente (w/ Santa Fe Clan)","year":"2025"}],
        "cover_base_url":"https://img.radioparadise.com/"}"#;

    #[test]
    fn parses_song_without_rating() {
        let np = parse(&SAMPLE.replace("RATING", "null")).unwrap();
        assert_eq!(np.song_id, Some(54078));
        assert_eq!(np.user_rating, None);
        assert_eq!(np.avg_rating, Some(6.4));
        assert_eq!(np.cover, "https://img.radioparadise.com/covers/m/23672.jpg");
        assert_eq!(np.duration, Some(Duration::from_millis(179171)));
    }

    #[test]
    fn parses_user_rating_as_number_or_string() {
        assert_eq!(parse(&SAMPLE.replace("RATING", "8")).unwrap().user_rating, Some(8));
        assert_eq!(parse(&SAMPLE.replace("RATING", "\"7\"")).unwrap().user_rating, Some(7));
        assert_eq!(parse(&SAMPLE.replace("RATING", "0")).unwrap().user_rating, None);
    }
}
