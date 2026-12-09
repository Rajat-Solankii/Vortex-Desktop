# Handoff: where the work stopped (2026-12-09)

Everything below is committed on `main` (pushed directly with `git push origin main`).

**Commit rule:** every commit is authored by Rajat
(`Rajat <65675683+Rajat-Solankii@users.noreply.github.com>`) with **no** `Co-Authored-By: Claude`
or `Claude-Session:` lines. History on `main` was rewritten once to remove them; the old remote
branch `ccr-f0127c8b-kl7q5k` on GitHub still has 7 Claude-authored commits and can be deleted.

## Build and run

```powershell
$env:VORTEX_API_HOST="https://your-api-host"   # never hardcoded; CI uses the secret
cargo run                                       # the app
cargo build -p vortex-setup --release           # the installer (see "Installer")
cargo test                                      # 46 tests + 2 ignored live tests
cargo test live_servers -- --ignored --nocapture  # checks each server against the live sites
cargo test live_anime_pipeline -- --ignored --nocapture  # checks AniList + anime servers live
```

Playback needs libmpv: `libmpv-2.dll` next to the exe on Windows (CI bundles it), `brew install
mpv` on macOS, `libmpv2` on Linux. Debug-only hooks: `VORTEX_APP_ID` (separate profile),
`VORTEX_DEBUG_DETAILS` (title substring, `1`, or `anime:<id>`), `VORTEX_DEBUG_PLAY` (including
`server2:movie:<id>`, `server2:tv:<id>:<s>:<e>`, and `anime:<id>[:<ep>[:<1..6>]]`),
`VORTEX_DEBUG_DOWNLOADS[_PLAY]` (`tv:...`, `movie:...`, `anime:...`), `VORTEX_DEBUG_SNIFF=<embed url>`,
`VORTEX_MPV_LOG=<path>`, `VORTEX_SETUP_DIR` (installer test folder).

## CI: build, sign, post to Telegram

`.github/workflows/desktop.yml` runs on **every push to `main`** only. Separate jobs:

- **Windows**: tests, release build, downloads the latest `libmpv-2.dll` from
  shinchiro/mpv-winbuild-cmake, builds `uninstall.exe` (the installer crate with no payload),
  then `Vortex-Setup-windows-x64.exe` (payload built in), plus a portable zip.
- **macOS** arm64 + Intel: `.dmg`. **Linux** x64: `.tar.gz` (with an xvfb start-up check).
- **Telegram**: `scripts/telegram_upload.py` posts a summary and every file through the MTProto
  API (Telethon, api_id + api_hash, logged in as the bot) so files up to 2 GB work. Posts even
  if one system fails.

Secrets set: `VORTEX_API_HOST`, `TELEGRAM_API_ID`, `TELEGRAM_API_HASH`, `TELEGRAM_BOT_TOKEN`,
`TELEGRAM_CHAT_ID` (channel "VortexPC", `-1005799317521`, bot `@vortex_pc_bot`).
**The bot token was pasted in chat: revoke it in @BotFather and update the secret.**
Optional, not set: Windows signing `ES_USERNAME`, `ES_PASSWORD`, `ES_CREDENTIAL_ID`,
`ES_TOTP_SECRET` (SSL.com eSigner, signs app, uninstaller and installer in place), macOS
`MACOS_CERTIFICATE_P12`, `MACOS_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_TEAM_ID`,
`APPLE_APP_PASSWORD` (Developer ID, hardened runtime with `scripts/macos-entitlements.plist`,
notarised dmg). Signing steps have never run (no certificates yet).

## Done in this round

- Downloads (HLS + AES-128, resumable files, pause/resume/delete, offline playback) — earlier.
- App icon embedded in the exe (`build.rs` + `assets/vortex.ico`, via `winresource`).
- Own installer (`installer/` crate, egui): movie-themed brand panel (logo, glow, moving film
  strip), install location + free space, desktop / Start menu / start-with-Windows options,
  progress and finish screens, per-user install (no admin, `asInvoker` manifest), update in
  place, "Vortex is open" check (by process path) with a Close button, Apps & features entry,
  removes the old Inno Setup entry when it points at the same folder, `uninstall.exe` with
  "also delete my profiles and history" and `--quiet`. Replaced `scripts/windows-installer.iss`.
