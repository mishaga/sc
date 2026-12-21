#!/bin/sh
# Pack a prebuilt `sc` binary into swift-commander_<version>_<arch>.deb.
#
#   build-deb.sh <version> <debian-arch> <path/to/sc> <output.deb>
#
# Called by the `build` job of .github/workflows/release.yml for each Linux
# target. Needs only dpkg-deb, which every Debian-based image has.
set -eu

version="$1"
arch="$2"
binary="$3"
out="$4"

here="$(cd "$(dirname "$0")" && pwd)"

# The modes in the package are the modes on disk: keep them independent of
# whatever umask the caller runs with.
umask 022
root="$(mktemp -d)"
trap 'rm -rf "${root}"' EXIT
# mktemp creates its directory 0700, and that would become the mode of the
# package's top-level `./` entry.
chmod 0755 "${root}"

install -D -m 0755 "${binary}" "${root}/usr/bin/sc"

# Installed-Size is in KiB, counted before DEBIAN/ exists.
size="$(du -sk "${root}/usr" | cut -f 1)"

mkdir "${root}/DEBIAN"
sed -n '/^Package:/,$p' "${here}/control" | sed \
  -e "s/@VERSION@/${version}/" \
  -e "s/@ARCH@/${arch}/" \
  -e "s/@INSTALLED_SIZE@/${size}/" \
  > "${root}/DEBIAN/control"
# a placeholder left unfilled would publish a package dpkg refuses
if grep -n '@[A-Z0-9_]*@' "${root}/DEBIAN/control"; then echo "unfilled placeholder" >&2; exit 1; fi

# xz, not dpkg's newer zstd default on Ubuntu: every dpkg still in use reads xz.
dpkg-deb --root-owner-group -Zxz --build "${root}" "${out}"
