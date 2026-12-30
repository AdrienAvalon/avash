# Construire et distribuer Avash

Objectif : **un fichier par système**, qui s'installe ou se lance avec les
seules dépendances du tableau ci-dessous, et dont l'origine se vérifie. Les
binaires Windows et macOS ne portent pas encore de signature de l'éditeur
(Authenticode, notarisation Apple) ; les artefacts de mise à jour sont signés
pour la mise à jour intégrée.

| Système | Artefact | Déploiement | Dépendance à l'exécution |
|---|---|---|---|
| Linux | `Avash_<version>_amd64.AppImage` | copier le fichier, `chmod +x`, lancer | aucune (tout est empaqueté dedans) |
| Linux | `Avash_<version>_amd64.deb` | `apt install ./Avash_<version>_amd64.deb` | WebKitGTK 4.1 et GTK 3 du système (Debian 12, Ubuntu 22.04 et suivants) |
| Linux | `Avash-<version>-1.x86_64.rpm` | `dnf install` ou `zypper install ./Avash-<version>-1.x86_64.rpm` | idem (Fedora, openSUSE) |
| Windows | `Avash_<version>_x64-setup.exe` (NSIS) | lancer l'installeur | WebView2 (préinstallé Win10 récent / Win11) |
| Windows | `avash-<version>-windows-x64.zip` | décompresser et lancer, sans installation | WebView2 ; garder `avash-rdp.exe` et `avash-shell.exe` à côté d'`avash.exe` |
| macOS | `Avash_<version>_aarch64.dmg` | ouvrir l'image, glisser dans Applications | WebView natif de macOS (WKWebView, présent d'origine) |
| macOS | `Avash_<version>_aarch64.app.tar.gz` (archive de mise à jour) | consommée par le plugin updater, pas installée à la main | idem (Apple Silicon) |

> L'AppImage embarque WebKitGTK et ses dépendances : c'est le seul artefact
> qui ne demande aucune bibliothèque du système à l'exécution.
> Sous Windows, Tauri ne produit pas de binaire autonome : il s'appuie sur
> WebView2, présent par défaut sur les Windows actuels.

---

## 1. Prérequis

```
cargo install tauri-cli --version 2.11.4 --locked   # une fois (version exacte de la chaîne)
# Linux : rien d'autre (Tauri télécharge linuxdeploy et ses greffons au premier
#   build de l'AppImage, sans empreinte que ce dépôt contrôle : voir SECURITY.md)
# Windows : Rust (MSVC), Node.js, et WebView2 SDK géré par Tauri
```

## 2. Build

Un seul point d'entrée, qui **valide puis construit** :

```
./scripts/release.sh                 # build + SHA256SUMS
./scripts/release.sh --sign-gpg <KEYID>   # + signature GPG de SHA256SUMS (facultatif, local)
```

- `check.sh --strict` est exécuté d'abord : format, clippy strict (debug **et**
  release), tous les tests (les compteurs à jour sont dans `README.md`),
  `cargo audit` et `cargo deny` sur les trois arbres de dépendances, les gardes
  du dépôt, lint, typage, tests et audit du front. En `--strict`, un contrôle
  sauté faute d'outil (`cargo-audit`, `cargo-deny`, PyYAML, `gitleaks`) arrête
  la construction : on ne publie pas du code non validé.
- Le **sidecar RDP** (`avash-rdp`, projet séparé hors espace de travail) est construit
  et déposé dans `crates/avash-ui/binaries/avash-rdp-<triple>` ; Tauri l'embarque
  via `externalBin` **à côté de l'exe** dans l'AppImage (le RDP marche donc dans
  le binaire distribué).
- Le **shell incorporé** (`avash-shell`, projet séparé lui aussi) n'entre que
  dans les paquets Windows : il y est construit, déposé dans
  `crates/avash-ui/binaries/avash-shell-<triple>.exe` et embarqué par
  `crates/avash-ui/tauri.windows.conf.json`, dont la liste `externalBin`
  remplace celle de `tauri.conf.json`.
- `NO_STRIP=1` est passé au bundler : le `strip` embarqué par `linuxdeploy` ne
  gère pas la section `.relr.dyn` des bibliothèques système récentes et ferait
  échouer le build sinon.
- Les artefacts atterrissent dans `dist-release/` avec un fichier
  `SHA256SUMS` (et `SHA256SUMS.asc` si signé). Cette signature GPG est un
  chemin local et facultatif : la release publiée par le workflow ne porte
  pas de `.asc`, son authenticité repose sur l'attestation Sigstore.

