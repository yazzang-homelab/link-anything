# Contributing to Link Anything

Thank you for your interest in contributing to **Link Anything**!

## Development Setup

- **Rust**: `1.89+` (stable toolchain)
- **NASM** *(x86 only)*: without it the software video encoder is about three times slower
- **Bun / Node** *(only needed if modifying `web/`)*: `bun 1.1+`

### 1. Build & Test Rust Workspace

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo check -p link-host --no-default-features
```

### 2. Build the Embedded Web PWA (`web/`)

```bash
cd web
bun install
bun run typecheck
bun run build
```

> `web/dist/` is embedded into `link-host` via `rust-embed`, so Rust builds work even without Node/Bun installed.

## Pull Request Guidelines

1. Keep PRs focused on a single feature, bugfix, or subsystem.
2. Add unit or integration tests for new logic and bugfixes.
3. Run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` before opening a PR.
4. Never commit personal IPs, credentials, certificates, or local machine paths.

## License

By contributing, you agree that your contributions will be dual-licensed under **MIT OR Apache-2.0**.
