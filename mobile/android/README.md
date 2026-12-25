# Link Anything for Android

Native Android viewer for [Link Anything](../../README.md) hosts: remote desktop, file explorer and
video streaming on phones, tablets and Chromebooks. It is a Kotlin app that loads the host's own
**Studio web UI**. The UI is always served by the host you connect to, so it always matches that
host's version. On top of the web UI the app adds native discovery, TLS trust and keyboard handling.

| | |
| :--- | :--- |
| Application ID | `com.sayahlee.linkanything` (set once in [`gradle.properties`](gradle.properties)) |
| Min / target SDK | 29 (Android 10) / 36 (Android 16) |
| Version name | follows `[workspace.package].version` in the root `Cargo.toml` |
| Languages | English, 한국어, 简体中文 (per-app language supported) |

## Features

- **Finding the PC**
  - The first steps, with a button that sends the download link of the PC version, until this device
    has connected once.
  - LAN discovery through `NsdManager` for `_link-anything._tcp`. It reads the TXT records
    (`host_id`, `name`, `os`, `tls`, `version`) published by `crates/link-host/src/discovery.rs`.
  - Manual entry of an IP, host name, Tailscale IP or URL. If you leave out the scheme and port, the
    app uses `http` and port `8484`. A PC that encrypts (`--tls`) sends the app on to `https`, and the
    list then remembers that address.
  - QR scanning (ZXing, on-device) of the URL shown by `link-anything host` or the desktop GUI.
  - A list of recent PCs with their names, and whether they are on. Long-press an entry to remove it or
    to forget its trusted certificate.
  - A `linkanything://connect?url=<encoded url>` deep link.
- **Viewer**
  - Immersive full screen. Swipe from the edge to show the system bars for a moment.
  - The screen stays on, and the layout adapts to display cutouts and the on-screen keyboard.
  - All orientations, multi-window and Chromebooks are supported.
  - **Hardware keyboard pass-through.** Android does not turn unhandled physical-keyboard keys into
    focus navigation (Tab/arrows), Back (Esc) or menu shortcuts (Ctrl+…). Those keys stay with the
    host. Hangul and other IME composition still works.
  - **Self-signed TLS (`--tls`).** You confirm the certificate's SHA-256 fingerprint once in a
    dialog. After that, that exact certificate is pinned for that `host:port`. If the certificate
    changes, the app warns you and does not accept it silently.
  - **Uploads.** `<input type=file>` opens the system document picker and supports picking multiple
    files.
  - **Downloads** are saved to the public *Downloads* folder:
    - `DownloadManager` for http hosts and hosts with CA-trusted certificates;
    - an in-app transfer that accepts only the pinned certificate for self-signed hosts.
  - Element and video full screen, and recovery when the WebView renderer crashes.
  - If the PC does not answer, the error screen connects by itself as soon as it does.
  - **Back** closes what is open on the page first (a dialog, the keyboard, a menu, a folder), and asks
    before it disconnects. The page decides this in `window.linkAnythingBack` (`web/src/back.ts`).
  - The phone's name is filled in as the default device name in the pairing form.
- Adaptive launcher icon with a themed monochrome layer, and an AndroidX SplashScreen.
  Both are derived from `web/public/icon.svg`.

Pairing works the same as in a browser: scan the QR code or enter the 10-digit code shown on the PC,
then choose **Approve** on the PC. That is needed once per device.

## Build

Requirements: JDK 21 and the Android SDK (platform 36, build-tools 36). The Gradle wrapper (9.8.2)
downloads everything else.

```bash
cd mobile/android
./gradlew :app:testDebugUnitTest :app:lintRelease :app:assembleDebug   # debug APK, tests, lint
```

### Signed release

The upload keystore is **never** stored in this repository. Gradle reads it from environment
variables:

| Variable | Meaning |
| :--- | :--- |
| `LINK_ANYTHING_UPLOAD_KEYSTORE` | absolute path to the PKCS12 upload keystore |
| `LINK_ANYTHING_UPLOAD_STORE_PASSWORD` | keystore password |
| `LINK_ANYTHING_UPLOAD_KEY_ALIAS` | key alias (default `upload`) |
| `LINK_ANYTHING_UPLOAD_KEY_PASSWORD` | key password (defaults to the store password) |
| `LINK_ANYTHING_APP_ID` | optional application ID override |

```bash
set -a; . /path/outside/repo/signing.env; set +a
./gradlew :app:bundleRelease :app:assembleRelease -PversionCode=1
# app/build/outputs/bundle/release/app-release.aab, app/build/outputs/apk/release/app-release.apk
```

Without `LINK_ANYTHING_UPLOAD_KEYSTORE`, release builds are produced unsigned.

## CI and Google Play

[`.github/workflows/android.yml`](../../.github/workflows/android.yml):

- **push / pull request** (paths `mobile/android/**`, pull requests also `web/src/**`): runs unit tests, release lint and builds the
  debug APK. Then [`tools/emulator/check.mjs`](tools/emulator/check.mjs) uses the app on an emulator
  like a person would, with a real host that shares a small stand-in desktop. Its pictures are in the
  `emulator` artifact of the run. These jobs use **no secrets**.
- **workflow_dispatch only**: builds the signed AAB and APK (`versionCode = run_number × 1000`) and
  verifies them with `apksigner` and `jarsigner`. It can also upload to a Play track
  (`internal|alpha|beta|production`, `draft|completed`) with
  [`tools/play_upload.py`](tools/play_upload.py).

The workflow uses these repository secrets: `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`,
`ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` and `PLAY_SERVICE_ACCOUNT_JSON`.

> [!IMPORTANT]
> The Google Play Developer API cannot create an app or accept an app's **first** bundle. Do this
> once in Play Console:
>
> 1. Create the app `com.sayahlee.linkanything`. Opt in to Play App Signing; the default is fine.
> 2. Upload the first signed `app-release.aab` to the **Internal testing** track.
> 3. Grant the release service account access to the app (*Users and permissions*).
>
> After that, the `android` workflow (or `tools/play_upload.py`) handles every later release.

Store listing texts (en-US, ko-KR, zh-CN), the privacy policy and the graphics are in
[`store/`](store/). Regenerate the graphics with `python3 tools/render_store_graphics.py`.

### Play Console declarations

- **Data safety**:
  - No data is collected or shared.
  - Everything stays on the device or goes only to the user's own host.
  - No account is required.
- **Camera** is optional and used only to scan the host's QR code.
- **Cleartext traffic** is enabled because hosts listen on LAN or Tailscale addresses and serve plain
  HTTP by default. Only system CAs are trusted; self-signed hosts need the user's explicit, pinned
  approval.
- **Ads**: none.
- **Target audience**: adults (13+); the app is not designed for children.
