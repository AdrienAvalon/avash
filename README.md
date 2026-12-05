<div align="center">

<img src="web/public/hero.svg" alt="avash" width="150">

# avash

**Gestionnaire de connexions SSH, RDP et VNC, natif, rapide, sécurisé.**

Vos terminaux SSH, vos bureaux distants et vos transferts de fichiers dans une
seule application, qui lit votre `~/.ssh/config` tel quel.

[Site](https://adrienavalon.github.io/avash/) · [Français](README.md) · [English](README.en.md)

[![Version](https://img.shields.io/badge/version-0.18.7-0f7a52.svg)](https://github.com/AdrienAvalon/avash/releases/latest)
[![winget](https://img.shields.io/badge/winget-AdrienCros.Avash-0078d4.svg)](https://github.com/microsoft/winget-pkgs/tree/master/manifests/a/AdrienCros/Avash)
[![Plateformes](https://img.shields.io/badge/Linux%20%C2%B7%20Windows%20%C2%B7%20macOS-plateformes-informational)](#installation)
[![Licence](https://img.shields.io/badge/licence-AGPL--3.0-e05d44.svg)](LICENSE)

[![CI](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/ci.yml)
[![Sécurité](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml/badge.svg?branch=main)](https://github.com/AdrienAvalon/avash/actions/workflows/securite.yml)
[![OpenSSF Scorecard](https://img.shields.io/badge/OpenSSF%20Scorecard-rapport-informational.svg)](https://scorecard.dev/viewer/?uri=github.com/AdrienAvalon/avash)
[![Tests](https://img.shields.io/badge/tests-3212%20verts-brightgreen.svg)](docs/qualite.md)
[![Couverture](https://img.shields.io/badge/couverture-84%25%20des%20lignes-brightgreen.svg)](docs/qualite.md#couverture-et-mutations--le-workflow-hebdomadaire)
[![Mutants](https://img.shields.io/badge/mutants-201%2F264%20attrap%C3%A9s-brightgreen.svg)](docs/qualite.md#couverture-et-mutations--le-workflow-hebdomadaire)

<img src="docs/captures/demo.webp" alt="Démonstration : l'accueil, un terminal SSH et sa barre de sécurité, le panneau SFTP, puis un bureau Windows 11, dans avash" width="880">

</div>

> **Nouveau dans la 0.14.** Une identité refaite, « Encre et menthe » (nouveau
> logo, thèmes sombre et clair, accueil épuré), et une **barre d'état de
> sécurité** sous chaque terminal SSH : clé d'hôte connue ou premier contact,
> empreinte, algorithmes réellement négociés. Le détail est dans le
> [CHANGELOG](CHANGELOG.md).

## En bref

| Fonction | Ce qu'elle apporte |
|---|---|
| **SSH** | terminal complet (xterm.js), onglets, `ProxyJump` en chaîne, agent, clés générées et déployées depuis l'application, barre d'état qui dit ce que la poignée de main a établi |
| **RDP** | bureaux Windows, xrdp et GNOME Remote Desktop intégrés (IronRDP), redimensionnement natif sans zoom d'image, presse-papiers partagé sur demande, fichiers copiés-collés dans les deux sens, un dossier du poste servi comme lecteur sur le distant, son du distant ; les serveurs sans NLA, aux suites TLS d'avant 2016 ou limités à l'ancienne sécurité RDP (RC4) sont joignables, sur votre accord seulement |
| **VNC** | les bureaux VNC dans la même fenêtre (ZRLE, clavier en keysyms, presse-papiers), chiffrés par VeNCrypt quand le serveur l'offre, certificat épinglé au premier contact |
| **SFTP** | panneau de fichiers sur la session du terminal : parcourir, envoyer et télécharger fichiers ou dossiers entiers, reprendre un transfert coupé, file de transferts avec vitesse, copie d'un hôte à l'autre sans passer par le disque du poste |
| **Série** | la console d'un commutateur, d'un routeur ou d'une carte dans un onglet de terminal, ports du poste détectés, vitesse au choix |
| **Tunnels** | locaux (`-L`), distants (`-R`) et SOCKS (`-D`), avec leur état en direct |
| **Organisation** | dossiers par glisser-déposer, étiquettes, recherche instantanée, palette de commandes, snippets, santé des hôtes, enregistrement de session, journal des commandes, journal des sessions chiffré et documents d'intervention (procédure, doc client, audit) |
| **Import** | PuTTY (fichiers ou registre) et MobaXterm, bureaux RDP et dossiers compris |
| **Sécurité** | mots de passe dans le trousseau du système, clés d'hôte vérifiées en SSH **et** en RDP avant le moindre identifiant, aucune télémétrie |

<div align="center">
<img src="docs/captures/bureau-rdp.png" alt="Un bureau Windows 11 affiché dans avash, la liste des hôtes à gauche" width="880">
</div>

## Pourquoi avash

- **Rien à migrer.** avash lit `~/.ssh/config` et y écrit ce que vous ajoutez, au
  format d'OpenSSH : vos hôtes apparaissent au premier lancement, et `ssh` en
  ligne de commande continue de voir la même chose.
- **Natif.** Tauri 2 et Rust, pas d'Electron : un installeur d'une dizaine de
  mégaoctets, un démarrage en une fraction de seconde, un bureau distant qui
  suit la fenêtre au pixel près.
- **Sûr par défaut.** Un serveur dont la clé change est refusé, en SSH comme en
  RDP, et un serveur RDP ne peut pas obtenir un mot de passe sans
  authentification mutuelle. Les secrets vivent dans le trousseau, jamais dans
  un fichier.
- **Lisible.** Sous chaque terminal, une ligne dit ce que la connexion a
  réellement négocié : clé d'hôte déjà connue ou apprise à l'instant, empreinte,
  échange de clés, chiffrement, méthode d'authentification. Rien n'est déduit
  de la configuration.
- **Libre.** AGPL-3.0, code auditable, binaires avec attestation de provenance
  et nomenclature logicielle (SBOM).

<div align="center">
<img src="docs/captures/terminal-ssh.png" alt="Une session SSH dans avash ; en bas, la barre d'état de sécurité signale un premier contact et donne l'empreinte de la clé d'hôte et les algorithmes négociés" width="880">
</div>

## Installation

Les binaires sont sur la [page des versions](https://github.com/AdrienAvalon/avash/releases/latest),
signés pour la mise à jour automatique et accompagnés de leurs empreintes. Dans
les commandes ci-dessous, `x.y.z` est le numéro de la version téléchargée.

### Linux

```bash
chmod +x Avash_x.y.z_amd64.AppImage
./Avash_x.y.z_amd64.AppImage
```

L'AppImage embarque tout ce qu'il faut, WebKitGTK compris : rien à installer.
Pour une installation par le gestionnaire de paquets, la release porte aussi un
`.deb` (Debian, Ubuntu) et un `.rpm` (Fedora, openSUSE) :

```bash
sudo apt install ./Avash_x.y.z_amd64.deb      # Debian, Ubuntu
sudo dnf install ./Avash-x.y.z-1.x86_64.rpm    # Fedora
```

Arch Linux : `packaging/aur/avash/PKGBUILD` construit le paquet depuis les
sources (`makepkg -si`).

### Windows

```powershell
winget install AdrienCros.Avash
```

- **winget** installe l'installeur ci-dessous et le met à jour avec le reste
  du poste (`winget upgrade`).
- **Installeur** `Avash_x.y.z_x64-setup.exe`, installation classique.
- **Portable** `avash-x.y.z-windows-x64.zip`, à décompresser et lancer, sans
  installation ni écriture dans la base de registre. Garder `avash-rdp.exe` à
  côté d'`avash.exe`.

Windows affiche un avertissement au premier lancement : avash n'est pas signé
par un certificat Authenticode. « Informations complémentaires », puis
« Exécuter quand même ».

### macOS

`Avash_x.y.z_aarch64.dmg` pour les Mac à puce Apple. L'application n'est pas
notarisée : clic droit sur l'application, **Ouvrir**, une fois. La version
macOS est construite et testée en intégration continue mais n'a pas encore été
éprouvée sur une machine réelle : les retours sont bienvenus.

### Vérifier ce que vous avez téléchargé

```bash
sha256sum -c SHA256SUMS                                             # intégrité
gh attestation verify Avash_x.y.z_amd64.AppImage --repo AdrienAvalon/avash \
  --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml \
  --source-ref refs/tags/vx.y.z --deny-self-hosted-runners            # provenance
```

La seconde vérification prouve que le fichier a été attesté (Sigstore) par le
workflow de publication de ce dépôt, `release.yml`, lancé sur le tag de cette
version et sur un exécuteur hébergé par GitHub. Remplacez `x.y.z` par la
version téléchargée. Avec `--repo` seul, gh n'imposerait que le dépôt : une
attestation produite par n'importe quel autre workflow du dépôt serait
acceptée, notamment par la vérification hors ligne (`--bundle`). Détails dans
[SECURITY.md](SECURITY.md).

### Depuis les sources

Rust 1.98 ou plus récent, Node.js 22 et les dépendances système de Tauri
suffisent ; les
étapes sont dans [CONTRIBUTING.md](CONTRIBUTING.md). `./scripts/release.sh`
enchaîne validation, construction et empreintes.

### Premier lancement, en trois gestes

1. Vos hôtes de `~/.ssh/config` sont déjà dans la barre latérale ; **double-clic**
   pour ouvrir un terminal, `Ctrl+Maj+B` pour le panneau de fichiers.
2. **Connexion directe** pour un serveur SSH ou un bureau RDP qui n'y est pas
   encore ; cochez « enregistrer » et il y reste, au format d'OpenSSH.
3. `Ctrl+Maj+K` pour tout le reste : hôtes, tunnels, snippets, langue, santé des
   hôtes, enregistrements. Le mot de passe, une seule fois : il va au trousseau.

## Au quotidien

<div align="center">
<img src="docs/captures/accueil.png" alt="L'accueil d'avash en thème sombre : hôtes rangés par dossiers, raccourcis" width="49%">
<img src="docs/captures/accueil-clair.png" alt="Le même accueil en thème clair" width="49%">
</div>

| Raccourci | Action |
|---|---|
| `Ctrl+Maj+K` | Palette de commandes : hôtes, actions, langue, santé, enregistrements |
| `Ctrl+W` · `Ctrl+Tab` · `Ctrl+1`…`9` | Fermer (confirmation si la session est ouverte), suivant, aller à un onglet |
| `Ctrl+Maj+C` · `Ctrl+Maj+V` | Copier, coller dans un terminal ; sous Windows, `Ctrl+C` (avec une sélection) et `Ctrl+V` aussi, comme dans Windows Terminal |
| `Ctrl+Maj+B` | Panneau de fichiers (SFTP) |
| `Ctrl+Maj+E` | Vue partagée : deux onglets côte à côte |
| `↑` `↓` `Entrée` `Maj+F10` | La barre latérale entière au clavier |

Hors d'un terminal, `Ctrl+K` et `Ctrl+B` suffisent ; dans un terminal, ils
restent au shell distant (préfixe tmux, effacement de fin de ligne readline).

<div align="center">
<img src="docs/captures/sftp.png" alt="Le panneau SFTP à côté du terminal : un dossier de sauvegardes, un transfert terminé dans la file" width="880">
</div>

- **Paramètres** : la roue crantée en haut de la barre latérale réunit tous les
  réglages (langue, thème, taille du texte, `Ctrl+C`/`Ctrl+V`, presse-papiers
  et son des bureaux distants, journal des commandes, journal des sessions) ;
  la palette les garde aussi. On y vérifie les mises à jour, comme d'un clic
  sur le numéro de version.
- Interface en **français** et en **anglais** : suit la locale, se change dans les
  paramètres ou la palette, ou `AVASH_LANGUE=fr|en`.
- **Sombre ou clair** : le thème se change d'un clic en haut de la barre
  latérale. Les polices sont embarquées, l'interface ne charge rien du réseau.
- **Santé des hôtes** : une sonde TCP par hôte, à la demande ou au démarrage,
  voyant sur chaque ligne.
- **Enregistrement de session** au format asciicast v2, rejouable avec
  `asciinema play` ; la sortie, jamais les frappes.
- **Journal des commandes** passées en SSH, lu dans les journaux de session
  (et dans l'ancien journal en clair par jour, coupé par défaut) : la ligne
  telle qu'elle était à l'écran quand elle est partie, donc jamais un mot de
  passe tapé à une invite ; secrets écrits dans une commande masqués,
  recherche, export, conservation réglable (90 jours par défaut). Les
  marqueurs OSC 133 du shell distant, quand il les envoie, ajoutent le code
  de retour.
- **Journal des sessions**, toujours actif : chaque session SSH et série est
  enregistrée sur le poste, sorties, frappes (mots de passe compris),
  commandes et codes de retour, dans un fichier **chiffré** (AES-256-GCM) et
  chaîné, dont la clé vit dans le trousseau du système. « Vérifier
  l'intégrité » dit de chaque session si elle est intacte, tronquée ou
  altérée ; un voyant sur chaque onglet dit qu'il est enregistré. La clé
  s'exporte et s'importe sous phrase de passe, la conservation se règle (un
  an par défaut), et une session s'exporte en asciicast, les frappes
  seulement dans une archive zip chiffrée. Ce qu'il garde et ce qu'il
  garantit est dans [SECURITY.md](SECURITY.md).
- **Générer une doc** d'intervention à partir du journal des sessions, sans
  IA et sans rien envoyer hors du poste : choisissez une période et ses
  sessions, Avash écrit en Markdown une **procédure** (à refaire plus tard,
  ou réutilisable sur une autre machine, noms et adresses remplacés par des
  marques), une **doc client** relue élément par élément avant d'être écrite,
  et un **audit** complet qui ne sort que dans une archive zip chiffrée. Un
  repère posé par `Ctrl+Maj+M` ouvre une étape. Par défaut, la procédure
  garde **tout**, dans l'ordre : sorties entières, fautes de frappe, et
  **mots de passe en clair**, tapés ou injectés (trousseau, snippets
  secrets), avec les jetons des commandes et les secrets des sorties
  (confirmé à chaque génération ; décochez « Inclure les mots de passe »
  pour une procédure sans eux). La doc client,
  elle, est nettoyée (fautes reprises, doublons, consultation), tronquée, et
  ses mots de passe tapés et secrets affichés sont toujours masqués par des
  heuristiques, qui ont leurs limites (écrites dans
  [SECURITY.md](SECURITY.md)) : elle se relit avant d'être écrite.
  « Nettoyer », « Sorties complètes » et « Couleurs » se choisissent par
  document : avec les couleurs (procédure par défaut), une sortie colorée
  sort en bloc HTML `<pre>` à styles en ligne, que VS Code, Obsidian et
  Typora affichent en couleur et que GitHub montre sans (il retire les
  styles). Une application plein écran (vim, less, top) est résumée, pas
  reproduite. Commandes vérifiées sous bash, zsh, fish, tmux, PowerShell et
  cmd.exe. Aucune mention par défaut ; Diffusion Restreinte, Spécial France ou texte libre
  au choix ; Secret et Très Secret derrière un réglage, selon l'IGI 1300.
- **Accessible** : navigation complète au clavier, contrastes vérifiés par
  `axe-core` sur les deux thèmes.
- **Les onglets de la dernière fois** : au lancement, l'accueil propose de
  rouvrir ce qui était ouvert, connexions directes comprises (hôte, port et
  utilisateur, jamais le mot de passe, redemandé à la réouverture) ; proposé,
  jamais imposé.
- **Un diagnostic à joindre à un ticket** : « Exporter un diagnostic… » dans
  la palette écrit versions, système, configuration en nombre et journaux des
  bureaux distants ; jamais un mot de passe ni un nom d'hôte.

## Face aux autres outils

| | avash | PuTTY | MobaXterm | Remmina | Termius |
|---|:-:|:-:|:-:|:-:|:-:|
| SSH, RDP, VNC et SFTP dans la même fenêtre | ✓ | SSH | ✓ | ✓ | SSH, SFTP |
| Lit et écrit `~/.ssh/config` | ✓ | – | – | – | import |
| Linux, Windows, macOS | ✓ | Windows, Unix | Windows | Linux | ✓ |
| Natif, sans Electron | ✓ | ✓ | ✓ | ✓ | – |
| Clé d'hôte RDP vérifiée avant les identifiants | ✓ | – | – | ✓ | – |
| Mots de passe dans le trousseau du système | ✓ | – | chiffrés | ✓ | nuage |
| Libre | AGPL-3.0 | MIT | freemium | GPL-2.0 | abonnement |

D'après la documentation publique de chaque outil, septembre 2026. Corrigez-nous
par une issue si une case est fausse.

## Sécurité

- Mots de passe **uniquement dans le trousseau du système**, jamais en clair sur
  le disque ni transmis à l'interface : le cœur natif les lit au moment de
  connecter, et le mot de passe RDP part par l'entrée standard du processus RDP,
  invisible dans la liste des processus.
- Clés d'hôte SSH vérifiées (TOFU), connexion refusée si la clé change, **y
  compris quand seul l'algorithme diffère**. Même règle pour le serveur RDP,
  **avant** que CredSSP ne transmette le moindre identifiant ; le repli de NLA
  vers TLS seul est refusé. Un serveur qui ne parle que l'ancienne sécurité
  RDP (RC4, sans TLS : typiquement un xrdp qui ne peut pas lire sa clé
  privée) est refusé par défaut ; Avash peut s'y connecter sur votre accord,
  en disant ce que cela coûte, et marque l'onglet « RC4 ». Même règle encore pour un serveur VNC sous
  VeNCrypt : certificat épinglé au premier contact, refusé s'il change.
- **Ce qui a été négocié se lit à l'écran.** La barre d'état d'une session SSH
  affiche l'algorithme et l'empreinte SHA-256 de la clé du serveur, l'échange
  de clés, le chiffrement, le code d'intégrité et la méthode d'authentification
  relevés pendant la poignée de main. Un **premier contact**, où la clé vient
  d'être apprise sans que personne l'ait comparée à une référence, y est
  signalé en ambre.
- Presse-papiers partagé avec les bureaux distants seulement si vous le voulez,
  dans les deux sens, révocable à tout moment. Un dossier partagé comme lecteur
  RDP ne donne que ce dossier : chaque chemin demandé par le serveur est ramené
  sous sa racine avant toute ouverture.
- Écritures atomiques de `~/.ssh/config`, `known_hosts` et des fichiers de
  configuration ; rien d'illimité ne vient du réseau (résolution, surfaces,
  images, sortie de commande, presse-papiers, tous plafonnés).
- Le journal des sessions n'écrit **rien en clair** de lui-même : sorties et
  frappes sont chiffrées et chaînées ; seul l'export asciicast sans les
  frappes, que vous demandez et qui vous prévient, sort en clair. Une session
  modifiée, raccourcie ou supprimée se lit « altérée », avec des limites
  écrites : avec le trousseau, ce qui suit la dernière tête rangée peut
  disparaître sans alerte ; sous phrase de passe ou clé éphémère, il n'y a
  aucune ancre hors du disque, et la fin du dernier lancement peut disparaître
  sans alerte ; et qui détient aussi la clé peut tout réécrire
  (`SECURITY.md`).
- Aucune télémétrie, aucun appel réseau autre que vos connexions.
- **Chaîne d'approvisionnement tenue** : aucune alerte de dépendance ne reste
  ouverte sans justification écrite, les actions de la chaîne d'intégration
  sont épinglées sur leur commit, et chaque binaire publié porte une
  attestation de provenance vérifiable.

Le modèle de sécurité, ce qu'il couvre et ce qu'il ne couvre pas, et comment
signaler une faille : [SECURITY.md](SECURITY.md).

## Qualité

**3212 tests** à chaque commit, sur GitHub Actions (Linux, Windows et macOS,
conformité contre de vrais serveurs xrdp comprise) :

| Niveau | Tests | En un mot |
|---|---:|---|
| Cœur Rust et intégration contre un vrai sshd | 947 | parseurs, import, SFTP, tunnels, rebonds, journal de session chiffré |
| Interface Tauri | 345 | commandes, magasin de sessions, clavier |
| Processus RDP | 335 | négociation, canal graphique, session VNC, fichiers par le presse-papiers, rejeu d'enregistrements réels, fuzzing par mutation |
| Serveurs de test | 33 | côté serveur RDPDR (décodeurs écrits à la main, automate du scénario, dialogue complet avec le canal client) et serveur VNC |
| Paquets IronRDP et vnc-rs portés | 668 | nos correctifs, un serveur VNC hostile, et les tests amont qui ne s'exécutaient nulle part |
| Front (Vitest) | 778 | logique pure, keysyms VNC, traductions |
| Bout en bout (WebdriverIO) | 106 | l'application réelle, connexions SSH, RDP et VNC effectives, audit `axe-core` |

Plus `clippy` strict en debug et en release, ESLint, stylelint, knip, `cargo
audit`, `cargo deny`, `npm audit`, CodeQL, gitleaks, le Scorecard de l'OpenSSF,
vingt-deux cibles cargo-fuzz et un parc RDP en conteneurs. Une règle tient lieu de
discipline : **un nouveau test doit avoir été vu échouer.** Le détail, avec ce
que chaque dispositif a réellement trouvé : [docs/qualite.md](docs/qualite.md).

## Architecture

Trois composants : un cœur SSH réutilisable (`crates/avash`), l'application
Tauri (`crates/avash-ui`), et un processus de bureau distant séparé
(`rdp-sidecar` : IronRDP pour le RDP, vnc-rs pour le VNC) qui parle à
l'interface par WebSocket binaire local. Cinq paquets IronRDP et le client
VNC sont portés avec des correctifs ciblés, documentés dans
[rdp-sidecar/vendor/README.md](rdp-sidecar/vendor/README.md). Le reste est dans
[docs/architecture.md](docs/architecture.md).

```mermaid
flowchart LR
    subgraph app["Application (Tauri 2)"]
        front["Front TypeScript<br/>xterm.js, canvas RDP"]
        ui["avash-ui (Rust)<br/>commandes, trousseau"]
        coeur["avash (Rust)<br/>~/.ssh/config, russh, SFTP, tunnels"]
        front <-->|IPC Tauri| ui
        ui --> coeur
    end
    sidecar["avash-rdp (Rust)<br/>IronRDP, vnc-rs, codecs, magnétoscope"]
    front <-->|WebSocket binaire local| sidecar
    coeur -->|SSH, SFTP| ssh[("Serveurs SSH")]
    sidecar -->|RDP, TLS, NLA| rdp[("Windows, xrdp,<br/>GNOME Remote Desktop")]
    sidecar -->|VNC| vnc[("Serveurs VNC")]
```

## Contribuer

Les défauts et les propositions se déposent dans les
[issues](https://github.com/AdrienAvalon/avash/issues/new/choose), les questions
dans les [discussions](https://github.com/AdrienAvalon/avash/discussions). Avant
une PR : [CONTRIBUTING.md](CONTRIBUTING.md) (outillage, `./check.sh`, règles de
test) et [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). En français ou en anglais.

## Documentation

- [CHANGELOG.md](CHANGELOG.md), l'historique des versions
- [docs/feuille-de-route.md](docs/feuille-de-route.md), le cap et les priorités
- [docs/qualite.md](docs/qualite.md), les tests et ce qu'ils ont trouvé
- [docs/architecture.md](docs/architecture.md), l'architecture technique
- [SECURITY.md](SECURITY.md), le modèle de sécurité
- [tests-parc/README.md](tests-parc/README.md), le parc RDP local
- [RELEASE.md](RELEASE.md), construire et distribuer

## Licence

avash est distribué sous licence **[AGPL-3.0-or-later](LICENSE)**. Cette licence
autorise l'usage commercial et la vente de copies, à condition d'en partager les
sources dans les mêmes termes, y compris pour une mise à disposition comme
service en réseau. Elle ne crée aucune redevance et n'interdit ni la revente ni
les forks.

Pour un usage qui demande d'autres permissions, par exemple intégrer avash dans
un produit propriétaire sans l'obligation de partage de l'AGPL, une licence
commerciale distincte peut être négociée avec l'auteur :
[avalon-network.com/contact](https://avalon-network.com/contact). Elle s'ajoute
à l'AGPL sans retirer les droits déjà accordés aux versions publiées.

Les composants tiers gardent leurs propres licences et attributions : les
paquets IronRDP et vnc-rs portés (MIT, Apache-2.0) sont documentés dans
[rdp-sidecar/vendor/README.md](rdp-sidecar/vendor/README.md), la police Meslo
Nerd Font dans
[web/public/fonts/LICENSE-MesloLGS-NerdFont.txt](web/public/fonts/LICENSE-MesloLGS-NerdFont.txt)
et la police Space Grotesk des titres (SIL OFL 1.1) dans
[web/public/fonts/licenses/SPACE-GROTESK-OFL.txt](web/public/fonts/licenses/SPACE-GROTESK-OFL.txt).
Un composant sous GPL-2.0-or-later et ses données sous BSD-3-Clause portent
leur notice dans [web/doom/README.md](web/doom/README.md).

© 2026 Adrien Cros.

