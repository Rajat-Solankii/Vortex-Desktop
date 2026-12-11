<div align="center">

  <img src="composeApp/src/desktopMain/resources/icons/vortex-app-icon-transparent.png" alt="Vortex" width="112" />

  <h1>Vortex Desktop</h1>

  <p>
    A free, open-source media client for Windows, macOS, and Linux.
    <br />
    Browse movies, series, and anime with Kotlin &amp; Compose Multiplatform, local profiles, and native playback via <code>libmpv</code>.
  </p>

  <p>
    <a href="https://github.com/Rajat-Solankii/Vortex-Desktop/releases">Releases</a> ·
    <a href="https://github.com/Rajat-Solankii/Vortex-Desktop/actions/workflows/desktop.yml">Desktop Builds</a> ·
    <a href="./LICENSE">GPL-3.0 License</a>
  </p>

</div>

---

## Features

- **Cross-Platform Desktop App:** Built with Kotlin Multiplatform and Compose Multiplatform targeting Windows (`x64`), macOS (`arm64` &amp; `x86_64`), and Linux (`x64`).
- **Catalogs &amp; Discovery:** Home rows, trending shelves, customizable genre rows, `Discover` (`All` across Movies, Series &amp; Anime + `Surprise me`), Episode Calendar, trailers, cast, and title details powered by Cinemeta (`v3-cinemeta.strem.io`) and AniList.
- **Native Playback &amp; Companion View:** Embedded `libmpv` playback starting in an in-app 16:9 companion view (server switcher, seasons/episodes, trailers, cast, recommendations) with one-click full landscape mode, live mid-playback server switching, staggered mirror racing, and sandboxed WebView fallback.
- **Profiles, Library &amp; Continue Watching:** Up to 6 local profiles (with optional PIN lock &amp; security questions), Library bookmarks, Watch Progress persistence, Settings Hub, and configurable optional addons (`Sources` / Stremio addons).
- **Automated Multi-Platform Builds:** Every push to `main` builds Windows, macOS, and Linux installers/archives in GitHub Actions and publishes builds to Telegram.

---

## Get Vortex Desktop

Download packages from [GitHub Actions artifacts](https://github.com/Rajat-Solankii/Vortex-Desktop/actions/workflows/desktop.yml) or [GitHub Releases](https://github.com/Rajat-Solankii/Vortex-Desktop/releases):

- **Windows (`x64`):** `.msi` installer (`Vortex-Windows-x64-*.msi`) or portable `.zip` (`Vortex-Windows-x64-*-portable.zip`)
- **macOS (`arm64` / `x86_64`):** `.dmg` disk image (`Vortex-macOS-arm64-*.dmg`, `Vortex-macOS-x86_64-*.dmg`)
- **Linux (`x64`):** `.deb` package (`Vortex-Linux-x86_64-*.deb`) or `.AppImage` (`Vortex-Linux-x86_64-*.AppImage`)

> **Note:** Vortex Desktop is under active development. Expect breaking changes between alpha builds.

---

## Build from Source

```bash
git clone https://github.com/Rajat-Solankii/Vortex-Desktop.git
cd Vortex-Desktop
git lfs pull
```

### Run the app

macOS / Linux:

```bash
./gradlew :composeApp:run
```

Windows PowerShell:

```powershell
.\gradlew.bat :composeApp:run
```

### Run tests

```bash
./gradlew :composeApp:desktopTest
```

### Package the app

Build a release package for your current OS:

```bash
./gradlew :composeApp:packageReleaseDistributionForCurrentOS
```

Platform-specific packaging:

- **Windows PowerShell (`.msi`):**

  ```powershell
  .\gradlew.bat :composeApp:packageReleaseMsi
  ```

- **macOS (`.dmg`):**

  ```bash
  ./scripts/build-macos-release-dmgs.sh --package-only
  ```

- **Linux (`.deb` / `.AppImage`):**

  ```bash
  ./gradlew :composeApp:packageReleaseDeb :composeApp:packageReleaseAppImage
  ```

---

## Automated CI Builds &amp; Telegram Publishing

[Desktop builds](.github/workflows/desktop.yml) runs on every push to `main` (or manual dispatch), compiles Windows, macOS (`arm64` + `x86_64`), and Linux (`.deb` + `.AppImage`) packages, and posts builds to Telegram via `.github/scripts/publish_telegram.py`.

Optional repository secrets:
- **Telegram upload:** `TELEGRAM_API_ID`, `TELEGRAM_API_HASH`, `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`, and optional `TELEGRAM_THREAD_ID`.
- **Optional integrations:** `VORTEX_DESKTOP_LOCAL_PROPERTIES_BASE64` (or `NUVIO_DESKTOP_LOCAL_PROPERTIES_BASE64`), `TMDB_API_KEY`, `TRAKT_CLIENT_ID`, `TRAKT_CLIENT_SECRET`, `MDBLIST_CLIENT_ID`, `SENTRY_DESKTOP_DSN`.

---

## Credits

Vortex Desktop is built on the open-source **[Nuvio Desktop](https://github.com/NuvioMedia/NuvioDesktop)** foundation by **NuvioMedia** and its contributors. Huge thanks to the Nuvio team for the desktop player engine and Compose Multiplatform architecture. Upstream copyright notices are preserved under the GNU General Public License v3.0.

---

## Legal &amp; Disclaimer

1. **Software License (GPL-3.0):** This project is free software redistributed under the [GNU General Public License v3.0](./LICENSE). Anyone receiving binaries or source builds has the right to obtain, inspect, modify, and redistribute the corresponding source code under the same GPL-3.0 terms.
2. **No Warranty:** Per **GPL-3.0 Sections 15–16**, this software is provided **"AS IS"**, without warranty of any kind, express or implied.
3. **Third-Party Services &amp; Content:** Vortex Desktop is a media player and metadata client. This repository does not host, store, or distribute media files. Any external catalog services, trackers, or add-on endpoints queried by users are operated by independent third parties and remain the responsibility of their respective operators and users.
4. **Maintainer:** Maintained by **Rajat Solanki** (`@Rajat-Solankii`).

---

<p align="center">Made with 💖 by <a href="https://github.com/Rajat-Solankii">Rajat Solanki</a></p>
