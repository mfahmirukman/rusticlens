class Rusticlens < Formula
  desc "Native Rust Kubernetes IDE (GUI + TUI, no Electron)"
  homepage "https://github.com/mfahmirukman/rusticlens"
  version "0.6.7"
  license "MIT"

  on_macos do
    url "https://github.com/mfahmirukman/rusticlens/releases/download/v#{version}/rusticlens-#{version}-macos-universal.tar.gz"
    # Update on each release: sha256 of the macos-universal tarball.
    sha256 "REPLACE_WITH_RELEASE_SHA256"
  end

  on_linux do
    url "https://github.com/mfahmirukman/rusticlens/releases/download/v#{version}/rusticlens-#{version}-linux-x86_64.tar.gz"
    # Update on each release: sha256 of the linux-x86_64 tarball.
    sha256 "REPLACE_WITH_RELEASE_SHA256"
  end

  def install
    bin.install "rusticlens", "rusticlens-tui"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rusticlens-tui --version")
  end
end
