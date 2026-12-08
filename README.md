# Vortex Desktop

> **Work in progress.** See [HANDOFF.md](HANDOFF.md) for where the work stopped and what to do next.

**Vortex Desktop is licensed under the GNU General Public License, version 3 only (`GPL-3.0-only`).** The full license is in [LICENSE](LICENSE). Third-party assets and dependencies retain their own licenses.

A native Rust desktop app based on the streaming catalog of the Vortex website. It uses egui/eframe for Windows, Linux (X11 and Wayland), and macOS (Apple silicon and Intel).

The app follows the Vortex Android app's design: the same `#0D0D0D` page, `#1A1A1A` and `#222222` surfaces, white primary buttons, and a floating tab bar at the bottom with Home, Search, Library and Profile. Catalog pages (Movies, TV Shows, Anime, Dramas, Genres and more) open from the Browse chips on Search. Open Search with Ctrl+K on Windows/Linux, ⌘K on macOS, or `/`.

There is no account or sign-in. Instead, as in the Vortex app's no-account mode, Vortex keeps up to six local **profiles** on this device and asks "Who's watching?" at launch. Each profile has its own name, colour, library, watch history and recent searches. A profile can be locked with a 4-digit PIN, which is stored only as a salted SHA-256 hash; after five wrong tries the PIN screen waits 30 seconds. A forgotten PIN can't be recovered, but the profile can be deleted from the PIN screen. Switch or manage profiles from the avatar at the end of the navigation bar or from Settings, where you can also choose to open the last profile at launch (locked profiles still ask for their PIN). On first launch after updating, the existing library and history move into the first profile you create.

- **Home** has the website's hero: trending titles with their transparent title logos, **View details** and **Play now**, rotating every 8 seconds. Below it come Continue watching, Streaming hubs, Trending anime, Trending today, Popular movies, Bollywood blockbusters, Coming soon, K-dramas, Top rated TV shows, Turkish series, Chinese series and Filipino favorites, each with **View all**.
- **Catalog pages** (Movies, TV Shows, Anime, Dramas, Hollywood, Bollywood, K-Drama, Cartoons & Kids, genres and streaming hubs) sort by Popular, Top rated or Newest.
- **Title pages** show the logo, genres, year, rating and runtime or seasons over the artwork, with Play (or Resume) and Add to library. Series list their seasons and episodes. Trailers and clips, cast and recommendations follow. The player opens below the hero, with a server selector.
- **Search** searches as you type, with popular and recent searches. **Library** has your watchlist and watch history. **Settings** holds playback and appearance options.
- The footer links every catalog and opens the website's DMCA, terms and privacy pages. Set `VORTEX_SITE_URL` (at build time or launch) to point those links at another copy of the website.

Everything uses the Vortex catalog API, the same `/api/tmdb` backend as the Vortex app and website. Library and history are saved on this computer. Chinese, Japanese and Korean titles use an installed system font. The Linux player uses X11 or XWayland. Streaming hubs show US availability.

### Ad-free playback

Vortex Desktop plays streams in its own player, with no ads, pop-ups, or third-party pages. It uses the stream extraction from the Vortex app (`VortexMediaExtractor`): it reads the server's page over HTTP and finds the direct HLS or MP4 stream, the headers its CDN needs, and any subtitles. A small server on `127.0.0.1` passes the stream through with those headers, and the built-in native player (libmpv, drawn inside the app window) plays it. There is no web player.

- **Auto** races the servers and plays the first stream found. The server that last worked for a series goes first, then the fastest servers this session. Pick a server to use only that one.
- Opening a title finds its stream in the background, so Play usually starts at once. Found streams are reused for five minutes.
- If a stream stops working, the player switches to another CDN mirror of the same server. On Auto it then tries the next server, resuming from the same position.
- The player has quality, audio-language and subtitle menus. Keys: Space play/pause, ←/→ seek 10 s, ↑/↓ volume, F fullscreen, M mute, N next episode, 0–9 jump to that tenth.
- Continue Watching remembers your position and shows a progress bar. Playback resumes where you stopped, and the next episode can start automatically.

When no ad-free stream is found, **Use web player** opens the server's own page instead. Vortex Shield then blocks known ad and tracking requests and prevents pop-ups and off-list navigation. Turn off **Ad-free Vortex player** in Settings to always use the web players.

Use **Fullscreen** by the player to expand it, then **Exit fullscreen** to return to the title page. **Cast screen** opens the Windows wireless display picker, macOS Displays settings for AirPlay, or GNOME Network Displays on Linux. Screen mirroring requires a compatible receiver and, on Linux, `gnome-network-displays`.

