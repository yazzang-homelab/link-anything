# Link Anything for Android — Privacy Policy

_Last updated: 2026-12-09_

Link Anything is an open-source remote desktop, file and video viewer for computers **you** run the
Link Anything host on. This policy covers the Android app (`com.sayahlee.linkanything`).

## Summary

- **No account, no cloud, no analytics, no ads, no tracking.** The app has no backend of its own.
- The app connects **only** to host addresses you enter, scan, or select from your local network.
- Nothing you view, upload or download passes through any server operated by the developers.

## Data the app handles

| Data | Purpose | Where it stays |
| :--- | :--- | :--- |
| Host addresses and names you used ("Recent hosts") | Reconnect quickly | Private app storage on your device |
| SHA-256 fingerprints of self-signed host certificates you approved | Detect certificate changes (security) | Private app storage on your device |
| Pairing session token issued by your host | Stay signed in to that host | WebView storage on your device |
| Device name (e.g. "Pixel 9") | Shown to your host when you pair, so you can recognize the device | Sent only to the host you pair with |
| Files you choose to upload / download | File transfer you requested | Sent to / received from your own host; downloads are saved to your Downloads folder |

App data is excluded from Android cloud backup and device-to-device transfer. Uninstalling the app or
clearing its storage deletes all of it.

## Permissions

- **Internet / network state** — connect to your hosts on your LAN, Tailscale/VPN, or self-hosted WAN.
- **Local network discovery (mDNS `_link-anything._tcp`)** — list hosts on the same network. Discovery
  traffic stays on your local network.
- **Camera (optional, on demand)** — only while you scan a host's pairing QR code. Images are processed
  on the device and never stored or transmitted.

## Third parties

The app does not include third-party analytics, advertising or crash-reporting SDKs. QR decoding uses
the open-source ZXing library on-device.

## Children

The app is not directed at children and does not knowingly collect any personal information.

## Contact

Questions or security reports: open an issue at
<https://github.com/yazzang-homelab/link-anything/issues> or follow
[SECURITY.md](https://github.com/yazzang-homelab/link-anything/blob/main/SECURITY.md).
