# Cask Homebrew pour macOS (Mac à puce Apple). À soumettre au dépôt
# Homebrew/homebrew-cask une fois l'application notarisée ; l'empreinte et la version se relèvent depuis le
# SHA256SUMS de la release GitHub. `livecheck` suit les releases pour
# `brew bump-cask-pr`.
cask "avash" do
  version "0.20.0"
  sha256 "0d3ff871f19efdaf360bf6e68978d59fdc40fb181bf977687128ea616779fad8"

  url "https://github.com/AdrienAvalon/avash/releases/download/v#{version}/Avash_#{version}_aarch64.dmg",
      verified: "github.com/AdrienAvalon/avash/"
  name "Avash"
  desc "Open, secure and fast remote connection manager (SSH, RDP, VNC, SFTP, serial)"
  homepage "https://github.com/AdrienAvalon/avash"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: ">= :ventura"

  app "Avash.app"

  # Les trois répertoires `dev.avash.app` ne couvrent que l'état de la
  # webview Tauri. Le cœur range
  # le sien (bureaux RDP, tunnels, snippets, empreintes TOFU, enregistrements)
  # sous `config_dir()/avash`, soit `~/Library/Application Support/avash` sur
  # macOS ; sans cette ligne, `brew uninstall --zap` le laisserait sur le disque.
  zap trash: [
    "~/Library/Application Support/avash",
    "~/Library/Application Support/dev.avash.app",
    "~/Library/Caches/dev.avash.app",
    "~/Library/WebKit/dev.avash.app",
  ]

  caveats <<~EOS
    Avash n'est pas notarisé par Apple : macOS le bloque au premier lancement.
    Ouvrez alors Réglages Système > Confidentialité et sécurité et choisissez
    « Ouvrir quand même » en face d'Avash, une fois (macOS 15 et suivants).
    Avash is not notarized: macOS blocks it on first launch. Then open
    System Settings > Privacy & Security and choose "Open Anyway" next to
    Avash, once (macOS 15 and later).
  EOS
end
