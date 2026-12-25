# Architecture

`link-anything` is an all-to-all cross-platform remote desktop, DOS-style dual-pane file commander, and cinema video streaming suite packaged into a single Rust binary (`link-anything`) with an embedded TypeScript/Vite Progressive Web App (PWA).

## Workspace Crates

| Crate | Purpose |
| --- | --- |
| `crates/link-protocol` | Shared wire messages (`SignalingMessage`, `ControlMessage`, `InputEvent`, binary `/ws/control` wire codecs `0x05`/`0x06`, file/video DTOs), Ed25519 identity/challenge-response helpers, 10-digit pairing code normalization, and SRT/ASS/SMI → WebVTT subtitle converters. |
| `crates/link-capture` | Cross-platform screen capture (Windows DXGI Desktop Duplication + GDI, Linux Wayland Portal/PipeWire + X11 RandR, macOS CoreGraphics, Headless), audio loopback, dedicated OS input injection, hardware H.264 encoders (`h264_amf`, `h264_nvenc`, `h264_qsv`, `h264_videotoolbox`, `h264_vaapi`, `OpenH264`) with automatic HW self-recovery, adaptive Tile/JPEG encoders, and `doctor` diagnostics. |
| `crates/link-relay` | Self-hostable Axum WebSocket rendezvous & WebRTC signaling relay with 10-digit room routing, per-IP rate limiting, and `/ice-config`. Experimental: no viewer in this repository connects through it yet. |
| `crates/link-host` | Main Native GUI (`egui`/`eframe`), headless host daemon, HTTP/HTTPS + WebSocket server, embedded trilingual PWA (`rust-embed`), Control Island `InputExecutor`, WebRTC session manager, mDNS LAN + Tailscale discovery, streaming sandboxed file server, video Range/transmux server, and CLI client. |
| `web/` | Trilingual (`en` / `ko` / `zh`) TypeScript + Vite PWA embedded directly into `link-anything`. |

## Control Island + Disposable Video (`v0.4.0+`)

To eliminate input freezes under video congestion or WAN jitter, `link-anything` strictly decouples input control from media transport:

1. **Dedicated `/ws/control` Binary Channel**: Compact binary frames (`15B` mouse move, `17B` atomic click-with-position Motion Barrier, `14B` ACK) over `TCP_NODELAY` sockets.
2. **Dedicated OS Thread (`link-input-island`)**: Executes OS input injection off the async Tokio runtime, coalescing high-frequency mouse moves while preserving exact click/key ordering (`110 µs` p50 / `542 µs` p99 host execution).
3. **Video Budget Governor**: Drops stale frames on backpressure rather than queueing latency; video never blocks control.
4. **Hardware Encoder Auto-Recovery**: Detects transient GPU encoder stalls and recovers hardware acceleration automatically with exponential backoff.

## DOS Dual-Pane File Commander (`v0.5.0+`)

- **Left Pane**: Direct local OS filesystem browsing (drives/roots, breadcrumbs, `..`, search, sort, mkdir/rename/delete).
- **Right Pane**: Connected remote device browsing via `/api/files/*` with server-enforced `allow_file_write` guard.
- **Streaming Transfers**: Multi-GB uploads and downloads stream directly to/from disk (`DefaultBodyLimit::disable()` on authenticated `/api/files/upload`, `ReaderStream` multipart upload, chunked download) with recursive directory support and cross-OS canonical path handling.

## Streaming (`v0.7.0+`)

```
capture thread → encoder worker → broadcast ring → one task per viewer → video backlog → socket
```

- There is one encoder worker for every combination of display, format and quality that viewers use, and the fastest viewer sets its pace. Each viewer's own backlog drops what a slow link cannot take, so one viewer never slows down another.
- The backlog holds only pictures that the viewer can still decode. If something it needs was dropped, it asks for a full picture instead of sending a broken one.
- When the screen stops changing, the last change is encoded again until it has really left the encoder.
- Losing the capture (locked screen, unplugged display, restarted compositor) does not end the session. The host starts capturing again by itself and tells viewers in the meantime why there is no picture (`capture_state`).

## Security & Trust Model

See [SECURITY.md](../SECURITY.md).
