# Link Anything

**All-to-all cross-platform remote desktop, sandboxed file explorer, and cinema video streaming in a single Rust binary + embedded PWA.**

Connect **Linux ↔ Linux**, **macOS ↔ Linux**, **Windows ↔ macOS**, **Windows ↔ Linux**, **iOS / iPadOS / Android → Any Computer**, all without proprietary cloud lock-in or vendor accounts.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

> Korean documentation: [README.ko.md](README.ko.md)

---

## Features

- **Low-Latency Remote Desktop**
  - **WebRTC H.264** (`OpenH264` Constrained Baseline `42e01f`) + **automatic WebSocket MJPEG + PCM16 audio fallback** when P2P ICE is blocked.
  - Multi-monitor enumeration and live switching across Linux (Wayland Portal + PipeWire / X11 RandR), macOS (`CoreGraphics`), and Windows (`EnumDisplayMonitors` + GDI).
  - Mobile-first touch trackpad (1-finger move, tap click, 2-finger tap right-click, 2-finger scroll, long-press drag, pinch zoom), direct touch, desktop mouse / pointer lock, virtual keyboard, customizable shortcut bar, and explicit **한/영 (Han/Yeong)** IME toggle.
  - Live system audio loopback on Linux via PipeWire (`pw-record`) / PulseAudio (`parec`).
  - Bidirectional host/viewer clipboard synchronization.

- **Independent Sandboxed File Explorer**
  - Browse shared roots without starting a screen stream.
  - Canonical path sandboxing (rejects `..`, NUL bytes, and symlinks escaping shared roots).
  - Previews for images, PDFs, and text/code/markdown files.
  - HTTP `Range` resumable downloads, multipart uploads, folder pinning (favorites), search, sorting, mkdir, rename, and delete (guarded by host write permission).

- **Cinema Video Streaming**
  - Auto-discovers `.mp4`, `.mov`, `.mkv`, `.webm`, `.avi`, and `.m4v` files across shared roots.
  - HTTP `Range` (`206 Partial Content`) seeking + optional on-the-fly `ffmpeg` fragmented-MP4 transmuxing for MKV/AVI.
  - Sidecar subtitle auto-detection with built-in **SRT & ASS/SSA → WebVTT** conversion.
  - Picture-in-Picture, playback speed controls, and automatic playback resume bookmarks.

- **Zero-Vendor-Lock Connectivity & Security**
  - **Native Cross-Platform Desktop GUI** (`link-anything` / `link-anything gui`) powered by `egui`/`eframe`: manage your host, copy 10-digit pairing codes/QR, approve waiting devices, auto-discover **LAN mDNS + Tailscale peers**, control remote desktops natively, browse/download files, and inspect `doctor` diagnostics.
  - **10-digit one-time pairing codes** (`XXXXX-XXXXX`) with constant-time validation, per-IP rate limiting (5 failures → 60s lockout), and host approval queue (`--auto-approve` optional).
  - **Ed25519** device identity (`0600`) for passwordless trusted CLI/GUI/peer re-authentication.
  - **mDNS LAN discovery** (`_link-anything._tcp.local.`) and optional **Tailscale peer detection** (`tailscale status --json`).
  - Optional self-signed **TLS (`--tls`)** via `rcgen` + `rustls`.
  - Self-hostable **WebSocket signaling relay** (`link-anything relay`) and optional Cloudflare Worker Durable Object template (`deploy/cloudflare-worker/`).

---

## Platform Matrix

| Host \ Viewer | Linux | macOS | Windows | iOS / iPadOS (PWA) | Android (PWA) |
| --- | :---: | :---: | :---: | :---: | :---: |
| **Linux** (Wayland Portal/PipeWire, X11, Headless) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **macOS** (CoreGraphics + CGEvent) | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Windows** (GDI + SendInput) | ✅ | ✅ | ✅ | ✅ | ✅ |

---

## Quickstart

### 1. Build from Source

