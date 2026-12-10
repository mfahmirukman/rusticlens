class Rusticlens < Formula
  desc "Native Rust Kubernetes IDE (GUI + TUI, no Electron)"
  homepage "https://github.com/mfahmirukman/rusticlens"
  version "0.7.3"
  license "MIT"

  on_macos do
    url "https://github.com/mfahmirukman/rusticlens/releases/download/v#{version}/rusticlens-#{version}-macos-universal.tar.gz"
    # Update on each release: sha256 of the macos-universal tarball.
    sha256 "4a0b0ea1a1d988aa4d69148726adc07040f7cf25808dd7c3aa327c7f1805bc9d"
  end

  on_linux do
    url "https://github.com/mfahmirukman/rusticlens/releases/download/v#{version}/rusticlens-#{version}-linux-x86_64.tar.gz"
    # Update on each release: sha256 of the linux-x86_64 tarball.
    sha256 "60b5b8bb36f031f367bccca58c79d37824c2a6796b7a5480c83b869cebdc78f4"
  end

  def install
    bin.install "rusticlens", "rusticlens-tui"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rusticlens-tui --version")
  end
end
