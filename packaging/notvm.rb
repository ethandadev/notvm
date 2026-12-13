# Homebrew cask for notvm. It goes in Casks/ of a tap repository, ethandadev/homebrew-tap, after which:
#   brew install --cask ethandadev/tap/notvm
# For a new release, change the version and the checksum.
cask "notvm" do
  version "0.4.0"
  sha256 "444f11a74ee76833fb7bce6777ff52e707ee621d80150bdc947b4dc18325c02f"

  url "https://github.com/ethandadev/notvm/releases/download/v#{version}/notvm-#{version}.dmg"
  name "notvm"
  desc "Virtual machines made to look like real laptops"
  homepage "https://notvm.ethandadev.com/"

  depends_on arch: :arm64
  depends_on macos: ">= :tahoe"

  app "notvm.app"
end
