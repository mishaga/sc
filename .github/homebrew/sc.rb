# Template for the formula in the mishaga/homebrew-tap repository.
#
# The `homebrew` job of .github/workflows/release.yml fills in the @…@
# placeholders for every release and pushes the result to Formula/sc.rb in the
# tap. Do not edit the formula in the tap by hand: the next release overwrites it.
#
# The formula installs the prebuilt release tarballs instead of building from
# source, so a user needs no Rust toolchain.
class Sc < Formula
  desc "Two-panel terminal file manager"
  homepage "https://github.com/mishaga/sc"
  version "@VERSION@"

  on_macos do
    on_arm do
      url "https://github.com/mishaga/sc/releases/download/#{version}/sc-macos-arm64.tar.gz"
      sha256 "@SHA256_MACOS_ARM64@"
    end
    on_intel do
      url "https://github.com/mishaga/sc/releases/download/#{version}/sc-macos-amd64.tar.gz"
      sha256 "@SHA256_MACOS_AMD64@"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/mishaga/sc/releases/download/#{version}/sc-linux-arm64.tar.gz"
      sha256 "@SHA256_LINUX_ARM64@"
    end
    on_intel do
      url "https://github.com/mishaga/sc/releases/download/#{version}/sc-linux-amd64.tar.gz"
      sha256 "@SHA256_LINUX_AMD64@"
    end
  end

  def install
    # each tarball holds a bare `sc` at its root
    bin.install "sc"
  end

  test do
    assert_equal "sc #{version}", shell_output("#{bin}/sc --version").strip
  end
end
