# Contribuer à Avash

> **In English, in short.** Issues, pull requests and commit messages are
> welcome in French or English. The project's documentation, code comments
> and test names are in French; the project maintainers may translate your wording when
> merging. Run `./check.sh` before opening a pull request, add a test that
> was first seen failing with every fix, and follow the security rules below.

Ce document décrit comment mettre en place l'environnement, lancer les tests
et proposer des changements, ainsi que les règles du dépôt.

## Prérequis

- **Rust 1.98 ou plus récent** (le `rust-version` de `Cargo.toml`). Installez-le
  via [rustup](https://rustup.rs/), avec les composants `rustfmt` et `clippy`.
- **Node.js 22 ou plus récent** (le front et l'outillage E2E ciblent cette version).
- **Dépendances système Tauri** (Linux). Tauri s'appuie sur WebKitGTK et GTK ;
  la fenêtre tire `libdbus-sys`, qui lie la bibliothèque D-Bus du système (le
  trousseau, lui, passe par `zbus`, sans elle). Sur une machine neuve, il faut aussi le compilateur C, `pkg-config`
  et `curl` (pour rustup) :

  ```bash
  # Debian / Ubuntu
  sudo apt-get install -y build-essential pkg-config curl libdbus-1-dev \
    libwebkit2gtk-4.1-dev libgtk-3-dev \
    libayatana-appindicator3-dev librsvg2-dev patchelf \
    python3-yaml putty-tools
  ```

  Sur d'autres distributions, installez les paquets équivalents
  (compilateur C, `pkg-config`, `dbus`, `webkit2gtk-4.1`, `gtk3`,
  `libayatana-appindicator`, `librsvg`, `patchelf`, PyYAML, `puttygen`).
  PyYAML sert aux gardes qui lisent les workflows (`scripts/gardes.sh`), et
  `puttygen` aux tests de conversion des clés `.ppk`. L'outil `reuse`
  (`pip install --require-hashes -r scripts/reuse-requirements.txt`, dans un
  environnement virtuel) vérifie que chaque fichier déclare sa licence : un
  fichier tiers ajouté au dépôt reçoit son annotation dans `REUSE.toml`.
- **Windows** : Rust avec la chaîne MSVC (outils de génération de Visual
  Studio, charge « Développement Desktop en C++ »), Node.js 22, et WebView2
  (présent d'origine sur Windows 10 à jour et Windows 11). La porte `check.sh`
  est un script bash : la lancer depuis Git Bash.
- **macOS** : les outils en ligne de commande de Xcode
  (`xcode-select --install`), Rust et Node.js 22.

## Disposition du dépôt

| Chemin | Rôle |
|---|---|
| `crates/avash` | cœur : config SSH, clés, secrets, import PuTTY/MobaXterm, enregistrement asciicast, santé des hôtes, tunnels, snippets |
| `crates/avash-pty` | pseudo-terminal du terminal local (POSIX par `rustix`, ConPTY par `windows-sys`), sans autre dépendance |
| `crates/avash-ui` | interface Tauri ; commandes dans `src/commands/` (un fichier par domaine), `src/rdp.rs`, `src/langue.rs` |
| `web/` | front TypeScript (Vite, Vitest, ESLint, stylelint, knip) ; i18n dans `web/i18n.ts` |
| `rdp-sidecar/` | processus de bureau distant (RDP par IronRDP, VNC par vnc-rs dans `src/vnc.rs`), **hors espace de travail**, avec des copies vendorisées d'IronRDP et vnc-rs dans `rdp-sidecar/vendor/` (copies locales des paquets amont, corrigées) |
| `shell/` | shell Unix incorporé (`avash-shell`) : le shell `brush` et les commandes d'uutils dans un seul binaire, **hors espace de travail**, avec son verrou et sa politique d'audit (`shell/deny.toml`) |
| `test-rdp-server/` | serveur RDP de test pour la suite bout en bout (presse-papiers, son, lecteur RDPDR côté serveur), hors espace de travail, avec une copie vendorisée d'ironrdp-server dans `test-rdp-server/vendor/` |
| `test-vnc-server/` | serveur VNC de test (rustvncserver), hors espace de travail, qui réagit aux entrées pour que le scénario mesure les pixels |
| `conformite/` | serveurs xrdp et SSH en conteneurs pour les contrôles de conformité (`scripts/conformite-rdp.sh`, `scripts/conformite.sh`, `scripts/conformite-sshd.sh`) |
| `e2e/` | suite WebdriverIO sur la vraie application (Linux : tauri-driver + WebKitWebDriver ; Windows et macOS : serveur WebDriver embarqué) |
| `fuzz/` | cibles cargo-fuzz (nightly), hors espace de travail |
| `docs/` | `architecture.md`, `feuille-de-route.md`, `qualite.md`, `guide.md` (et `guide.en.md`) |
| racine | `CHANGELOG.md`, `SECURITY.md`, `CONTRIBUTING.md`, `RELEASE.md`, `THIRD_PARTY_NOTICES.md` (composants tiers), `check.sh` |
| `packaging/` | canaux de distribution : `aur/` (PKGBUILD), `flathub/` (manifeste et sources figées, régénérées par `scripts/flathub-sources.sh`), `homebrew/`, métadonnées AppStream ; les manifestes winget naissent de `scripts/winget-manifeste.sh` |
| `site/` | vitrine GitHub Pages (FR à la racine, EN dans `en/`), publiée par `pages.yml` ; les captures viennent de `docs/captures` |

## Installation

```bash
git clone https://github.com/AdrienAvalon/avash.git avash
cd avash

# Dépendances du front, puis le front lui-même : `avash-ui` embarque
# web/dist (frontendDist de tauri.conf.json), que git ne suit pas
cd web && npm ci && npm run build && cd ..
```

Le binaire d'`avash-ui` embarque le front (`web/dist`) et le processus RDP
(section suivante) : **les deux doivent exister avant toute compilation
d'`avash-ui`**, `cargo check` compris, et `web/dist` se reconstruit après
chaque changement du front (`npm --prefix web run build`). `check.sh` et la CI
s'en chargent dans le bon ordre.

## Lancer en développement

Le front se construit avec Vite, et l'application native avec Tauri. Avant
`cargo tauri dev`, `web/dist` doit exister (section précédente) et le
processus RDP être déposé (ci-dessous) :

```bash
# Application native complète (nécessite tauri-cli)
cargo install tauri-cli --version 2.11.4 --locked   # une fois (version exacte de la chaîne)
npm --prefix web run build                           # après chaque changement du front
cd crates/avash-ui && cargo tauri dev

# Front seul (rechargement à chaud), pour la mise en page : la page est servie
# hors de l'application, sans `invoke` ; l'application native ne suit pas ce
# serveur
cd web && npm run dev
```

Le **sidecar RDP** (`avash-rdp`) est un projet séparé, hors de l'espace de travail Cargo
(voir `docs/architecture.md`). Son binaire est déclaré en ressource embarquée
(`externalBin`) : **il doit exister avant toute compilation d'`avash-ui`**, sinon
le script de build de Tauri s'arrête sur `resource path ... doesn't exist`. Le
dossier `binaries/` n'est pas versionné : c'est un artefact. À faire une fois,
puis à refaire quand le sidecar change :

```bash
cargo build --release --manifest-path rdp-sidecar/Cargo.toml
mkdir -p crates/avash-ui/binaries
# Linux
cp rdp-sidecar/target/release/avash-rdp \
   crates/avash-ui/binaries/avash-rdp-x86_64-unknown-linux-gnu
# Windows : le shell incorporé aussi, que seuls les paquets Windows livrent
cp rdp-sidecar/target/release/avash-rdp.exe \
   crates/avash-ui/binaries/avash-rdp-x86_64-pc-windows-msvc.exe
cargo build --release --manifest-path shell/Cargo.toml
cp shell/target/release/avash-shell.exe \
   crates/avash-ui/binaries/avash-shell-x86_64-pc-windows-msvc.exe
# macOS (puce Apple)
cp rdp-sidecar/target/release/avash-rdp \
   crates/avash-ui/binaries/avash-rdp-aarch64-apple-darwin
```

Le suffixe est le triplet de la cible (`rustc -vV`, ligne `host`).

## Lancer les tests

La porte qualité complète est le script `check.sh` à la racine :

```bash
./check.sh            # tout : compilation, tests, format, clippy, audit, front, build release
./check.sh --quick    # idem, sans le build release final (boucle de dev plus rapide)
./check.sh --strict   # un contrôle sauté faute d'outil devient un échec
scripts/gardes.sh     # les gardes seules (sources, workflows, docs), en secondes
scripts/verif-rapide.sh   # palier rapide : format, clippy, front et gardes des zones touchées
```

`scripts/verif-rapide.sh` sert entre deux modifications : il ne joue que les
zones dont un fichier a changé depuis `HEAD` (`--depuis origin/main` pour la
branche entière, `--tout` pour toutes), en une à deux minutes. Il ne joue ni
les tests Rust, ni les audits, ni le build release, et n'écrit pas le témoin
du hook : `check.sh` reste la porte.

Un contrôle qui ne peut pas tourner faute d'outil (`cargo-audit`,
`cargo-deny`, PyYAML, `gitleaks`) s'affiche en jaune et le verdict final le
nomme : `check.sh` ne dit alors pas « Tout est vert » et n'écrit pas le témoin
du hook. `scripts/release.sh` lance `check.sh --strict`.

`check.sh` enchaîne :

- pour l'espace de travail (cœur + interface) : `cargo check`, `cargo test`,
  `cargo fmt --check`, `cargo clippy -D warnings`, et **`clippy` une seconde
  fois en profil release**. Clippy compile par défaut en profil debug : un bloc placé sous
  `cfg(debug_assertions)` peut laisser une variable orpheline en release sans
  que rien ne le signale ;
- pour le **processus RDP**, qui vit hors de l'espace de travail : ses propres `check`,
  `test`, `fmt` et `clippy`, car `cargo test --workspace` ne le voit pas ;
- pour le **shell incorporé** (`shell/`), hors de l'espace de travail lui
  aussi : ses `test`, `fmt` et `clippy` ; ses tests lancent le binaire sur de
  vrais scripts ;
- pour les **copies vendorisées d'IronRDP et de vnc-rs** (`rdp-sidecar/vendor`) : leurs
  tests propres, sans quoi un correctif pourrait être défait en silence lors
  d'une montée de version ;
- `cargo audit` sur **les trois** `Cargo.lock` livrés (espace de travail,
  processus RDP, shell), et `cargo deny` sur les trois également : licences, dépendances en joker, sources hors du registre
  officiel, trois portes qu'`audit` ne regarde pas (sans l'outil, le contrôle
  est dit sauté) ;
- la garde `scripts/guard.sh` (front **et** sources Rust) ; puis pour le
  front : ESLint typé, stylelint sur le
  CSS d'`index.html`, knip (fichiers jamais importés, exports jamais lus,
  dépendances jamais utilisées, que ni `tsc` ni ESLint ne voient),
  `tsc --noEmit`,
  Vitest, `npm audit` sur le front et sur la suite bout en bout ;
- les gardes de `scripts/gardes.sh` (`scripts/tests/`) : chaîne de
  publication, workflows, documentation, audit, IPC, emballage. Le job
  `gardes` de la CI les joue toutes en `--strict`, et le job `securite` de la
  publication rejoue celles de la chaîne (`--chaine`) avant toute signature ;
- en tout premier, avant la section Rust : le build Vite et la construction
  du processus RDP, dont `avash-ui` dépend (`frontendDist`, `externalBin`).

> **Tout crate ajouté hors de l'espace de travail doit être branché explicitement sur
> les deux portes obligatoires** : `check.sh` et `.github/workflows/ci.yml`.
> Aucune ne le verra autrement. Le hook de pré-commit reste une barrière
> *rapide* : il ne joue que l'espace de travail et le processus RDP (`rdp-sidecar`),
> pas le shell incorporé (`shell`) ni les serveurs de test (`test-rdp-server`,
> `test-vnc-server`), dont la compilation hors espace de travail alourdirait
> chaque commit sans rien couvrir qu'une des deux portes ne voie déjà.

Le hook `pre-commit` reprend l'essentiel : garde, format, clippy, tests Rust,
tests du processus RDP, et les vérifications rapides du front (`tsc`, ESLint,
stylelint, knip, Vitest). Il refuse un commit quand l'index diffère de l'arbre
ou qu'un fichier non suivi (hors `.gitignore`) reste hors du commit : il
vérifierait un autre arbre que celui commité. Il ne rejoue rien si `check.sh`
vient d'être vert sur
l'arbre exactement tel qu'il va être commité : `check.sh` laisse un témoin
(`.git/avash-temoin-check`, empreinte de `scripts/temoin-arbre.sh`) que le hook
compare à l'arbre ; le moindre octet changé depuis, et tout est rejoué. La
boucle courte est donc `./check.sh --quick` puis `git commit`, sans attendre
deux fois. Les copies vendorisées (`vendor/`) échappent à Dependabot :
`scripts/portes-amont.sh` les compare à crates.io, et le workflow Qualité le
joue chaque lundi.

Le hook de pré-commit est versionné dans `scripts/hooks/` ; un clone neuf
l'active une fois pour toutes :

```bash
git config core.hooksPath scripts/hooks
```

Il se contourne ponctuellement avec `git commit --no-verify`.

### Valider avant de proposer

- Lancez `./check.sh` **en entier** avant de pousser : le hook n'en joue
  qu'une partie.
- Le hook refuse un commit dont le code Rust n'est pas formaté (`cargo fmt
  --check`) : lancez `cargo fmt -p <crate>` avant de commiter. Pas de
  `cargo fmt` dans `vendor/` : les copies vendorisées se reformatent fichier par
  fichier, pour garder leurs écarts à l'amont lisibles.
- `./check.sh --quick` saute le build release : **reconstruisez toujours en
  release avant la suite bout en bout**, le binaire embarque `web/dist`.

### Regards extérieurs, couverture et mutations

Cinq regards extérieurs tournent hors de `check.sh` : **SonarCloud**, qui
analyse le dépôt de son côté à chaque poussée (`.sonarcloud.properties` dit ce
qu'il lit) et pose son verdict sur chaque pull request, puis, sur GitHub, **CodeQL**
(Rust et TypeScript, constats dans l'onglet Security), **Semgrep**
(`scripts/semgrep.sh`, qui échoue au moindre constat ; un faux positif se
justifie sur place par `nosemgrep: <règle> -- <raison>`), **gitleaks** sur tout
l'historique, et le **Scorecard** de l'OpenSSF sur la posture du dépôt ;
**Dependabot** propose les mises à jour des quatre arbres de dépendances et des
actions. `cargo machete` (dépendances déclarées mais jamais utilisées) sert à
la main ; `cargo mutants` (force des tests : un mutant qui survit est un test
qui manque) tourne chaque lundi dans le workflow Qualité, et peut se lancer à
la main sur un module. La couverture se mesure par `scripts/couverture.sh` :
tests unitaires **et** suite bout en bout, sur des binaires instrumentés par
cargo-llvm-cov, parce que les commandes Tauri et la boucle du processus RDP ne
sont traversées que par la suite ; le workflow Qualité le joue chaque lundi,
et les chiffres à retenir vont dans `docs/qualite.md`. Les deux `main` portent
un fil `cfg(coverage)` qui réécrit le profil chaque seconde, parce que le
pilote WebDriver tue l'application sans sortie propre ; ce cfg n'est posé que
par cargo-llvm-cov, jamais dans un binaire publié. Après un passage local,
**reconstruisez en release** : le script remplace `target/release/avash-ui` et
le sidecar par leurs versions instrumentées.

### Suite bout en bout

Les tests de bout en bout pilotent la **vraie application compilée** via
`tauri-driver` et WebdriverIO. Ils vivent dans `e2e/` :

```bash
# Reconstruire le front puis l'app : le binaire release embarque web/dist,
# et sans la première ligne la suite testerait l'ancien front
npm --prefix web run build
cargo build --release -p avash-ui
# Les serveurs de test (RDP, VNC), hors espace de travail
cargo build --release --manifest-path test-rdp-server/Cargo.toml
cargo build --release --manifest-path test-vnc-server/Cargo.toml

cd e2e && npm install   # une fois
xvfb-run -a npm test    # toute la suite, serveurs locaux compris
```

Sous-ensemble sans serveur : `E2E_NO_RDP=1`.

**Régression visuelle.** `specs/visuel.spec.js` compare des captures de
l'interface (accueil sur les deux thèmes, palette, modale) à des références,
pixel à pixel, avec une tolérance d'un demi pour-cent. Les références de
`e2e/visuel/reference` sont celles de la chaîne (ubuntu-24.04) : les polices
d'une autre machine ne rendent pas pareil, donc en local le scénario est sauté
sauf `VISUEL=1 npx wdio run wdio.conf.js --spec specs/visuel.spec.js` (un
passage à part, car le service de comparaison ralentit chaque fichier de
scénarios), et ses captures vont dans `e2e/.tmp`, ignoré. Après
un changement d'interface voulu, rafraîchissez les références : récupérez
l'artefact « visuel » du job E2E, copiez son dossier `reference` dans
`e2e/visuel/reference`, commitez.

**Sous Windows.** Pas de pilote natif : Edge WebDriver ne lance plus une
application WebView2 depuis sa version 133 (« DevToolsActivePort file doesn't
exist »). L'application est compilée avec son serveur WebDriver embarqué, et
c'est le harnais qui la lance à chaque fichier de scénarios :

```powershell
cargo build --release -p avash-ui --features webdriver
cd e2e; npm test
```

La chaîne joue la suite à chaque poussée (job `e2e-windows`),
serveurs locaux compris : le sshd est le service OpenSSH Server de
l'exécuteur, les serveurs RDP et VNC de test sont construits sur place. L'import PuTTY, la régression visuelle, les vraies touches, la réouverture
des onglets et quelques scénarios propres à Linux se sautent sur ce chemin
(liste dans `e2e/README.md`). Le même chemin se force partout avec
`E2E_EMBARQUE=1` : c'est celui de macOS en chaîne (aucun pilote ; serveurs locaux
compris), et le moyen de vérifier le harnais sous Linux
avant de pousser : le serveur embarqué ne transmet pas tout au DOM
(double-clic, caractères tapés), et `e2e/README.md` dit comment les scénarios
s'en accommodent. La fonctionnalité `webdriver` n'entre jamais dans un binaire
publié.

Voir `e2e/README.md` pour les prérequis (`tauri-driver`, `webkit2gtk-driver`)
et le détail des 141 scénarios.

### Fuzzing (nightly, optionnel)

`fuzz/` secoue les parseurs du cœur avec cargo-fuzz ; il exige nightly, donc
il est hors de l'espace de travail et de `check.sh`. Une fois
`rustup toolchain install nightly` et `cargo install cargo-fuzz --version 0.13.2 --locked`
passés : `fuzz/fuzz.sh` (60 s par cible), ou plus longtemps avec `DUREE=600` ;
`fuzz/fuzz.sh <cible>…` ne joue que les cibles nommées.
Une entrée qui fait paniquer atterrit dans `fuzz/artifacts/<cible>/` ; elle
se rejoue avec `cargo +nightly fuzz run <cible> <fichier>` et mérite un test
unitaire à côté du correctif. Toucher à un parseur (`parse_config_str`,
`import.rs`, `enregistrement::relire`, le journal de session) = relancer la
cible correspondante.
Détails et invariants dans `fuzz/README.md`.

### Conformité RDP : le dialogue avec un serveur

Les tests unitaires vérifient nos fonctions, la suite bout en bout vérifie
l'interface. Entre les deux se trouve le **dialogue avec un serveur RDP**, que
seul un serveur xrdp en conteneur exerce.

```bash
scripts/conformite-rdp.sh up tous        # XFCE 3390, GNOME 3391, sshd 2222, standard 3392 à 3394
scripts/conformite.sh tous
scripts/conformite-rdp.sh down

# ou intégré à la porte complète
scripts/conformite-rdp.sh up tous && CONFORMITE_RDP=1 CONFORMITE_SERVEURS=tous ./check.sh
```

La liste des contrôles, et ce que les serveurs de conformité en conteneurs
**ne** couvrent pas (GNOME Remote Desktop, Windows, la lecture du flux RDP au
fil), sont dans [conformite/README.md](conformite/README.md).

### Conformité SSH : le dialogue avec un vrai `sshd`

`scripts/conformite-sshd.sh` (podman et sudo) joue les transferts, les rebonds
et les copies entre hôtes contre OpenSSH et Dropbear en conteneurs. À passer
pour tout changement de `ssh.rs`, `sftp.rs` ou de la copie entre hôtes.

### Compteurs de tests

Les compteurs de tests figurent dans `README.md` et `README.en.md` (badge et
section Qualité), `docs/qualite.md` (qui fait foi), `docs/feuille-de-route.md`,
le site (`site/index.html`, `site/en/index.html`), ainsi que `CONTRIBUTING.md`
et `e2e/README.md` pour le compteur de scénarios bout en bout : mettez-les à
jour quand ils changent. Le décompte des scénarios est la somme des `it(` de
`e2e/specs/*.spec.js` (source de vérité, gardée par
`scripts/tests/compteur-scenarios-e2e.sh`) ; les autres sont gardés par
`scripts/tests/compteurs-tests-partout.sh`, et la ligne du shell incorporé,
comptée sur les `#[test]` de `shell/`, par
`scripts/tests/qualite-shell-compte.sh`.

## Écrire un test

Une seule règle, mais elle n'est pas négociable : **un nouveau test doit avoir
été vu échouer**. Débranchez ce qu'il couvre (inversez une condition, retirez
un garde) et vérifiez qu'il tombe, puis remettez en état. Un test qui ne peut
pas échouer ne protège rien, et il coûte plus cher qu'il ne rapporte : il
donne l'illusion d'une couverture.

- Chaque correctif vient avec le test qui l'aurait vu.
- Le test porte le nom du comportement, en français
  (`fn le_port_zero_n_est_pas_un_port`) ; s'il vient d'une origine technique
  précise, un mot suffit (« trouvé par cargo-fuzz »).
- Un nouveau parseur reçoit une cible dans `fuzz/` et une graine dans
  `fuzz/seeds/`.
- Le sidecar RDP est hors espace de travail : `cargo test --workspace` ne le
  voit pas, `check.sh` et la CI le lancent séparément.
- Les tests ne touchent jamais le trousseau de la machine : `check.sh` et le hook
  détournent le bus de session, et le cœur refuse l'accès dans un binaire de
  test sauf dérogation `AVASH_TESTS_TROUSSEAU_REEL=1`.

Deux corollaires :

- **Un serveur de test complaisant ne prouve rien.** Un serveur qui rend le
  même bloc quel que soit le décalage demandé validerait n'importe quel
  lecteur, y compris un lecteur parallèle qui réassemble de travers. Un serveur
  factice doit être aussi exigeant que la chose qu'il remplace.
- **Attendre un état, jamais une durée.** Les échecs intermittents viennent
  presque tous d'une interrogation faite trop tôt. Et « le port répond » n'est
  pas un état suffisant : un serveur qui traite ses clients l'un après l'autre
  doit être vu *revenir* accepter.

## Style de code

- **Langue.** La documentation, les commentaires de code, les noms de tests et
  les messages destinés à l'utilisateur sont en français (l'interface a aussi
  sa traduction anglaise dans `web/i18n.ts`). Une phrase écrite par le Rust et
  montrée à l'utilisateur a la sienne dans `web/messages-coeur-en.ts`, que le
  front applique par `messageCoeur()` au moment d'afficher ; une garde refuse la
  phrase sans traduction. Les contributions sont acceptées
  en français ou en anglais : issues, descriptions de PR et messages de commit
  dans l'une ou l'autre langue, les responsables du projet pouvant reformuler à la fusion.
  Identifiants techniques et termes consacrés restent tels quels. Orthographe
  complète, accents compris.
- **Commentaires sobres.** Ils disent le pourquoi technique, en peu de mots ;
  l'historique du changement appartient au message de commit.
- **`unsafe` justifié.** Un bloc `unsafe` porte un commentaire `// SAFETY:`
  (préfixe anglais collé aux deux-points, seul reconnu par clippy
  `undocumented_unsafe_blocks` ; `SAFETY :` et `Sûreté :` sont refusés). La
  justification, en français, nomme l'invariant et l'endroit du code qui le
  garantit.
- **Rust : clippy en mode pédant.** Le socle est `clippy::pedantic` (déclaré
  dans `Cargo.toml` au niveau de l'espace de travail). Les avertissements sont traités
  comme des erreurs en CI (`clippy -D warnings`). Les rares exceptions sont
  déclarées et justifiées au niveau de l'espace de travail, pas ajoutées au cas par cas
  sans raison.
- **Front : ESLint typé + TypeScript strict.** Le front est vérifié par ESLint
  (configuration typée, `typescript-eslint`) et par `tsc --noEmit`.
- **Garde anti-étourderie (`scripts/guard.sh`).** Cette garde bloque avant
  commit les restes de mise au point (harnais de test, `debugger`,
  auto-connexion vers un serveur de test) **et** l'usage des dialogues natifs
  `confirm()` / `prompt()` / `alert()`. Ces dialogues sont **INOPÉRANTS sous
  WebKitGTK/WRY** : `confirm()` renvoie une `Promise` toujours vraie,
  `prompt()` renvoie `null`, et `alert()` ne bloque pas. Utilisez à la place
  les fonctions maison `askConfirm()`, `askText()` et `notify()`.
  Elle couvre aussi les **sources Rust** (hors copies vendorisées) : un marqueur de
  contrôle négatif laissé en place (`CONTROLE NEGATIF`, où qu'il soit, y compris
  en fin de ligne de code) et les macros `dbg!` / `todo!` hors commentaires :
  un correctif neutralisé puis oublié passerait le format, clippy et les tests
  unitaires.

## Sécurité

- **La sécurité prime dans tout arbitrage** : Avash manipule des clés, des
  mots de passe et des accès à des serveurs. Aucune alerte de dépendance ne
  reste ouverte sans justification écrite dans `.cargo/audit.toml` ou
  `deny.toml` ; une exception se réexamine à chaque montée de version et se
  retire dès qu'elle n'a plus d'objet. Quand le niveau maximal casse une
  compatibilité (vieux serveurs, algorithmes hérités), le choix se discute
  dans la PR, il ne se tranche pas en silence.
- Jamais de secret dans un fichier suivi, un message de commit ou un
  commentaire.
- Les durcissements (WebKit inspector, `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`,
  TOFU SSH et RDP, écritures atomiques 0600) sont documentés dans
  `SECURITY.md` et `docs/architecture.md` : ne les affaiblissez pas sans y
  écrire pourquoi.
- La fonctionnalité cargo `webdriver` (serveur WebDriver embarqué) ne doit
  **jamais** entrer dans un binaire publié : seuls les jobs E2E la posent.

### Ajouter une dépendance

- **Choisir** : une dépendance n'entre que si elle évite d'écrire du code
  sensible soi-même (cryptographie, protocole) ou un travail notable ; elle
  doit être maintenue, sous une licence admise par `deny.toml`, et sans avis
  de sécurité ouvert.
- **Obtenir** : seulement depuis crates.io et le registre npm (`deny.toml`
  refuse toute autre source), en version précise, figée par `Cargo.lock` et
  `package-lock.json` ; les builds tournent en `--locked` et `npm ci`.
- **Suivre** : Dependabot propose les mises à jour ; `cargo audit`,
  `cargo deny` et `npm audit` tournent dans `check.sh` et à chaque pull
  request ; une alerte se corrige, ou se justifie par écrit.

Une vulnérabilité se signale en privé, comme le décrit [SECURITY.md](SECURITY.md).

## Chaîne d'intégration et publication

- Actions GitHub **épinglées sur leur commit** avec la version en commentaire
  (`uses: owner/action@<sha> # vX.Y.Z`) ; `permissions` minimales ; groupe de
  concurrence sur `ci.yml` et `securite.yml`.
- Dependabot ouvre les montées de version. Les majeures se traitent en lot et
  à la main quand elles vont ensemble (les trois étapes de codeql-action) ;
  les refus sont notés dans `.github/dependabot.yml` avec leur raison.
- Une montée de dépendance périme trois produits dérivés, et Dependabot ne
  les régénère pas : l'avis de licences et les verrous des cibles de fuzzing,
  que la CI exige à jour, et les sources hors ligne du manifeste Flathub,
  attendues à la publication. `scripts/apres-montee-dependances.sh` les
  régénère (après `npm ci` dans `web/`) et rejoue leurs gardes ; il ne
  commite rien.
- Les paquets `@tauri-apps/*` du front gardent la mineure de leur crate Rust
  (`@tauri-apps/api` et `tauri`, `@tauri-apps/plugin-X` et `tauri-plugin-X`) :
  une montée côté npm attend que le crate suive (garde
  `scripts/tests/tauri-versions-accordees.sh`). tauri-cli ne fait pas ce
  contrôle ici, son marqueur `crates/avash-ui/package.json` étant vide.
- **Les binaires publiés se construisent à froid** : aucun cache
  (rust-cache, cache npm de setup-node) dans les jobs de `release.yml` et
  `essai-windows.yml` qui livrent, et tauri-cli s'installe à part
  (`$RUNNER_TEMP/outil-tauri`). Un cache écrit par un autre workflow de
  `main` pourrait y glisser un binaire ou un outil compromis, que le job de
  signature signerait. Garde : `scripts/tests/release-construit-sans-cache.sh` ;
  la publication refuse aussi tout binaire qui contient le serveur WebDriver
  embarqué (`scripts/verifier-sans-webdriver.sh`).
- **Linux publié construit sur ubuntu-22.04**, la base la plus ancienne
  annoncée : un binaire lie la glibc de son image.
  `scripts/verifier-glibc.sh` refuse toute référence forte au-delà de
  GLIBC_2.35 (garde : `scripts/tests/release-linux-base-glibc.sh`).
- Publication : voir `RELEASE.md` (version dans `Cargo.toml` de l'espace de
  travail, `CHANGELOG.md` section `[Non publié]` → version datée, tag `vX.Y.Z`,
  workflow Release, `latest.json` signé). La version sort en préversion, puis
  devient publique après l'essai par le workflow Promouvoir (garde :
  `scripts/tests/promotion-apres-essai.sh`).

## Documentation à tenir à jour

À chaque changement visible : `CHANGELOG.md` (`[Non publié]`), puis selon le
cas `README.md` **et sa traduction `README.en.md`** (même structure, mêmes
chiffres), `docs/qualite.md`, `docs/feuille-de-route.md` (axes et compteurs),
`docs/architecture.md`, `docs/guide.md` et `docs/guide.en.md`,
`CONTRIBUTING.md`, `e2e/README.md`, `SECURITY.md`.
La documentation s'adresse au lecteur en le vouvoyant.

## Format des commits

**Chaque commit est signé** selon le
[Developer Certificate of Origin](https://developercertificate.org/) : en
ajoutant `Signed-off-by: Nom <adresse>` (`git commit -s`), au nom et à
l'adresse de l'auteur du commit, vous attestez avoir le droit de proposer
cette contribution sous la licence du projet. Le job `DCO` de la CI le
vérifie sur chaque pull request (`scripts/verifier-dco.sh`) ; un commit
oublié se signe par `git rebase --signoff`.

Le dépôt suit la convention [Conventional Commits](https://www.conventionalcommits.org/) :
`type(portée): résumé`, en français de préférence, en anglais accepté.
Le corps du commit, comme la description de PR, est concis et factuel,
centré sur le changement et sa raison technique. Types utilisés :

- `feat:` : nouvelle fonctionnalité ;
- `fix:` : correction de bug ;
- `perf:` : optimisation de performance ;
- `test:` : ajout ou modification de tests ;
- `docs:` : documentation ;
- `ci:` : intégration continue (workflows, scripts de CI) ;
- `build:` : système de build, dépendances, empaquetage ;
- `refactor:` : remaniement sans changement de comportement ;
- `chore:` : maintenance et outillage divers.

Exemples :

```
feat: arborescence de dossiers pour ranger les hôtes (SSH + RDP unifiés)
fix(front): confirmations de suppression contournées sous WebKitGTK + E2E étendu
perf: config release plus agressive (Rust) + bundle front allégé (vite)
```

## Diagnostic avancé

Rien de ce qui suit n'est nécessaire pour compiler ; tout l'est pour
**chercher** un défaut plutôt que le deviner.

### Outillage de diagnostic

| Outil | Ce qu'il permet |
|---|---|
| `podman` ou `docker` | les serveurs de conformité en conteneurs (voir [conformite](conformite/README.md)) |
| `python3-numpy`, `python3-pil` | le détecteur de cisaillement d'image |
| `freerdp` (`xfreerdp3`) | un client de référence, pour comparer notre rendu au sien |
| `tcpdump`, `tshark` | lire le flux RDP déchiffré (voir `scripts/tracer-rdp.sh`) |
| `strace` | voir où un processus se bloque vraiment |
| `perf` | profiler à l'échantillonnage, sans instrumenter |
| `hyperfine` | mesurer un temps d'exécution de façon reproductible |
| `cargo-deny` | licences, dépendances en joker, sources inconnues |
| `cargo-audit` | vulnérabilités déclarées |
| `cargo-nextest` | exécution des tests plus lisible et plus rapide |
| `python-websockets` | mesurer le trafic de trames RDP comme le fait l'interface |

```bash
# Debian / Ubuntu
sudo apt-get install -y podman freerdp3-x11 tcpdump tshark xvfb hyperfine \
  python3-numpy python3-pil python3-websockets
# Fedora
sudo dnf install -y podman freerdp tcpdump wireshark-cli xorg-x11-server-Xvfb \
  hyperfine python3-numpy python3-pillow python3-websockets
# Arch Linux
sudo pacman -S --needed podman freerdp tcpdump wireshark-cli \
  xorg-server-xvfb hyperfine python-numpy python-pillow python-websockets

cargo install cargo-audit cargo-deny cargo-nextest --locked
```

### Traces du processus RDP

Le processus RDP sait journaliser toute la séquence de connexion, étape par
étape : c'est ainsi qu'on situe une connexion suspendue (NLA, licence,
détection automatique du réseau).

```bash
# Le mot de passe se lit sur l'entrée standard (première ligne) : `-p` est refusé.
printf '%s\n' "$MOT_DE_PASSE" | \
  AVASH_RDP_TRACE=ironrdp_connector=debug rdp-sidecar/target/release/avash-rdp \
  --host … -u … --shot /tmp/ecran.png
```

Elles sont écrites dans un fichier du répertoire temporaire, dont le chemin
paraît sur la sortie d'erreur. **Elles ne contiennent pas le mot de passe**,
quel que soit le filtre (`trace` compris) : les traces de `sspi` sont coupées,
une requête CredSSP n'est décrite que par sa forme, et l'écriture retire toute
ligne où le mot de passe serait reconnu (`rdp-sidecar/src/traces.rs`, éprouvé
par `rdp-sidecar/tests/traces_sans_secret.rs`). Elles nomment en revanche le
serveur, le compte et le domaine : relisez avant de coller quoi que ce soit.
Elles ne s'activent pas sur `RUST_LOG`, que beaucoup exportent globalement,
mais sur une variable qui n'appartient qu'à nous.

### Les captures d'écran du README

Elles sont prises sur l'application réelle, par le harnais de la suite bout
en bout, et se régénèrent après un build release (la pastille de version est
celle du binaire) :

```bash
(cd web && npx vite build) && cargo build --release -p avash-ui
scripts/captures-readme.sh      # podman (ou docker) et xvfb-run requis
```

Le script construit et démarre deux conteneurs (`e2e/captures/Containerfile.ssh`,
un sshd de démonstration au compte `alice` dans le conteneur `app` ;
`Containerfile.bureau`, un bureau XFCE servi par xrdp), puis les arrête. Le
bac à sable est semé d'hôtes fictifs (adresses documentaires), et les
commandes tapées ne montrent que le conteneur, sans date ni heure. `CAPTURES_SSH_HOTE`,
`CAPTURES_RDP_HOTE` et leurs compagnons (voir l'en-tête du script) visent
d'autres serveurs. `README.en.md` et `site/en` prennent le jeu anglais (`docs/captures/en`).

### Un défaut d'affichage : enregistrer, rejouer, bissecter

Un bureau qui s'affiche mal se juge sur pièces, pas à l'œil. Le magnétoscope
enregistre tout ce que le serveur envoie, et le rejeu, sans réseau, dit si le
défaut vient de notre décodage :

```bash
# Depuis l'application : le processus RDP enregistre la session (0600).
AVASH_RDP_ENREGISTRER=/tmp/session.rec AVASH_RDP_ENREGISTRER_PLAFOND=536870912 avash-ui

# Rejouer, écrire l'image finale, s'arrêter après N PDU pour bissecter.
avash-rdp --rejouer /tmp/session.rec --image /tmp/fin.png
avash-rdp --rejouer /tmp/session.rec --jusqu-a 280 --image /tmp/pdu-280.png

# Décrire chaque commande du canal graphique : rectangles, tuiles en
# différence, tables de quantification, couches et sous-codecs ClearCodec.
AVASH_RDP_JOURNAL_EGFX=1 avash-rdp --rejouer /tmp/session.rec 2> /tmp/journal.txt
```

Puis **mesurez** la zone en cause (moyenne, écart-type, pixels sombres) avec
Python plutôt que de la regarder : une capture réduite trompe l'œil. Un
enregistrement contient l'écran du serveur ; il reste sur votre machine. Ceux qui
reproduisent un défaut corrigé vont dans `conformite/enregistrements/` avec
leur empreinte et un test qui dit ce qui doit être vrai. Pour un doute sur un
codec, la référence est FreeRDP (`libfreerdp/codec/`), pas IronRDP.

### Lire le flux RDP en clair

RDP est chiffré dès la négociation : `tcpdump` et `tshark` ne montrent que du
TLS. Construit en profil de développement (`cd rdp-sidecar && cargo build
--locked`), le processus honore `SSLKEYLOGFILE` ; un binaire publié l'ignore.
Avec les clés, `tshark` nomme chaque PDU :

```bash
scripts/tracer-rdp.sh 127.0.0.1 3390 essai 'essai-mot-de-passe' 15 --sans-nla
```

```
  16    T.125    erectDomainRequest
  19    T.125    attachUserConfirm
  22    T.125    channelJoinConfirm 1003
  72    RDP      RDP PDU Type: Update
  92    RDP      Virtual Channel PDU 1004
```

C'est le complément du magnétoscope : celui-ci rejoue ce qu'on a compris, celui-là
montre ce qui passe réellement sur le fil, en-têtes compris.

**Le fichier de clés déchiffre TOUTE la session**, y compris l'échange CredSSP
qui porte le mot de passe. Le script l'écrit dans un répertoire temporaire privé
et l'efface en sortant ; ne le conservez pas, ne le joignez à aucun rapport.

## Licence des contributions

Avash est distribué sous licence **AGPL-3.0-or-later**. En proposant une
contribution, vous acceptez qu'elle soit intégrée et distribuée sous cette même
licence.
