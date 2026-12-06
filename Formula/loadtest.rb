class Loadtest < Formula
  desc "Load testing CLI that fires concurrent HTTP requests from JSON scenarios"
  homepage "https://github.com/dmnkx/homebrew-loadtest"
  url "https://github.com/dmnkx/homebrew-loadtest/archive/refs/tags/v0.1.0.tar.gz"
  sha256 "4bb6a2fa3edfb337d5b82a5b1bc4d7a9bebe6789c4beaa48c34ee7e4861ff2ba"
  license :cannot_represent

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match "Usage: loadtest", shell_output("#{bin}/loadtest --help")
  end
end