### Compilation répétable

Sous Linux, deux compilations du même commit, au même emplacement et avec
les mêmes outils, donnent les mêmes binaires `avash-ui` et `avash-rdp`, octet
pour octet. La seule date inscrite (celle qu'OpenSSL grave dans le processus RDP)
vient de `SOURCE_DATE_EPOCH`, que `release.sh` et le workflow de publication
fixent à la date du commit. Le chemin de compilation reste inscrit dans le
processus RDP (dossiers de modules d'OpenSSL) : changer d'emplacement change
donc ce binaire, pas `avash-ui`. Pour le vérifier :

```
export SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
cargo clean && (cd rdp-sidecar && cargo clean) && ./scripts/release.sh
sha256sum target/release/avash-ui rdp-sidecar/target/release/avash-rdp
# recommencer les deux dernières lignes : les empreintes sont les mêmes
```

Les paquets (AppImage, deb, rpm, installeurs) ne sont pas encore vérifiés de
la même façon.

Le build Windows doit être lancé **sur une machine Windows** (ou un runner CI
Windows). La cross-compilation Linux→Windows avec Tauri est fragile et
déconseillée.

## 3. Vérifier l'intégrité

Sur n'importe quelle machine, avant d'exécuter quoi que ce soit :

```
sha256sum --ignore-missing -c SHA256SUMS   # les fichiers présents correspondent-ils ?
gpg --verify SHA256SUMS.asc SHA256SUMS   # authenticité (construction locale signée GPG)
```

Pour vérifier un binaire sans faire confiance au réseau qui l'a apporté :
copier l'artefact et `SHA256SUMS`, recalculer l'empreinte et la comparer ; le
lot d'attestation joint à la release (`--bundle`, section 6) se vérifie aussi
sans connexion.

## 4. Signature de code Windows (anti-SmartScreen / antivirus)

C'est **le** point qui réduit les alertes. Il exige un **certificat de
signature de code** (Authenticode) au nom de l'éditeur :

- **OV** (Organisation Validée) : réduit les alertes ; la réputation
  SmartScreen se construit avec le nombre de téléchargements.
- **EV** (Extended Validation, sur token matériel) : plus cher, mais donne une
  **réputation SmartScreen immédiate**.

Une fois le certificat obtenu, deux voies :

**a) Via Tauri** : importer le certificat dans le magasin Windows, puis renseigner
son empreinte dans `tauri.conf.json` :
```json
"bundle": { "windows": { "certificateThumbprint": "<EMPREINTE_SHA1_DU_CERT>" } }
```
`cargo tauri build` signe alors automatiquement l'exe et l'installeur.

**b) À la main**, après le build, avec le SDK Windows :
```
signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 \
  /a Avash_<version>_x64-setup.exe
signtool verify /pa Avash_<version>_x64-setup.exe
```

`timestampUrl` et `digestAlgorithm: sha256` sont déjà configurés : la signature
reste valide après expiration du certificat (horodatage).

> Un certificat **auto-signé ne sert à rien** ici : il n'est pas de
> confiance, l'alerte Windows persiste. Seul un certificat d'une autorité
> reconnue lève l'avertissement.

## 5. Faux positifs antivirus

Un binaire non signé peut déclencher des heuristiques antivirus ; la
signature (section 4) réduit ce risque, et Avash n'utilise ni compression
d'exécutable ni obfuscation. Un faux positif se signale à l'éditeur de
l'antivirus avec l'empreinte SHA-256 de l'artefact.

