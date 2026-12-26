# User guide

This guide covers how to use Avash in detail; the [README](../README.en.md)
gives the overview, [SECURITY.md](../SECURITY.md) the security model (in
French).

## Your hosts, as they are

- **Nothing to migrate.** Avash reads `~/.ssh/config` and writes what you add
  in OpenSSH's own format: your hosts show up on first launch, and `ssh` on the
  command line keeps seeing the same thing. A few exceptions, each flagged by a
  note under the host list: `Match` blocks, whose directives Avash does not
  apply, `CertificateFile`, `AddressFamily` and a few others, a `Port` written as
  a name (`Port https`) or an unreadable included file, whose hosts Avash does not
  connect to, the system-wide
  configuration (`/etc/ssh/ssh_config`) when it changes the route, and an
  `Include` written under a `Host` block, which `ssh` applies
  only to that block's host (put it at the top of the file). As long as it is
  there, Avash refuses to delete that host.
- **Transparent.** At the top, the path runs from your computer to the server,
  jump by jump, with the verdict on each key. At the bottom, one line states what the connection
  really negotiated: host key already known or learned just now, fingerprint,
  key exchange, cipher, authentication method. Nothing is inferred from the
  configuration.

## First launch

1. Your hosts from `~/.ssh/config` are already in the sidebar; **double-click**
   to open a terminal, `Ctrl+Shift+B` for the file panel.
2. **Direct connection** (“+ new”) for an SSH server, an RDP or VNC desktop, or a
   serial port that is not there yet; check “save” and an SSH host (in OpenSSH's
   own format) or a desktop stays. A serial port is not saved.
   **Local** mode opens a shell of your computer in a tab: the system's own on
   Linux and macOS; PowerShell, the command prompt, Git Bash and your WSL
   distributions on Windows (Windows 10 1809 or Windows Server 2019 and
   later). On Windows the list also offers **Shell Avash**, shipped with
   the application: a bash-compatible shell and the usual Unix commands
   (`ls`, `grep`, `sed`, `find`…), with nothing to install. It runs Windows
   programs and reads Windows paths (`C:/Users/…`): it is not a Linux. `find`
   prints its paths with `/` there, so that `find … | xargs …` works; other
   commands keep Windows' `\` (after them, use `xargs -d '\n'` or
   `xargs -0`); the error messages of most of its commands start with
   `avash-shell.exe`. The
   palette (“Local terminal”) opens your usual
   shell directly. The first time after each launch, Avash asks for your
   consent in a system dialog. A local terminal is never logged.
3. `Ctrl+Shift+K` for everything else: hosts, desktops, language, host health,
   recordings, journal, diagnostics, settings. The password, once: it goes to the keyring.

