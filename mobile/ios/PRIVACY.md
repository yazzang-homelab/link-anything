# Link Anything for iOS & iPadOS — Privacy Policy

_Last updated: 2026-12-09_

Link Anything is an open-source remote desktop, file explorer, and video viewer for computers **you** run the
Link Anything host on. This policy covers the iOS and iPadOS app (`com.sayahlee.linkanything`).

## Summary

- **No account, no cloud, no analytics, no ads, no tracking.** The app has no backend of its own.
- The app connects **only** to host addresses you enter, scan, or select from your local network.
- Nothing you view, upload, or download passes through any server operated by the developers.

## Data the app handles

| Data | Purpose | Where it stays |
| :--- | :--- | :--- |
| Host addresses and names ("Pinned / Recent Hosts") | Reconnect quickly | On-device `UserDefaults` storage |
| SHA-256 fingerprints of self-signed host certificates you approved | Detect certificate changes (security) | On-device `UserDefaults` storage |
| Pairing session token issued by your host | Stay signed in to that host | On-device `WKWebView` storage |
| Device name (e.g. "iPhone" / "iPad") | Shown to your host when you pair so you can identify the device | Sent only to the host you pair with |
| Files you choose to upload or download | File transfer you explicitly initiate | Sent to / received from your own host; downloads are exported via the iOS Share Sheet / Files app |

You can clear cached web data, remove saved hosts, or revoke trusted certificates at any time in the app's
**Settings** screen. Uninstalling the app deletes all local app data.

## Permissions

- **Local Network & Bonjour (`_link-anything._tcp`)** — discover and connect to Link Anything hosts on your
  Wi-Fi / LAN. Discovery traffic stays on your local network.
- **Camera (optional, on demand)** — used only when you scan a host connection QR code. Camera frames are
  processed entirely on-device using Apple's `AVFoundation` framework and are never stored or transmitted.

## Third parties

The app uses only Apple system frameworks (`SwiftUI`, `WebKit`, `Network`, `AVFoundation`, `CryptoKit`) and
contains **no** third-party analytics, advertising, or crash-reporting SDKs.

## Children

The app is not directed at children and does not knowingly collect any personal information.

## Contact

Questions or security reports: open an issue at
<https://github.com/yazzang-homelab/link-anything/issues> or follow
[SECURITY.md](https://github.com/yazzang-homelab/link-anything/blob/main/SECURITY.md).
