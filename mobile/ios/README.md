# Link Anything for iOS & iPadOS

Native SwiftUI companion app for **Link Anything**, supporting iPhone and iPadOS (`iOS 16.0+`).

## Features

- **Automatic LAN Host Discovery**: Uses `Network.framework` (`NWBrowser`) to discover `_link-anything._tcp` hosts on Wi-Fi, reading TXT metadata (`host_id`, `name`, `os`, `tls`, `version`) and resolving host endpoints across both IPv4 and IPv6.
- **QR Code Pairing**: Native `AVFoundation` QR scanner supporting host URLs (with optional `#token=...`), bare `host:port`, `link-anything://` URIs, and JSON payloads.
- **Recent & Pinned Hosts**: Persists connected LAN / Tailscale / MagicDNS hosts with pin, rename, and quick reconnect.
- **User-Approved Self-Signed TLS**: Verifies `--tls` hosts and presents a native SHA-256 fingerprint confirmation sheet for self-signed certificates, with certificate change detection and revocation in Settings.
- **Full-Screen Remote Workspace**: `WKWebView` with inline WebRTC & video playback, file upload/download (Save to Files / Share Sheet), iPadOS external keyboard & trackpad (`UIApplicationSupportsIndirectInputEvents`) support, special key menu, safe-area layout, immersive fullscreen mode, and keep-screen-awake control.
- **App Store Compliance**: Complete `Info.plist` usage descriptions (`NSLocalNetworkUsageDescription`, `NSBonjourServices`, `NSCameraUsageDescription`, `ITSAppUsesNonExemptEncryption=NO`), `PrivacyInfo.xcprivacy` (`UserDefaults` reason `CA92.1`), and opaque 1024×1024 `AppIcon` asset catalog.

## Local Build (macOS + Xcode 15/16+)

```bash
cd mobile/ios
brew install xcodegen
xcodegen generate
open LinkAnything.xcodeproj
```

To run unit tests from the command line without code signing:

```bash
xcodebuild test \
  -project LinkAnything.xcodeproj \
  -scheme LinkAnything \
  -destination 'platform=iOS Simulator,name=iPhone 16' \
  CODE_SIGNING_ALLOWED=NO
```

## App Store Connect & TestFlight Release (GitHub Actions)

Signing and TestFlight uploads run on GitHub Actions `macos-15` using **App Store Connect API Key cloud signing** (`.github/workflows/ios-appstore.yml`) — no `.p8`, `.p12`, or `.mobileprovision` files are ever committed to this repository.

### Required Repository Secrets & Variables

| Name | Type | Description |
| --- | --- | --- |
| `ASC_API_KEY_BASE64` | Secret | Base64-encoded App Store Connect `.p8` private key |
| `ASC_KEY_ID` | Secret | 10-character App Store Connect API Key ID |
| `ASC_ISSUER_ID` | Secret | App Store Connect Issuer UUID |
| `APPLE_TEAM_ID` | Secret or Var | 10-character Apple Developer Team ID |
| `IOS_BUNDLE_ID` | Var (optional) | Canonical Bundle ID (defaults to `IOS_BUNDLE_ID` in `project.yml`) |

### First-Time Release Steps

1. Bundle ID is configured in `mobile/ios/project.yml` (`com.sayahlee.linkanything`, overridable via repo variable `IOS_BUNDLE_ID`).
2. Register the Bundle ID in Apple Developer Portal (or via `scripts/asc_release.py register-bundle-id`).
3. Run the **iOS App Store / TestFlight** workflow (`workflow_dispatch`, `upload=false`) to verify cloud signing and inspect the exported `.ipa` artifact.
4. Create the App Record once in App Store Connect web UI (App Store Connect API cannot create initial App Records).
5. Run the **iOS App Store / TestFlight** workflow with `upload=true` to upload the signed build directly to TestFlight.

### App Store Review Notes (ATS Justification)

Because Link Anything connects to user-owned self-hosted desktop computers over private LANs and WireGuard/Tailscale overlay networks (`100.64.0.0/10` CGNAT, which iOS does not classify under `NSAllowsLocalNetworking`), `Info.plist` sets `NSAllowsArbitraryLoads = YES`. All HTTPS (`--tls`) connections still enforce strict TLS validation with explicit user SHA-256 fingerprint confirmation for self-signed host certificates. Include this explanation in App Store Connect App Review Notes.
