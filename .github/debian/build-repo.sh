#!/bin/sh
# Turn a directory of .deb files into a signed APT repository.
#
#   build-repo.sh <site-dir>
#
# <site-dir>/pool/ must already hold the packages, and gpg's keyring must hold
# exactly one secret key, without a passphrase: the repository signing key.
# Called by the `apt` job of .github/workflows/release.yml, whose output is
# served by GitHub Pages; users point apt at it with
#
#   deb [arch=amd64,arm64 signed-by=/etc/apt/keyrings/swift-commander.gpg] https://mishaga.github.io/sc stable main
#
# The binaries are static, so one suite (`stable`) serves every Debian and
# Ubuntu release. The site is rebuilt from nothing on every release and carries
# only that release's packages: apt only ever needs the newest, and nothing
# accumulates in git or in the Pages artifact. Needs apt-ftparchive (apt-utils)
# and gpg.
set -eu

site="$1"
dist=dists/stable
archs="amd64 arm64"

cd "${site}"

for arch in ${archs}; do
  dir="${dist}/main/binary-${arch}"
  mkdir -p "${dir}"
  # Filename: entries come out relative to the site root, as apt expects
  apt-ftparchive --arch "${arch}" packages pool > "${dir}/Packages"
  # an empty index would publish a repository that installs nothing
  grep -q '^Package: swift-commander$' "${dir}/Packages" || { echo "no ${arch} package in pool/" >&2; exit 1; }
  gzip -9 -k -n "${dir}/Packages"
done

# The Release file lists checksums of everything under dists/stable, so it is
# written outside that tree first: otherwise apt-ftparchive would hash its own
# half-written output.
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=swift-commander \
  -o APT::FTPArchive::Release::Label="Swift Commander" \
  -o APT::FTPArchive::Release::Suite=stable \
  -o APT::FTPArchive::Release::Codename=stable \
  -o APT::FTPArchive::Release::Architectures="${archs}" \
  -o APT::FTPArchive::Release::Components=main \
  -o APT::FTPArchive::Release::Description="Swift Commander, a two-panel terminal file manager" \
  release "${dist}" > Release.tmp
mv Release.tmp "${dist}/Release"

# InRelease is what current apt reads; Release.gpg serves the old ones.
gpg --batch --yes --clearsign --output "${dist}/InRelease" "${dist}/Release"
gpg --batch --yes --armor --detach-sign --output "${dist}/Release.gpg" "${dist}/Release"

# The public key users download into /etc/apt/keyrings: a binary keyring,
# which every apt accepts for signed-by.
gpg --batch --export > swift-commander.gpg

# Check the signature the way apt will, against nothing but the published key.
gpgv --keyring ./swift-commander.gpg "${dist}/InRelease"
