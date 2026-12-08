# Wire Protocol & HTTP API Specification

## Authentication & Pairing

- `GET /api/health` (public): `{ "status": "ok", "version": "0.1.0", "os": "linux" }`
- `POST /api/auth/pair` (public):
  - Request: `{ "code": "12345-67890", "device_id": "...", "device_name": "...", "os": "ios", "public_key_b64": "..." }`
  - Response: `{ "status": "approved", "token": "...", "host": { ... } }` or `{ "status": "pending", "request_id": "..." }`
- `GET /api/auth/pair/status?request_id=...` (public): polls approval status and returns `token` once approved.
- `POST /api/auth/challenge` & `POST /api/auth/verify` (public): Ed25519 challenge-response for registered trusted devices.
- All `/api/host`, `/api/files/*`, `/api/video/*`, `/api/remote/*`, `/api/devices/*`, `/api/settings/*`, `/api/discovery/*`, and `/ws/remote` endpoints require `Authorization: Bearer <token>` or `?token=<token>`.

## Remote Desktop Transport

1. **WebRTC H.264 (`POST /api/remote/webrtc/offer`)**:
   - Viewer sends an SDP offer containing a `video` transceiver (`recvonly`) and a `control` DataChannel.
   - Host responds with an SDP answer and streams H.264 Constrained Baseline (`profile-level-id=42e01f;packetization-mode=1`) encoded via OpenH264.
2. **Adaptive WebSocket Fallback (`GET /ws/remote`)**:
   - Text frames: JSON-encoded `ControlMessage` (`input`, `select_display`, `set_quality`, `request_keyframe`, `clipboard_set`, `clipboard_get`, `clipboard_data`, `set_audio`, `toggle_ime`, `stats`, `ping`, `pong`, `switch_transport`).
   - Binary frames from host:
     - Video JPEG frame: `[0x01, width: u16 BE, height: u16 BE, timestamp_ms: u64 BE, jpeg_bytes...]`
     - Audio PCM16 frame: `[0x02, sample_rate: u32 BE, channels: u8, pcm_s16le_bytes...]`

## Relay Signaling Protocol (`GET /ws/relay`)

JSON messages tagged by `"type"`:
- `register_host` / `host_registered`
- `join_room` / `peer_joined`
- `offer`, `answer`, `ice_candidate`
- `ping` / `pong`
- `relay_error`

## File Explorer & Cinema Video Endpoints

- `GET /api/files/roots`
- `GET /api/files/list?path=...&sort=name|size|mtime&q=...`
- `GET /api/files/favorites`, `POST /api/files/favorites`, `DELETE /api/files/favorites?path=...`
- `GET /api/files/thumbnail?path=...&size=256`
- `GET /api/files/download?path=...` (supports HTTP `Range` / `206 Partial Content`)
- `POST /api/files/upload?dir=...` (multipart, requires `allow_file_write`)
- `POST /api/files/mkdir`, `POST /api/files/rename`, `DELETE /api/files/item?path=...`
- `GET /api/video/library`
- `GET /api/video/stream?path=...&transmux=0|1`
- `GET /api/video/subtitles?path=...` & `GET /api/video/subtitle?path=...` (returns `text/vtt`)
- `GET /api/video/resume?path=...` & `PUT /api/video/resume`