- Crash logging: a panic writes `crash.log` to `%APPDATA%\me.watchvortex.desktop\data`.
- Fixed a panic: the seek-bar time tip `clamp` in a very narrow player window.
- Servers trimmed to **Server 1** (Rozgarlelo) and **Server 2** (Nxsha), plus PenguPlay when its
  addon is added (as in the app). Other `Server` variants remain only so saved settings load.
- Release build reads the catalog secret in public repos too.

## Open bugs and work still to do

### 1. "This build has no configured catalog API" — checked and hardened

- Checked CI runs `48155366084` (also the build in `%LOCALAPPDATA%\Programs\Vortex`) and
  `48160929258`: `VORTEX_API_HOST` is set as an Actions secret starting with `https://`, embedded
  into `vortex-desktop.exe` (`option_env!("VORTEX_API_HOST")`) with no `example.invalid`
  placeholder, and opens HTTPS connections on startup.
- Fixed `catalog_endpoint()` in `src/catalog.rs` so empty or invalid runtime env vars no longer
  shadow the compiled-in endpoint, and runtime `VORTEX_API_HOST` overrides a built-in placeholder.
- Tightened `scripts/build-desktop.sh` to trim whitespace and require a non-empty HTTPS URL, and
  added unit tests verifying runtime/built-in precedence and `catalog_endpoint().is_some()` when a
  build-time HTTPS endpoint is set.

### 2. Server 2 on desktop — working on Windows

Only Server 1 returns a stream over plain HTTP (`live_servers` test: Server 1 OK for movie 550
and tv 1396; 2,3,4,6,7 return pages without a stream; 5 is a bot challenge). Server 2's page is a
Next.js player that calls `/api/servers` and `/api/sources` with AES-encrypted queries.
**Decrypting that API was blocked as unauthorized access — do not go that way.**

Implemented like the Android app's WebView sniffer: `src/sniffer/` (`mod.rs`, `windows.rs`,
`shield.rs`), wired in `main.rs` (`sniffer.pump(frame, ctx)` every frame) and `extractor.rs`
(`Server::Nxsha` → `sniff()`, `RACE_BUDGET` 25 s). Windows deps: `wry 0.57.3`, `webview2-com 0.39`,
`windows 0.62`, `windows-core 0.62`.

- Kept the WebView2 child inside the window's client area (`0, 0, 320x180`) at `HWND_BOTTOM`,
  clipped to `1x1` pixel with `SetWindowRgn` so Chromium keeps `visibilityState === "visible"`
  without covering the UI.
- Updated `NUDGE_SCRIPT` to click the splash overlay play button (`button.relative.z-10`) as well
  as `[aria-label="Play video"]`, and only call `video.play()` once `<video>` has a `src`.
- Fixed `0x800700AA` ("resource in use") by using `app_id()` (honouring `VORTEX_APP_ID`) and a
  per-run WebView2 data folder (`sniffer/run-{pid}-{attempt}`), cleaning stale folders on startup,
  and retrying `ERROR_BUSY` up to 4 attempts.
- Tested end-to-end on Windows through `libmpv` (`VORTEX_DEBUG_PLAY=server2:movie:550` and
  `server2:tv:1396:1:1`, plus concurrent sniffer runs): both play video and audio in ~5–8 s.
- Captures external `.vtt`/`.srt`/`.ass` requests if loaded automatically; remaining items:
  macOS/Linux sniffing (`SUPPORTED` is Windows-only), and `nxsha.space` only loads subtitles lazily
  when its Subtitles menu is opened.

### 3. Anime: AniList only, never TMDB — implemented

