<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/hero-light.svg">
  <img alt="Link Anything Studio Edition" src="docs/assets/hero-dark.svg" width="100%">
</picture>

<br/>

**English** · [한국어](README.ko.md) · [简体中文](README.zh-CN.md)

[![Release](https://img.shields.io/github/v/release/yazzang-homelab/link-anything?style=for-the-badge&color=1d5fd1&label=Release)](https://github.com/yazzang-homelab/link-anything/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yazzang-homelab/link-anything/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/yazzang-homelab/link-anything/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/License-MIT%20%7C%20Apache--2.0-0f8a7e?style=for-the-badge)](LICENSE-MIT)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-e2701f?style=for-the-badge&logo=rust&logoColor=white)](Cargo.toml)
[![Platforms](https://img.shields.io/badge/Platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20PWA-6366f1?style=for-the-badge)](#05--platform-matrix--quickstart)

<br/>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/kpi-strip-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/kpi-strip-light.svg">
  <img alt="Link Anything Key Metrics" src="docs/assets/kpi-strip-dark.svg" width="100%">
</picture>

</div>

---

## 01 · End-to-End Architecture

**Link Anything** unifies **ultra-low-latency remote desktop**, a **DOS-style dual-pane file commander**, and **cinema video streaming** into **one self-contained Rust binary** with an embedded trilingual Progressive Web App (PWA) — with **zero cloud lock-in** and **zero vendor accounts**.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-e2e-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/architecture-e2e-light.svg">
  <img alt="End-to-End Architecture" src="docs/assets/architecture-e2e-dark.svg" width="100%">
</picture>
</div>

| Layer | Design Principle | Implementation |
| :--- | :--- | :--- |
| **Control Island** | Input is sacred — never blocked by video | Dedicated `/ws/control` binary channel (`15B` move · `17B` atomic click-with-pos), `TCP_NODELAY`, isolated OS thread (`link-input-island`) |
| **Disposable Video** | Drop stale frames, never queue latency | `VideoBudgetGovernor`, hardware H.264 (`AMF`, `NVENC`, `QSV`, `VideoToolbox`, `VA-API`, `OpenH264`) with automatic GPU self-recovery |
| **Dual-Pane Files** | Classic DOS productivity, streaming scale | Left = Local Host, Right = Remote Device, marquee box select, cross-pane drag & drop, recursive multi-GB streaming |
| **Zero-Trust Auth** | Direct LAN / Tailscale / self-hosted WAN | 10-digit one-time pairing code (`XXXXX-XXXXX`), Ed25519 device identity (`0600`), optional `--tls`, canonical path sandboxing |

---

## 02 · Studio UI Showcase

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-window.png" alt="The window on the computer" width="100%"/>
      <br/><sub><b>On the computer</b> · one address, one QR code, and what connected devices may do</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-phone.png" alt="The computer on a phone" width="100%"/>
      <br/><sub><b>On the phone</b> · trackpad or direct touch, with the PC keys above the keyboard</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/assets/preview-files.png" alt="Files in the browser" width="100%"/>
      <br/><sub><b>Files</b> · browse, preview, upload and download, also several at once</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/assets/preview-auth.png" alt="Pairing in the browser" width="100%"/>
      <br/><sub><b>Pairing</b> · scan the QR code, or type the 10 digits</sub>
    </td>
  </tr>
</table>

---

## 03 · DOS Dual-Pane File Commander

Transfer files and entire folder trees bidirectionally between your **Local Host (Left)** and **Connected Remote Device (Right)** with zero RAM spikes, marquee rubber-band selection, cross-pane drag-and-drop, and classic Norton/Midnight Commander shortcuts.

<div align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/dos-commander-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/dos-commander-light.svg">
  <img alt="DOS Dual-Pane File Commander" src="docs/assets/dos-commander-dark.svg" width="100%">
</picture>
</div>

| Shortcut | Action |
| :--- | :--- |
| `Tab` | Switch active pane (**Local ↔ Remote**) |
| `↑` / `↓` / `PgUp` / `PgDn` / `Home` / `End` | Navigate cursor (`Shift` extends range selection) |
| `Space` / `Insert` | Toggle mark on focused item and advance cursor |
| `Ctrl+A` / `Esc` | Select all items / cancel dialog or clear selection |
| `Enter` / `Backspace` | Open folder (`..` parent) / go up one directory |
| `F5` | **Copy / Transfer** selected items to opposite pane (recursive folders supported) |
| `F2` / `F6` | Inline rename focused item |
| `F7` | Create new folder in active pane |
| `F8` / `Delete` | Delete selected items (with confirmation banner) |
| `Ctrl+R` | Refresh both panes |
| **Mouse Drag** | Drag inside pane for **marquee box selection** · Drag across panes to **transfer** · Drop OS files/folders to **upload** |

---

## 04 · Key Capabilities & Measured Performance

### Control Island Live Benchmark *(Tailscale DERP WAN)*

| Metric | Measured Result |
| :--- | :--- |
| **Host Input Execution (`p50` / `p99`)** | **`110 µs`** / **`542 µs`** |
| **Input → ACK RTT (`p50` / `p99`)** | **`67 ms`** / **`122 ms`** |
| **Input Stalls Under Heavy Video Load** | **`0` stalls** |
| **Binary Control Wire Size** | **`15 B`** mouse move · **`17 B`** click-with-pos · **`14 B`** ACK |
| **Hardware Capture & Encode** | Windows **DXGI + AMF / NVENC / QSV**, Linux **PipeWire / X11 + VA-API**, macOS **CoreGraphics + VideoToolbox**, **OpenH264** fallback |

### Additional Built-In Modules

- **Cinema Video Streaming**: Auto-discovers `.mp4`, `.mov`, `.mkv`, `.webm`, `.avi`, `.m4v` across shared roots with HTTP `Range` (`206 Partial Content`), live `ffmpeg` fMP4 transmuxing, automatic **SRT / ASS / SMI → WebVTT** subtitle conversion in any common encoding, PiP, and playback resume.
- **Multi-Controller Collaboration**: Connect multiple viewers to one host with **Everyone can control**, **One at a time**, or **Person at the PC first**, where viewers wait while someone uses the computer itself (Windows, macOS, X11, GNOME, and Wayland desktops with `ext-idle-notify` such as KDE and sway). Individual devices can be limited to **Watch only**.
- **Made for Phones and Tablets**: Trackpad or direct touch (tap to click, two fingers to scroll or right-click, long press to drag, pinch to zoom), a row with Ctrl, Alt, Win, arrows and F1–F12 above the phone keyboard, your own shortcuts, and typing in any language, also Korean while a word is still being composed.
- **Connections That Come Back**: After a lost network, a locked screen or a restart of the PC, the picture returns by itself, and until then the viewer says what is wrong. The computer stays awake while someone is connected.

---

## 05 · Platform Matrix & Quickstart

| Host \ Viewer | Linux | macOS | Windows | iOS / iPadOS (app or browser) | Android (app or browser) |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Linux** (Wayland Portal/PipeWire, X11, Headless) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **macOS** (CoreGraphics + CGEvent + VideoToolbox) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Windows** (DXGI + GDI + SendInput + AMF/NVENC/QSV) | ✅ | ✅ | ✅ | ✅ | ✅ |

### Option A · Download Prebuilt Binaries (Recommended)

Get the latest version from [**GitHub Releases**](https://github.com/yazzang-homelab/link-anything/releases/latest):

- **Linux** x86-64 and ARM64: `.deb` for Debian 12+, Ubuntu 22.04+ and relatives, `.tar.gz` for others (glibc 2.35 or newer)
- **Windows** 10 / 11: `.zip`, nothing else to install
- **macOS** Apple Silicon and Intel: `.tar.gz`

Then open it on the computer you want to reach, choose **Start sharing**, scan the QR code with your phone, and choose **Approve** on the computer. From then on the phone connects right away. On the phone, use the browser or the [**iPhone / iPad app**](https://apps.apple.com/app/id6845082697). To reach the computer at any time, switch on **Start at login**.

### Option B · Build from Source

Requires Rust `1.89+` and a C++ compiler. On x86, also install [NASM](https://www.nasm.us) (`nasm` in `apt`, `dnf`, `pacman` and `brew`): without it the software video encoder is about three times slower. `web/dist` is pre-embedded, so Node/Bun is **not** required.

```bash
git clone https://github.com/yazzang-homelab/link-anything.git
cd link-anything
cargo build --release -p link-host
./target/release/link-anything doctor
```

*(Headless server build without GUI: `cargo build --release -p link-host --no-default-features`)*

### Launch Native Desktop GUI or Headless Host

```bash
# Launch Native Desktop Studio GUI (Linux / macOS / Windows)
link-anything

# Launch GUI and auto-start hosting
link-anything gui --start-host

# Headless CLI host daemon (prints 10-digit code, URLs & ASCII QR)
link-anything host --bind 0.0.0.0:8484 --tls

# From another terminal: show the pairing code, let a waiting device in, remove one
link-anything devices --code
link-anything devices --approve last
link-anything devices --revoke "My phone"

# Experimental: signaling relay. No viewer connects through it yet; from outside, use Tailscale
link-anything relay --bind 0.0.0.0:9443 --stun stun:stun.l.google.com:19302
```

---

## 06 · Platform Setup & Documentation

<details>
<summary><b>Linux (Wayland / PipeWire / uinput / systemd)</b></summary>

```bash
# .deb: installs the app, its icon, a user service, and access to input under Wayland
sudo apt install ./link-anything-*.deb

# Other packages: allow keyboard and mouse input under Wayland
echo 'KERNEL=="uinput", SUBSYSTEM=="misc", OPTIONS+="static_node=uinput", TAG+="uaccess"' \
  | sudo tee /etc/udev/rules.d/60-link-anything.rules
sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=uinput

# Installed from source: add the app icon
./deploy/linux/install-desktop.sh

# Run the host in the background, without its window (needs the .deb)
systemctl --user enable --now link-anything
```

- **Wayland ScreenCast**: Requires `xdg-desktop-portal` and `libpipewire-0.3.so.0` at runtime.
- **Audio Loopback**: Uses `pw-record` (PipeWire) or `parec` (PulseAudio).
- **Systemd Service**: See [`deploy/systemd/link-anything.service`](deploy/systemd/link-anything.service).

</details>

<details>
<summary><b>macOS &amp; Windows Setup</b></summary>

- **macOS**: The app asks for **Screen Recording** and **Accessibility** when it needs them; both are in *System Settings → Privacy & Security*. The window says so when one is missing. The download is not notarized by Apple; if macOS refuses to open it, run `xattr -d com.apple.quarantine link-anything` once.
- **Windows**: Allow `link-anything.exe` through Windows Defender Firewall for Private networks. The download is not signed; if SmartScreen appears, choose *More info → Run anyway*. Hardware H.264 (`AMF`, `NVENC`, `QSV`) is auto-detected when `ffmpeg` is available on `PATH`.

</details>

<details>
<summary><b>Access from outside your network</b></summary>

Install [Tailscale](https://tailscale.com) on both devices; Link Anything finds the computers in your tailnet by itself. The signaling relay (`link-anything relay` or [`deploy/cloudflare-worker/`](deploy/cloudflare-worker/README.md)) is experimental: hosts can register with it, but no viewer connects through it yet.

</details>

### Documentation & Community

- [Architecture & Backends](docs/ARCHITECTURE.md) · [HTTP / WebSocket / WebRTC Protocol](docs/PROTOCOL.md)
- [Contributing Guide](CONTRIBUTING.md) · [Security Policy](SECURITY.md)

### License

Dual-licensed under either **MIT** ([LICENSE-MIT](LICENSE-MIT)) or **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE)) at your option.

The programs contain a JPEG encoder that is based in part on the work of the Independent JPEG Group.
