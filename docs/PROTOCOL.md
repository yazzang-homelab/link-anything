# Wire Protocol & HTTP API

Errors are JSON: `{ "error": "..." }` with a matching HTTP status. Clients must ignore message types and fields they do not know.

## Signing In

| Endpoint | Purpose |
| --- | --- |
| `GET /api/health` | `{ "status": "ok", "version": "0.7.0", "os": "linux" }` |
| `POST /api/auth/pair` | `{ "code", "device_id", "device_name", "os", "public_key_b64" }` → `{ "status": "approved", "token", "host" }`, or `{ "status": "pending", "request_id" }` while someone has to approve it on the host |
| `GET /api/auth/pair/status?request_id=…` | Poll until `approved` (with `token`), `403` (turned away) or `404` (expired after 10 minutes) |
| `POST /api/auth/challenge`, `POST /api/auth/verify` | Ed25519 login of a trusted device: `{ "device_id" }` → `{ "challenge_b64" }`, then `{ "device_id", "challenge_b64", "signature_b64" }` → `{ "token" }`. The signature covers the decoded challenge |

Everything else needs the token, as `Authorization: Bearer <token>` or `?token=<token>`. `401` means that the login has ended and the device has to pair again.

- A pairing code works once. Repeated wrong codes give `429`.
- Tokens end 30 days after their last use.
- `GET /api/host` tells the device what it may do: `permissions` and `view_only`.
- A host that encrypts answers plain HTTP on the same port with `307` and its `https://` address.
- Two URL fragments sign a viewer in: `#pair=<10 digits>` starts pairing with that code (the QR code contains such an address) and `#token=<token>` uses an existing login. The web app removes either from the address bar.

## Remote Desktop

### Video

1. **WebRTC H.264** — `POST /api/remote/webrtc/offer` with `{ "sdp", "viewer_id" }` → `{ "sdp" }`. The offer has a `recvonly` video transceiver and a `control` DataChannel. The host sends H.264 Constrained Baseline (`profile-level-id=42e01f;packetization-mode=1`).
2. **WebSocket** — `GET /ws/remote`. The viewer starts with a `hello` message that says which formats it can show (`supports_h264`, `supports_tile`, `supports_tile_moves`); `switch_transport` changes the format later (`auto`, `web-rtc`, `ws-h264`, `ws-tile`, `ws-mjpeg`). With `auto`, the host may change between H.264 and tiles at any time. Either starts with a complete picture.

Binary frames from the host on `/ws/remote` (numbers are big-endian):

| First byte | Contents | Layout after the first byte |
| --- | --- | --- |
| `0x01` | JPEG picture | `width: u16, height: u16, timestamp_ms: u64`, JPEG |
| `0x02` | Sound, PCM16 | `sample_rate: u32, channels: u8`, samples (little-endian) |
| `0x03` | H.264 access unit | `flags: u8` (1 keyframe, 2 hardware encoder), `seq: u32, width: u16, height: u16, timestamp_ms: u64`, Annex B |
| `0x04` | Changed tiles | `flags: u8` (1 full picture), `seq: u32, base_seq: u32, width: u16, height: u16, timestamp_ms: u64, tile_count: u16`, then per tile `x: u16, y: u16, width: u16, height: u16, codec: u8` (0 RGBA, 1 PNG, 2 JPEG, 3 move), `length: u32`, data |

- H.264 is BT.709 in limited range, and the stream says so.
- Tiles apply to the picture with the number `base_seq`, one after the other. A viewer that does not have that picture sends `request_keyframe`.
- A tile may have any size, up to the whole picture.
- `move` is not a picture. Its data, `x: u16, y: u16`, is the corner in the current picture from where the tile is copied. Only viewers that sent `supports_tile_moves` get it.
- If `seq` and `base_seq` are equal, the tiles only improve what is on the screen already: photos that have stopped moving, and what is beside them. Such a packet may be left out.

### Control messages

JSON text frames on `/ws/remote` and on the DataChannel, tagged by `"type"`.

| From | Messages |
| --- | --- |
| Viewer | `hello`, `input`, `select_display`, `set_quality`, `request_keyframe`, `switch_transport`, `set_audio`, `toggle_ime`, `clipboard_set`, `clipboard_get`, `request_input_control`, `release_input_control`, `ping` |
| Host | `display_selected`, `displays_updated`, `session_state`, `viewers_updated`, `stats`, `clipboard_data`, `capture_state`, `session_ended`, `pong` |

- `capture_state` says why there is no fresh picture. `state` is `live`, `locked`, `awaiting_permission`, `denied` or `unavailable`; `detail` is an optional explanation. The host sends it after `hello` and whenever it changes.
- `displays_updated` comes whenever a monitor, its resolution or its position changes.
- `session_ended` comes right before the host closes a connection on purpose. `reason` is `kicked`, `revoked` or `remote_disabled`. The viewer must not reconnect on its own.
- `session_state` carries the viewer's `role` (`controller` or `view_only`) and the `policy` for input from several viewers: `shared`, `single_lock` or `host_priority`. Under `host_priority`, viewers wait while someone uses the host computer itself. `POST /api/remote/sessions/policy` answers `409` where the host cannot notice that.