Chaque paquet publié est soumis à VirusTotal par le job `antivirus` de
`release.yml`, et le verdict entre tel quel dans le rapport de vérification
de la release. Le job lit le secret de dépôt `VIRUSTOTAL_API_KEY` (une clé de
l'interface publique suffit) ; sans lui, le rapport dit « non soumis ».

## 6. Ce que le dépôt fournit déjà

- `tauri.conf.json` : cibles AppImage, deb, rpm et NSIS, métadonnées,
  horodatage de signature, emplacement du certificat (à renseigner). Les
  dépendances du `.deb` (`libwebkit2gtk-4.1-0`, `libgtk-3-0`) et du `.rpm`
  (les mêmes, par nom de bibliothèque) sont posées par tauri-cli ; le
  processus RDP `avash-rdp` est installé dans `/usr/bin` à côté de l'exe.
- `.syft.yaml` : la nomenclature logicielle (SBOM, SPDX 2.3) jointe à chaque
  release, calculée sur les fichiers de verrouillage de ce qui est livré et
  attestée à son tour, liée aux binaires. Vérification :
  `gh attestation verify --predicate-type https://spdx.dev/Document/v2.3 <fichier> --repo AdrienAvalon/avash --signer-workflow AdrienAvalon/avash/.github/workflows/release.yml --source-ref refs/tags/vX.Y.Z --deny-self-hosted-runners`.
- `scripts/release.sh` : build validé + `SHA256SUMS` + signature GPG de
  `SHA256SUMS`, facultative.
- `check.sh` : la porte qualité exécutée avant chaque release.
- `LICENSE` (**AGPL-3.0-or-later**), icônes multi-résolutions
  (`crates/avash-ui/icons/`).
- `.github/workflows/release.yml` : sur un tag de version finale `vX.Y.Z`
  (une pré-version `v1.2.0-rc.1` ne déclenche rien : sa release deviendrait
  « latest » et serait proposée à toutes les installations), construit Linux (sur
  ubuntu-22.04, la base la plus ancienne annoncée ; `scripts/verifier-glibc.sh`
  refuse toute référence au-delà de GLIBC_2.35), Windows et macOS, produit le manifeste `latest.json` signé, les empreintes
  `SHA256SUMS`, le SBOM et une **attestation de provenance Sigstore**, dont le
  lot est aussi joint à la release (`avash-vX.Y.Z.intoto.jsonl`, vérifiable
  hors ligne par `gh attestation verify --bundle`), puis publie la release.
  Avant cela, le job `verification` ouvre chaque paquet et contrôle ses
  binaires, rejoue les audits de dépendances et refuse toute alerte d'analyse
  de code ouverte ; la release reçoit le **rapport de vérification**
  (`avash-vX.Y.Z-verification.md` et `.json`) et les avis acceptés au format
  OpenVEX (`avash-vX.Y.Z.openvex.json`), attestés eux aussi
  (SECURITY.md, « Chaîne d'approvisionnement »). Chaque job qui produit un
  fichier en transmet l'empreinte par sa sortie de job ; `signer` et
  `publier` refusent tout fichier reçu qui n'y correspond pas. La release est
  créée en préversion par `gh release create` ; la rendre publique est l'affaire
  du workflow « Promouvoir » (« Publier une version », étape 6).

À fournir par l'éditeur : le **certificat Authenticode** (Windows) et, pour
signer `SHA256SUMS` lors d'une construction locale, une **clé GPG**
(facultative).

> L'attestation Sigstore n'est **pas** de l'Authenticode : elle prouve d'où
> vient le binaire, elle ne lève pas l'avertissement de Windows.

## 7. Mise à jour intégrée

Avash embarque le plugin updater (Tauri). La vérification se fait à la
demande : un clic sur la pastille de version, ou « Vérifier les mises à jour »
dans les Réglages, lit un manifeste distant et propose d'installer. Rien ne
part en arrière-plan ; seule une mise à jour reportée au prochain lancement
(Windows, sessions ouvertes) relance la vérification au démarrage suivant,
pour s'installer.

**En place** : sur demande, une version installée détecte la suivante, la
télécharge, l'installe après accord et redémarre :
- Plugins `updater` + `process`, permissions, UI de vérification.
- Clé publique de signature dans `tauri.conf.json` (`plugins.updater.pubkey`).
- Endpoint : `https://github.com/AdrienAvalon/avash/releases/latest/download/latest.json`.
- `bundle.createUpdaterArtifacts: true` dans `tauri.conf.json`, mais **coupé à la
  construction** (`--config '{"bundle":{"createUpdaterArtifacts":false}}'`) :
  la clé n'entre pas dans l'environnement du build (voir plus bas). Les
  artefacts de mise à jour sont signés ensuite, un par un, par
  `cargo tauri signer sign`. Sans signature, pas de mise à jour : le job
  `publier` refuse un manifeste sans signature.

**Clé de signature des updates** (minisign) :
- Privée : **hors dépôt**, protégée par une phrase de passe ; elle n'existe
  dans la chaîne que comme secret de l'environnement GitHub `release`
  (`TAURI_SIGNING_PRIVATE_KEY` et `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`), lu par
  le seul job `signer`. C'est elle qui signe chaque artefact de mise à jour.
- Publique (dans la config) : `dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEY5M0RGQ0EyRUE1RjFFMzkKUldRNUhsL3Fvdnc5K2RCTHVLZklWLzYrazR5VDNoL1Q1UVBUWEVlMW9lTWVtMTBSWWVJemZ6VEEK`
- Pour en régénérer une : `cargo tauri signer generate -w <chemin>`, puis
  remplacer `pubkey` dans `tauri.conf.json`.

**Publier une mise à jour, la voie normale :**

1. Porter le numéro de version dans les cinq endroits qui le déclarent :
   `Cargo.toml` (espace de travail, dont les deux crates membres héritent par
   `version.workspace = true`), `rdp-sidecar/Cargo.toml` et `shell/Cargo.toml`
   (hors espace de travail),
   `tauri.conf.json` et `web/package.json` (avec les deux champs `version` de
   tête de `web/package-lock.json`, que `npm install` remet d'accord). Le
   `VERSION` du workflow Release se
   dérive tout seul du tag (`${GITHUB_REF_NAME#v}`) : rien à y toucher.
   Ajouter aussi l'entrée `<release version="X.Y.Z" date="AAAA-MM-JJ">` en tête
   du bloc `<releases>` de `packaging/dev.avash.app.metainfo.xml` : l'AUR et
   Flathub embarquent ce fichier depuis l'archive du tag, et sans elle la
   logithèque (GNOME Logiciels, KDE Discover) annonce la version précédente
   comme la plus récente ; `appstreamcli validate` ne signale pas cet oubli.
   Un badge de version dans les README, s'il y en a un, est statique et
   prend la version ici (garde `scripts/tests/readme-badges-statiques.sh`).
   Jusqu'à cette étape, le numéro de ces fichiers est celui
   de l'espace de travail : il ne désigne une version publiée qu'une fois le
   tag posé.
   Enfin, régénérer puis **commiter** les deux `Cargo.lock` : sinon les builds
   `--frozen` du PKGBUILD (AUR) et du manifeste Flathub échouent sur « the lock
   file needs to be updated but --frozen was passed » (la CI, dont
   chaque commande cargo porte `--locked`, rougit alors, comme `check.sh`). Deux verrous
   distincts, le sidecar étant hors espace de travail :
   `cargo update -w -p avash -p avash-ui` (verrou de l'espace de travail) et
   `cargo update --manifest-path rdp-sidecar/Cargo.toml -p avash-rdp` (celui du
   sidecar). Le shell incorporé a le sien, que la CI lit en `--locked` :
   `cargo update --manifest-path shell/Cargo.toml -p avash-shell`. Les cibles
   de fuzzing ont aussi les leurs, qui dépendent de ces
   paquets : `cargo update --manifest-path fuzz/Cargo.toml -p avash` et
   `cargo update --manifest-path fuzz/rdp/Cargo.toml -p avash-rdp`. Le job
   « Sécurité avant publication » contrôle le verrou avant de fuzzer : un verrou en retard
   arrête la publication.
   Puis régénérer et commiter `THIRD_PARTY_LICENSES` par
   `scripts/avis-licences.py` (hors ligne, après `npm ci` dans `web/`) : ce
   fichier, installé avec chaque binaire et chaque paquet, porte les avis de
   licence de toutes les dépendances livrées, Rust et npm ; `check.sh` refuse
   un fichier en retard sur les verrous.
   Tant que les références de régression visuelle (`e2e/visuel/reference`)
   ne viennent pas de l'exécuteur, les recaler sur l'artefact « visuel »
   d'une exécution du job E2E (déclenchement manuel du workflow CI, qui pose
   `VISUEL_INIT`) : celles du dépôt sont produites localement, et les polices
   d'une autre machine ne rendent pas comme celles de l'exécuteur.
2. Renseigner le `CHANGELOG.md` : la section `[Non publié]` devient
   `[X.Y.Z] - AAAA-MM-JJ`, une section `[Non publié]` vide la précède, et les
   liens de bas de page suivent (`[Non publié]` compare `vX.Y.Z...HEAD`,
   `[X.Y.Z]` pointe sur `releases/tag/vX.Y.Z`). Les notes de version tiennent
   une ligne par changement, du point de vue de l'utilisateur : ce qui change
   pour lui, sans référence interne ni récit.
3. `NO_STRIP=1 ./scripts/release.sh` : valide, construit, et **régénère la
   distribution locale**, celle que l'on essaie avant de publier.
4. Poser le tag sur un commit de `main` et le pousser :
   `git tag -a vX.Y.Z -m "…" && git push <remote> vX.Y.Z`.
   Le workflow fait le reste : le job `securite` rejoue les gardes de la
   chaîne et refuse un tag dont le commit n'est pas dans `main` ou dont les
   emplacements de version, ou le métainfo, ne disent pas `X.Y.Z`
   (`scripts/verifier-tag.sh`) ; les trois plateformes (Linux, Windows, macOS)
   sont construites **sans aucun secret**, le job `signer` (environnement
   GitHub `release`) vérifie les empreintes reçues puis signe les trois
   artefacts de mise à jour (AppImage, setup NSIS, archive macOS) sans rien
   compiler, et `publier` écrit le manifeste, les empreintes, l'attestation et
   la release. Les paquets `.deb` et `.rpm` ne sont pas signés pour la mise à
   jour intégrée : aucun dépôt ne les sert encore, la nouvelle version se
   télécharge et s'installe à la main.
   L'environnement `release` est protégé : `signer` et `publier` attendent
   chacun son approbation.
   La version sort en **préversion**, sans devenir « latest » : ni la mise à
   jour intégrée, ni le site, ni `releases/latest` ne la proposent.
5. L'essayer au moins cinq jours, une semaine de préférence, à partir des
   fichiers de sa page. Un défaut grave se corrige par une version suivante,
   essayée à son tour ; l'étiquette ne bouge pas.
6. La rendre publique : workflow « Promouvoir », lancé **depuis l'étiquette**
   (`gh workflow run promouvoir.yml --ref vX.Y.Z`), sous l'approbation de
   l'environnement `release`. Il refuse un essai trop court, une version
   remplacée par une suivante de la même série, un fichier étranger ou
   manquant ; il revérifie l'empreinte de chaque fichier que `SHA256SUMS` nomme,
   la provenance de `SHA256SUMS` et des paquets, et l'accord des signatures avec
   `latest.json` ; puis il fait de ces mêmes fichiers la dernière version, sans
   rien reconstruire. Une version ancienne ne passe pas devant la dernière.
   AUR, Flathub, Homebrew et winget suivent la promotion, jamais l'essai.

**Correctif de sécurité urgent.** Urgent : la faille est exploitée ou décrite
publiquement, ou s'exploite à distance sans geste de l'utilisateur. Lui seul se
promeut sans attendre, et le dit : `-f urgence=true`. Si une autre version est à
l'essai, étiqueter `main` la servirait à tous avec le correctif. Partir donc de
la dernière version publique :

1. `git switch -c urgence/X.Y.Z v<dernière version publique>`, le correctif et
   la montée de version, rien d'autre ;
2. fusionner cette branche dans `main` par un **commit de fusion** (ni
   rebasage, ni écrasement : le commit étiqueté doit faire partie de `main`) ;
3. étiqueter le commit **de la branche**, pas celui de la fusion ;
4. annuler une promotion en attente d'approbation, puis promouvoir avec
   `-f urgence=true`. La version à l'essai repart, corrigée, en version suivante.

Réglages requis du dépôt : la protection de `main` (ni poussée forcée ni
suppression, contrôles de la chaîne requis avant toute avance, conformité SSH
comprise), les versions immuables (« Release immutability » : un fichier fautif ne
se remplace pas, il se corrige par une version suivante), le signalement de
contenu (« Reported content », que CODE_OF_CONDUCT.md annonce) et les
étiquettes `défaut` et `proposition` que posent les modèles d'issue (GitHub
ignore sans rien dire une étiquette absente).

Le workflow **échoue volontairement** si aucune signature n'est trouvée : un
manifeste sans signature ferait échouer la mise à jour sans rien dire, ce qui
est pire qu'une publication qui s'arrête.

**En local, hors workflow** (rarement utile) : construire sans la clé, puis
signer chaque artefact de mise à jour à part, comme le fait `scripts/release.sh` :
```
cd crates/avash-ui && NO_STRIP=1 cargo tauri build \
  --config '{"bundle":{"createUpdaterArtifacts":false}}' -- --locked
cargo tauri signer sign -f <chemin-de-la-clé> <artefact>
```
`scripts/release.sh` signe de même la clé désignée par `AVASH_UPDATER_KEY`.
La phrase de passe de la clé est lue dans `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`
si elle est posée, sinon demandée au terminal. Pourquoi deux temps :
`cargo tauri build` exécute `beforeBuildCommand`
(vite et ses greffons), tous les `build.rs` et les macros procédurales, qui
liraient la clé d'un simple `std::env::var` si elle était dans l'environnement.

## 8. Canaux de distribution

### winget (Windows)

Le paquet `AdrienAvalon.Avash` est destiné au dépôt communautaire
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) ; une fois
accepté, les utilisateurs l'installeront par `winget install AdrienAvalon.Avash`.
Chaque version publiée s'y soumettra par une PR contenant quatre manifestes (version,
installeur, locales en-US et fr-FR), générés depuis la release GitHub :