## Day to day

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+K` | Command palette: hosts, actions, language, health, recordings |
| `Ctrl+W` · `Ctrl+Tab` · `Ctrl+1`…`9` | Close (asks first if the session is live), next, go to a tab |
| `Ctrl+Shift+C` · `Ctrl+Shift+V` | Copy, paste in a terminal; on Windows, `Ctrl+C` (with a selection) and `Ctrl+V` too, as in Windows Terminal |
| `Ctrl+Shift+B` | File panel (SFTP) |
| `Ctrl+Shift+E` | Split view: two tabs side by side; the pane you click becomes the active tab (accent line), and a dropped file goes to the pane under the pointer |
| `↑` `↓` `Enter` `Shift+F10` | The whole sidebar from the keyboard: sessions, pinned hosts, folders |
| `Ctrl+click` · `Shift+click` · `Ctrl+A` | Select several hosts in the sidebar; `Esc` clears the selection |
| `F2` · `Delete` | Edit the host; delete the host or the selection |
| `F5` · `F6` · `F7` · `F8` | Hosts screen: check their status, move, new folder, delete |

Outside a terminal, `Ctrl+K` and `Ctrl+B` are enough; inside one, they stay
with the remote shell (tmux prefix, readline's kill to end of line).
The bottom bar recalls the keys of the current screen; in a session, function
keys go to the server, except `F11` on a remote desktop (full screen).

A QEMU or libvirt console (VNC) receives the key, not the character: set the
remote system to the same layout as your keyboard. To other VNC desktops
from a Mac, Option is AltGr and left Cmd is Alt.

An RDP desktop translates keys with the layout Avash announces to it, your own.
On Linux the variant counts: bépo and Colemak are known from Windows 11 on,
Dvorak by every Windows. A variant Windows does not have (Workman, Neo) is
reported when you connect: the `AVASH_RDP_LAYOUT` environment variable then
announces another one, by name (`fr`, `us(dvorak)`) or by Windows identifier
(`0x00010409`).

- **Settings**: “Settings”, at the bottom of the sidebar, gathers every setting
  (language, look, theme, text size, `Ctrl+C`/`Ctrl+V`, remote desktop clipboard and
  sound, command log, session log); the palette keeps them too. It also checks
  for updates, like a click on the version number.
- Interface in **French** and **English**: follows the locale, switchable from
  the settings or the palette, or `AVASH_LANGUE=fr|en`.
- **Look**: “Console”, in the spirit of a Linux terminal, or “Ink”, chosen in
  the settings; each one **dark or light**, with one click at the bottom of the
  sidebar. Fonts are bundled, the interface loads nothing from the network.
- **Finding a host**: the hosts screen searches several words at once in the
  name, address, folder and tags. A name or an address typed in full comes
  first, then names that start that way, then the most recently used; the palette
  sorts the same way. Once you search, `Enter` opens the marked row, which the keys of
  the bottom bar act on too; `↓` moves into the table, where `Enter` opens, `Space` selects, `F2` edits, `Delete` deletes
  and `/` goes back to the search.
- **Keeping a search**: “Keep this view…” stores the words, the filter and the
  folder under a name, in the left column; the palette opens it too. Its count
  follows your hosts, and “All” leaves it. Right-click, `F2` or `Delete` to
  rename or delete it; keeping a view under the same name replaces it.
- **Sessions and pinned hosts**: open sessions sit at the top of the sidebar, in
  the colour of their folder. “Pin”, in a host's menu, keeps it just below.
- **Organising hosts**: “New host” adds one without connecting to it, “+ folder”
  creates a folder. A selection is moved or deleted at once, from the bar that
  appears, the right-click menu or by drag and drop; a folder goes into another
  from its menu. After a deletion, a move or a rename, “Undo” puts everything back,
  passwords included.
- **Renaming a host**: the jumps (`ProxyJump`) that go through it, its tunnels and its
  tabs follow the new name. Avash lists the lines left to fix by hand, in an
  included file for instance. Before a deletion, the question says what goes through
  the host.
- **Setting up a whole folder**: “SSH settings…”, in a folder's menu, gives its
  hosts a user, a key and a jump host. The host's own form wins, then the
  subfolder, then its parent; the host used as the jump is left out. Avash
  writes these settings to a block of `~/.ssh/config`, which `ssh` follows too,
  and rewrites its `Host` line at each change; your other lines stay. After
  editing `#Folder:` by hand, that line catches up at the next change made in
  Avash.
- **Protecting production**: a folder named “prod” or “production” is
  protected by default; “Protect” and “Stop protecting”, in a folder's menu,
  decide otherwise, subfolders included. Its sessions carry a red frame and
  the word “protected”. Pasting several lines there names the target server; a
  snippet asks first if it has several lines or runs in several sessions at
  once.
- **Host health**: one TCP probe per host, on demand or at start-up, a light on
  each row.
- **Asciicast recording** of a session (asciicast v2, terminal menu “Record the
  session (asciinema)”), replayable with `asciinema play`; the output, never the
  keystrokes. Not to be confused with the session log below, encrypted and
  off by default.
- **Command log** of what is run over SSH, read from the session logs (and
  from the plain-text command log, one file per day, optional and off by
  default): the line as it was on
  screen when it was sent, so never a password typed at a prompt; secrets
  written in a command masked, search, export, adjustable retention (90 days
  by default; shortening it deletes the older days, after confirmation). The remote shell's OSC 133 marks, when it sends them, add the
  exit code.
