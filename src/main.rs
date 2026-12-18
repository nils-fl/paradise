//! Paradise — a tiny Radio Paradise menu bar player.

mod account;
mod meta;
mod player;

use account::{Account, url_encode};
use meta::{CHANNELS, NowPlaying, Saved};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, PlatformConfig};
use std::sync::Arc;
use std::sync::mpsc;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use std::time::{Duration, Instant, SystemTime};
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBaselineOffsetAttributeName, NSColor, NSFont, NSFontAttributeName, NSFontWeightRegular,
    NSForegroundColorAttributeName, NSKernAttributeName,
};
use objc2_foundation::{NSMutableAttributedString, NSNumber, NSRange, NSString};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const TITLE_MAX: usize = 36;

enum UserEvent {
    Menu(MenuEvent),
    Media(MediaControlEvent),
    Player(player::Event),
    /// Song details from the API: channel, fetch generation, details.
    Details(usize, u64, NowPlaying),
    /// Sign-in finished: None if cancelled.
    SignedIn(Option<Result<Account, String>>),
    /// A rating was sent: song id, rating before the click, what the server answered.
    Rated(u32, Option<u8>, Result<u8, account::Error>),
}

/// Distance from (px, py) to a round-capped segment a–b of radius r (negative = inside).
fn capsule(px: f32, py: f32, (ax, ay): (f32, f32), (bx, by): (f32, f32), r: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (px - ax - t * dx).hypot(py - ay - t * dy) - r
}

/// Signed distance to the glyph: a setting sun with rays over two waves (36×36 canvas).
fn sunset(x: f32, y: f32) -> f32 {
    let (cx, cy) = (18.0, 21.0);
    // Half disc above the horizon.
    let mut d = ((x - cx).hypot(y - cy) - 7.5).max(y - (cy - 1.0));
    for deg in [180.0f32, 140.0, 90.0, 40.0, 0.0] {
        let (s, c) = deg.to_radians().sin_cos();
        let ray = capsule(x, y, (cx + c * 10.0, cy - s * 10.0), (cx + c * 13.2, cy - s * 13.2), 1.45);
        d = d.min(ray);
    }
    for (y0, phase) in [(25.5, 0.0), (31.0, std::f32::consts::PI)] {
        let pt = |i: u32| {
            let wx = 4.0 + i as f32 * 28.0 / 40.0;
            (wx, y0 + 1.4 * (0.55 * wx + phase).sin())
        };
        for i in 0..40 {
            d = d.min(capsule(x, y, pt(i), pt(i + 1), 1.45));
        }
    }
    d
}

/// The menu bar glyph, rendered with 4×4 supersampling as a template image.
fn icon() -> Icon {
    const N: u32 = 36;
    const SS: u32 = 4;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let mut hits = 0;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 + (sx as f32 + 0.5) / SS as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SS as f32;
                    // Shifted so the glyph (y≈6.4–33.9) is centred in the canvas, in line with the title text.
                    if sunset(px, py + 2.1) <= 0.0 {
                        hits += 1;
                    }
                }
            }
            rgba.extend_from_slice(&[0, 0, 0, (hits * 255 / (SS * SS)) as u8]);
        }
    }
    Icon::from_rgba(rgba, N, N).expect("icon")
}