```bash
scripts/winget-manifeste.sh X.Y.Z     # écrit packaging/winget/AdrienAvalon.Avash/X.Y.Z/
```

Ces manifestes ne sont pas suivis par le dépôt : le script les régénère à la
demande, après vérification de l'attestation de provenance de l'installeur.
Puis, sans cloner le dépôt (plusieurs centaines de mégaoctets), depuis un fork
de `microsoft/winget-pkgs` : une branche `AdrienAvalon.Avash-<version>` créée
sur le `master` amont par l'API, les quatre fichiers déposés dans
`manifests/a/AdrienAvalon/Avash/<version>/`, et une PR titrée
`Update: AdrienAvalon.Avash to <version>` (`New package:` pour la première).
Le robot du dépôt valide le manifeste et installe réellement le paquet ; la
personne qui soumet doit avoir signé une fois le CLA de Microsoft (le robot le
demande dans la PR).

Trois règles de la validation winget. `ReleaseNotesUrl` est refusé dans le
manifeste **installer** ; il n'a sa place que dans les manifestes de langue.
`DisplayVersion` ne s'écrit pas quand il répète `PackageVersion`, ce qui est
le cas d'Avash. Et une seule PR « New package » est ouverte à la fois : une
nouvelle version publiée avant son acceptation remplace, sur la même branche,
le dossier de version qu'elle porte.

