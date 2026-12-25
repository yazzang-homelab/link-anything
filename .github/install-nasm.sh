#!/usr/bin/env bash
# Installs NASM. Without it OpenH264 leaves out its assembly for x86, and the software video encoder
# is about three times slower.
set -euo pipefail

case "$RUNNER_OS" in
  Linux)
    sudo apt-get update -qq
    sudo apt-get install -y -qq --no-install-recommends nasm >/dev/null
    ;;
  macOS) brew install --quiet nasm ;;
  Windows)
    choco install nasm --yes --no-progress >/dev/null
    PATH="/c/Program Files/NASM:$PATH"
    echo 'C:\Program Files\NASM' >>"$GITHUB_PATH"
    ;;
esac
nasm --version
