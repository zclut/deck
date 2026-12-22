#!/bin/sh
# Builds the `deck` command line binary (the repo root crate) and copies it
# to src-tauri/binaries/deck-cli-<target triple>, where Tauri picks it up as
# the app's sidecar: Deck.app/Contents/MacOS/deck-cli. Not named `deck`: on a
# case-insensitive disk that would clash with an app executable named `Deck`.
#
#   sh scripts/sidecar.sh                         # host triple, debug build
#   sh scripts/sidecar.sh --release               # host triple, release build
#   sh scripts/sidecar.sh --release universal-apple-darwin  # both Mac arches, lipo'd
#
# Run from `tauri dev` / `tauri build` (beforeDevCommand / beforeBuildCommand),
# it follows their target (TAURI_ENV_TARGET_TRIPLE) and profile (TAURI_ENV_DEBUG).
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$here/../src-tauri/binaries"

# By hand: a debug build for this machine, enough for `cargo test` and
# `cargo clippy` in src-tauri. From the Tauri CLI: its target and profile.
profile=debug
triple=${TAURI_ENV_TARGET_TRIPLE:-}
if [ -n "$triple" ] && [ "${TAURI_ENV_DEBUG:-}" != true ]; then profile=release; fi
explicit_profile=
for arg in "$@"; do
  case "$arg" in
    --release) explicit_profile=release ;;
    --debug) explicit_profile=debug ;;
    -*) echo "sidecar.sh: unknown option $arg" >&2; exit 2 ;;
    *) triple=$arg ;;
  esac
done
[ -n "$explicit_profile" ] && profile=$explicit_profile
host=$(rustc -vV | sed -n 's/^host: //p')
[ -n "$triple" ] || triple=$host

mkdir -p "$out"

# Builds deck for one target triple and prints the path of the binary.
build() {
  flag=
  [ "$profile" = release ] && flag=--release
  if [ "$1" = "$host" ]; then
    cargo build $flag --locked --manifest-path "$root/Cargo.toml" --bin deck >&2
    echo "$root/target/$profile/deck"
  else
    cargo build $flag --locked --manifest-path "$root/Cargo.toml" --bin deck --target "$1" >&2
    echo "$root/target/$1/$profile/deck"
  fi
}

if [ "$triple" = universal-apple-darwin ]; then
  # `tauri build --target universal-apple-darwin` compiles the app once per
  # arch (each wants its own sidecar), then bundles the lipo'd one.
  arm=$(build aarch64-apple-darwin)
  intel=$(build x86_64-apple-darwin)
  cp "$arm" "$out/deck-cli-aarch64-apple-darwin"
  cp "$intel" "$out/deck-cli-x86_64-apple-darwin"
  lipo -create -output "$out/deck-cli-universal-apple-darwin" "$arm" "$intel"
else
  cp "$(build "$triple")" "$out/deck-cli-$triple"
fi
echo "sidecar: $(ls "$out" | tr '\n' ' ')($profile)" >&2