Une fois le paquet accepté, les versions suivantes se soumettent par une PR
`Update: AdrienAvalon.Avash to <version>`, même contenu, même chemin.
Automatiser depuis le workflow Release est possible avec l'action
`vedantmgoyal9/winget-releaser` sur un exécuteur Windows ; elle exige un jeton
personnel (`public_repo`) capable de pousser sur le fork, à déposer en secret
`WINGET_TOKEN`.

### AUR (Arch Linux, Manjaro…)

Le paquet `avash` se construit depuis les sources de la version publiée :
`packaging/aur/avash/PKGBUILD` (front Vite, processus RDP, application Tauri,
outil en ligne de commande, icônes, `.desktop`, métadonnées AppStream).
Éprouvé par `makepkg` avant chaque publication. À chaque version :

```bash
cd packaging/aur/avash
sed -i "s/^pkgver=.*/pkgver=X.Y.Z/; s/^pkgrel=.*/pkgrel=1/" PKGBUILD
updpkgsums                          # remplace l'empreinte de l'archive (pacman-contrib)
BUILDDIR=<dossier hors du dépôt> PKGDEST=<même dossier> makepkg -f --noconfirm
makepkg --printsrcinfo > .SRCINFO   # obligatoire, l'AUR le lit à la place du PKGBUILD
```