### Ordered input (`GET /ws/control?session_id=…`)

- Viewer → host binary input frames: `[0x05, kind: u8, seq: u32 BE, client_ts_ms: u32 BE, body...]`, executed strictly in `seq` order on the host input executor. Only pointer moves may be skipped when newer ones are waiting.

  | kind | event | body |
  | --- | --- | --- |
  | 1 | `mouse_move_abs` | `x: u16, y: u16` (normalized ×65535), `display_len: u8`, display id |
  | 2 | `mouse_move_rel` | `dx: f32, dy: f32` |
  | 3 | `mouse_button` | `button: u8, down: u8, has_pos: u8, x: u16, y: u16, display_len: u8`, display id |
  | 4 | `mouse_scroll` | `dx: f32, dy: f32` |
  | 5 | `key` | `down: u8, modifiers: u8` (ctrl 1, alt 2, shift 4, meta 8), `code_len: u8`, `KeyboardEvent.code` |
  | 6 | `ime_toggle` | none — host flips 한/영 (fcitx5 D-Bus `Toggle()` on Linux, IME conversion mode on Windows, key tap fallback) |
  | 7 | `text` | `len: u16`, UTF-8 |
  | 8 | `clipboard_set` | `len: u32`, UTF-8 (≤ 4 MiB); host clipboard is set before any later frame runs |
  | 9 | `clipboard_readback` | none — runs after every earlier frame (e.g. a forwarded copy chord) and replies with a `clipboard_data` text frame |

- Host → viewer: 14-byte ACK frames `[0x06, status: u8, seq: u32 BE, client_ts_ms: u32 BE, host_exec_us: u32 BE]` (status 0 injected, 1 denied, 2 failed) and JSON text frames (`clipboard_data`, session updates).
- Clipboard sync requires the host's `allow_clipboard` permission and the input lock; denied requests are ACKed with status `denied`. Viewers publish their clipboard with `clipboard_set` immediately before forwarding a paste chord, and request `clipboard_readback` immediately after forwarding a copy/cut chord. JSON `clipboard_set`/`clipboard_get` on the DataChannel or `/ws/remote` are queued on the same ordered executor.

### The web app inside the phone apps

The apps show the web app of the host. They rely on two things in it:

- The title of the page is `<name of the PC> – Link Anything` as soon as the device is signed in.
- `window.linkAnythingBack()` does what the Back button should do, and returns `closed` if it closed something, `leave` if there was nothing to close, or `ask` if leaving would also end a connection.

## Files & Video

| Endpoint | Notes |
| --- | --- |
| `GET /api/files/roots` | Shared folders |
| `GET /api/files/list?path=…&sort=name\|size\|mtime&q=…` | |
| `GET /api/files/thumbnail?path=…&size=256` | JPEG, upright |
| `GET /api/files/download?path=…` | Supports `Range` (`206 Partial Content`) |
| `GET` / `POST` / `DELETE /api/files/favorites` | |
| `POST /api/files/upload?dir=…&on_conflict=rename\|overwrite` | Multipart. By default an existing file stays and the new one becomes `name (1).ext`. Returns the final paths in `uploaded` |
| `POST /api/files/mkdir` | `{ "dir", "name", "exist_ok" }` → the path in `created` |
| `POST /api/files/rename` | `{ "path", "new_name" }`; `409` if that name is taken |
| `DELETE /api/files/item?path=…` | Files, links, and folders with everything in them |
| `GET /api/video/library`, `GET /api/video/stream?path=…&transmux=0\|1` | |
| `GET /api/video/subtitles?path=…`, `GET /api/video/subtitle?path=…` | SRT, ASS/SSA, SMI and VTT files, returned as `text/vtt` |
| `GET` / `PUT /api/video/resume` | |

Changing files needs the `allow_file_write` permission and a device that is not view-only.

## Administration

`GET /api/devices` lists trusted devices. The following need a device with remote control, or the command line on the host itself: `/api/devices/pending`, `/api/devices/approve`, `/api/devices/code`, `/api/devices/rotate-code`, `DELETE /api/devices/:id`, `/api/settings/permissions`, `/api/remote/sessions/policy`, `/api/remote/sessions/:id/role` and `DELETE /api/remote/sessions/:id`.

## Relay Signaling (`GET /ws/relay`)

JSON messages tagged by `"type"`: `register_host` / `host_registered`, `join_room` / `peer_joined`, `offer`, `answer`, `ice_candidate`, `ping` / `pong` and `relay_error`.

A host answers an `offer` only if it carries `device_id` and `signature_b64`: the Ed25519 signature of a trusted device over the 32 bytes of `SHA-256("link-anything relay offer v1\n" + host_id + "\n" + sdp)`.

The relay is a building block. None of the viewers in this repository connects through it yet; to reach a host from outside, use Tailscale or WireGuard.