/// Opens a Spotify search for the song: the desktop app if installed, else the web player.
fn open_in_spotify(np: &NowPlaying) {
    let query = url_encode(&format!("{} {}", np.artist, np.title));
    let open = |url: String| {
        std::process::Command::new("/usr/bin/open")
            .arg(url)
            .status()
            .is_ok_and(|s| s.success())
    };
    if !open(format!("spotify:search:{query}")) {
        open(format!("https://open.spotify.com/search/{query}"));
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

/// The progress row as styled text: "1:57  ━━━━━━━━━━━●━━━━━━━━━  3:26". Menu item images get
/// shrunk into the icon slot on current macOS, so the bar is drawn with line characters: played
/// part in the label colour, the rest faint, a small knob between, digits monospaced.
fn progress_title(elapsed: Duration, duration: Duration) -> Retained<NSMutableAttributedString> {
    const SEGMENTS: usize = 20;
    let frac = elapsed.as_secs_f64() / duration.as_secs_f64().max(1.0);
    let k = ((frac * SEGMENTS as f64).round() as usize).min(SEGMENTS);
    let (left, right) = (format!("{}  ", mmss(elapsed)), format!("  {}", mmss(duration)));
    let text = format!("{left}{}●{}{right}", "━".repeat(k), "━".repeat(SEGMENTS - k));
    // All characters are in the BMP, so UTF-16 offsets equal char counts.
    let n = |s: &str| s.chars().count();
    let range = |loc: usize, len: usize| NSRange::new(loc, len);
    let l = n(&left);
    let bar = range(l, SEGMENTS + 1);
    let rest = range(l + k + 1, SEGMENTS - k);
    let all = range(0, n(&text));

    let s = NSMutableAttributedString::initWithString(
        NSMutableAttributedString::alloc(),
        &NSString::from_str(&text),
    );
    unsafe {
        let digits = NSFont::monospacedDigitSystemFontOfSize_weight(14.0, NSFontWeightRegular);
        s.addAttribute_value_range(NSFontAttributeName, &digits, all);
        s.addAttribute_value_range(NSForegroundColorAttributeName, &NSColor::labelColor(), all);
        s.addAttribute_value_range(NSFontAttributeName, &NSFont::systemFontOfSize(12.0), bar);
        s.addAttribute_value_range(NSBaselineOffsetAttributeName, &NSNumber::new_f64(1.0), bar);
        let knob = range(l + k, 1);
        s.addAttribute_value_range(NSFontAttributeName, &NSFont::systemFontOfSize(9.0), knob);
        s.addAttribute_value_range(NSBaselineOffsetAttributeName, &NSNumber::new_f64(1.5), knob);
        s.addAttribute_value_range(NSKernAttributeName, &NSNumber::new_f64(-1.5), knob);
        let faint = NSColor::tertiaryLabelColor();
        s.addAttribute_value_range(NSForegroundColorAttributeName, &faint, rest);
    }
    s
}

fn mmss(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// `t` shifted by a signed number of milliseconds.
fn shift(t: SystemTime, ms: i64) -> SystemTime {
    if ms >= 0 {
        t + Duration::from_millis(ms as u64)
    } else {
        t - Duration::from_millis(ms.unsigned_abs())
    }
}

struct App {
    tray: Option<TrayIcon>,
    menu: Menu,
    now_item: MenuItem,
    play_item: MenuItem,
    spotify_item: MenuItem,
    flac_item: CheckMenuItem,
    channel_items: Vec<CheckMenuItem>,
    quit_item: MenuItem,
    /// "Rate" submenu (signed in) or "Sign In to Rate…" (signed out), below "Open in Spotify".
    rate_menu: Submenu,
    /// Ratings 10 down to 1.
    rate_items: Vec<CheckMenuItem>,
    sign_out_item: MenuItem,
    sign_in_item: MenuItem,
    account: Option<Account>,
    signing_in: bool,
    /// Last rating error, shown in the submenu title until the song changes.
    rate_error: Option<String>,
    controls: Option<MediaControls>,
    audio: mpsc::Sender<player::Cmd>,
    proxy: EventLoopProxy<UserEvent>,
    saved: Saved,
    now: Option<NowPlaying>,
    /// Bumped on every fetch; answers from older fetches (or cancelled polls) are dropped.
    fetch_gen: u64,
    /// When the current song should end, from the API (FLAC polling).
    song_end: Option<Instant>,
    /// How far the audio lags the API's schedule, in ms; learned at song changes heard in the
    /// AAC stream and used to place API start times.
    offset_ms: i64,
    progress_item: MenuItem,
    progress_shown: bool,
    /// Last drawn (elapsed, duration) in seconds, to skip redundant redraws.
    progress_drawn: (u64, u64),
}

impl App {
    fn start_stream(&self) {
        let url = meta::stream_url(self.saved.channel, self.saved.flac);
        let _ = self.audio.send(player::Cmd::Play(url));
    }

    /// The FLAC streams carry no song titles, so there the API is polled when each song ends.
    fn polling(&self) -> bool {
        self.saved.flac && self.saved.playing
    }

    fn set_playing(&mut self, on: bool) {
        if on == self.saved.playing {
            return; // e.g. "Play" from AirPods while already playing: don't restart the stream
        }
        self.saved.playing = on;
        self.saved.save();
        if on {
            self.start_stream();
            self.fetch_details(0);
        } else {
            let _ = self.audio.send(player::Cmd::Stop);
            self.fetch_gen += 1; // cancel a pending poll
        }
        self.refresh();
    }

    fn set_channel(&mut self, idx: usize) {
        for (i, item) in self.channel_items.iter().enumerate() {
            item.set_checked(i == idx);
        }
        if idx == self.saved.channel && self.saved.playing {
            return;
        }
        self.saved.channel = idx;
        self.saved.playing = true;
        self.saved.save();
        self.now = None;
        self.start_stream();
        self.fetch_details(0);
        self.refresh();
    }

    fn set_flac(&mut self, on: bool) {
        self.flac_item.set_checked(on);
        self.saved.flac = on;
        self.saved.save();
        if self.saved.playing {
            self.start_stream();
            self.fetch_details(0);
        }
    }

    /// Fetches the channel's current song from the API in the background, after `delay_secs`.
    fn fetch_details(&mut self, delay_secs: u64) {
        self.fetch_gen += 1;
        let (idx, generation, proxy) = (self.saved.channel, self.fetch_gen, self.proxy.clone());
        let cookie = self.account.as_ref().map(|a| a.cookie.clone());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(delay_secs));
            let np = meta::fetch(CHANNELS[idx].id, cookie.as_deref()).unwrap_or_default();
            let _ = proxy.send_event(UserEvent::Details(idx, generation, np));
        });
    }

    /// A new title from the stream: the song you hear right now.
    fn on_stream_title(&mut self, title: &str, cover: &str, first: bool) {
        eprintln!("paradise: now playing: {title}");
        let mut np = NowPlaying::from_stream_title(title, cover);
        if self.now.as_ref().is_some_and(|n| n.same_song(&np)) {
            return;
        }
        if !first {
            np.start = Some(SystemTime::now()); // a song change, heard right now
        }
        self.now = Some(np);
        self.rate_error = None;
        self.fetch_details(0);
        self.refresh();
    }

    fn on_details(&mut self, idx: usize, generation: u64, mut api: NowPlaying) {
        if idx != self.saved.channel || generation != self.fetch_gen {
            return;
        }
        let api_start = api.start; // the API's own schedule
        api.start = api_start.map(|t| shift(t, self.offset_ms));
        let remaining = api.progress().map(|(e, d)| (d - e).as_secs());
        if std::env::var_os("RP_DEBUG").is_some() {
            eprintln!("paradise: details {:?} ({remaining:?}s left, offset {}ms)", api.title, self.offset_ms);
        }
        if self.polling() {
            // Next poll just after this song should end. The API can answer from a stale cache:
            // if the song should be over but is still reported, ask again shortly.
            let now = Instant::now();
            let same = self.now.as_ref().is_some_and(|n| n.same_song(&api));
            let overdue = same && self.song_end.is_some_and(|end| now >= end);
            if !same || self.song_end.is_none() {
                self.song_end = Some(now + Duration::from_secs(remaining.unwrap_or(0)));
            }
            let wait = match remaining {
                _ if api.title.is_empty() => 15, // fetch failed
                _ if overdue => 10,
                Some(r) => (r + 2).clamp(5, 600),
                None => 30,
            };
            self.fetch_details(wait);
        }
        if api.title.is_empty() {
            return;
        }
        let polling = self.polling();
        match &mut self.now {
            Some(now) if now.same_song(&api) => {
                now.album = api.album;
                now.year = api.year;
                if !api.cover.is_empty() {
                    now.cover = api.cover;
                }
                now.duration = api.duration;
                now.song_id = api.song_id;
                now.avg_rating = api.avg_rating;
                if api.user_rating.is_some() {
                    now.user_rating = api.user_rating; // keep a rating just made if the API lags
                }
                match (now.start, api_start) {
                    // Heard the song change: learn how far the audio lags the API's schedule.
                    (Some(heard), Some(sched)) => {
                        let ms = match heard.duration_since(sched) {
                            Ok(d) => d.as_millis() as i64,
                            Err(e) => -(e.duration().as_millis() as i64),
                        };
                        self.offset_ms = ms.clamp(-60_000, 60_000);
                    }
                    (None, _) => now.start = api.start,
                    _ => {}
                }
            }
            // AAC: the stream title decides which song is playing; the API can run ahead.
            Some(_) if !polling => return,
            _ => {
                self.now = Some(api);
                self.rate_error = None;
            }
        }
        self.refresh();
    }

    /// Puts the Rate submenu or the sign-in item below "Open in Spotify".
    fn place_account_items(&mut self) {
        let _ = self.menu.remove(&self.rate_menu);
        let _ = self.menu.remove(&self.sign_in_item);
        let spotify = self.spotify_item.id();
        let at = self.menu.items().iter().position(|i| i.id() == spotify).map_or(0, |i| i + 1);
        match &self.account {
            Some(a) => {
                self.sign_out_item.set_text(format!("Sign Out ({})", truncate(&a.username, 30)));
                let _ = self.menu.insert(&self.rate_menu, at);
            }
            None => {
                let _ = self.menu.insert(&self.sign_in_item, at);
            }
        }
    }

    fn sign_in(&mut self) {
        if self.signing_in {
            return;
        }
        self.signing_in = true;
        self.sign_in_item.set_text("Signing In…");
        self.sign_in_item.set_enabled(false);
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let Some((user, pass)) = account::ask_credentials() else {
                let _ = proxy.send_event(UserEvent::SignedIn(None));
                return;
            };
            let result = account::login(&user, &pass).map_err(|e| e.to_string());
            let failed = result.as_ref().err().cloned();
            let _ = proxy.send_event(UserEvent::SignedIn(Some(result)));
            if let Some(e) = failed {
                account::alert(&format!("Sign-in failed.\n\n{e}"));
            }
        });
    }

    fn on_signed_in(&mut self, result: Option<Result<Account, String>>) {
        self.signing_in = false;
        self.sign_in_item.set_text("Sign In to Rate…");
        self.sign_in_item.set_enabled(true);
        if let Some(Ok(account)) = result {
            eprintln!("paradise: signed in as {}", account.username);
            account.save();
            self.account = Some(account);
            self.place_account_items();
            self.fetch_details(0); // picks up your rating of the current song
        }
    }

    fn sign_out(&mut self) {
        Account::clear();
        self.account = None;
        if let Some(np) = &mut self.now {
            np.user_rating = None;
        }
        self.place_account_items();
        self.refresh();
    }

    fn rate(&mut self, rating: u8) {
        let (Some(np), Some(account)) = (&mut self.now, &self.account) else { return };
        let Some(song_id) = np.song_id else { return };
        let before = np.user_rating;
        np.user_rating = Some(rating); // show it right away
        self.rate_error = None;
        let (cookie, proxy) = (account.cookie.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let result = account::rate(&cookie, song_id, rating);
            let _ = proxy.send_event(UserEvent::Rated(song_id, before, result));
        });
        self.refresh();
    }

    fn on_rated(&mut self, song_id: u32, before: Option<u8>, result: Result<u8, account::Error>) {
        let current = self.now.as_mut().filter(|np| np.song_id == Some(song_id));
        match result {
            Ok(r) => {
                eprintln!("paradise: rated song {song_id}: {r}");
                if let Some(np) = current {
                    np.user_rating = Some(r);
                }
            }
            Err(e) => {
                eprintln!("paradise: rating song {song_id} failed: {e}");
                if let Some(np) = current {
                    np.user_rating = before;
                }
                if matches!(e, account::Error::SignedOut) {
                    self.sign_out();
                    std::thread::spawn(|| {
                        account::alert("Radio Paradise no longer accepts your sign-in. Please sign in again.")
                    });
                } else {
                    self.rate_error = Some(e.to_string());
                }
            }
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        let playing = self.saved.playing;
        let chan = CHANNELS[self.saved.channel].name;
        self.play_item.set_text(if playing { "Pause" } else { "Play" });
        self.spotify_item.set_enabled(self.now.is_some());

        let song_id = self.now.as_ref().and_then(|n| n.song_id);
        let mine = self.now.as_ref().and_then(|n| n.user_rating);
        for (i, item) in self.rate_items.iter().enumerate() {
            item.set_enabled(song_id.is_some());
            item.set_checked(mine == Some(10 - i as u8));
        }
        let avg = self.now.as_ref().and_then(|n| n.avg_rating);
        self.rate_menu.set_text(match (&self.rate_error, avg) {
            (Some(e), _) => truncate(&format!("Rate — failed: {e}"), 50),
            (None, Some(a)) => format!("Rate  (avg {a:.1})"),
            (None, None) => "Rate".to_string(),
        });

        let (title, full) = match &self.now {
            Some(np) => {
                let song = format!("{} – {}", np.artist, np.title);
                let detail = match (np.album.is_empty(), np.year.is_empty()) {
                    (true, _) => song.clone(),
                    (false, true) => format!("{song}  ({})", np.album),
                    (false, false) => format!("{song}  ({}, {})", np.album, np.year),
                };
                (song, detail)
            }
            None => (chan.to_string(), format!("Radio Paradise · {chan}")),
        };
        self.now_item.set_text(truncate(&full, 70));
        if let Some(tray) = &self.tray {
            // Only show the song in the menu bar while playing; otherwise just the icon.
            tray.set_title(playing.then(|| truncate(&title, TITLE_MAX)));
            tray.set_tooltip(Some(&full)).ok();
        }

        if let Some(c) = &mut self.controls {
            if let Some(np) = &self.now {
                let _ = c.set_metadata(MediaMetadata {
                    title: Some(&np.title),
                    artist: Some(&np.artist),
                    album: (!np.album.is_empty()).then_some(np.album.as_str()),
                    cover_url: (!np.cover.is_empty()).then_some(np.cover.as_str()),
                    duration: None,
                });
            }
            let _ = c.set_playback(if playing {
                MediaPlayback::Playing { progress: None }
            } else {
                MediaPlayback::Paused { progress: None }
            });
        }
        self.update_progress();
    }

    /// Shows the progress row (below the song) while playing a song of known length.
    fn update_progress(&mut self) {
        let progress = self.now.as_ref().filter(|_| self.saved.playing).and_then(|n| n.progress());
        let Some((elapsed, duration)) = progress else {
            if self.progress_shown {
                let _ = self.menu.remove(&self.progress_item);
                self.progress_shown = false;
            }
            return;
        };
        if !self.progress_shown {
            let _ = self.menu.insert(&self.progress_item, 1);
            self.progress_shown = true;
        }
        let key = (elapsed.as_secs(), duration.as_secs());
        if key != self.progress_drawn {
            self.progress_drawn = key;
            self.progress_item.set_attributed_title(Some(&progress_title(elapsed, duration)));
        }
    }
}

