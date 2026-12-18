# rp

A tiny macOS menu bar player for [Radio Paradise](https://radioparadise.com), written in Rust.

- All music channels, AAC 320k or lossless FLAC
- Current song in the menu bar, with a progress bar in the menu
- macOS Now Playing widget and media keys (play/pause; next/previous switch channel)
- "Open in Spotify" searches for the current song
- Reconnects on its own; uses almost no CPU while paused; remembers channel, quality and play state

## Build and install

```sh
scripts/bundle.sh   # builds a release, installs ~/Applications/rp.app (menu bar only, no Dock icon)
```

Settings live in `~/Library/Application Support/rp/state`.