- **Session log**, off by default (“Record SSH and serial sessions” in
  Settings): once on, every SSH and serial session is
  recorded on your computer, output, keystrokes (without the passwords recognized as you type them, which are not written), commands and exit codes,
  in an **encrypted** (AES-256-GCM) and chained file whose key lives in the
  system keyring. “Check integrity” tells, for each session, whether it is
  intact, truncated or altered; a light on each tab says whether it is
  recorded. It can be turned off for all sessions (Settings) or for a host
  (its menu); turning it back on is confirmed in a system dialog, and the
  change applies to the sessions opened afterwards. The
  key exports and imports under a passphrase, retention is adjustable (30
  days by default; shortening it asks first), and a session exports to asciicast, keystrokes only in an
  encrypted zip archive. What it keeps and what it guarantees is in
  [SECURITY.md](../SECURITY.md).
- **Generate a document** of a session from the session log, without
  AI and without sending anything off your computer: pick a period and its
  sessions, Avash writes in Markdown a **procedure** (to redo later, or
  reusable on another machine, names and addresses replaced by placeholders),
  a **report** reviewed item by item before it is written, and a full
  **audit** that only leaves in an encrypted zip archive. A marker set with
  `Ctrl+Shift+M` opens a step. The procedure keeps **everything**, in order:
  full outputs and typos. **Secrets**, the tokens in commands and the secrets in
  outputs, are only there if you check “Include passwords” (unchecked by
  default, confirmed at every generation). A password typed at a
  prompt is no longer written to the log: documents only say that an input
  was removed (sessions recorded by an earlier version keep it, and the
  procedure then shows it). The detection prefers removing too much to too
  little: a keystroke the screen does not echo is removed like a password,
  even when it is not one (what you type in vim or `less`, a command typed
  before the login banner is displayed, a serial console without echo, the
  mouse in tmux). Those keystrokes are no longer in the log; what the screen
  displayed stays. The report is cleaned up (corrected
  typos, duplicates, read-only commands), truncated, and its typed passwords
  and displayed secrets are always masked by heuristics, which have their
  limits (written in [SECURITY.md](../SECURITY.md)): it is reviewed before it is
  written. “Clean up”, “Full outputs” and “Colors” are chosen per document:
  with colors (the procedure's default), a colored output comes out as an
  HTML `<pre>` block with inline styles, which most Markdown editors show in
  color and GitHub shows without (it strips the styles). A
  full-screen application (vim, less, top) is summarized, not reproduced.
  Commands checked under bash, zsh, fish, tmux, PowerShell and cmd.exe. The
  **document banner** (“Header” section) is an optional free text at the top
  of the document, for example “Draft” or “Version 2”.
- **Accessible**: full keyboard navigation, contrasts checked by `axe-core` on
  both themes.
- **A session end that explains itself**: the date, time and reason are written
  in the terminal. “Ended” for a shell you left, “lost” when the connection
  dropped; `Enter` reconnects in the same tab.
- **Last time's tabs**: on launch, the home screen offers to reopen what was
  open, direct connections included (host, port and user, never the password,
  asked again on reopening); offered, never imposed.
- **Report a problem**: Settings › “Report a problem…” prepares a report of
  versions and counts, without any server, account or file name. Say what
  happened, review, copy: you paste it on the public page yourself, Avash sends
  nothing.
- **A diagnostic to attach to an issue**: “Export a diagnostic…” in the palette
  writes versions, system, configuration as counts and the last log lines
  (application, remote desktops); never a password, nor an alias or address
  copied from `~/.ssh/config`. Log lines may name a server address: read the
  file before publishing it.

## Security in practice

- Passwords **only in the system keyring**, never in clear text on disk
  (except in a procedure generated with “Include passwords”, unchecked by default,
  to check so that a procedure can be replayed as is, confirmed at each
  generation) nor handed to the interface: the Rust core reads them when connecting, and the
  RDP password goes to the RDP process through standard input, invisible in
  the process list.
- SSH host keys verified (TOFU), connection refused when the key changes,
  **including when only the algorithm differs**. `~/.ssh/known_hosts` is read
  the way `ssh` reads it: hashed lines, patterns (`*.example.com`), any case,
  `@revoked` and `@cert-authority` markers, and the shared
  `/etc/ssh/ssh_known_hosts` file. A host behind a `ProxyCommand` is refused
  rather than reached directly. Accepting the new key is decided in a system
  dialog that shows its fingerprint; any other key presented afterwards is
  refused. The other decisions that expose a secret
  (reusing a saved password when an entry's address changes, lending the SSH
  agent for a direct copy) are also made in a system dialog. A direct copy only
  targets the machine of the tab you chose, recognized by its host key: it needs
  OpenSSH 8.5 or later on the source host, which must reach the target by itself;
  the copy through this computer always works. Same rule for
  the RDP server,
  **before** CredSSP sends any credential. NLA is required: falling back to
  plain TLS is only offered after NLA fails and only happens with your
  explicit consent, remembered for that desktop if it is saved (for the
  current session only with a direct connection). A server that only speaks legacy RDP security (RC4, no TLS:
  typically an xrdp that cannot read its private key) is refused by default;
  Avash can connect to it with your consent, stating what it costs, and marks
  the tab “RC4”. Same rule again for a VNC server under VeNCrypt: certificate
  pinned on first contact, refused if it changes. A VNC server that encrypts
  nothing (no VeNCrypt with a certificate) is refused by default: Avash only
  connects with your consent, after stating that the picture, the keystrokes
  and the clipboard will travel in the clear, and marks the tab “PLAIN” for
  as long as the session lasts. The consent can be remembered for a saved
  desktop and withdrawn in its entry. Through an SSH tunnel to `127.0.0.1`,
  the recommended path, nothing is asked.
- **What was negotiated is on screen.** The status bar of an SSH session shows
  the algorithm and SHA-256 fingerprint of the server key, the key exchange,
  the cipher, the integrity code and the authentication method recorded during
  the handshake. A **first contact**, where the key was just learned and nobody
  compared it to a reference, is flagged in orange.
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
  A session modified, cut short or deleted reads as “altered”, within written
  limits: with the keyring, what follows the last stored head can vanish
  without an alert; under a passphrase or an ephemeral key there is no anchor
  off the disk, and the end of the last launch can vanish without an alert;
  and whoever also holds the key can rewrite everything ([SECURITY.md](../SECURITY.md)).
- No telemetry. Apart from your connections, only the update check contacts
  GitHub: when you ask for it (version badge or Settings), and at every launch
  while an update postponed to the next launch is waiting (Windows).
- **A supply chain kept in check**: no dependency alert stays open without a
  written justification, CI actions are pinned to their commit, and every
  published binary carries a verifiable provenance attestation.

The full model, what it covers and what it does not:
[SECURITY.md](../SECURITY.md) (in French).

## Compared with other tools

| | Avash | [PuTTY](https://www.chiark.greenend.org.uk/~sgtatham/putty/) | [MobaXterm](https://mobaxterm.mobatek.net/) | [Remmina](https://remmina.org/) | [Termius](https://termius.com/) |
|---|:-:|:-:|:-:|:-:|:-:|
| SSH, RDP, VNC and SFTP in one window | ✓ | SSH | ✓ | ✓ | SSH, SFTP |
| Reads and writes `~/.ssh/config` | ✓ | – | – | – | import |
| Linux, Windows, macOS | ✓ | Windows, Unix | Windows | Linux | ✓ |
| No Electron | ✓ | ✓ | ✓ | ✓ | – |
| RDP host key checked before credentials | ✓ | not applicable | not documented | ✓ | not applicable |
| Passwords in the system keyring | ✓ | – | own encrypted vault | ✓ | encrypted vault, synced per account |
| License or model | AGPL-3.0 | MIT | proprietary, free and paid editions | GPL-2.0 | proprietary, free and subscription |

From each tool's public documentation; these tools evolve, and their
documentation is authoritative. Open an issue if a cell is wrong.
