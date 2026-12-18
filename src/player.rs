//! Audio: an HTTP stream (AAC, or FLAC in Ogg) decoded on its own thread, played through rodio.
//!
//! The decoder thread pushes sample chunks into a bounded channel; the rodio source pulls them
//! without blocking (silence on underrun), so a network stall never blocks the audio callback.
//! While stopped, the output device is closed and the audio thread sleeps until the next command.
//!
//! Song titles come from the stream itself (Icecast ICY metadata). They travel through the same
//! channel as the samples and are announced when playback reaches them, so the title changes
//! when you hear the new song, not when the server sends it.

use rodio::{ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source};
use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub enum Cmd {
    Play(String),
    Stop,
}

pub enum Event {
    /// `StreamTitle` ("Artist - Title") and `StreamUrl` (cover image) from the stream.
    /// `first`: the first title after connecting (joined mid-song), not a song change.
    Title { title: String, cover: String, first: bool },
    Error(String),
}

const CHUNK: usize = 4096;
/// ~3 s of stereo 44.1 kHz audio in flight between decoder and output.
const QUEUE_CHUNKS: usize = 64;
/// Samples to buffer before (re)starting output: ~1 s.
const PREBUFFER: usize = 88_200;

/// Shared HTTP agent. A read that stalls for 10 s fails, which ends the stream and makes the
/// audio thread reconnect (e.g. after sleep or a network change).
pub static HTTP: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(Duration::from_secs(10)))
        .build()
        .into()
});

/// Live HTTP body with ICY metadata stripped out. Not seekable.
struct IcyReader<R> {
    inner: R,
    metaint: usize,
    until_meta: usize,
    /// Latest metadata block, picked up by the decoder thread.
    meta: Arc<Mutex<Option<String>>>,
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.metaint > 0 && self.until_meta == 0 {
            let mut len = [0u8; 1];
            self.inner.read_exact(&mut len)?;
            let mut block = vec![0u8; len[0] as usize * 16];
            self.inner.read_exact(&mut block)?;
            if !block.is_empty() {
                let text = String::from_utf8_lossy(&block).trim_end_matches('\0').to_string();
                *self.meta.lock().unwrap() = Some(text);
            }
            self.until_meta = self.metaint;
        }
        let max = if self.metaint > 0 { buf.len().min(self.until_meta) } else { buf.len() };
        let n = self.inner.read(&mut buf[..max])?;
        if self.metaint > 0 {
            self.until_meta -= n;
        }
        Ok(n)
    }
}

impl<R> Seek for IcyReader<R> {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "live stream"))
    }
}

/// Parses `StreamTitle='…';StreamUrl='…';`.
fn parse_icy(meta: &str) -> Option<(String, String)> {
    let field = |key: &str| {
        let start = meta.find(&format!("{key}='"))? + key.len() + 2;
        let end = meta[start..].find("';").map_or(meta.len(), |e| start + e);
        Some(meta[start..end].to_string())
    };
    let title = field("StreamTitle").filter(|t| !t.is_empty())?;
    Some((title, field("StreamUrl").unwrap_or_default()))
}

enum Msg {
    Samples(Vec<f32>),
    Title(String, String),
}

struct StreamSource {
    rx: Receiver<Msg>,
    buf: VecDeque<f32>,
    buffering: bool,
    emitted: u64,
    /// Samples ever received / ever played, to announce titles at the right moment.
    received: u64,
    played: u64,
    titles: VecDeque<(u64, String, String)>,
    announced: bool,
    events: Sender<Event>,
    channels: ChannelCount,
    rate: SampleRate,
}

impl StreamSource {
    fn pull(&mut self) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(Msg::Samples(chunk)) => {
                    self.received += chunk.len() as u64;
                    self.buf.extend(chunk);
                }
                Ok(Msg::Title(t, c)) => self.titles.push_back((self.received, t, c)),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }
}

impl Iterator for StreamSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        // Only switch between silence and audio on a frame boundary, so L/R never swap.
        let frame_start = self.emitted.is_multiple_of(self.channels.get() as u64);
        if frame_start && (self.buffering || self.buf.is_empty()) {
            let alive = self.pull();
            if !alive {
                if self.buf.is_empty() {
                    return None; // stream ended or failed: player empties, thread reconnects
                }
                self.buffering = false;
            } else if self.buf.is_empty() {
                self.buffering = true;
            } else if self.buffering && self.buf.len() >= PREBUFFER {
                self.buffering = false;
            }
        }
        self.emitted += 1;
        if self.buffering {
            return Some(0.0);
        }
        if self.titles.front().is_some_and(|(at, ..)| self.played >= *at) {
            let (_, title, cover) = self.titles.pop_front().unwrap();
            let first = !self.announced;
            self.announced = true;
            let _ = self.events.send(Event::Title { title, cover, first });
        }
        self.played += 1;
        Some(self.buf.pop_front().unwrap_or(0.0))
    }
}

