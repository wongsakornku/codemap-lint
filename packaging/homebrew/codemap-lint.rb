class CodemapLint < Formula
  desc "Zero-build cross-layer wiring verifier for CI and AI coding agents"
  homepage "https://github.com/wongsakornku/codemap-lint"
  version "0.2.0"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/wongsakornku/codemap-lint/releases/download/v#{version}/codemap-lint-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_AARCH64_APPLE_DARWIN_SHA256"
    else
      url "https://github.com/wongsakornku/codemap-lint/releases/download/v#{version}/codemap-lint-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_X86_64_APPLE_DARWIN_SHA256"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/wongsakornku/codemap-lint/releases/download/v#{version}/codemap-lint-aarch64-unknown-linux-musl.tar.gz"
      sha256 "REPLACE_WITH_AARCH64_LINUX_MUSL_SHA256"
    else
      url "https://github.com/wongsakornku/codemap-lint/releases/download/v#{version}/codemap-lint-x86_64-unknown-linux-musl.tar.gz"
      sha256 "REPLACE_WITH_X86_64_LINUX_MUSL_SHA256"
    end
  end

  def install
    bin.install "codemap-lint"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/codemap-lint --version")
  end
end