Implemented in `src/anime.rs` and wired across catalog, search, genres, calendar, library,
details, downloads, and playback (`Kind::Anime` / `Target::Anime`):
- **Catalog, search, discover, genres, and calendar**: powered by AniList GraphQL
  (`https://graphql.anilist.co` with a 2-slot concurrency gate and HTTP 429 retries) with
  franchise prequel/sequel deduplication and the 18 AniList genres. Combined multi-search
  queries AniList in parallel for the Anime row while filtering Japanese animation out of TMDB
  results; Calendar entries open AniList IDs directly without any TMDB lookup.
- **Details, logos, multi-season episodes, and recommendations**: merges AniList GraphQL,
  Konoha CDN (`cdn.jsdelivr.net/gh/anilifecommunity/media-index@main/data`), and `api.ani.zip`
  mappings (`Season.anilist_id` maps each season to its own AniList entry and aired episodes).
- **Playback (`Server::ANIME_ALL`)**: player Sources list shows **Anime Server 1 · Multi-Language**
  (Server 2 WebView2 sniffer via `api.ani.zip` TMDB cross-mapping), **Anime Server 2 · Sub** /
  **3 · Dub** (AniPm / Settlar), **Anime Server 4 · Sub** / **5 · Dub** (AniChan), and
  **Anime Server 6** (AnimeHeaven), keeping `Server::ALL` unchanged for Movies/TV and skipping
  PenguPlay for Anime. Added a `curl` TLS fallback (`extractor::curl_command` / `curl_bytes` and
  `stream_server` `proxy_via_curl` on HTTP 403) because `embed.settlar.io` / `media.settlar.io`
  reject `rustls` fingerprints with Cloudflare 403 while `curl` succeeds cleanly.
- Verified with `VORTEX_API_HOST=""`: unit tests (`cargo test --locked`: 46 passed), live
  `live_anime_pipeline` (Demon Slayer multi-season detail, Aoashi search, AniPm Sub/Dub), GUI
  details/search smoke runs, and live `libmpv` playback (`anime:134732:1:2` on AniPm Sub with
  10 subtitle tracks and `anime:134732:1:1` on Anime Server 1).

### 4. Freeze / crash after resizing — not reproduced

Scripted resizes, minimise/maximise and the user's own profile data never crashed or hung
(release builds). The only crash found was the seek-bar clamp (fixed). Ask the user for
`crash.log` if it happens again, and which screen was open.

### 5. Installer leftovers and checks

- A **test install** sits in the scratch folder and is registered as
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Vortex` (it was launched, so the
  quiet uninstall correctly refused to delete it). Uninstall it from Apps & features. The user's
  real Inno Setup install in `%LOCALAPPDATA%\Programs\Vortex` and its Start menu shortcut are
  untouched (the shortcut was restored).
- Seen working: start screen, update in place, busy check, quiet uninstall of shortcuts. Not yet
  seen: progress, finish and uninstall screens (scripted clicks raced the user's own clicks).
- The installer is 52 MB (zstd 19). The CI run that first builds it is 48158855155; check it.
- SmartScreen still warns until the files are signed with a certificate in the user's name.
  Free route: SignPath Foundation (OSS; publisher shows as SignPath). Cheap: Certum or SSL.com
  OV. A PowerShell one-line installer (`irm … | iex`, no Mark-of-the-Web) was proposed, not built.

### 6. Smaller items

- macOS and Linux packages do not bundle libmpv; macOS signing/notarisation untested.
- **Bumped GitHub Actions off Node 20**: updated `.github/workflows/desktop.yml` to
  `actions/checkout@v7`, `actions/upload-artifact@v7`, `actions/download-artifact@v8`, and
  `actions/setup-python@v7` (all `node24`).
- The eSigner action is used as `sslcom/esigner-codesign@develop` with `override: true`; first
  signed run needs checking.
- **Downloads tested against a real host**: verified `VORTEX_DEBUG_DOWNLOADS=anime:134732:1:1`
  resolves and writes real media (`video.mp4.part` 51.5 MB) to `VORTEX_DOWNLOADS_DIR`, plus
  added `curl` fallback on HTTP 403 in `downloads::Fetcher::bytes`.
- **Player panel reset on playback start**: `start_playback` now clears `player_panel`,
  `player_more`, and `player_locked` so no overlay panel carries over when starting a title.