`BUILDDIR` est hors du dépôt : sinon cargo voit l'archive extraite sous
`packaging/aur/avash/src/` comme un membre égaré de l'espace de travail
(« current package believes it's in a workspace when it's not ») et
`prepare()` échoue. Il demande aussi plusieurs Gio libres : un `/tmp` monté
en mémoire (tmpfs) peut ne pas suffire à une construction Tauri complète.

Publication : un compte sur https://aur.archlinux.org avec une clé SSH, puis
le dépôt `ssh://aur@aur.archlinux.org/avash.git` où l'on pousse `PKGBUILD` et
`.SRCINFO` sur `master`. Les utilisateurs installent par un assistant AUR
(`avash` est le nom du paquet). La première poussée crée le paquet.

Entre deux versions, ces fichiers (`PKGBUILD` et `.SRCINFO`, cask Homebrew,
manifeste Flathub) décrivent la dernière version publiée, avec ses vraies
empreintes : la montée de version ne les touche pas, et les commandes de
cette section les portent à la nouvelle version une fois celle-ci publiée.

### Homebrew (macOS)

Un cask `packaging/homebrew/avash.rb` (image disque, empreinte, `livecheck`
sur les releases GitHub). Il se soumet en PR au dépôt `Homebrew/homebrew-cask`
(`brew bump-cask-pr` depuis un Mac, ou à la main), après avoir posé la
version et l'empreinte du `.dmg` relevée dans `SHA256SUMS`. Ce canal est
**à venir** : Homebrew écarte les casks dont l'application échoue aux
contrôles de Gatekeeper, et sa soumission attend donc la notarisation. D'ici
là, le cask porte un `caveats` qui explique l'ouverture d'une application non
notarisée (Réglages Système › Confidentialité et sécurité › « Ouvrir quand
même », macOS 15 et suivants).

