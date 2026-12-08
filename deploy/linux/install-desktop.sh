#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)

SVG_SRC="$SCRIPT_DIR/link-anything.svg"
DESKTOP_SRC="$SCRIPT_DIR/link-anything.desktop"

BINARY=""
PREFIX="${PREFIX:-$HOME/.local}"
DESTDIR="${DESTDIR:-}"
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: install-desktop.sh [OPTIONS] [BINARY_PATH]

Install Link Anything desktop entry, SVG icon, and binary into a user or staged prefix.

Options:
  --binary <path>   Path to compiled link-anything binary
                    (defaults to target/release/link-anything or `command -v link-anything`)
  --prefix <dir>    Installation prefix (default: $HOME/.local)
  --destdir <dir>   Optional staging root prepended to installation paths
  --dry-run         Print actions without modifying the filesystem
  -h, --help        Show this help message
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --binary)
      [ "$#" -ge 2 ] || { echo "error: --binary requires a path" >&2; exit 1; }
      BINARY="$2"
      shift 2
      ;;
    --binary=*)
      BINARY="${1#--binary=}"
      shift
      ;;
    --prefix)
      [ "$#" -ge 2 ] || { echo "error: --prefix requires a directory" >&2; exit 1; }
      PREFIX="$2"
      shift 2
      ;;
    --prefix=*)
      PREFIX="${1#--prefix=}"
      shift
      ;;
    --destdir)
      [ "$#" -ge 2 ] || { echo "error: --destdir requires a directory" >&2; exit 1; }
      DESTDIR="$2"
      shift 2
      ;;
    --destdir=*)
      DESTDIR="${1#--destdir=}"
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
    *)
      if [ -z "$BINARY" ]; then
        BINARY="$1"
        shift
      else
        echo "error: unexpected argument: $1" >&2
        usage >&2
        exit 1
      fi
      ;;
  esac
done

if [ ! -f "$SVG_SRC" ]; then
  echo "error: missing icon source: $SVG_SRC" >&2
  exit 1
fi

if [ ! -f "$DESKTOP_SRC" ]; then
  echo "error: missing desktop entry source: $DESKTOP_SRC" >&2
  exit 1
fi

if [ -n "$BINARY" ]; then
  if [ ! -f "$BINARY" ]; then
    echo "error: specified binary does not exist: $BINARY" >&2
    exit 1
  fi
else
  if [ -x "$REPO_ROOT/target/release/link-anything" ]; then
    BINARY="$REPO_ROOT/target/release/link-anything"
  elif [ -x "target/release/link-anything" ]; then
    BINARY="target/release/link-anything"
  elif FOUND_BIN=$(command -v link-anything 2>/dev/null || true) && [ -n "$FOUND_BIN" ] && [ -x "$FOUND_BIN" ]; then
    BINARY="$FOUND_BIN"
  else
    echo "error: could not find link-anything binary (checked $REPO_ROOT/target/release/link-anything and PATH)." >&2
    echo "Build it first with: cargo build --release -p link-host" >&2
    echo "Or pass: --binary /path/to/link-anything" >&2
    exit 1
  fi
fi

# Strip trailing slash from PREFIX unless PREFIX is "/"
case "$PREFIX" in
  /) ;;
  */) PREFIX="${PREFIX%/}" ;;
esac

BIN_DIR="${DESTDIR}${PREFIX}/bin"
ICON_DIR="${DESTDIR}${PREFIX}/share/icons/hicolor/scalable/apps"
APP_DIR="${DESTDIR}${PREFIX}/share/applications"

BIN_DST="$BIN_DIR/link-anything"
ICON_DST="$ICON_DIR/link-anything.svg"
DESKTOP_DST="$APP_DIR/link-anything.desktop"

EXEC_PATH="${PREFIX}/bin/link-anything"
case "$EXEC_PATH" in
  *" "*) EXEC_LINE="Exec=\"$EXEC_PATH\"" ;;
  *)     EXEC_LINE="Exec=$EXEC_PATH" ;;
esac

run_cmd() {
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] %s\n' "$*"
  else
    "$@"
  fi
}

echo "Installing Link Anything desktop integration:"
echo "  Binary:  $BINARY -> $BIN_DST"
echo "  Icon:    $SVG_SRC -> $ICON_DST"
echo "  Desktop: $DESKTOP_SRC -> $DESKTOP_DST ($EXEC_LINE)"

run_cmd mkdir -p "$BIN_DIR" "$ICON_DIR" "$APP_DIR"

SRC_REAL=$(CDPATH= cd -- "$(dirname -- "$BINARY")" && pwd)/$(basename -- "$BINARY")
DST_REAL=$(CDPATH= cd -- "$(dirname -- "$BIN_DST")" 2>/dev/null && pwd || printf '%s' "$BIN_DIR")/$(basename -- "$BIN_DST")
if [ "$SRC_REAL" = "$DST_REAL" ]; then
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] %s\n' "chmod 0755 $BIN_DST (source already at destination)"
  else
    chmod 0755 "$BIN_DST"
  fi
else
  run_cmd install -m 0755 "$BINARY" "$BIN_DST"
fi

run_cmd install -m 0644 "$SVG_SRC" "$ICON_DST"

if [ "$DRY_RUN" -eq 1 ]; then
  printf '[dry-run] write %s with %s\n' "$DESKTOP_DST" "$EXEC_LINE"
else
  TMP_DESKTOP=$(mktemp "${TMPDIR:-/tmp}/link-anything-desktop.XXXXXX")
  awk -v exec_line="$EXEC_LINE" '
    /^Exec=/ { print exec_line; next }
    { print }
  ' "$DESKTOP_SRC" > "$TMP_DESKTOP"
  install -m 0644 "$TMP_DESKTOP" "$DESKTOP_DST"
  rm -f "$TMP_DESKTOP"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] update-desktop-database %s\n' "$APP_DIR"
  else
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
  fi
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  ICON_ROOT="${DESTDIR}${PREFIX}/share/icons/hicolor"
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '[dry-run] gtk-update-icon-cache -f -t %s\n' "$ICON_ROOT"
  else
    gtk-update-icon-cache -f -t "$ICON_ROOT" >/dev/null 2>&1 || true
  fi
fi

echo "Done."
