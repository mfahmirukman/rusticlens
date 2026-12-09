class Rusticlens < Formula
  desc "Native Rust Kubernetes IDE (GUI + TUI, no Electron)"
  homepage "https://github.com/mfahmirukman/rusticlens"
  version "0.7.1"
  license "MIT"

  on_macos do
    url "https://github.com/mfahmirukman/rusticlens/releases/download/v#{version}/rusticlens-#{version}-macos-universal.tar.gz"
    # Update on each release: sha256 of the macos-universal tarball.
    sha256 "d72750868d57f206fa853b2e4202e955d6c4226d45b998c0ae5d7ec2ddb860e0"
  end

  on_linux do
    url "https://github.com/mfahmirukman/rusticlens/releases/download/v#{version}/rusticlens-#{version}-linux-x86_64.tar.gz"
    # Update on each release: sha256 of the linux-x86_64 tarball.
    sha256 "1d2f0f9a6ae4a385a5ca0f1047a4c37412616c9a12311e52650b9b7dcbd8bc86"
  end

  def install
    bin.install "rusticlens", "rusticlens-tui"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rusticlens-tui --version")
  end
end
