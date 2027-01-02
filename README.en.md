<div align="center">

<img src="web/public/hero.svg" alt="Avash" width="150">

# Avash

**Avash, the open, secure and fast remote connection manager.**

Avash brings SSH, RDP, VNC, SFTP and serial ports together in a single
application, on Linux, Windows and macOS. It reads and writes your
`~/.ssh/config` as is and verifies every server before sending a credential.

[Website](https://adrienavalon.github.io/avash/en/) · [Français](README.md) · [English](README.en.md)

[![Platforms](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows%20%C2%B7%20macOS-informational)](#install)
[![License](https://img.shields.io/badge/license-AGPL--3.0-e05d44.svg)](LICENSE)

[![CI](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml)
[![Security](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml)
[![SonarCloud](https://img.shields.io/badge/SonarCloud-analyzed-informational)](https://sonarcloud.io/project/overview?id=AdrienAvalon_avash)
[![Tests](https://img.shields.io/badge/tests-4816-informational.svg)](docs/qualite.md)
[![OpenSSF Best Practices](https://img.shields.io/badge/OpenSSF%20Best%20Practices-passing-brightgreen)](https://www.bestpractices.dev/projects/18103)
[![OpenSSF Baseline](https://img.shields.io/badge/OpenSSF%20Baseline-level%202-brightgreen)](https://www.bestpractices.dev/projects/18103/baseline-2)
[![REUSE](https://img.shields.io/badge/REUSE-compliant-brightgreen)](REUSE.toml)

<img src="docs/captures/en/demo.webp" alt="Demo: the home screen, an SSH terminal with its security bar, the SFTP panel, then a Linux (XFCE) desktop over RDP, inside Avash" width="880">

</div>

> The project's documentation and code are written in French. The interface
> is available in French and English, and issues, pull requests and commit
> messages are welcome in either language.

## Principles

- **Secure**: secrets encrypted at rest, servers verified before any
  credential, code analyzed, fuzzed and tested on every commit.
- **Fast**: Rust core, lightweight interface (Tauri 2, no Electron); 9 ms
  from keystroke to frame (median) on the reference measurement; the bench
  compares typing latency on every PR that touches code
  ([quality](docs/qualite.md#banc-de-performance--mesurer-avant-de-croire), in French).
- **Everywhere**: the same features on Linux, Windows and macOS.
- **Traceable**: if you turn it on, every SSH and serial session is logged,
  encrypted, and can produce its procedure or report.
- **Open**: free license, no usage limits, no account, no telemetry.

## Features

| Feature | What it brings |
|---|---|
| **SSH** | full terminal (xterm.js), tabs, `~/.ssh/config` read and written as is, chained `ProxyJump`, agent, keys generated and deployed, a status bar showing the negotiated algorithms |
| **RDP** | Windows, xrdp and GNOME Remote Desktop desktops (IronRDP), native resizing, clipboard and files both ways, a local folder served as a drive, remote sound |
| **VNC** | in the same window, encrypted with VeNCrypt when the server offers it, certificate pinned on first contact; unencrypted only with explicit consent |
| **SFTP** | a file panel on the terminal's own session, whole folders, resume of an interrupted transfer, host-to-host copy |
| **Serial** | the console of a switch, a router or a board in a tab |
| **Local** | a shell of the computer in a tab: the system's own on Linux and macOS; PowerShell, the command prompt, Git Bash and WSL distributions on Windows, where Avash also ships its own Unix shell (bash-compatible, with the usual commands, nothing to install) |
| **Tunnels** | local (`-L`), remote (`-R`) and SOCKS (`-D`), with live status |
| **Organization** | folders, tags, search, command palette, snippets, host health, per-folder SSH settings, protected production folders |
| **Traceability** | asciicast recording, command log, encrypted session log, procedure and report generated on your machine |
| **Import** | PuTTY (files or registry) and MobaXterm, RDP desktops and folders included |

Detailed usage, shortcuts and a comparison with other tools are in the
[user guide](docs/guide.en.md).

## Install

Binaries are on the [releases page](https://github.com/AdrienAvalon/avash/releases),
signed for the built-in updater (checked and installed on demand) and
shipped with their checksums. In the
commands below, `x.y.z` is the number of the version you downloaded.

On Windows, Avash also installs with winget. AUR, Homebrew and Flathub
packages are coming (their recipes are in `packaging/`); they will be listed
here once published. Until then, take the files from the releases page.

Each version first appears there as a **pre-release**, on trial for at least
five days; the built-in updater only offers it afterwards. Trying it and
[reporting what is wrong](https://github.com/AdrienAvalon/avash/issues) helps everyone.

### Linux

```bash
chmod +x Avash_x.y.z_amd64.AppImage
./Avash_x.y.z_amd64.AppImage
```

The AppImage bundles everything, WebKitGTK included: nothing to install.
If the system lacks FUSE (`libfuse2`), it also runs with
`./Avash_x.y.z_amd64.AppImage --appimage-extract-and-run`.
For a package-manager install, each release also carries a `.deb` (Debian,
Ubuntu) and an `.rpm` (Fedora, openSUSE):

```bash
sudo apt install ./Avash_x.y.z_amd64.deb      # Debian, Ubuntu
sudo dnf install ./Avash-x.y.z-1.x86_64.rpm    # Fedora
sudo zypper install ./Avash-x.y.z-1.x86_64.rpm # openSUSE
```

No repository serves these packages: they do not update themselves. Avash
reports a new version and points to the releases page.

### Windows

- **winget**: `winget install AdrienAvalon.Avash`.
- **Installer** `Avash_x.y.z_x64-setup.exe`, a regular installation.
- **Portable** `avash-x.y.z-windows-x64.zip`: unzip and run, no installation
  and nothing written to the registry. Keep `avash-rdp.exe` and
  `avash-shell.exe` next to `avash.exe`.

Windows shows a warning on first launch: Avash is not signed with an
Authenticode certificate. "More info", then "Run anyway".

### macOS

`Avash_x.y.z_aarch64.dmg` for Apple silicon Macs. The app is not notarized,
so macOS blocks it on first launch. Then open **System Settings › Privacy &
Security** and choose **Open Anyway** next to Avash, once (macOS 15 and
later). If macOS reports the app as damaged or offers no such button, remove
the quarantine attribute set at download, which lifts the Gatekeeper check
for this application only:
`xattr -dr com.apple.quarantine /Applications/Avash.app`. The macOS version is built and
tested in CI (core, RDP process and interface tests, end-to-end scenarios
with real SSH, SFTP, RDP and VNC connections), less often on actual Macs:
feedback is welcome.

### Verify what you downloaded

```bash
sha256sum --ignore-missing -c SHA256SUMS                            # integrity
gh attestation verify Avash_x.y.z_amd64.AppImage --repo AdrienAvalon/avash \
  --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml \
  --source-ref refs/tags/vx.y.z --deny-self-hosted-runners            # provenance
```

`SHA256SUMS` lists the files to install and their reports; `--ignore-missing`
only checks the ones you downloaded. On macOS, the command is
`shasum -a 256 --ignore-missing -c SHA256SUMS`; on Windows (PowerShell),
`(Get-FileHash .\Avash_x.y.z_x64-setup.exe -Algorithm SHA256).Hash` gives the
hash, to compare with the file's line in `SHA256SUMS`.

The second check proves the file was attested (Sigstore) by this
repository's release workflow, run on this version's tag and on a GitHub-hosted
runner. Details in [SECURITY.md](SECURITY.md) (in French).

### Uninstall

- **Windows**: Settings › Apps › Avash › Uninstall. The "Delete the
  application data" box also removes the configuration (`%APPDATA%\avash`),
  the command log and the recordings (`%LOCALAPPDATA%\avash`). Saved
  passwords stay in Credential Manager; to remove them (PowerShell):

  ```powershell
  cmdkey /list | Select-String 'target=(\S+\.avash)$' | ForEach-Object { cmdkey "/delete:$($_.Matches.Groups[1].Value)" }
  ```

- **Linux**: `sudo apt remove avash` or `sudo dnf remove avash` (for the
  AppImage, delete the file). The configuration and data stay in
  `~/.config/avash` and `~/.local/share/dev.avash.app`; passwords stay in the
  desktop keyring: `secret-tool clear service avash` (package
  `libsecret-tools`).
- **macOS**: move Avash to the Trash. The configuration and data stay in
  `~/Library/Application Support`, folders `avash` and `dev.avash.app`, and in
  `~/Library/WebKit/dev.avash.app` and `~/Library/Caches/dev.avash.app`; passwords
  stay in the keychain
  (Keychain Access app, search for "avash").

Your OpenSSH configuration (`~/.ssh`) is never touched.

On macOS, since the application is not signed by Apple, the keychain may ask for your
permission again after each update: answer "Always Allow".

### From source

Rust 1.98 or later, Node.js 22 or later and Tauri's system dependencies are enough; the
steps are in [CONTRIBUTING.md](CONTRIBUTING.md) (in French).

## Screenshots

<div align="center">
<img src="docs/captures/en/bureau-rdp.png" alt="A Linux (XFCE) desktop over RDP inside Avash, the host list on the left" width="880">
<img src="docs/captures/en/terminal-ssh.png" alt="An SSH session inside Avash; at the bottom, the security status bar flags a first contact and shows the host key fingerprint" width="880">
<img src="docs/captures/en/sftp.png" alt="The SFTP panel next to the terminal: a backups folder, a finished transfer in the queue" width="880">
<img src="docs/captures/en/accueil.png" alt="Avash home in the dark theme: hosts table, pinned hosts and folders on the left, keys at the bottom" width="49%">
<img src="docs/captures/en/accueil-clair.png" alt="The same home screen in the light theme" width="49%">
</div>

## Security

- Passwords in the system keyring; host keys verified over SSH, RDP and VNC
  before any credential.
- Legacy connections (RC4, old TLS, no NLA) only with your explicit consent.
- The session log is off by default; once turned on, it is encrypted at
  rest, keeps keystrokes for 30 days by default, without the passwords
  recognized as you type them, which are not written, and can be turned off
  for a host
  ([details](SECURITY.md#le-journal-des-sessions--coupé-par-défaut-chiffré-et-ce-quil-garde), in French).
- A generated procedure includes secrets in clear text (tokens in commands,
  displayed secrets) only when the option is checked; that choice is
  confirmed at each generation. A password typed at a prompt without echo is
  no longer in the log: no document carries it.
- A provenance attestation on every published binary, a software bill of
  materials per release, no telemetry.
- A verification report attached to every release: binary hardening,
  dependency security advisories, antivirus scan.

Security model and vulnerability reporting: [SECURITY.md](SECURITY.md) (reporting section in English).

## Quality

**4816 tests** on every commit, all of them on Linux, a large share on
Windows and macOS (breakdown in [docs/qualite.md](docs/qualite.md), in French):

| Level | Tests | In a word |
|---|---:|---|
| Rust core and integration against a real sshd | 1485 | parsers, import, SFTP, tunnels, jump hosts, encrypted session log |
| Tauri interface | 460 | commands, session store, keyboard |
| RDP process | 517 | negotiation, graphics pipeline, VNC session, clipboard files, replay of session recordings, mutation fuzzing |
| Test servers | 35 | server-side RDPDR (hand-written decoders, scenario state machine, full dialogue with the application's channel) and the VNC server |
| Embedded shell | 39 | the binary run on real scripts, its commands, no file of the computer read or written |
| Vendored IronRDP and vnc-rs crates | 705 | our fixes, a hostile VNC server, and the upstream tests that ran nowhere |
| Web interface (Vitest) | 1433 | pure logic, VNC keysyms, translations |
| End to end (WebdriverIO) | 142 | the real application, actual SSH, RDP and VNC connections, `axe-core` audit |


On top of that: strict `clippy`, ESLint, `cargo audit`, `cargo deny`, CodeQL,
Semgrep, SonarCloud, gitleaks, the [OpenSSF Scorecard](https://scorecard.dev/viewer/?uri=github.com/AdrienAvalon/avash), twenty-four cargo-fuzz targets and xrdp
servers in containers. Details: [docs/qualite.md](docs/qualite.md) (in French).

## Contributing

Bugs and proposals go to the
[issues](https://github.com/AdrienAvalon/avash/issues/new/choose), questions to
the [discussions](https://github.com/AdrienAvalon/avash/discussions). Before a
PR: [CONTRIBUTING.md](CONTRIBUTING.md) and
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Issues, pull requests and commit
messages are welcome in French or English.

## Documentation

- [docs/guide.en.md](docs/guide.en.md), the user guide ([in French](docs/guide.md))
- [CHANGELOG.md](CHANGELOG.md), the release history (in French)
- [docs/feuille-de-route.md](docs/feuille-de-route.md), the roadmap by axis (in French)
- [docs/qualite.md](docs/qualite.md), the tests and the quality chain (in French)
- [docs/architecture.md](docs/architecture.md), the technical architecture (in French)
- [SECURITY.md](SECURITY.md), the security model (in French)
- [docs/argumentaire-securite.md](docs/argumentaire-securite.md), the security assurance case (in French)
- [GOVERNANCE.md](GOVERNANCE.md), governance and roles (in French)
- [conformite/README.md](conformite/README.md), the conformance servers in containers (in French)
- [RELEASE.md](RELEASE.md), building and distributing (in French)

## License

Avash is distributed under the **[AGPL-3.0-or-later](LICENSE)** license. It
allows any use, commercial included; whoever distributes Avash, or offers a
modified version of it over a network, provides the sources under the same
terms. The license text is authoritative.

Bundled third-party components keep their licenses; they are listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (in French).

© 2026 The Avash contributors.
