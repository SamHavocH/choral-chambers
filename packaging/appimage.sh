#!/usr/bin/env bash
# Builds Choral Chambers as an AppImage: target/appimage/Choral_Chambers-<version>-x86_64.AppImage
#
#   packaging/appimage.sh            # build the release binary, then package it
#   SKIP_BUILD=1 packaging/appimage.sh   # package an already built target/release/choral-chambers
#
# Needs rsvg-convert (librsvg) for the icon. appimagetool is downloaded into target/appimage/
# unless APPIMAGETOOL points to one.
#
# The AppImage bundles only the app. PipeWire, Wayland, xkbcommon and GPU drivers come from
# the host on purpose: PipeWire must speak the running daemon's protocol, and GPU drivers
# belong to the system. The binary needs the glibc version it was built against or newer;
# build on an older distribution for wider reach (see README, "AppImage").
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)"
out="$root/target/appimage"
appdir="$out/AppDir"
id="io.github.samhavoch.ChoralChambers"

if [[ -z "${SKIP_BUILD:-}" ]]; then
  cargo build --release -p choral-chambers
fi
bin="$root/target/release/choral-chambers"
[[ -x "$bin" ]] || { echo "missing $bin" >&2; exit 1; }

rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" "$appdir/usr/share/metainfo" \
  "$appdir/usr/share/icons/hicolor/256x256/apps" "$appdir/usr/share/icons/hicolor/scalable/apps"

install -m755 "$bin" "$appdir/usr/bin/choral-chambers"
install -m644 "packaging/$id.desktop" "$appdir/usr/share/applications/$id.desktop"
install -m644 "packaging/$id.metainfo.xml" "$appdir/usr/share/metainfo/$id.appdata.xml"
install -m644 packaging/icon.svg "$appdir/usr/share/icons/hicolor/scalable/apps/choral-chambers.svg"
rsvg-convert -w 256 -h 256 packaging/icon.svg -o "$appdir/usr/share/icons/hicolor/256x256/apps/choral-chambers.png"

# AppImage root: the desktop file, the icon and the entry point.
cp "$appdir/usr/share/applications/$id.desktop" "$appdir/"
cp "$appdir/usr/share/icons/hicolor/256x256/apps/choral-chambers.png" "$appdir/choral-chambers.png"
ln -sf choral-chambers.png "$appdir/.DirIcon"
cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/choral-chambers" "$@"
EOF
chmod 755 "$appdir/AppRun"

tool="${APPIMAGETOOL:-$out/appimagetool-x86_64.AppImage}"
if [[ ! -x "$tool" ]]; then
  echo "downloading appimagetool…"
  curl -fsSL -o "$tool" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$tool"
fi

target="$out/Choral_Chambers-$version-x86_64.AppImage"
# --appimage-extract-and-run: works without FUSE (containers, CI).
ARCH=x86_64 "$tool" --appimage-extract-and-run "$appdir" "$target"
echo "$target"
