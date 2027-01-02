<div align="center">

<img src="web/public/hero.svg" alt="Avash" width="150">

# Avash

**Avash, le gestionnaire de connexions à distance ouvert, sûr et rapide.**

Avash réunit SSH, RDP, VNC, SFTP et port série dans une seule application, sur
Linux, Windows et macOS. Il lit et écrit votre `~/.ssh/config` tel quel et
vérifie chaque serveur avant d'envoyer un identifiant.

[Site](https://adrienavalon.github.io/avash/) · [Français](README.md) · [English](README.en.md)

[![Plateformes](https://img.shields.io/badge/plateformes-Linux%20%C2%B7%20Windows%20%C2%B7%20macOS-informational)](#installation)
[![Licence](https://img.shields.io/badge/licence-AGPL--3.0-e05d44.svg)](LICENSE)

[![CI](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml)
[![Sécurité](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml)
[![SonarCloud](https://img.shields.io/badge/SonarCloud-analys%C3%A9-informational)](https://sonarcloud.io/project/overview?id=AdrienAvalon_avash)
[![Tests](https://img.shields.io/badge/tests-4816-informational.svg)](docs/qualite.md)
[![OpenSSF Best Practices](https://img.shields.io/badge/OpenSSF%20Best%20Practices-passing-brightgreen)](https://www.bestpractices.dev/projects/18103)
[![OpenSSF Baseline](https://img.shields.io/badge/OpenSSF%20Baseline-niveau%202-brightgreen)](https://www.bestpractices.dev/projects/18103/baseline-2)
[![REUSE](https://img.shields.io/badge/REUSE-conforme-brightgreen)](REUSE.toml)

<img src="docs/captures/demo.webp" alt="Démonstration : l'accueil, un terminal SSH et sa barre de sécurité, le panneau SFTP, puis un bureau Linux (XFCE) par RDP, dans Avash" width="880">

</div>

## Principes

- **Sûr** : secrets chiffrés au repos, serveurs vérifiés avant tout
  identifiant, code analysé, fuzzé et testé à chaque commit.
- **Rapide** : cœur en Rust, interface légère (Tauri 2, sans Electron) ;
  9 ms de la frappe à l'image en médiane sur la mesure de référence ; le banc
  compare la frappe sur chaque PR qui touche du code
  ([qualité](docs/qualite.md#banc-de-performance--mesurer-avant-de-croire)).
- **Partout** : les mêmes fonctions sur Linux, Windows et macOS.
- **Traçable** : si vous l'activez, chaque session SSH et série est journalisée,
  chiffrée, et peut produire sa procédure ou son compte rendu.
- **Ouvert** : licence libre, sans limite d'usage, sans compte, sans télémétrie.

## Fonctions

| Fonction | Ce qu'elle apporte |
|---|---|
| **SSH** | terminal complet (xterm.js), onglets, `~/.ssh/config` lu et écrit tel quel, `ProxyJump` en chaîne, agent, clés générées et déployées, barre d'état des algorithmes négociés |
| **RDP** | bureaux Windows, xrdp et GNOME Remote Desktop (IronRDP), redimensionnement natif, presse-papiers et fichiers dans les deux sens, dossier local servi comme lecteur, son du distant |
| **VNC** | dans la même fenêtre, chiffré par VeNCrypt quand le serveur l'offre, certificat épinglé au premier contact ; sans chiffrement, seulement sur accord explicite |
| **SFTP** | panneau de fichiers sur la session du terminal, dossiers entiers, reprise d'un transfert coupé, copie d'un hôte à l'autre |
| **Série** | console d'un commutateur, d'un routeur ou d'une carte dans un onglet |
| **Local** | un shell de l'ordinateur dans un onglet : ceux du système sous Linux et macOS ; PowerShell, l'invite de commandes, Git Bash et les distributions WSL sous Windows, où Avash livre aussi son propre shell Unix (compatible bash, avec les commandes courantes, sans rien installer) |
| **Tunnels** | locaux (`-L`), distants (`-R`) et SOCKS (`-D`), avec leur état en direct |
| **Organisation** | dossiers, étiquettes, recherche, palette de commandes, snippets, santé des hôtes, réglages SSH par dossier, dossiers de production protégés |
| **Traçabilité** | enregistrement asciicast, journal des commandes, journal des sessions chiffré, procédure et compte rendu générés localement |
| **Import** | PuTTY (fichiers ou registre) et MobaXterm, bureaux RDP et dossiers compris |

L'usage détaillé, les raccourcis et la comparaison avec d'autres outils sont
dans le [guide d'utilisation](docs/guide.md).

## Installation

Les binaires sont sur la [page des versions](https://github.com/AdrienAvalon/avash/releases),
signés pour la mise à jour intégrée (vérification et installation à la
demande) et accompagnés de leurs empreintes. Dans
les commandes ci-dessous, `x.y.z` est le numéro de la version téléchargée.

Sous Windows, Avash s'installe aussi par winget. Des paquets AUR, Homebrew
et Flathub sont à venir (leurs recettes sont dans `packaging/`) ; ils seront
annoncés ici une fois publiés. En attendant, prenez les fichiers de la page
des versions.

Chaque version y paraît d'abord en **préversion**, à l'essai pendant au moins
cinq jours ; la mise à jour intégrée ne la propose qu'ensuite. L'essayer et
[dire ce qui cloche](https://github.com/AdrienAvalon/avash/issues) aide tout le monde.

### Linux

```bash
chmod +x Avash_x.y.z_amd64.AppImage
./Avash_x.y.z_amd64.AppImage
```

L'AppImage embarque tout ce qu'il faut, WebKitGTK compris : rien à installer.
Si le système n'a pas FUSE (`libfuse2`), elle se lance aussi par
`./Avash_x.y.z_amd64.AppImage --appimage-extract-and-run`.
Pour une installation par le gestionnaire de paquets, chaque version publiée porte aussi un
`.deb` (Debian, Ubuntu) et un `.rpm` (Fedora, openSUSE) :

```bash
sudo apt install ./Avash_x.y.z_amd64.deb      # Debian, Ubuntu
sudo dnf install ./Avash-x.y.z-1.x86_64.rpm    # Fedora
sudo zypper install ./Avash-x.y.z-1.x86_64.rpm # openSUSE
```

Aucun dépôt ne sert ces paquets : ils ne se mettent pas à jour seuls. Avash
signale une nouvelle version et renvoie vers la page des versions.

### Windows

- **winget** : `winget install AdrienAvalon.Avash`.
- **Installeur** `Avash_x.y.z_x64-setup.exe`, installation classique.
- **Portable** `avash-x.y.z-windows-x64.zip`, à décompresser et lancer, sans
  installation ni écriture dans la base de registre. Gardez `avash-rdp.exe` et
  `avash-shell.exe` à côté d'`avash.exe`.

Windows affiche un avertissement au premier lancement : Avash n'est pas signé
par un certificat Authenticode. « Informations complémentaires », puis
« Exécuter quand même ».

### macOS

`Avash_x.y.z_aarch64.dmg` pour les Mac à puce Apple. L'application n'est pas
notarisée : au premier lancement, macOS la bloque. Ouvrez alors **Réglages
Système › Confidentialité et sécurité** et choisissez **Ouvrir quand même**
en face d'Avash, une fois (macOS 15 et suivants). Si macOS déclare l'application
endommagée ou ne propose pas ce bouton, retirez l'attribut de quarantaine
posé au téléchargement, ce qui lève la vérification de Gatekeeper pour cette
seule application : `xattr -dr com.apple.quarantine /Applications/Avash.app`. La version
macOS est construite et testée en intégration continue (tests du cœur, du
processus RDP et de l'interface, scénarios bout en bout avec de vraies connexions
SSH, SFTP, RDP et VNC), moins souvent sur de vrais postes : les retours sont
bienvenus.

### Vérifier ce que vous avez téléchargé

```bash
sha256sum --ignore-missing -c SHA256SUMS                            # intégrité
gh attestation verify Avash_x.y.z_amd64.AppImage --repo AdrienAvalon/avash \
  --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml \
  --source-ref refs/tags/vx.y.z --deny-self-hosted-runners            # provenance
```

`SHA256SUMS` liste les fichiers à installer et leurs rapports ;
`--ignore-missing` ne vérifie que ceux que vous avez téléchargés. Sous macOS, la commande est
`shasum -a 256 --ignore-missing -c SHA256SUMS` ; sous Windows (PowerShell),
`(Get-FileHash .\Avash_x.y.z_x64-setup.exe -Algorithm SHA256).Hash` donne
l'empreinte, à comparer à la ligne du fichier dans `SHA256SUMS`.

La seconde vérification prouve que le fichier a été attesté (Sigstore) par le
workflow de publication de ce dépôt, lancé sur le tag de cette version et sur
un exécuteur hébergé par GitHub. Détails dans [SECURITY.md](SECURITY.md).

### Désinstaller

- **Windows** : Paramètres › Applications › Avash › Désinstaller. La case
  « Supprimer les données de l'application » efface aussi la configuration
  (`%APPDATA%\avash`), le journal des commandes et les enregistrements
  (`%LOCALAPPDATA%\avash`). Les mots de passe enregistrés restent dans le
  Gestionnaire d'identification ; pour les effacer (PowerShell) :

  ```powershell
  cmdkey /list | Select-String 'target=(\S+\.avash)$' | ForEach-Object { cmdkey "/delete:$($_.Matches.Groups[1].Value)" }
  ```

- **Linux** : `sudo apt remove avash` ou `sudo dnf remove avash` (pour
  l'AppImage, supprimer le fichier). La configuration et les données restent
  dans `~/.config/avash` et `~/.local/share/dev.avash.app` ; les mots de passe,
  dans le trousseau du bureau : `secret-tool clear service avash` (paquet
  `libsecret-tools`).
- **macOS** : mettre Avash à la corbeille. La configuration et les données
  restent dans `~/Library/Application Support`, dossiers `avash` et
  `dev.avash.app`, et dans `~/Library/WebKit/dev.avash.app` et
  `~/Library/Caches/dev.avash.app` ; les mots de passe, dans le trousseau (application Trousseaux d'accès, rechercher « avash »).

Votre configuration OpenSSH (`~/.ssh`) n'est jamais touchée.

Sous macOS, l'application n'étant pas signée par Apple, le trousseau peut redemander
votre accord après chaque mise à jour : répondez « Toujours autoriser ».

### Depuis les sources

Rust 1.98 ou plus récent, Node.js 22 ou plus récent et les dépendances système de Tauri
suffisent ; les étapes sont dans [CONTRIBUTING.md](CONTRIBUTING.md).

## Captures

<div align="center">
<img src="docs/captures/bureau-rdp.png" alt="Un bureau Linux (XFCE) affiché dans Avash par RDP, la liste des hôtes à gauche" width="880">
<img src="docs/captures/terminal-ssh.png" alt="Une session SSH dans Avash ; en bas, la barre d'état de sécurité signale un premier contact et donne l'empreinte de la clé d'hôte" width="880">
<img src="docs/captures/sftp.png" alt="Le panneau SFTP à côté du terminal : un dossier de sauvegardes, un transfert terminé dans la file" width="880">
<img src="docs/captures/accueil.png" alt="L'accueil d'Avash en thème sombre : tableau des hôtes, épinglés et dossiers à gauche, touches en bas" width="49%">
<img src="docs/captures/accueil-clair.png" alt="Le même accueil en thème clair" width="49%">
</div>

## Sécurité

- Mots de passe dans le trousseau du système ; clés d'hôte vérifiées en SSH,
  RDP et VNC avant le moindre identifiant.
- Connexions héritées (RC4, TLS ancien, sans NLA) seulement sur accord exprès.
- Journal des sessions coupé par défaut ; activé, il est chiffré au repos,
  garde les frappes 30 jours par défaut, sans les mots de passe repérés à la
  frappe, qui ne sont pas écrits, et se coupe pour un hôte
  ([détail](SECURITY.md#le-journal-des-sessions--coupé-par-défaut-chiffré-et-ce-quil-garde)).
- Une procédure générée n'inclut les secrets en clair (jetons des commandes,
  secrets affichés) que si l'on coche l'option ; ce choix se confirme à
  chaque génération. Un mot de passe tapé à une invite sans écho n'est plus
  dans le journal : aucun document ne le porte.
- Attestation de provenance sur chaque binaire publié, nomenclature logicielle
  par version, aucune télémétrie.
- Rapport de vérification joint à chaque version : durcissement des binaires,
  avis de sécurité des dépendances, analyse antivirus.

Modèle de sécurité et signalement d'une faille : [SECURITY.md](SECURITY.md).

## Qualité

**4816 tests** à chaque commit, tous sous Linux, une large partie sous
Windows et macOS (répartition dans [docs/qualite.md](docs/qualite.md)) :

| Niveau | Tests | En un mot |
|---|---:|---|
| Cœur Rust et intégration contre un vrai sshd | 1485 | parseurs, import, SFTP, tunnels, rebonds, journal de session chiffré |
| Interface Tauri | 460 | commandes, magasin de sessions, clavier |
| Processus RDP | 517 | négociation, canal graphique, session VNC, fichiers par le presse-papiers, rejeu d'enregistrements de sessions, fuzzing par mutation |
| Serveurs de test | 35 | côté serveur RDPDR (décodeurs écrits à la main, automate du scénario, dialogue complet avec le canal client) et serveur VNC |
| Shell incorporé | 39 | le binaire lancé sur de vrais scripts, ses commandes, aucun fichier du poste lu ni écrit |
| Copies vendorisées d'IronRDP et vnc-rs | 705 | nos correctifs, un serveur VNC hostile, et les tests amont qui ne s'exécutaient nulle part |
| Interface web (Vitest) | 1433 | logique pure, keysyms VNC, traductions |
| Bout en bout (WebdriverIO) | 142 | l'application réelle, connexions SSH, RDP et VNC effectives, audit `axe-core` |


S'y ajoutent `clippy` strict, ESLint, `cargo audit`, `cargo deny`, CodeQL,
Semgrep, SonarCloud, gitleaks, l'[OpenSSF Scorecard](https://scorecard.dev/viewer/?uri=github.com/AdrienAvalon/avash), vingt-quatre cibles cargo-fuzz et des serveurs
xrdp en conteneurs. Le détail : [docs/qualite.md](docs/qualite.md).

## Contribuer

Les défauts et les propositions se déposent dans les
[issues](https://github.com/AdrienAvalon/avash/issues/new/choose), les questions
dans les [discussions](https://github.com/AdrienAvalon/avash/discussions). Avant
une PR : [CONTRIBUTING.md](CONTRIBUTING.md) et
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Issues, PR et messages de commit
sont acceptés en français ou en anglais ; la documentation et le code du
projet sont en français.

## Documentation

- [docs/guide.md](docs/guide.md), le guide d'utilisation
- [CHANGELOG.md](CHANGELOG.md), l'historique des versions
- [docs/feuille-de-route.md](docs/feuille-de-route.md), la feuille de route par axe
- [docs/qualite.md](docs/qualite.md), les tests et la chaîne de qualité
- [docs/architecture.md](docs/architecture.md), l'architecture technique
- [SECURITY.md](SECURITY.md), le modèle de sécurité
- [docs/argumentaire-securite.md](docs/argumentaire-securite.md), l'argumentaire de sécurité
- [GOVERNANCE.md](GOVERNANCE.md), la gouvernance et les rôles
- [conformite/README.md](conformite/README.md), les serveurs de conformité en conteneurs
- [RELEASE.md](RELEASE.md), construire et distribuer

## Licence

Avash est distribué sous licence **[AGPL-3.0-or-later](LICENSE)**. Elle
autorise tout usage, y compris commercial ; qui distribue Avash, ou en offre
une version modifiée par le réseau, en fournit les sources sous les mêmes
termes. Le texte de la licence fait foi.

Les composants tiers embarqués gardent leurs licences ; ils sont recensés dans
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

© 2026 Les contributeurs d'Avash.