Requires Rust (`1.83+`). Node/Bun is **not** required to compile Rust because the built `web/dist` PWA bundle is already embedded!

```bash
git clone https://github.com/yazzang-homelab/link-anything.git
cd link-anything
cargo build --release -p link-host
./target/release/link-anything doctor
```

(For headless servers without GUI support, pass `--no-default-features` to `cargo build`.)

### 2. Launch the Native Desktop GUI (Linux / macOS / Windows)

Running `link-anything` with no arguments (or double-clicking `link-anything.exe` on Windows) launches the native desktop GUI:

```bash
./target/release/link-anything
# Or auto-start hosting on launch:
./target/release/link-anything gui --start-host
```

See [`deploy/linux/link-anything.desktop`](deploy/linux/link-anything.desktop) for Linux desktop launcher integration.

### 3. Start the Host from CLI (Headless / Daemon)

```bash
./target/release/link-anything host --bind 0.0.0.0:8484
```

The terminal prints:
- Your **10-digit pairing code**
- Local LAN URLs (`http://<lan-ip>:8484`)
- A scannable **ASCII QR code** for iPhone, iPad, or Android browsers

Optional flags:
- `--tls`: Enable HTTPS/WSS with an auto-generated self-signed certificate covering `localhost` and LAN IPs.
- `--auto-approve`: Skip per-device interactive approval after entering the 10-digit code.
- `--backend auto|portal|x11|headless`: Choose Linux capture backend explicitly.
- `--share /path/to/dir`: Share specific folders (can be passed multiple times; defaults to home directory).
- `--relay wss://relay.example.com/ws/relay`: Register with a self-hosted `link-anything relay` for WAN access.

### 3. Connect from Any Device

- **iPhone / iPad / Android / Desktop Browser**: Open the LAN URL (or scan the QR code), enter the 10-digit pairing code, and optionally **Add to Home Screen** to install as a standalone PWA.
- **CLI Client (Linux / macOS / Windows)**:
  ```bash
  link-anything connect http://192.168.1.50:8484 --open
  # Or via a self-hosted relay:
  link-anything connect 12345-67890 --relay wss://relay.example.com/ws/relay --open
  ```

### 4. Run Your Own WAN Signaling Relay (Optional)

```bash
link-anything relay --bind 0.0.0.0:9443 --stun stun:stun.l.google.com:19302
```

See [`deploy/cloudflare-worker/`](deploy/cloudflare-worker/README.md) for a free Cloudflare Workers + Durable Objects option, and [`deploy/systemd/link-anything.service`](deploy/systemd/link-anything.service) for Linux systemd user daemon setup.

---

## Platform Setup Notes

- **Linux Wayland Input (`/dev/uinput`)**:
  If `/dev/uinput` is not writable by your user, grant access to the `input` group:
  ```bash
  sudo usermod -aG input "$USER"
  echo 'KERNEL=="uinput", MODE="0660", GROUP="input"' | sudo tee /etc/udev/rules.d/99-link-anything-uinput.rules
  sudo udevadm control --reload-rules && sudo udevadm trigger
  ```
- **Linux Wayland ScreenCast**: Requires `xdg-desktop-portal` and your compositor's portal backend + `libpipewire-0.3.so.0` (loaded dynamically at runtime).
- **Linux Audio Loopback**: Uses `pw-record` (PipeWire) or `parec` (PulseAudio).
- **macOS**: Grant **Screen Recording** and **Accessibility** permissions in *System Settings → Privacy & Security*.
- **Windows**: Allow `link-anything.exe` through Windows Defender Firewall for Private networks.

---

## Documentation

- [Architecture & Backends](docs/ARCHITECTURE.md)
- [HTTP / WebSocket / WebRTC Protocol](docs/PROTOCOL.md)

## License

Dual-licensed under either **MIT** ([LICENSE-MIT](LICENSE-MIT)) or **Apache-2.0** ([LICENSE-APACHE](LICENSE-APACHE)) at your option.
