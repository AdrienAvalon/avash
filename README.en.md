<div align="center">

<img src="web/public/hero.svg" alt="avash" width="150">

# avash

**A native, fast and secure SSH, RDP and VNC connection manager.**

Your SSH terminals, your remote desktops and your file transfers in a single
application, which reads your `~/.ssh/config` as it is.

[Website](https://adrienavalon.github.io/avash/en/) · [Français](README.md) · [English](README.en.md)

[![Version](https://img.shields.io/badge/version-0.18.5-0f7a52.svg)](https://github.com/AdrienAvalon/avash/releases/latest)
[![winget](https://img.shields.io/badge/winget-AdrienCros.Avash-0078d4.svg)](https://github.com/microsoft/winget-pkgs/tree/master/manifests/a/AdrienCros/Avash)
[![Platforms](https://img.shields.io/badge/Linux%20%C2%B7%20Windows%20%C2%B7%20macOS-platforms-informational)](#install)
[![License](https://img.shields.io/badge/license-AGPL--3.0-e05d44.svg)](LICENSE)

[![CI](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml)
[![Security](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml)
[![OpenSSF Scorecard](https://img.shields.io/badge/OpenSSF%20Scorecard-report-informational.svg)](https://scorecard.dev/viewer/?uri=github.com/AdrienAvalon/avash)
[![Tests](https://img.shields.io/badge/tests-3195%20passing-brightgreen.svg)](docs/qualite.md)
[![Coverage](https://img.shields.io/badge/coverage-84%25%20of%20lines-brightgreen.svg)](docs/qualite.md#couverture-et-mutations--le-workflow-hebdomadaire)
[![Mutants](https://img.shields.io/badge/mutants-201%2F264%20caught-brightgreen.svg)](docs/qualite.md#couverture-et-mutations--le-workflow-hebdomadaire)

<img src="docs/captures/demo.webp" alt="Demo: the home screen, an SSH terminal with its security bar, the SFTP panel, then a Windows 11 desktop, inside avash" width="880">

</div>

> **New in 0.14.** A redesigned identity, "Ink and mint" (new logo, dark and
> light themes, a cleaner home screen), and a **security status bar** under
> every SSH terminal: known host key or first contact, fingerprint, the
> algorithms actually negotiated. Details in the [CHANGELOG](CHANGELOG.md).

> The project's language is French: documentation, commit messages and the
> interface strings live in French first. The interface itself is available in
> French and English, and issues are welcome in either language.

## At a glance

| Feature | What it brings |
|---|---|
| **SSH** | full terminal (xterm.js), tabs, chained `ProxyJump`, agent, keys generated and deployed from the app, a status bar that states what the handshake established |
| **RDP** | Windows, xrdp and GNOME Remote Desktop desktops built in (IronRDP), native resizing with no image scaling, clipboard shared on request, files copied and pasted both ways, a local folder served as a drive on the remote desktop, remote sound; servers without NLA, with pre-2016 TLS suites or limited to legacy RDP security (RC4) can be reached, with your consent only |
| **VNC** | VNC desktops in the same window (ZRLE, keyboard as keysyms, clipboard), encrypted with VeNCrypt when the server offers it, certificate pinned on first contact |
| **SFTP** | a file panel on the terminal's own session: browse, upload and download files or whole folders, resume an interrupted transfer, a transfer queue with speeds, host-to-host copy without touching the local disk |
| **Serial** | the console of a switch, a router or a board in a terminal tab, ports detected on the machine, speed of your choice |
| **Tunnels** | local (`-L`), remote (`-R`) and SOCKS (`-D`), with live status |
| **Organisation** | drag-and-drop folders, tags, instant search, command palette, snippets, host health, session recording, command log, encrypted session log and intervention documents (procedure, customer report, audit) |
| **Import** | PuTTY (files or registry) and MobaXterm, RDP desktops and folders included |
| **Security** | passwords in the system keyring, host keys checked for SSH **and** RDP before any credential leaves, no telemetry |

<div align="center">
<img src="docs/captures/bureau-rdp.png" alt="A Windows 11 desktop inside avash, the host list on the left" width="880">
</div>

## Why avash

- **Nothing to migrate.** avash reads `~/.ssh/config` and writes what you add
  in OpenSSH's own format: your hosts show up on first launch, and `ssh` on the
  command line keeps seeing the same thing.
- **Native.** Tauri 2 and Rust, no Electron: an installer of about ten
  megabytes, a start-up in a fraction of a second, a remote desktop that
  follows the window pixel for pixel.
- **Safe by default.** A server whose key changed is refused, for SSH as for
  RDP, and an RDP server cannot obtain a password without mutual
  authentication. Secrets live in the keyring, never in a file.
- **Legible.** Under every terminal, one line states what the connection
  really negotiated: host key already known or learned just now, fingerprint,
  key exchange, cipher, authentication method. Nothing is inferred from the
  configuration.
- **Free software.** AGPL-3.0, auditable code, binaries with a provenance
  attestation and a software bill of materials (SBOM).

<div align="center">
<img src="docs/captures/terminal-ssh.png" alt="An SSH session inside avash; at the bottom, the security status bar flags a first contact and shows the host key fingerprint and the negotiated algorithms" width="880">
</div>

## Install

Binaries are on the [releases page](https://github.com/AdrienAvalon/avash/releases/latest),
signed for the automatic updater and shipped with their checksums. In the
commands below, `x.y.z` is the number of the version you downloaded.

### Linux

```bash
chmod +x Avash_x.y.z_amd64.AppImage
./Avash_x.y.z_amd64.AppImage
```

The AppImage bundles everything, WebKitGTK included: nothing to install.
For a package-manager install, each release also carries a `.deb` (Debian,
Ubuntu) and an `.rpm` (Fedora, openSUSE):

```bash
sudo apt install ./Avash_x.y.z_amd64.deb      # Debian, Ubuntu
sudo dnf install ./Avash-x.y.z-1.x86_64.rpm    # Fedora
```

Arch Linux: `packaging/aur/avash/PKGBUILD` builds the package from source
(`makepkg -si`).

### Windows

```powershell
winget install AdrienCros.Avash
```

- **winget** installs the installer below and updates it along with the rest
  of the machine (`winget upgrade`).
- **Installer** `Avash_x.y.z_x64-setup.exe`, a regular installation.
- **Portable** `avash-x.y.z-windows-x64.zip`: unzip and run, no installation
  and nothing written to the registry. Keep `avash-rdp.exe` next to
  `avash.exe`.

Windows shows a warning on first launch: avash is not signed with an
Authenticode certificate. "More info", then "Run anyway".

### macOS

`Avash_x.y.z_aarch64.dmg` for Apple silicon Macs. The app is not notarised:
right-click the application, **Open**, once. The macOS build is built and
tested in CI but has not been tried on a real machine yet: feedback welcome.

### Verify what you downloaded

```bash
sha256sum -c SHA256SUMS                                             # integrity
gh attestation verify Avash_x.y.z_amd64.AppImage --repo AdrienAvalon/avash \
  --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml \
  --source-ref refs/tags/vx.y.z --deny-self-hosted-runners            # provenance
```

The second check proves the file was attested (Sigstore) by this
repository's release workflow, `release.yml`, run on this version's tag and on
a GitHub-hosted runner. Replace `x.y.z` with the version you downloaded. With
`--repo` alone, gh would only enforce the repository: an attestation produced
by any other workflow of the repository would be accepted, notably by offline
verification (`--bundle`). Details in [SECURITY.md](SECURITY.md) (in French).

### From source

Rust 1.98 or later, Node.js 22 and Tauri's system dependencies are enough; the
steps
are in [CONTRIBUTING.md](CONTRIBUTING.md) (in French). `./scripts/release.sh`
runs validation, build and checksums in one go.

### First launch, in three moves

1. Your hosts from `~/.ssh/config` are already in the sidebar; **double-click**
   to open a terminal, `Ctrl+Shift+B` for the file panel.
2. **Direct connection** for an SSH server or an RDP desktop that is not there
   yet; tick "save" and it stays, in OpenSSH's own format.
3. `Ctrl+Shift+K` for everything else: hosts, tunnels, snippets, language, host
   health, recordings. The password, once: it goes to the keyring.

## Day to day

<div align="center">
<img src="docs/captures/accueil.png" alt="avash home in the dark theme: hosts in folders, shortcuts" width="49%">
<img src="docs/captures/accueil-clair.png" alt="The same home screen in the light theme" width="49%">
</div>

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+K` | Command palette: hosts, actions, language, health, recordings |
| `Ctrl+W` · `Ctrl+Tab` · `Ctrl+1`…`9` | Close (asks first if the session is live), next, go to a tab |
| `Ctrl+Shift+C` · `Ctrl+Shift+V` | Copy, paste in a terminal; on Windows, `Ctrl+C` (with a selection) and `Ctrl+V` too, as in Windows Terminal |
| `Ctrl+Shift+B` | File panel (SFTP) |
| `Ctrl+Shift+E` | Split view: two tabs side by side |
| `↑` `↓` `Enter` `Shift+F10` | The whole sidebar from the keyboard |

Outside a terminal, `Ctrl+K` and `Ctrl+B` are enough; inside one, they stay
with the remote shell (tmux prefix, readline's kill to end of line).

<div align="center">
<img src="docs/captures/sftp.png" alt="The SFTP panel next to the terminal: a backups folder, a finished transfer in the queue" width="880">
</div>

- **Settings**: the gear at the top of the sidebar gathers every setting
  (language, theme, text size, `Ctrl+C`/`Ctrl+V`, remote desktop clipboard and
  sound, command log, session log); the palette keeps them too. It also checks
  for updates, like a click on the version number.
- Interface in **French** and **English**: follows the locale, switchable from
  the settings or the palette, or `AVASH_LANGUE=fr|en`.
- **Dark or light**: the theme switches with one click at the top of the
  sidebar. Fonts are bundled, the interface loads nothing from the network.
- **Host health**: one TCP probe per host, on demand or at start-up, a light on
  each row.
- **Session recording** in asciicast v2, replayable with `asciinema play`; the
  output, never the keystrokes.
- **Command log** of what is run over SSH, read from the session logs (and
  from the old plain-text daily log, off by default): the line as it was on
  screen when it was sent, so never a password typed at a prompt; secrets
  written in a command masked, search, export, adjustable retention (90 days
  by default). The remote shell's OSC 133 marks, when it sends them, add the
  exit code.
- **Session log**, always on: every SSH and serial session is recorded on the
  computer, output, keystrokes (passwords included), commands and exit codes,
  in an **encrypted** (AES-256-GCM) and chained file whose key lives in the
  system keyring. "Check integrity" tells, for each session, whether it is
  intact, truncated or altered; a light on each tab says it is recorded. The
  key exports and imports under a passphrase, retention is adjustable (one
  year by default), and a session exports to asciicast, keystrokes only in an
  encrypted zip archive. What it keeps and what it guarantees is in
  [SECURITY.md](SECURITY.md).
- **Generate a document** of an intervention from the session log, without
  AI and without sending anything off the computer: pick a period and its
  sessions, Avash writes in Markdown a **procedure** (to redo later, or
  reusable on another machine, names and addresses replaced by placeholders),
  a **customer report** reviewed item by item before it is written, and a full
  **audit** that only leaves in an encrypted zip archive. A marker set with
  `Ctrl+Shift+M` opens a step. By default, the procedure keeps
  **everything**, in order: full outputs, typos, and **passwords in clear
  text**, typed or injected (keyring, secret snippets), with the tokens in
  commands and the secrets in outputs (confirmed at every generation; untick
  “Include passwords” for a procedure without them). The customer report is cleaned up (retried
  typos, duplicates, look-only commands), truncated, and its typed passwords
  and displayed secrets are always masked by heuristics, which have their
  limits (written in [SECURITY.md](SECURITY.md)): it is reviewed before it is
  written. “Clean up”, “Full outputs” and “Colours” are chosen per document:
  with colours (the procedure's default), a coloured output comes out as an
  HTML `<pre>` block with inline styles, which VS Code, Obsidian and Typora
  show in colour and GitHub shows without (it strips the styles). A
  full-screen application (vim, less, top) is summarised, not reproduced.
  Commands checked under bash, zsh, fish, tmux, PowerShell and cmd.exe. No marking
  by default; Diffusion Restreinte, Spécial France or free text on request;
  Secret and Très Secret behind a setting, per the French IGI 1300.
- **Accessible**: full keyboard navigation, contrasts checked by `axe-core` on
  both themes.
- **Last time's tabs**: on launch, the home screen offers to reopen what was
  open, direct connections included (host, port and user, never the password,
  asked again on reopening); offered, never imposed.
- **A diagnostic to attach to an issue**: "Export a diagnostic…" in the palette
  writes versions, system, configuration as counts and remote desktop logs;
  never a password nor a host name.

## Compared with other tools

| | avash | PuTTY | MobaXterm | Remmina | Termius |
|---|:-:|:-:|:-:|:-:|:-:|
| SSH, RDP, VNC and SFTP in one window | ✓ | SSH | ✓ | ✓ | SSH, SFTP |
| Reads and writes `~/.ssh/config` | ✓ | – | – | – | import |
| Linux, Windows, macOS | ✓ | Windows, Unix | Windows | Linux | ✓ |
| Native, no Electron | ✓ | ✓ | ✓ | ✓ | – |
| RDP host key checked before credentials | ✓ | – | – | ✓ | – |
| Passwords in the system keyring | ✓ | – | encrypted | ✓ | cloud |
| Free software | AGPL-3.0 | MIT | freemium | GPL-2.0 | subscription |

From each tool's public documentation, September 2026. Open an issue if a cell
is wrong.

## Security

- Passwords **only in the system keyring**, never in clear text on disk nor
  handed to the interface: the native core reads them when connecting, and the
  RDP password goes to the RDP process through standard input, invisible in
  the process list.
- SSH host keys verified (TOFU), connection refused when the key changes,
  **including when only the algorithm differs**. Same rule for the RDP server,
  **before** CredSSP sends any credential; falling back from NLA to plain TLS
  is refused. A server that only speaks legacy RDP security (RC4, no TLS:
  typically an xrdp that cannot read its private key) is refused by default;
  Avash can connect to it with your consent, stating what it costs, and marks
  the tab "RC4". Same rule again for a VNC server under VeNCrypt: certificate
  pinned on first contact, refused if it changes.
- **What was negotiated is on screen.** The status bar of an SSH session shows
  the algorithm and SHA-256 fingerprint of the server key, the key exchange,
  the cipher, the integrity code and the authentication method recorded during
  the handshake. A **first contact**, where the key was just learned and nobody
  compared it to a reference, is flagged in amber.
- Clipboard shared with remote desktops only if you want it, both ways,
  revocable at any time. A folder shared as an RDP drive gives that folder
  only: every path the server asks for is brought back under its root before
  anything is opened.
- Atomic writes of `~/.ssh/config`, `known_hosts` and the configuration files;
  nothing unbounded comes from the network (resolution, surfaces, images,
  command output, clipboard: all capped).
- The session log writes **nothing in clear text** on its own: output and
  keystrokes are encrypted and chained; only the asciicast export without
  keystrokes, which you ask for and which warns you, comes out in clear text.
  A session modified, cut short or deleted reads as "altered", within written
  limits: with the keyring, what follows the last stored head can vanish
  without an alert; under a passphrase or an ephemeral key there is no anchor
  off the disk, and the end of the last launch can vanish without an alert;
  and whoever also holds the key can rewrite everything (`SECURITY.md`).
- No telemetry, no network call other than your connections.
- **A supply chain kept in check**: no dependency alert stays open without a
  written justification, CI actions are pinned to their commit, and every
  published binary carries a verifiable provenance attestation.

The security model, what it covers and what it does not, and how to report a
vulnerability: [SECURITY.md](SECURITY.md).

## Quality

**3195 tests** on every commit, on GitHub Actions (Linux, Windows and macOS,
including conformance against real xrdp servers):

| Level | Tests | In a word |
|---|---:|---|
| Rust core and integration against a real sshd | 947 | parsers, import, SFTP, tunnels, jump hosts, encrypted session log |
| Tauri interface | 345 | commands, session store, keyboard |
| RDP process | 332 | negotiation, graphics pipeline, VNC session, clipboard files, replay of real recordings, mutation fuzzing |
| Test servers | 33 | server-side RDPDR (hand-written decoders, scenario state machine, full dialogue with the client channel) and the VNC server |
| Vendored IronRDP and vnc-rs crates | 668 | our fixes, a hostile VNC server, and the upstream tests that ran nowhere |
| Front (Vitest) | 764 | pure logic, VNC keysyms, translations |
| End to end (WebdriverIO) | 106 | the real application, actual SSH, RDP and VNC connections, `axe-core` audit |

Plus strict `clippy` in debug and release, ESLint, stylelint, knip, `cargo
audit`, `cargo deny`, `npm audit`, CodeQL, gitleaks, the OpenSSF Scorecard, twenty-two
cargo-fuzz targets and an RDP test fleet in containers. One rule stands in for
discipline: **a new test must have been seen failing.** Details, with what each
device actually found: [docs/qualite.md](docs/qualite.md) (in French).

## Architecture

Three components: a reusable SSH core (`crates/avash`), the Tauri application
(`crates/avash-ui`), and a separate remote-desktop process (`rdp-sidecar`:
IronRDP for RDP, vnc-rs for VNC) that talks to the interface over a local
binary WebSocket. Five IronRDP crates and the VNC client are vendored with
targeted fixes, documented in
[rdp-sidecar/vendor/README.md](rdp-sidecar/vendor/README.md). The rest is in
[docs/architecture.md](docs/architecture.md).

```mermaid
flowchart LR
    subgraph app["Application (Tauri 2)"]
        front["TypeScript front<br/>xterm.js, RDP canvas"]
        ui["avash-ui (Rust)<br/>commands, keyring"]
        core["avash (Rust)<br/>~/.ssh/config, russh, SFTP, tunnels"]
        front <-->|Tauri IPC| ui
        ui --> core
    end
    sidecar["avash-rdp (Rust)<br/>IronRDP, vnc-rs, codecs, recorder"]
    front <-->|local binary WebSocket| sidecar
    core -->|SSH, SFTP| ssh[("SSH servers")]
    sidecar -->|RDP, TLS, NLA| rdp[("Windows, xrdp,<br/>GNOME Remote Desktop")]
    sidecar -->|VNC| vnc[("VNC servers")]
```

## Contributing

Bugs and proposals go to the
[issues](https://github.com/AdrienAvalon/avash/issues/new/choose), questions to
the [discussions](https://github.com/AdrienAvalon/avash/discussions). Before a
PR: [CONTRIBUTING.md](CONTRIBUTING.md) (tooling, `./check.sh`, testing rules)
and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). French or English, as you prefer.

## Documentation

- [CHANGELOG.md](CHANGELOG.md), the release history
- [docs/feuille-de-route.md](docs/feuille-de-route.md), the roadmap and priorities (in French)
- [docs/qualite.md](docs/qualite.md), the tests and what they found (in French)
- [docs/architecture.md](docs/architecture.md), the technical architecture (in French)
- [SECURITY.md](SECURITY.md), the security model
- [tests-parc/README.md](tests-parc/README.md), the local RDP lab (in French)
- [RELEASE.md](RELEASE.md), building and distributing

## License

avash is distributed under the **[AGPL-3.0-or-later](LICENSE)** license. This
license allows commercial use and the sale of copies, provided the sources are
shared under the same terms, including when offered as a network service. It
creates no royalty and forbids neither resale nor forks.

For a use that needs other permissions, such as embedding avash in a proprietary
product without the AGPL's share-alike obligation, a separate commercial license
can be negotiated with the author:
[avalon-network.com/contact](https://avalon-network.com/contact). It adds to the
AGPL without removing rights already granted to published versions.

Third-party components keep their own licenses and attributions: the vendored
IronRDP and vnc-rs crates (MIT, Apache-2.0) are documented in
[rdp-sidecar/vendor/README.md](rdp-sidecar/vendor/README.md), the Meslo Nerd
Font in
[web/public/fonts/LICENSE-MesloLGS-NerdFont.txt](web/public/fonts/LICENSE-MesloLGS-NerdFont.txt),
and the Space Grotesk font used for headings (SIL OFL 1.1) in
[web/public/fonts/licenses/SPACE-GROTESK-OFL.txt](web/public/fonts/licenses/SPACE-GROTESK-OFL.txt).
One component under GPL-2.0-or-later and its data under BSD-3-Clause carry
their notice in [web/doom/README.md](web/doom/README.md).

© 2026 Adrien Cros.

