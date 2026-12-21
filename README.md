# Paradise

A tiny menu bar player for [Radio Paradise](https://radioparadise.com) on macOS.

One small Rust binary with no Dock icon and no window, just a sunset in your menu bar. It uses
almost no CPU while paused.

```
☀ Manu Chao – Solamente (w/ Santa Fe Clan)
┌──────────────────────────────────────────────┐
│ Manu Chao – Solamente  (Solamente, 2025)     │
│ 1:57  ━━━━━━━━━━━●━━━━━━━━━  2:59            │
├──────────────────────────────────────────────┤
│ Pause                                        │
│ Open in Spotify                              │
│ Rate  (avg 6.4)                            ▸ │
├──────────────────────────────────────────────┤
│ ✓ Main Mix                                   │
│   Mellow Mix                                 │
│   Rock Mix                                   │
│   …                                          │
├──────────────────────────────────────────────┤
│ ✓ Lossless (FLAC)                            │
│ Quit                                         │
└──────────────────────────────────────────────┘
```

## Features

- **Every channel:** Main Mix, Mellow, Rock, Global, Beyond…, Velvet, ParaSoul, Serenity and KFAT.
- **Your choice of quality:** AAC 320k or lossless FLAC.
- **The current song in the menu bar**, with album, year and a live progress bar in the menu.
- **Works with macOS:** Now Playing shows the song with its cover art, and the media keys and
  AirPods work. Play/pause toggles playback; next and previous switch channels.
- **Rate songs 1–10** with your Radio Paradise account. The menu shows the listener average too.
- **Open in Spotify:** searches Spotify for the current song, so you can save it there.
- **Low-maintenance:** reconnects on its own after network drops, and remembers channel, quality
  and whether it was playing.

## Install

1. Download `Paradise-x.y.z.dmg` from the
   [latest release](https://github.com/nils-fl/paradise/releases/latest).
2. Open it and drag **Paradise** into **Applications**.
3. Start Paradise. A sunset appears in the menu bar; click it and pick a channel.

It needs macOS 12 or later and runs natively on Apple silicon and Intel Macs. The app is signed
and notarized by Apple. To start it at login, add it in *System Settings → General → Login Items*.

### Build from source

You need a Rust toolchain (1.88 or later).

```sh
git clone https://github.com/nils-fl/paradise.git
cd paradise
scripts/bundle.sh
open ~/Applications/Paradise.app
```

`bundle.sh` builds a release binary, wraps it in `Paradise.app` (ad-hoc signed, menu bar only) and
installs it into `~/Applications`.

## Rating songs

Choose **Sign In to Rate…** and enter your Radio Paradise username and password. Paradise sends
them once to Radio Paradise's login API, then keeps only the session cookie RP returns, never your
password. After that, the **Rate** submenu checks your rating of the current song, and picking a
number rates it. **Sign Out** deletes the cookie.

## Where things are kept

Everything lives in `~/Library/Application Support/Paradise/`:

| File      | Contents                                                     |
|-----------|--------------------------------------------------------------|
| `state`   | Channel, quality, and whether it was playing                 |
| `account` | Your username and RP's login cookie (readable only by you)   |

Delete the folder to start fresh.

## Privacy

Paradise talks only to Radio Paradise (`radioparadise.com`: streams, song details, sign-in and
ratings), all over HTTPS. **Open in Spotify** opens a Spotify search for the current song in your
browser or the Spotify app. There is no analytics, tracking or update check.

## How it works

| File             | Role                                                                    |
|------------------|-------------------------------------------------------------------------|
| `src/main.rs`    | Menu bar icon and menu, Now Playing, media keys, the event loop         |
| `src/player.rs`  | Streams over HTTP and decodes AAC or FLAC on its own thread             |
| `src/meta.rs`    | Channel list, song details from the RP API, saved settings              |
| `src/account.rs` | Sign-in, the stored cookie, and ratings                                 |
| `src/glyph.rs`   | The sunset glyph, drawn as a distance field for both icons              |

The AAC streams carry the song title in-band (ICY metadata), so Paradise knows the moment a song
changes. It then asks the RP API for album, year, cover, length and ratings. The FLAC streams
carry no titles, so there it asks the API again when each song should end. The API's timing
runs a few seconds off from what you hear; Paradise measures that offset at song changes and
corrects the progress bar.

Built on [rodio](https://github.com/RustAudio/rodio) and symphonia for audio,
[tray-icon](https://github.com/tauri-apps/tray-icon) and [tao](https://github.com/tauri-apps/tao)
for the menu bar, and [souvlaki](https://github.com/Sinono3/souvlaki) for Now Playing.

## Development

```sh
cargo test                          # unit tests
cargo clippy
RP_DEBUG=1 cargo run                # log song details and timing
RP_AUTOPLAY=1 cargo run             # start playing at launch
scripts/make_icon.sh                # re-render assets/AppIcon.icns after changing the glyph
```

Releases are built, signed and notarized by GitHub Actions; see [RELEASING.md](RELEASING.md).

## Credits

Paradise is an unofficial player, not made by or affiliated with Radio Paradise. Radio Paradise
is listener-supported and ad-free. If you enjoy it, please
[support them](https://radioparadise.com/support).

## License

[MIT](LICENSE)
