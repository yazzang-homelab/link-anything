# Security Policy

## Supported Versions

| Version | Supported |
| --- | :---: |
| `0.7.x` | ✅ |
| `< 0.7.0` | ❌ |

Fixes go into the newest version only. Version 0.7.0 closes gaps in pairing, permissions and file handling, so please update every computer that runs the host. Phones and browsers load the viewer from the host and need no update for this.

## Security Model

A device you let in has the same power over the computer as someone sitting at it, unless you limit it. There is no account and no server in between: the host alone decides who gets in and what they may do.

### Letting a device in

- The host shows a random 10-digit pairing code (`XXXXX-XXXXX`). It works **once**; the next code replaces it as soon as it is used.
- After the right code, the host still asks on its own screen whether to let the device in. Without a screen, use `link-anything devices --approve <name>`. `host --auto-approve` skips the question for that run. Requests nobody answers expire after 10 minutes.
- Five wrong codes within a minute lock out the address they came from for a minute, and 60 wrong codes in total lock out everyone for a minute.
- The QR code contains the pairing code, in the part of the address that browsers never send to a server. A photo of the QR code is worth as much as the code itself.
- A device that got in holds a 256-bit login token; the host stores only its SHA-256 hash. Logins end 30 days after the device last connected, or at once when you remove the device. Removing it also closes its open sessions.
- Desktop apps sign in with an Ed25519 key that only its owner can read.

### What a device may do

- Remote control, files, changing files, clipboard and sound can each be switched off. The host enforces this, whatever the viewer shows.
- **View-only** devices see the screen and shared files. They cannot send input, change files, use the clipboard or change settings.
- Files are reachable only inside shared folders. The home folder is shared by default, read-only. The host resolves every path first and refuses `..`, NUL bytes and links that lead out of a shared folder.
- Uploads and renames never replace a file unless asked to. Deleting or renaming a link does not touch what it points to.

### On the network

- **Without `--tls`, Link Anything itself encrypts nothing but WebRTC video.** Use it that way only in a network you trust, or over Tailscale or WireGuard, which encrypt everything.
- With `--tls`, the host uses a certificate it made itself. The phone apps show it before they trust it the first time; the desktop app and `link-anything connect` remember the first one they see. All of them warn you if it changes. Browsers show their usual warning for such certificates.
- Do not open the port to the internet.
- The optional relay learns the host's name and its current pairing code, and passes on connection offers. It never sees the screen or files. A host accepts an offer from a relay only if a device it trusts has signed it.

## Reporting a Vulnerability

Please do **not** open public GitHub issues for security vulnerabilities.
Instead, use GitHub's **Private Vulnerability Reporting** ("Report a vulnerability" in the repository's **Security** tab) with:

- Affected version and platform
- Reproduction steps or proof of concept
- Potential impact and suggested mitigation (if any)

We aim to acknowledge reports within 72 hours.