### Flathub (Linux)

Flathub exige une construction depuis les sources dans son bac à sable, pas
un emballage de l'AppImage. Tout est dans `packaging/flathub/` : le manifeste
`io.github.AdrienAvalon.avash.yml` (runtime GNOME 49, à vérifier avant la
soumission : Flathub refuse un runtime en fin de vie ; extensions Rust stable
et Node 22, construction hors ligne), le `.desktop`, et les sources figées
`cargo-sources.json`, `cargo-sources-rdp.json` et `node-sources.json`, à
régénérer à chaque version par `scripts/flathub-sources.sh` (générateurs de
flatpak-builder-tools). L'identifiant Flathub suit le dépôt GitHub, ce qui le
rend vérifiable sans domaine ; celui de Tauri reste `dev.avash.app`, mais
il ne sort pas de la webview et des métadonnées AppStream. La fenêtre, elle,
n'en porte rien : sans `enableGTKAppId` dans `tauri.conf.json`, tauri passe
`app_id: None` à tao et le WM_CLASS vaut le nom du binaire, d'où
`StartupWMClass=avash-ui` dans le `.desktop` des deux canaux (garde
`scripts/tests/flathub-startupwmclass-classe-reelle.sh`). À chaque version :

```bash
scripts/flathub-sources.sh                          # régénère les trois JSON
sed -i "s/tag: v.*/tag: vX.Y.Z/; s/commit: .*/commit: \"$(git rev-parse vX.Y.Z^{commit})\"/" \
  packaging/flathub/io.github.AdrienAvalon.avash.yml
flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest \
  packaging/flathub/io.github.AdrienAvalon.avash.yml
flatpak-builder --user --install --force-clean build-flatpak \
  packaging/flathub/io.github.AdrienAvalon.avash.yml   # une vingtaine de minutes
flatpak run io.github.AdrienAvalon.avash
```

Le linter signale cinq droits qui demandent une exception, à justifier dans
la PR de soumission (dépôt `flathub/flathub`, branche `new-pr`, le manifeste
et les JSON à la racine) : `--socket=ssh-auth` (l'agent SSH de la machine, avec ses
clés, et prêté le temps d'une copie directe), `--filesystem=home`
(`~/.ssh/config`, clés, `known_hosts`, transferts SFTP et fichiers RDP dans
les deux sens), `--own-name=dev.avash.app` (Tauri n'enregistre pas cet
identifiant sur D-Bus ; droit gardé tant que l'ouverture de la fenêtre sans
lui n'est pas vérifiée en bac à sable), `--socket=pulseaudio` (le son du bureau distant, joué
par la webview via WebKitGTK/GStreamer, couvre aussi PipeWire) et
`--device=all` (les consoles série sur `/dev/ttyUSB*` et `/dev/ttyACM*` :
aucune option `--device=` plus étroite ne cible les tty, permission large que
le robot Flathub signale, à décrire avec soin). Les mises à jour suivantes se
font par PR sur le dépôt `flathub/io.github.AdrienAvalon.avash` que Flathub
crée à l'acceptation.

**La soumission suit le modèle de PR de Flathub** : une liste à cocher que
son robot exige complète (une PR ouverte sans elle est fermée aussitôt) et
une vidéo de l'application en Flatpak sous Linux. La branche se prépare sur un
fork de `flathub/flathub` (branche `io.github.AdrienAvalon.avash`, quatre
fichiers) : ouvrir la PR contre `new-pr`, coller le modèle, cocher chaque
point, joindre la vidéo, demander les cinq exceptions énumérées plus haut,
sans oublier les deux plus larges (`--socket=pulseaudio` et `--device=all`).
