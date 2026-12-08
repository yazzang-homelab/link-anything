# Architecture

`link-anything` is an all-to-all cross-platform remote desktop, sandboxed file explorer, and cinema video streaming suite packaged into a single Rust binary (`link-anything`) with an embedded TypeScript/Vite Progressive Web App (PWA) viewer.

## Workspace Crates

| Crate | Purpose |
| --- | --- |
| `crates/link-protocol` | Shared wire messages (`SignalingMessage`, `ControlMessage`, `InputEvent`, file/video DTOs), Ed25519 identity/challenge-response helpers, 10-digit pairing code normalization, and SRT/ASS -> WebVTT subtitle converters. |
| `crates/link-capture` | Cross-platform screen capture, audio loopback capture, input injection, clipboard abstraction, OpenH264 H.264 Annex-B encoder, adaptive JPEG encoder, and system diagnostic checks (`doctor`). |
| `crates/link-relay` | Self-hostable Axum WebSocket rendezvous & WebRTC signaling relay with 10-digit room routing, per-IP rate limiting, and `/ice-config`. |
| `crates/link-host` | Main CLI & daemon binary (`link-anything`) hosting the HTTP/HTTPS + WebSocket server, embedded PWA (`rust-embed`), WebRTC session manager, mDNS LAN discovery, sandboxed file server, video Range/transmux server, and CLI client (`connect`, `devices`, `doctor`). |
| `web/` | Lightweight vanilla TypeScript + Vite PWA embedded directly into `link-anything`. |

## Platform Backends (`link-capture`)

### Linux
- **Wayland**: Pure-Rust `zbus` client for `org.freedesktop.portal.ScreenCast` + dynamic `libloading` binding to `libpipewire-0.3.so.0` (zero `-dev` header build dependency).
- **X11 / Xwayland**: Pure-Rust `x11rb` RandR multi-monitor enumeration, `GetImage` capture, and `XTest` input injection.
- **Headless**: Synthetic multi-display test-pattern generator for CI and headless servers.
- **Input**: Tiered `/dev/uinput` virtual keyboard+absolute pointer -> `x11rb` XTest -> `xdotool` fallback, with explicit Han/Yeong (`KEY_HANGEUL` / `XK_Hangul`) support.
- **Audio**: `pw-record` PipeWire monitor stream (`48 kHz` stereo `s16le`) with `parec` PulseAudio fallback.
- **Clipboard**: `wl-copy`/`wl-paste` -> `xclip` -> `xsel` -> memory fallback.

### macOS
- **Screen**: CoreGraphics `CGDisplay::active_displays()` + `CGDisplay::image()`.
- **Input**: `CGEvent` mouse, scroll wheel, keyboard, and IME toggle.
- **Clipboard**: `pbcopy` / `pbpaste`.

### Windows
- **Screen**: Win32 `EnumDisplayMonitors` + GDI `BitBlt` / `GetDIBits` top-down BGRA capture.
- **Input**: Win32 `SendInput` (`MOUSEEVENTF_VIRTUALDESK`, `KEYEVENTF_UNICODE`, `VK_HANGUL`).
- **Clipboard**: Win32 `CF_UNICODETEXT` clipboard APIs.

## Security & Trust Model

1. **Pairing**: Hosts generate a random 10-digit pairing code (`XXXXX-XXXXX`) at startup. Failed attempts are rate-limited (5 failures -> 60-second IP lockout) and validated with constant-time comparison.
2. **Host Approval**: New pairing requests queue for host owner approval unless `--auto-approve` is explicitly configured.
3. **Trusted Device Auth**: CLI and native clients pair an Ed25519 keypair (`0600` on Unix) and authenticate future sessions via challenge-response signatures. Browser viewers receive random 256-bit bearer tokens.
4. **TLS**: Passing `--tls` generates a self-signed certificate via `rcgen` with SANs for `localhost`, `127.0.0.1`, and detected LAN IPs.
5. **File Sandboxing**: Every file/video endpoint canonicalizes requested paths and rejects traversal (`..`), NUL bytes, and symlinks pointing outside configured `shared_roots`.
6. **Granular Host Permissions**: `allow_remote`, `allow_files`, `allow_file_write`, `allow_clipboard`, and `allow_audio` are enforced server-side.
