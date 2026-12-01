#!/usr/bin/env bash
# Builds every release artifact into target/dist/<version>/:
#   choral-chambers.exe, chambers.exe            (Windows x86-64, needs mingw-w64-gcc)
#   Choral_Chambers-<version>-x86_64.AppImage    (Linux x86-64, see packaging/appimage.sh)
#   SHA256SUMS.txt
#
# Build paths are remapped (--remap-path-prefix), so binaries don't carry the
# builder's home directory in panic messages.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
dist="$root/target/dist/$version"

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$root=/build --remap-path-prefix=$cargo_home=/cargo"

cargo build --release --target x86_64-pc-windows-gnu -p choral-chambers -p chambers-cli
packaging/appimage.sh

rm -rf "$dist"
mkdir -p "$dist"
cp target/x86_64-pc-windows-gnu/release/choral-chambers.exe target/x86_64-pc-windows-gnu/release/chambers.exe "$dist/"
cp "target/appimage/Choral_Chambers-$version-x86_64.AppImage" "$dist/"
(cd "$dist" && sha256sum choral-chambers.exe chambers.exe "Choral_Chambers-$version-x86_64.AppImage" > SHA256SUMS.txt)

if grep -rlq -- "$HOME" "$dist"/*.exe "$dist"/*.AppImage 2>/dev/null; then
  echo "warning: a build path from $HOME is still embedded in an artifact" >&2
fi
ls -la "$dist"