impl Source for StreamSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        self.channels
    }
    fn sample_rate(&self) -> SampleRate {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Opens the stream and starts a decoder thread. Returns once the format is known.
fn open(url: &str, stop: Arc<AtomicBool>, events: Sender<Event>) -> Result<StreamSource, String> {
    let resp = HTTP.get(url).header("Icy-MetaData", "1").call().map_err(|e| e.to_string())?;
    let metaint = resp
        .headers()
        .get("icy-metaint")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    let flac = url.ends_with("flac");
    let meta = Arc::new(Mutex::new(None));
    let reader = IcyReader {
        inner: resp.into_body().into_reader(),
        metaint,
        until_meta: metaint,
        meta: meta.clone(),
    };
    let decoder = Decoder::builder()
        .with_data(reader)
        .with_hint(if flac { "ogg" } else { "aac" })
        .with_mime_type(if flac { "application/ogg" } else { "audio/aac" })
        .with_seekable(false)
        .build()
        .map_err(|e| e.to_string())?;
    let (channels, rate) = (decoder.channels(), decoder.sample_rate());
    eprintln!("paradise: streaming {url} ({rate} Hz, {channels} ch)");
    let (tx, rx): (SyncSender<Msg>, _) = mpsc::sync_channel(QUEUE_CHUNKS);
    std::thread::spawn(move || {
        let mut decoder = decoder;
        let mut last = String::new();
        loop {
            if let Some(m) = meta.lock().unwrap().take()
                && let Some((title, cover)) = parse_icy(&m)
                && title != last
            {
                last.clone_from(&title);
                if tx.send(Msg::Title(title, cover)).is_err() {
                    return;
                }
            }
            let chunk: Vec<f32> = decoder.by_ref().take(CHUNK).collect();
            if chunk.is_empty() || stop.load(Ordering::Relaxed) || tx.send(Msg::Samples(chunk)).is_err()
            {
                return;
            }
        }
    });
    Ok(StreamSource {
        rx,
        buf: VecDeque::new(),
        buffering: true,
        emitted: 0,
        received: 0,
        played: 0,
        titles: VecDeque::new(),
        announced: false,
        events,
        channels,
        rate,
    })
}

struct Playing {
    _sink: MixerDeviceSink,
    player: Player,
    stop: Arc<AtomicBool>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.player.stop();
    }
}

fn start(url: &str, events: Sender<Event>) -> Result<Playing, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let source = open(url, stop.clone(), events)?;
    let mut sink = DeviceSinkBuilder::open_default_sink().map_err(|e| e.to_string())?;
    sink.log_on_drop(false);
    let player = Player::connect_new(sink.mixer());
    player.append(source);
    Ok(Playing { _sink: sink, player, stop })
}

/// Spawns the audio thread; `on_event` is called (from a helper thread) with titles and errors.
pub fn spawn(on_event: impl Fn(Event) + Send + 'static) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel::<Cmd>();
    let (ev_tx, ev_rx) = mpsc::channel::<Event>();
    std::thread::spawn(move || {
        for ev in ev_rx {
            on_event(ev);
        }
    });
    std::thread::spawn(move || {
        let mut url: Option<String> = None;
        let mut current: Option<Playing> = None;
        let mut retry_at: Option<Instant> = None;
        let mut backoff = Duration::from_secs(1);
        loop {
            // Stopped: sleep until told otherwise. Playing: wake twice a second to supervise.
            let cmd = if url.is_none() {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                rx.recv_timeout(Duration::from_millis(500))
            };
            match cmd {
                Ok(Cmd::Play(u)) => {
                    current = None;
                    url = Some(u);
                    backoff = Duration::from_secs(1);
                    retry_at = Some(Instant::now());
                }
                Ok(Cmd::Stop) => {
                    current = None;
                    url = None;
                    retry_at = None;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            // Stream ended (server restart, network hiccup, stalled read): reconnect.
            if current.as_ref().is_some_and(|p| p.player.empty()) {
                eprintln!("paradise: stream ended, reconnecting");
                current = None;
                retry_at = Some(Instant::now());
            }
            if let (Some(u), Some(at)) = (&url, retry_at)
                && Instant::now() >= at
            {
                match start(u, ev_tx.clone()) {
                    Ok(p) => {
                        current = Some(p);
                        retry_at = None;
                        backoff = Duration::from_secs(1);
                    }
                    Err(e) => {
                        let _ = ev_tx.send(Event::Error(e));
                        retry_at = Some(Instant::now() + backoff);
                        backoff = (backoff * 2).min(Duration::from_secs(30));
                    }
                }
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_icy_metadata() {
        let m = "StreamTitle='Be Bop Deluxe - Panic in the World';StreamUrl='http://img/24733.jpg';";
        let (t, c) = parse_icy(m).unwrap();
        assert_eq!(t, "Be Bop Deluxe - Panic in the World");
        assert_eq!(c, "http://img/24733.jpg");
        assert!(parse_icy("StreamTitle='';").is_none());
    }

    #[test]
    fn strips_icy_blocks() {
        // 4 audio bytes, metadata block of 16 bytes, 4 audio bytes, empty block, 2 bytes.
        let mut data = b"abcd".to_vec();
        data.push(1);
        data.extend(b"StreamTitle='x';");
        data.extend(b"efgh");
        data.push(0);
        data.extend(b"ij");
        let meta = Arc::new(Mutex::new(None));
        let mut r = IcyReader { inner: &data[..], metaint: 4, until_meta: 4, meta: meta.clone() };
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcdefghij");
        assert_eq!(meta.lock().unwrap().as_deref(), Some("StreamTitle='x';"));
    }
}
