class Loadtest < Formula
  desc "Load testing CLI that fires concurrent HTTP requests from JSON scenarios"
  homepage "https://github.com/dmnkx/homebrew-loadtest"
  url "https://github.com/dmnkx/homebrew-loadtest/archive/refs/tags/v0.0.0.tar.gz"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"
  license :cannot_represent

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match "Usage: loadtest", shell_output("#{bin}/loadtest --help")
  end
end