fn main() {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory); // no Dock icon
    let proxy = event_loop.create_proxy();

    let mut saved = Saved::load();
    if std::env::var_os("RP_AUTOPLAY").is_some() {
        saved.playing = true;
    }

    // Menu
    let menu = Menu::new();
    let now_item = MenuItem::new("Radio Paradise", false, None);
    let play_item = MenuItem::new("Play", true, None);
    let spotify_item = MenuItem::new("Open in Spotify", false, None);
    let channel_items: Vec<CheckMenuItem> = CHANNELS
        .iter()
        .enumerate()
        .map(|(i, c)| CheckMenuItem::new(c.name, true, i == saved.channel, None))
        .collect();
    let flac_item = CheckMenuItem::new("Lossless (FLAC)", true, saved.flac, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let rate_items: Vec<CheckMenuItem> =
        (1..=10).rev().map(|r| CheckMenuItem::new(r.to_string(), false, false, None)).collect();
    let sign_out_item = MenuItem::new("Sign Out", true, None);
    let rate_menu = Submenu::new("Rate", true);
    for item in &rate_items {
        rate_menu.append(item).unwrap();
    }
    rate_menu.append(&PredefinedMenuItem::separator()).unwrap();
    rate_menu.append(&sign_out_item).unwrap();
    menu.append(&now_item).unwrap();
    menu.append(&PredefinedMenuItem::separator()).unwrap();
    menu.append(&play_item).unwrap();
    menu.append(&spotify_item).unwrap();
    menu.append(&PredefinedMenuItem::separator()).unwrap();
    for item in &channel_items {
        menu.append(item).unwrap();
    }
    menu.append(&PredefinedMenuItem::separator()).unwrap();
    menu.append(&flac_item).unwrap();
    menu.append(&quit_item).unwrap();

    let p = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e| {
        let _ = p.send_event(UserEvent::Menu(e));
    })));

    let p = proxy.clone();
    let audio = player::spawn(move |e| {
        let _ = p.send_event(UserEvent::Player(e));
    });

    let mut app = App {
        tray: None,
        menu,
        now_item,
        play_item,
        spotify_item,
        flac_item,
        channel_items,
        quit_item,
        rate_menu,
        rate_items,
        sign_out_item,
        sign_in_item: MenuItem::new("Sign In to Rate…", true, None),
        account: Account::load(),
        signing_in: false,
        rate_error: None,
        controls: None,
        audio,
        proxy: proxy.clone(),
        saved,
        now: None,
        fetch_gen: 0,
        song_end: None,
        offset_ms: 0,
        progress_item: MenuItem::new("", true, None),
        progress_shown: false,
        progress_drawn: (u64::MAX, 0),
    };
    app.place_account_items();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                app.tray = Some(
                    TrayIconBuilder::new()
                        .with_menu(Box::new(app.menu.clone()))
                        .with_icon_templated(icon())
                        .with_tooltip("Radio Paradise")
                        .build()
                        .expect("tray icon"),
                );
                let config = PlatformConfig { display_name: "Paradise", dbus_name: "paradise", hwnd: None };
                if let Ok(mut c) = MediaControls::new(config) {
                    let p = proxy.clone();
                    if c.attach(move |e| {
                        let _ = p.send_event(UserEvent::Media(e));
                    })
                    .is_ok()
                    {
                        app.controls = Some(c);
                    }
                }
                // Resume if it was playing when last quit; show the current song either way.
                if app.saved.playing {
                    app.start_stream();
                }
                app.fetch_details(0);
                app.refresh();
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == *app.play_item.id() {
                    let on = !app.saved.playing;
                    app.set_playing(on);
                } else if e.id == *app.spotify_item.id() {
                    if let Some(np) = &app.now {
                        open_in_spotify(np);
                    }
                } else if e.id == *app.flac_item.id() {
                    let on = !app.saved.flac;
                    app.set_flac(on);
                } else if e.id == *app.quit_item.id() {
                    *control_flow = ControlFlow::Exit;
                } else if e.id == *app.sign_in_item.id() {
                    app.sign_in();
                } else if e.id == *app.sign_out_item.id() {
                    app.sign_out();
                } else if let Some(i) = app.rate_items.iter().position(|c| *c.id() == e.id) {
                    app.rate(10 - i as u8);
                } else if let Some(i) = app.channel_items.iter().position(|c| *c.id() == e.id) {
                    app.set_channel(i);
                }
            }
            Event::UserEvent(UserEvent::Media(e)) => match e {
                MediaControlEvent::Play => app.set_playing(true),
                MediaControlEvent::Pause | MediaControlEvent::Stop => app.set_playing(false),
                MediaControlEvent::Toggle => {
                    let on = !app.saved.playing;
                    app.set_playing(on);
                }
                MediaControlEvent::Next => app.set_channel((app.saved.channel + 1) % CHANNELS.len()),
                MediaControlEvent::Previous => {
                    let n = CHANNELS.len();
                    app.set_channel((app.saved.channel + n - 1) % n);
                }
                _ => {}
            },
            Event::UserEvent(UserEvent::Player(player::Event::Title { title, cover, first })) => {
                app.on_stream_title(&title, &cover, first);
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => app.update_progress(),
            Event::UserEvent(UserEvent::Player(player::Event::Error(e))) => {
                eprintln!("paradise: stream error: {e}");
                app.now_item.set_text(truncate(&format!("Connection problem: {e}"), 70));
            }
            Event::UserEvent(UserEvent::Details(idx, g, np)) => app.on_details(idx, g, np),
            Event::UserEvent(UserEvent::SignedIn(r)) => app.on_signed_in(r),
            Event::UserEvent(UserEvent::Rated(id, before, r)) => app.on_rated(id, before, r),
            _ => {}
        }
        // Tick once a second while the progress row is visible; otherwise sleep until an event.
        if app.progress_shown && *control_flow == ControlFlow::Wait {
            *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(1));
        }
    });
}

