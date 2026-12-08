# Handoff: where the work stopped

Branch: `ccr-f0127c8b-kl7q5k`

## Get the code

```bash
git clone -b ccr-f0127c8b-kl7q5k https://github.com/Rajat-Solankii/Vortex-Desktop.git Vortex_Desktop
cd Vortex_Desktop
```

If you already have a clone:

```bash
git fetch origin ccr-f0127c8b-kl7q5k
git checkout ccr-f0127c8b-kl7q5k
git pull origin ccr-f0127c8b-kl7q5k
```

## Run it

The catalog API is never hardcoded. Set it before running:

```bash
# Linux / macOS
export VORTEX_API_HOST=https://your-api-host
cargo run

# Windows (PowerShell)
$env:VORTEX_API_HOST="https://your-api-host"
cargo run
```

Playback needs **libmpv** at runtime:

| OS | Install |
| --- | --- |
| Windows | Put `libmpv-2.dll` (from a "mpv-dev" build, e.g. shinchiro's builds) next to `target\debug\vortex-desktop.exe` |
| macOS | `brew install mpv` |
| Linux | `sudo apt install libmpv2` (or your distro's `libmpv`) |

Without libmpv the app still runs; the player shows an install message instead of video.

## What is done

- **No accounts.** Local profiles with an optional 4-digit PIN (`src/profiles.rs`), up to 6 profiles, each with its own library, history and search history.
- **Native player** (no webview, no hls.js):
  - `src/mpv.rs` loads libmpv when the app starts and renders it into an OpenGL texture that egui draws.
  - `src/player_ui.rs` holds the player screen:
    - Back, title, volume and fullscreen.
    - Centre ±10 s and play/pause.
    - Seek bar, plus Fit, Speed, Subs, Audio, Sources and Episodes pills.
    - Side panels, a next-episode card and the error screen.
    - Keyboard: Space/K, ←/J, →/L, ↑/↓, M, F/F11, N, C, Esc.
  - `src/stream_server.rs` is now only a header-adding proxy for streams.
- **Webview removed:** `wry`, `src/player/*`, `src/screen_cast.rs`, `assets/player.html` and hls.js.

## Known problems in the player (fix these first)

1. **The video is drawn upside down.** In `Mpv::paint` (`src/mpv.rs`), mpv is told `FLIP_Y = 0` *and* the UV rect is flipped, which flips the picture twice. Keep the normal UV `Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))`, or set `flip = 1` and keep the flipped UV. Then check with the test video: its timestamp box must be at the top left.
2. **The picture looks like a dot grid** (every other pixel dark). The likely cause is the FBO size not matching the texture egui samples, or mpv's dither. Things to try:
   - Re-register the texture after a resize (`replace_native_texture`).
   - Allocate the texture with `tex_storage_2d`.
   - Set the mpv option `dither-depth=no`.
3. The fix that made video appear at all is `reset_gl_state()` after `mpv_render_context_render`: libmpv leaves GL state behind. Keep it.
4. Compiler warnings to clean up: `FORMAT_STRING`, `set_paused`, `set_subtitle_delay`, `stream_server::origin`, `Trailer::embed_url`, `Media.kind`.

### Testing the player without clicking

Debug builds only:

```bash
VORTEX_DEBUG_PLAY=/path/or/url/to/video.m3u8 cargo run
```

This creates a "Tester" profile if none exists and opens the player as soon as the home rows load. `VORTEX_MPV_LOG=/tmp/mpv.log` writes mpv's log.

## What is left (requested, not started)

The goal: the desktop app should look and behave like the **Android app** (the phone app is the main concept), with a phone-like layout on narrow windows and a wide layout on laptops. Nothing should look like the website: no top nav bar and no footer.

1. **Player screen:** match the Android app's player screen layout exactly (the last request).
2. **Theme:** the app's palette and font. Background `#0D0D0D`, elevated `#1A1A1A`, card `#222222`, accent `#F5F5F5`, text `#F5F7F8`, the JetBrains Sans font.
3. **Profile screens**, like the app's ProfileSelectionScreen and ProfileEditScreen:
   - Circular avatars.
   - "Manage Profiles" pill.
   - PIN dialog.
4. **Avatar gallery:** AniList characters and TMDB people, searchable, with All / Anime / Movies & TV chips. Store the avatar URL per profile.
5. **Home**, like the app:
   - Hero.
   - Rows: For You, Top 10, Trending, Featured, New This Year, Popular, Bollywood, Hollywood, Cartoons, Drama, Anime…
   - Continue watching.
   - Floating bottom nav pill: Home / Search / Library / Settings.
6. **Search**, like the app.
7. **Settings / profile options**, like the app.
8. **Library:** saved titles, history, sort, and links to Downloads and Calendar.
9. **Downloads:** save resolved streams, pause/resume/delete, offline playback.
10. **Episode calendar:** upcoming episodes for library titles.

## Build a release

```bash
scripts/build-desktop.sh
```

The script does not bundle libmpv yet. For Windows, copy `libmpv-2.dll` next to the exe. For macOS, copy `libmpv.2.dylib` into `Vortex.app/Contents/Frameworks`.
