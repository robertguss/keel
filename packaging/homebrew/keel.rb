class Keel < Formula
  desc "Unified Rust data-stack CLI for contracts, SQL trust, privacy twins, querying, and ML"
  homepage "https://github.com/robertguss/keel-stack"
  version "0.1.0"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/robertguss/keel-stack/releases/download/v#{version}/keel-aarch64-apple-darwin.tar.gz"
    else
      url "https://github.com/robertguss/keel-stack/releases/download/v#{version}/keel-x86_64-apple-darwin.tar.gz"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/robertguss/keel-stack/releases/download/v#{version}/keel-aarch64-unknown-linux-gnu.tar.gz"
    else
      url "https://github.com/robertguss/keel-stack/releases/download/v#{version}/keel-x86_64-unknown-linux-gnu.tar.gz"
    end
  end

  def install
    bin.install "keel"
    generate_completions_from_executable(bin/"keel", "completions")
  end

  def caveats
    <<~EOS
      To install legacy multi-call binary names (datakeel, statkeel, auditkeel, etc.):
        keel shims install --dir #{HOMEBREW_PREFIX}/bin
    EOS
  end

  test do
    assert_match "keel", shell_output("#{bin}/keel --version")
    output = shell_output("#{bin}/keel doctor --format agent")
    assert_match "\"ok\":true", output
  end
end
