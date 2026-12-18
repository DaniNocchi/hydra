#!/usr/bin/env bash
# autoscan fork: the rpm (Fedora, openSUSE...), made from the deb that
# package-linux.sh built: the same files (/opt/hydra-neo, the /usr/bin link,
# the desktop file with the hydralauncher:// handler, the icon) and the same
# after-install script.
#
# Dependencies come from rpm's own scan of the executables (sonames such as
# libgtk-3.so.0()(64bit), which every rpm distribution resolves); the
# libraries the package carries itself (/opt/hydra-neo/lib) are left out of
# both its requirements and what it provides.
#
# Usage: tools/package/package-rpm.sh <the .deb> <release number> [out dir]
# Needs rpmbuild (Ubuntu: the rpm package) and dpkg-deb.
set -euo pipefail

DEB=${1:?usage: package-rpm.sh <deb> <release> [out]}
RELEASE=${2:?usage: package-rpm.sh <deb> <release> [out]}
OUT=${3:-$(dirname "$DEB")}
[ -f "$DEB" ] || { echo "no such deb: $DEB" >&2; exit 1; }
case $RELEASE in
  '' | *[!0-9]*) echo "the release number must be digits: $RELEASE" >&2; exit 2 ;;
esac

VERSION=$(dpkg-deb -f "$DEB" Version)
# rpm versions can't hold '-'
VERSION=${VERSION//-/.}
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
ROOT="$WORK/root"
dpkg-deb -x "$DEB" "$ROOT"

# the sonames the package carries: neither required nor provided
private=$(find "$ROOT/opt/hydra-neo" -name '*.so*' -printf '%f\n' | sed 's/[.+]/\\&/g' | sort -u | paste -sd'|')

mkdir -p "$WORK"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}
cat > "$WORK/SPECS/hydra-neo.spec" <<SPEC
Name:           hydra-neo
Version:        $VERSION
Release:        $RELEASE
Summary:        Hydra game launcher
License:        Apache-2.0 WITH Commons-Clause
URL:            https://github.com/DaniNocchi/hydra
ExclusiveArch:  x86_64
Recommends:     python3 xdg-utils

# the files are already built: no stripping, no debug package, no
# byte-compiling
%global debug_package %{nil}
%global __os_install_post %{nil}
%global __provides_exclude_from ^/opt/hydra-neo/.*\$
%global __requires_exclude ^(${private:-NONE})(\\(.*\\))?\$

%description
The native build of the Hydra launcher (Rust and GPUI), with the autoscan
fork's Auto Scan.

%install
cp -a "$ROOT"/. %{buildroot}/
rm -rf %{buildroot}/DEBIAN

%post
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi

%postun
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi

%files
/opt/hydra-neo
/usr/bin/hydra-neo
/usr/share/applications/hydra-neo.desktop
/usr/share/icons/hicolor/256x256/apps/hydra-neo.png
SPEC

rpmbuild -bb --quiet --define "_topdir $WORK" --define "_build_id_links none" \
  "$WORK/SPECS/hydra-neo.spec"
rpm_file=$(find "$WORK/RPMS" -name '*.rpm' | head -n1)
[ -n "$rpm_file" ] || { echo "rpmbuild made no rpm" >&2; exit 1; }
name=$(basename "$DEB" .deb)
name="${name%-amd64}-x86_64.rpm"
mkdir -p "$OUT"
cp "$rpm_file" "$OUT/$name"
echo "$OUT/$name ($(du -m "$OUT/$name" | cut -f1) MB)"
rpm -qp --requires "$OUT/$name" | sed 's/^/  requires: /'
