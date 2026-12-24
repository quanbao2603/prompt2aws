class Prompt2aws < Formula
  desc "Local-first, AWS-first semantic architecture CLI, Web Canvas server, and MCP server"
  homepage "https://github.com/quanbao2603/prompt2aws"
  version "0.2.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/quanbao2603/prompt2aws/releases/download/v#{version}/prompt2aws-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_AARCH64_APPLE_DARWIN_SHA256"
    end
    on_intel do
      url "https://github.com/quanbao2603/prompt2aws/releases/download/v#{version}/prompt2aws-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_X86_64_APPLE_DARWIN_SHA256"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/quanbao2603/prompt2aws/releases/download/v#{version}/prompt2aws-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_AARCH64_LINUX_GNU_SHA256"
    end
    on_intel do
      url "https://github.com/quanbao2603/prompt2aws/releases/download/v#{version}/prompt2aws-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_X86_64_LINUX_GNU_SHA256"
    end
  end

  def install
    bin.install "prompt2aws"
    bin.install "prompt2aws-server"
    bin.install "prompt2aws-mcp"
  end

  test do
    assert_match "prompt2aws", shell_output("#{bin}/prompt2aws --version")
    assert_match "prompt2aws-server", shell_output("#{bin}/prompt2aws-server --version")
    assert_match "prompt2aws-mcp", shell_output("#{bin}/prompt2aws-mcp --version")
  end
end
