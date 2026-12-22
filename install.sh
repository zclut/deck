#!/bin/sh
# Install deck from the latest GitHub release.
#
#   curl -fsSL https://raw.githubusercontent.com/zclut/deck/main/install.sh | sh
#
# Options (environment variables):
#   DECK_INSTALL_DIR  where to put the binary (default: ~/.local/bin)
#   DECK_VERSION      a release tag such as v0.1.0 (default: the latest)
set -eu

REPO="zclut/deck"
DIR="${DECK_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${DECK_VERSION:-latest}"

say() { printf '%s\n' "$*"; }
fail() { printf 'deck install: %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || fail "needs $1"; }

need uname
need tar
if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
    fetch() { wget -qO "$2" "$1"; }
else
    fail "needs curl or wget"
fi

case "$(uname -s)" in
    Darwin) os=apple-darwin ;;
    Linux) os=unknown-linux-gnu ;;
    *) fail "unsupported system: $(uname -s) (macOS and Linux only)" ;;
esac
case "$(uname -m)" in
    arm64 | aarch64) arch=aarch64 ;;
    x86_64 | amd64) arch=x86_64 ;;
    *) fail "unsupported CPU: $(uname -m)" ;;
esac
target="$arch-$os"
file="deck-$target.tar.gz"
base="${DECK_RELEASES_URL:-https://github.com/$REPO/releases}"
if [ "$VERSION" = latest ]; then
    url="$base/latest/download/$file"
else
    url="$base/download/$VERSION/$file"
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

say "downloading deck ($target)…"
fetch "$url" "$tmp/$file" || fail "could not download $url"
if fetch "$url.sha256" "$tmp/$file.sha256" 2>/dev/null; then
    want="$(cut -d' ' -f1 <"$tmp/$file.sha256")"
    if command -v shasum >/dev/null 2>&1; then
        got="$(shasum -a 256 "$tmp/$file" | cut -d' ' -f1)"
    elif command -v sha256sum >/dev/null 2>&1; then
        got="$(sha256sum "$tmp/$file" | cut -d' ' -f1)"
    else
        got="$want"
    fi
    [ "$got" = "$want" ] || fail "checksum mismatch for $file"
fi

tar -xzf "$tmp/$file" -C "$tmp"
mkdir -p "$DIR"
# Replace atomically: a running deck keeps its old binary.
mv -f "$tmp/deck" "$DIR/deck.new"
chmod +x "$DIR/deck.new"
mv -f "$DIR/deck.new" "$DIR/deck"
say "installed $("$DIR/deck" --version 2>/dev/null || echo deck) at $DIR/deck"

case ":$PATH:" in
    *":$DIR:"*) ;;
    *)
        say ""
        say "$DIR is not in your PATH. Add it, for example:"
        case "${SHELL:-}" in
            */bash) rc="~/.bashrc" ;;
            */fish) rc="" ;;
            *) rc="~/.zshrc" ;;
        esac
        if [ -n "$rc" ]; then
            say "  echo 'export PATH=\"$DIR:\$PATH\"' >> $rc"
        else
            say "  fish_add_path $DIR"
        fi
        ;;
esac

say ""
say "run: deck"
say "updating? restart the daemon to use the new version: deck kill-server"
say "(that stops the processes running in your deck tabs)"
