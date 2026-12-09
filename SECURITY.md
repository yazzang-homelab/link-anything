# Security Policy

## Supported Versions

| Version | Supported |
| --- | :---: |
| `0.6.x` | ✅ |
| `0.5.x` | ✅ |
| `< 0.5.0` | ❌ |

## Security Model Overview

- **Zero-Trust Pairing**: Hosts generate a random 10-digit one-time pairing code (`XXXXX-XXXXX`) validated with constant-time comparison and per-IP rate limiting (5 failures → 60s lockout).
- **Ed25519 Device Identity**: Trusted CLI/GUI peers authenticate via Ed25519 challenge-response (`0600` private key permissions on Unix).
- **Optional TLS (`--tls`)**: Self-signed certificates via `rcgen` + `rustls` with SANs for `localhost` and detected LAN/Tailscale IPs.
- **Canonical File Sandboxing**: All `/api/files/*` and `/api/video/*` endpoints canonicalize paths and reject `..` traversal, NUL bytes, and symlinks escaping configured `shared_roots`.
- **Granular Host Permissions**: `allow_remote`, `allow_files`, `allow_file_write`, `allow_clipboard`, and `allow_audio` are enforced server-side.

## Reporting a Vulnerability

Please do **not** open public GitHub issues for security vulnerabilities.
Instead, use GitHub's **Private Vulnerability Reporting** ("Report a vulnerability" in the repository's **Security** tab) with:

- Affected version and platform
- Reproduction steps or proof of concept
- Potential impact and suggested mitigation (if any)

We aim to acknowledge reports within 72 hours.
