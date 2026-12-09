# Handoff: where the work stopped (2026-12-09)

Everything below is on `main` at `e10488d` unless it says **uncommitted**. The local working
branch is `ccr-f0127c8b-kl7q5k`, kept equal to `main` (push with `git push origin HEAD:main`).

**Commit rule:** every commit is authored by Rajat
(`Rajat <65675683+Rajat-Solankii@users.noreply.github.com>`) with **no** `Co-Authored-By: Claude`
or `Claude-Session:` lines. History on `main` was rewritten once to remove them; the old remote
branch `ccr-f0127c8b-kl7q5k` on GitHub still has 7 Claude-authored commits and can be deleted.

## Build and run

```powershell
$env:VORTEX_API_HOST="https://your-api-host"   # never hardcoded; CI uses the secret
cargo run                                       # the app
cargo build -p vortex-setup --release           # the installer (see "Installer")
cargo test                                      # 38 tests + 1 ignored live test
cargo test live_servers -- --ignored --nocapture  # checks each server against the live sites
```

Playback needs libmpv: `libmpv-2.dll` next to the exe on Windows (CI bundles it), `brew install
mpv` on macOS, `libmpv2` on Linux. Debug-only hooks: `VORTEX_APP_ID` (separate profile),
`VORTEX_DEBUG_PLAY`, `VORTEX_DEBUG_DOWNLOADS[_PLAY]`, `VORTEX_DEBUG_SNIFF=<embed url>` and
`VORTEX_DEBUG_SNIFF_LOG=1` (uncommitted, see Server 2), `VORTEX_SETUP_DIR` (installer test folder).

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

### 2. Server 2 on desktop — **uncommitted**, not working yet

Only Server 1 returns a stream over plain HTTP (`live_servers` test: Server 1 OK for movie 550
and tv 1396; 2,3,4,6,7 return pages without a stream; 5 is a bot challenge). Server 2's page is a
Next.js player that calls `/api/servers` and `/api/sources` with AES-encrypted queries.
**Decrypting that API was blocked as unauthorized access — do not go that way.**

Work in progress, like the Android app's WebView sniffer: `src/sniffer/` (`mod.rs`,
`windows.rs`, `shield.rs` restored from the old web player), wired in `main.rs`
(`sniffer.pump(frame, ctx)` every frame) and `extractor.rs` (`Server::Nxsha` → `sniff()`,
`RACE_BUDGET` 25 s). New Windows-only deps: `wry 0.57.3`, `webview2-com 0.39`, `windows 0.62`,
`windows-core 0.62`. A hidden WebView2 child view loads the embed page with Vortex Shield
blocking ads; `WebResourceRequested` (all frames) records the first `.m3u8`/master/`.mpd`/`.mp4`
request with its Referer/Origin/User-Agent/Cookie, and libmpv plays it.

Findings so far (debug runs with `VORTEX_DEBUG_SNIFF`):
- The page loads but **never calls `/api/servers`**. Its provider queue only starts when the
  page is not `hidden` and is `active`, so the off-screen view (bounds at -5000,-5000) is likely
  treated as hidden. Next: keep the view inside the window's client area (tiny, or covered by
  the egui surface), or keep it visible and clip it with `SetWindowRgn` like the old player did.
- A second run failed with `0x800700AA` ("resource is in use") creating the controller. The
  WebView2 data folder is `eframe::storage_dir(APP_ID)/sniffer` and ignores `VORTEX_APP_ID`;
  give it a per-run or per-profile folder and handle a busy folder.
- Not done: macOS/Linux sniffing (`SUPPORTED` is Windows-only), subtitles from Server 2,
  removing the debug request log once it works.

### 3. Anime: AniList only, never TMDB (user's explicit rule) — not started

The Android app (`VortexNewUI/.../features/vortex/AnilumosAnimeBackend.kt`) does anime fully
from AniList ids:
- Catalog, search and details: AniList GraphQL `https://graphql.anilist.co`; logos, backdrops
  and episodes: Konoha CDN (`cdn.jsdelivr.net/gh/anilifecommunity/media-index@main/data`) and
  ani.zip (`https://api.ani.zip/mappings?anilist_id=`).
- Streams, raced in order: "Anime Server 1 · Multi-Language" = Vortex Server 2 through ani.zip's
  `themoviedb_id` + season/episode (on desktop this waits for item 2); AniPm sub; AniChan sub;
  AnimeHeaven (direct mp4); then AniPm/AniChan dub. Labels: AniPm = Anime Server 2 (sub) /
  3 (dub), AniChan = 4 / 5, AnimeHeaven = 6.
- **AniPm works over plain HTTP** (checked with Aoashi, AniList 134732, ep 1):
  `ani.pm/api/anime/playback-bootstrap/anilist/{id}?ep={n}&lang=sub&core=0` →
  `settlarSelection` → `ani.pm/api/anime/settlar/session?selection=…&provider=anipm&ep=…&channel=sub&telemetry=0`
  → `embedUrl` (`t=` token) → `embed.settlar.io/api/embed/session?t=…` → `source` (HLS with
  subtitles inside). Headers: a Chrome mobile User-Agent and `Accept: application/json`.
- AniChan (`anichan.to`, session cookie from `POST /api/watch/session`) answered but returned
  no servers for Aoashi ep 1.
- Desktop today: the Anime page uses TMDB discover (`with_original_language=ja`) and
  `Title::is_anime()`; replace it with an AniList-backed section, details and episode list,
  and play through the anime servers above.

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
- GitHub warns that `actions/checkout@v4`, `upload-artifact@v4`, `download-artifact@v4`,
  `setup-python@v5` run on deprecated Node 20: bump them.
- The eSigner action is used as `sslcom/esigner-codesign@develop` with `override: true`; first
  signed run needs checking.
- Downloads were tested only against local test media, not real hosts.
- An Episodes panel appeared open unexpectedly in one player capture; not investigated.