## Build and run

Install a current stable Rust toolchain.

- **Windows** requires the MSVC C++ build tools and Windows SDK. Playback requires libmpv (`libmpv-2.dll` next to `vortex-desktop.exe`).
- **macOS** requires the Xcode command-line tools (`xcode-select --install`).
- **Debian/Ubuntu** requires a working OpenGL driver and desktop libraries. Install the build prerequisites with:

  ```sh
  sudo apt-get install build-essential pkg-config libgl1-mesa-dev libgtk-3-dev libwebkit2gtk-4.1-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-0 libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
  ```

On Debian/Ubuntu, the release executable needs the GTK 3, WebKitGTK 4.1, and XKB X11 runtime libraries (`libgtk-3-0`, `libwebkit2gtk-4.1-0`, and `libxkbcommon-x11-0`, or their distribution equivalents). The player uses GStreamer for decoding. Most streams are H.264 with AAC audio, so install the codecs too:

```sh
sudo apt-get install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav
```

The player says so when codecs are missing.

Set the catalog backend in your shell, then run from the desktop project directory. Use either the same `VORTEX_API_HOST` as the Vortex app (for example `https://your-vortex-host`, which becomes `https://your-vortex-host/api/tmdb`), or `VORTEX_CATALOG_API_URL` with the full HTTPS endpoint. Cargo embeds the value at compile time, so the app does not need it at runtime. A value set when the app launches overrides the built-in one.

```sh
VORTEX_API_HOST=https://your-vortex-host cargo run --locked
```

## Build release packages

Run the build script from the project directory. On Windows, use Git Bash with the MSVC build tools installed.

```sh
bash scripts/build-desktop.sh
```

The script runs the Rust tests with the locked dependencies, builds the release, and saves a `.tar.gz` archive under `target/packages`. The archive includes the executable or macOS `Vortex.app`, the GPL license, and the font license. macOS app bundles are ad hoc signed.

The [Desktop builds workflow](.github/workflows/desktop.yml) builds each system in its own job: **Windows x64** (an installer, `Vortex-Setup-windows-x64.exe`, and a portable zip), **macOS** Apple silicon and Intel (`.dmg`), and **Linux x64** (`.tar.gz`). It runs on pushes to `main`, on `v*` tags, and manually from **Actions → Desktop builds → Run workflow**. Download the packages from the run's **Artifacts** section. Builds from a public repository use a placeholder endpoint, so those packages cannot load the catalog. For a package with catalog access, build locally with `VORTEX_API_HOST` or `VORTEX_CATALOG_API_URL` set, or configure either one as an Actions secret in a private repository.

Tags and manual runs also post the packages to a Telegram channel through Telegram's API (`api_id` and `api_hash` from [my.telegram.org](https://my.telegram.org), logged in as a bot), which allows files up to 2 GB. Add the bot to the channel as an admin and set the `TELEGRAM_API_ID`, `TELEGRAM_API_HASH`, `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID` (`@channel` or `-100…`) secrets. Without them the post is skipped.

### Signing

Unsigned builds still work, but Windows SmartScreen shows "Windows protected your PC" and macOS Gatekeeper blocks the app. Signing needs a certificate issued in the publisher's name; the workflow signs automatically once these secrets exist:

- **Windows**: an OV code signing certificate from SSL.com with eSigner cloud signing (`ES_USERNAME`, `ES_PASSWORD`, `ES_CREDENTIAL_ID`, `ES_TOTP_SECRET`). The app and the installer are signed and timestamped. SmartScreen warnings fade as the signed downloads build reputation. Set the `VORTEX_PUBLISHER` Actions variable to the publisher name the installer shows.
- **macOS**: an Apple Developer Program membership. Export the *Developer ID Application* certificate as a `.p12` and save it base64-encoded as `MACOS_CERTIFICATE_P12` with `MACOS_CERTIFICATE_PASSWORD`; add `APPLE_ID`, `APPLE_TEAM_ID` and an app-specific password as `APPLE_APP_PASSWORD` to notarize the disk image.
- **Linux** packages are not signed.

The build setting keeps the URL out of the source files. The installed app’s network requests can reveal the destination, so API access control must be enforced by the server.

## Third-party attribution

The app icon and logo are the Vortex website's round logo. Its stream extraction is ported from Vortex Mobile's `VortexMediaExtractor`. The bundled Inter font is covered by the [SIL Open Font License](assets/Inter-OFL.txt).
