#!/usr/bin/env bash
# Builds the Linux packages from release binaries in target/release:
#   target/packages/musiton_<version>_amd64.deb        (Ubuntu, Zorin, Mint, Debian)
#   target/packages/musiton-<version>-1.x86_64.rpm     (Fedora; its package names do not
#                                                       match openSUSE's)
#   target/packages/Musiton-linux-x86_64.tar.gz        (portable folder, any distribution)
# Usage: scripts/make-linux-packages.sh [build number]   (needs dpkg-deb and rpmbuild)
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
build="${1:-${MUSITON_BUILD:-0}}"
base="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
version="$base.$build"
bin="target/release"
out="target/packages"
work="target/linux-pkg"

for f in musiton musiraw musiton-mcp; do
    [ -x "$bin/$f" ] || { echo "missing $bin/$f: run cargo build --release -p musiton-app -p musiraw" >&2; exit 1; }
done
rm -rf "$work"
mkdir -p "$out" "$work/bin"
# Release builds keep line tables for crash reports; the packages ship them stripped.
for f in musiton musiraw musiton-mcp; do
    strip -o "$work/bin/$f" "$bin/$f"
done
bin="$work/bin"

# The installed file tree, shared by both packages.
stage() {
    local dest="$1"
    install -Dm755 "$bin/musiton" "$dest/opt/musiton/musiton"
    install -Dm755 "$bin/musiraw" "$dest/opt/musiton/musiraw"
    install -Dm755 "$bin/musiton-mcp" "$dest/opt/musiton/musiton-mcp"
    # The build number, read by Creative Hub.
    printf '%s\n' "$build" | install -Dm644 /dev/stdin "$dest/opt/musiton/build.txt"
    mkdir -p "$dest/usr/bin"
    for f in musiton musiraw musiton-mcp; do
        ln -sf "/opt/musiton/$f" "$dest/usr/bin/$f"
    done
    install -Dm644 packaging/linux/musiton.desktop "$dest/usr/share/applications/musiton.desktop"
    install -Dm644 packaging/linux/musiraw.desktop "$dest/usr/share/applications/musiraw.desktop"
    install -Dm644 packaging/linux/musiton-mime.xml "$dest/usr/share/mime/packages/musiton.xml"
    install -Dm644 packaging/linux/musiton.metainfo.xml \
        "$dest/usr/share/metainfo/io.github.spoerkfabian_oss.Musiton.metainfo.xml"
    install -Dm644 crates/musiton-app/assets/icon-256.png \
        "$dest/usr/share/icons/hicolor/256x256/apps/musiton.png"
    install -Dm644 LICENSE-MIT "$dest/usr/share/doc/musiton/LICENSE-MIT"
    install -Dm644 LICENSE-APACHE "$dest/usr/share/doc/musiton/LICENSE-APACHE"
    install -Dm644 crates/musiton-ui/assets/fonts/OFL.txt \
        "$dest/usr/share/doc/musiton/FONT-LICENSE.txt"
}

# Refresh the menu, icon and file-type caches after (un)installing.
caches='
command -v update-desktop-database >/dev/null && update-desktop-database -q /usr/share/applications || true
command -v update-mime-database >/dev/null && update-mime-database /usr/share/mime || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
'

# --- .deb ---------------------------------------------------------------------------
deb="$work/deb"
stage "$deb"
mkdir -p "$deb/DEBIAN"
size="$(du -sk "$deb" | cut -f1)"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: musiton
Version: $version
Architecture: amd64
Maintainer: Musiton <musiton@users.noreply.github.com>
Installed-Size: $size
Section: sound
Priority: optional
Homepage: https://github.com/spoerkfabian-oss/Musiton
Depends: libc6 (>= 2.35), libasound2t64 | libasound2, libxkbcommon-x11-0, libx11-6, libxcursor1, libxi6, libxrandr2, libwayland-client0, libwayland-cursor0, libwayland-egl1, libegl1, libgl1
Recommends: ffmpeg, libvulkan1, xdg-desktop-portal, pipewire-alsa | pulseaudio, pkexec | policykit-1
Description: Musiton - a digital audio workstation
 Tracks, built-in instruments and effects, mixer, automation, VST3 and CLAP
 plugins, export to WAV, FLAC, MP3 and OGG. Includes MusiRaw, a simple program
 for songs in the Raw style.
CONTROL
for s in postinst postrm; do
    printf '#!/bin/sh\nset -e\n%s\n' "$caches" > "$deb/DEBIAN/$s"
    chmod 755 "$deb/DEBIAN/$s"
done
deb_file="$out/musiton_${version}_amd64.deb"
dpkg-deb -Zxz --root-owner-group --build "$deb" "$deb_file" >/dev/null
echo "built $deb_file"

# --- .rpm ---------------------------------------------------------------------------
rpmroot="$(pwd)/$work/rpm"
mkdir -p "$rpmroot"/{BUILD,RPMS,SOURCES,SPECS,SRPMS,stage}
stage "$rpmroot/stage"
cat > "$rpmroot/SPECS/musiton.spec" <<SPEC
Name:           musiton
Version:        $version
Release:        1
Summary:        Musiton - a digital audio workstation
License:        MIT OR Apache-2.0
URL:            https://github.com/spoerkfabian-oss/Musiton
BuildArch:      x86_64
AutoReqProv:    no
Requires:       glibc >= 2.35, alsa-lib, libxkbcommon-x11, libX11, libXcursor, libXi, libXrandr, libwayland-client, libwayland-cursor, libwayland-egl, libglvnd-egl, libglvnd-glx
Recommends:     /usr/bin/ffmpeg, vulkan-loader, xdg-desktop-portal, pipewire-alsa, /usr/bin/pkexec

%description
Tracks, built-in instruments and effects, mixer, automation, VST3 and CLAP
plugins, export to WAV, FLAC, MP3 and OGG. Includes MusiRaw, a simple program
for songs in the Raw style.

%install
cp -a $rpmroot/stage/. %{buildroot}/

%post
$caches

%postun
$caches

%files
/opt/musiton
/usr/bin/musiton
/usr/bin/musiraw
/usr/bin/musiton-mcp
/usr/share/applications/musiton.desktop
/usr/share/applications/musiraw.desktop
/usr/share/mime/packages/musiton.xml
/usr/share/metainfo/io.github.spoerkfabian_oss.Musiton.metainfo.xml
/usr/share/icons/hicolor/256x256/apps/musiton.png
%doc /usr/share/doc/musiton
SPEC
rpmbuild --quiet -bb --define "_topdir $rpmroot" --define "debug_package %{nil}" \
    --define "__strip /bin/true" --define "_build_id_links none" "$rpmroot/SPECS/musiton.spec"
rpm_file="$out/musiton-$version-1.x86_64.rpm"
cp "$rpmroot"/RPMS/x86_64/*.rpm "$rpm_file"
echo "built $rpm_file"

# --- portable .tar.gz ------------------------------------------------------------------
port="$work/Musiton"
mkdir -p "$port"
cp "$bin/musiton" "$bin/musiraw" "$bin/musiton-mcp" "$port/"
cp packaging/linux/musiton.desktop packaging/linux/musiraw.desktop "$port/"
cp crates/musiton-app/assets/icon-256.png "$port/musiton.png"
cp LICENSE-MIT LICENSE-APACHE "$port/"
cp crates/musiton-ui/assets/fonts/OFL.txt "$port/FONT-LICENSE.txt"
printf '%s\n' "$build" > "$port/build.txt"
tar_file="$out/Musiton-linux-x86_64.tar.gz"
tar -czf "$tar_file" -C "$work" Musiton
echo "built $tar_file"
