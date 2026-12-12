#!/usr/bin/env bash
# Validation complète d'Avash : cœur, interface, front.
# Usage : ./check.sh [--quick]
#   --quick  saute le build release (plus rapide en boucle de dev)
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CORE="$ROOT/crates/avash"
UI="$ROOT/crates/avash-ui"
WEB="$ROOT/web"
SIDECAR="$ROOT/rdp-sidecar"
SERVEUR_RDP="$ROOT/test-rdp-server"
SERVEUR_VNC="$ROOT/test-vnc-server"
QUICK=${1:-}
FAILED=()

step() { printf '\n\033[1;36m▸ %s\033[0m\n' "$1"; }
ok()   { printf '  \033[32m✓\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; }
bad()  { printf '  \033[31m✗\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; FAILED+=("$1"); }

# Durée d'une étape, affichée quand elle dépasse la seconde : dit où va le temps
# de la porte.
duree() { # <secondes> -> " (Ns)" ou rien
  [ "$1" -ge 2 ] && printf ' (%ds)' "$1"
}

run() { # run <libellé> <répertoire> <commande...>
  local label="$1" dir="$2"; shift 2
  if [ ! -d "$dir" ]; then bad "$label (répertoire absent : $dir)"; return; fi
  local debut=$SECONDS
  if (cd "$dir" && "$@" >/tmp/avash-check.$$ 2>&1); then
    ok "$label" "$(duree $((SECONDS - debut)))"
  else
    bad "$label" "$(duree $((SECONDS - debut)))"
    tail -25 /tmp/avash-check.$$ | sed 's/^/      /'
  fi
  rm -f /tmp/avash-check.$$
}

# Prérequis à la compilation d'avash-ui : son build.rs (tauri_build) exige deux
# artefacts non versionnés, web/dist (frontendDist) et
# binaries/avash-rdp-<triplet> (externalBin, le sidecar). Ils se fabriquent
# donc avant la section Rust, comme dans ci.yml, sans quoi un clone neuf échoue
# dès `cargo check --workspace`.
step "Prerequis (front dist + sidecar)"
run "front (dist)"       "$WEB" npx vite build
run "processus RDP"      "$SIDECAR" cargo build --locked --release
cible="$ROOT/crates/avash-ui/binaries/avash-rdp-$(rustc -vV | sed -n 's/^host: //p')"
mkdir -p "$(dirname "$cible")"
# Sans `|| true` : un echec de copie du sidecar doit rougir ici, sinon la section
# Rust echoue plus loin avec un message opaque de tauri_build.
run "depot du sidecar"   "$SIDECAR" cp "target/release/avash-rdp" "$cible"

# Le workspace valide les deux crates Rust d'un seul appel : dépendances
# communes compilées une fois, target partagé. Toute commande cargo porte
# --locked : un manifeste modifié sans son Cargo.lock rougit ici, au lieu d'un
# verrou réécrit en silence que les builds --frozen (AUR, Flathub) et le SBOM
# de la release contrediraient.
step "Rust (workspace : avash + avash-ui)"
run "compilation"        "$ROOT" cargo check --locked --workspace --all-targets
# Les tests ne touchent pas le trousseau du système : ceux qui écrivent exprès
# dans le Secret Service ouvriraient une demande de déverrouillage et
# bloqueraient le commit. Un bus de session introuvable les fait passer par
# leur branche « pas de trousseau », celle de la CI. Pour les jouer contre le
# vrai trousseau : AVASH_TESTS_TROUSSEAU_REEL=1.
if [ "${AVASH_TESTS_TROUSSEAU_REEL:-}" != 1 ] && [ "$(uname -s)" = Linux ]; then
  export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent-avash-tests
fi
run "tests"              "$ROOT" cargo test --locked --workspace --all-targets
run "format"             "$ROOT" cargo fmt --all --check
run "clippy"             "$ROOT" cargo clippy --locked --workspace --all-targets -- -D warnings
# Clippy ne compile qu'en debug : un bloc sous `cfg(debug_assertions)` peut
# laisser une variable inutilisée en release. Ce passage coûte peu, le cache
# étant chaud.
run "clippy (release)"   "$ROOT" cargo clippy --locked --workspace --release -- -D warnings

# Le sidecar RDP est hors du workspace (conflit de versions pré-publication
# entre IronRDP et russh) : `--workspace` ne voit pas ses tests, dont ceux du
# TOFU de certificat. Ils se jouent donc ici, à part.
step "Processus RDP (hors workspace)"
run "compilation"        "$SIDECAR" cargo check --locked --all-targets
run "tests"              "$SIDECAR" cargo test --locked
# Les correctifs portés (cf. rdp-sidecar/vendor/README.md) ont leurs propres
# tests. Le script compte ceux qui s'exécutent : les manifestes vendorisés
# portent « test = false », et un `cargo test` réussirait sans rien lancer.
run "correctifs portés"  "$SIDECAR" ./verifier-portes.sh
# L'épinglage d'un bureau ne vaut que si la poignée de main TLS prouve la
# possession de la clé : un seul montage TLS, qui vérifie la signature.
run "TLS des bureaux : signature vérifiée" "$ROOT" ./scripts/tests/rdp-tls-signature-verifiee.sh
run "format"             "$SIDECAR" cargo fmt --check
run "clippy"             "$SIDECAR" cargo clippy --locked --all-targets -- -D warnings

# Les serveurs de test sont eux aussi hors de l'espace de travail : leurs
# tests (côté serveur RDPDR, automate du scénario) se jouent ici.
step "Serveurs de test (hors workspace)"
run "tests serveur RDP"  "$SERVEUR_RDP" cargo test --locked
# Le paquet ironrdp-server porté hérite de `test = false` de l'amont : ses
# tests se jouent depuis son répertoire, hors espace de travail.
run "tests ironrdp-server porté" "$SERVEUR_RDP/vendor/ironrdp-server" env CARGO_TARGET_DIR="$SERVEUR_RDP/target/portes" cargo test --locked
run "format serveur RDP" "$SERVEUR_RDP" cargo fmt --check
run "clippy serveur RDP" "$SERVEUR_RDP" cargo clippy --locked --all-targets -- -D warnings
run "tests serveur VNC"  "$SERVEUR_VNC" cargo test --locked
run "format serveur VNC" "$SERVEUR_VNC" cargo fmt --check
run "clippy serveur VNC" "$SERVEUR_VNC" cargo clippy --locked --all-targets -- -D warnings
# Vulnerabilites connues des dependances. cargo-audit s'installe avec
#   cargo install cargo-audit --version 0.22.2 --locked
if cargo audit --version >/dev/null 2>&1; then
  # On échoue sur les vulnérabilités, pas sur les avertissements
  # « unmaintained » : ils viennent tous de la pile GTK que Tauri embarque,
  # hors de notre contrôle. Les avis acceptés sont dans .cargo/audit.toml, seul
  # fichier que cargo-audit lit.
  run "audit securite"     "$ROOT" cargo audit --deny unsound
  # Le sidecar RDP est hors du workspace mais il est compilé et livré : son
  # Cargo.lock s'audite aussi. Lancé depuis son dossier, il lit sa propre liste
  # (rdp-sidecar/.cargo/audit.toml) ; lancé d'ici avec --file, il passerait sous
  # celle de l'espace de travail.
  run "audit sidecar RDP"  "$SIDECAR" cargo audit --deny unsound
  # Les verrous qui ne partent dans aucun binaire (serveurs de test, fuzzing,
  # verrous autonomes des paquets portés) s'auditent aussi : le Scorecard les lit.
  run "audit verrous de test" "$ROOT" ./scripts/audit-verrous-de-test.sh
else
  printf '  \033[33m~\033[0m %s\n' "audit securite (cargo-audit absent)"
fi

# cargo-audit ne voit que les vulnérabilités déclarées. cargo-deny ferme trois
# autres portes : une licence inattendue arrivant par une dépendance
# transitive, une dépendance en joker qui rend la construction imprévisible,
# et une source hors du registre officiel.
#   cargo install cargo-deny --version 0.20.2 --locked
if cargo deny --version >/dev/null 2>&1; then
  run "licences et sources"  "$ROOT"    cargo deny --locked check advisories licenses bans sources
  run "licences (RDP)"       "$SIDECAR" cargo deny --locked check advisories licenses bans sources
else
  printf '  \033[33m~\033[0m %s\n' "licences et sources (cargo-deny absent)"
fi

# Conformité RDP contre des serveurs xrdp en conteneur. Hors du passage par
# défaut : démarrer les conteneurs coûte une minute et exige podman ou docker.
# C'est le seul contrôle qui voit l'image cisaillée, le clavier mal transposé
# ou une connexion suspendue, qu'aucun test en mémoire ne voit.
#   ./scripts/conformite-rdp.sh up tous && CONFORMITE_RDP=1 ./check.sh
if [ -n "${CONFORMITE_RDP:-}" ]; then
  step "Conformité RDP (serveurs xrdp en conteneur)"
  run "conformite"         "$ROOT" ./scripts/conformite.sh "${CONFORMITE_SERVEURS:-xfce}"
fi

step "Front (avash-web)"
run "garde"              "$ROOT" ./scripts/guard.sh
# La garde front proscrit les dialogues natifs sous toutes leurs formes, y
# compris préfixées (window.confirm(, globalThis.prompt(, self.alert().
run "garde : dialogues natifs préfixés proscrits" "$ROOT" ./scripts/tests/guard-dialogues-natifs-globaux.sh
# Proscrit les marqueurs qui désarment un contrôle (test négatif ignoré, fuzz
# qui s'arrête à la première cible, publication qui n'attend pas la sécurité).
run "garde : marqueurs Rust proscrits" "$ROOT" ./scripts/tests/guard-marqueurs-rust.sh
# clippy ne signale pas un lint absent : `unwrap_used` et `expect_used` doivent
# être déclarés.
run "lints unwrap et expect déclarés" "$ROOT" ./scripts/tests/lint-panique-declare.sh
# Toute commande Tauri exposée à la webview doit être appelée par le front :
# une commande inutilisée élargit la surface d'attaque.
run "IPC : commandes exposées toutes appelées" "$ROOT" ./scripts/tests/ipc-commandes-appelees-par-le-front.sh
# Les compteurs de tests de chaque emplacement disent ce que docs/qualite.md
# compte.
run "docs : compteurs de tests partout" "$ROOT" ./scripts/tests/compteurs-tests-partout.sh
# Les images des README ne dépendent pas d'un service qui interroge une API à
# l'affichage : un tel badge peut casser sans que le dépôt change.
run "docs : badges statiques des README" "$ROOT" ./scripts/tests/readme-badges-statiques.sh
run "fuzz : toutes les cibles jouées" "$ROOT" ./scripts/tests/fuzz-continue-toutes-cibles.sh
# Les verrous de fuzz/ et fuzz/rdp/ suivent les dépendances : sinon seule la
# publication (--locked) le verrait.
run "fuzz : verrous à jour" "$ROOT" ./scripts/tests/verrous-fuzz-a-jour.sh
# THIRD_PARTY_LICENSES, embarqué dans les binaires, suit les dépendances
# livrées : sinon un binaire partirait sans les avis que leurs licences exigent.
run "licences : avis des dépendances à jour" "$ROOT" ./scripts/tests/avis-licences-a-jour.sh
run "release : publier attend la sécurité" "$ROOT" ./scripts/tests/release-publier-attend-securite.sh
run "CI : main jamais annulée, groupes Dependabot" "$ROOT" ./scripts/tests/ci-main-et-groupes-dependabot.sh
# Un profil abîmé par l'arrêt de l'application ne doit pas faire refuser
# toute la fusion de la couverture.
run "couverture : profils abîmés écartés" "$ROOT" ./scripts/tests/ecarter-profils-abimes.sh
# Le texte d'une invite du serveur n'atteint ni les marqueurs internes (qui
# pilotent l'oubli d'une clé d'hôte) ni le terminal brut (séquences ANSI).
# Les deux barrières se vérifient de bout en bout.
run "texte distant neutralisé" "$ROOT" ./scripts/tests/texte-distant-neutralise.sh
run "allowlist gitleaks étroite" "$ROOT" ./scripts/tests/gitleaks-allowlist-etroite.sh
run "deny.toml sans avis fantôme" "$ROOT" ./scripts/tests/deny-ignore-sans-avis-fantome.sh
# Le résumé AppStream, le corps de la description et les mots-clés citent les
# mêmes protocoles, d'accord avec la fiche winget.
run "AppStream : la description couvre les protocoles annoncés" "$ROOT" ./scripts/tests/appstream-description-couvre-les-protocoles.sh
# RELEASE.md et docs/feuille-de-route.md annoncent le même nombre de droits
# Flathub à justifier que le manifeste n'en déclare : un droit oublié dans la
# PR de soumission la fait bloquer. Assertion textuelle, jouée sans PyYAML
# (relecture des finish-args à la main), donc hors du bloc ci-dessous.
run "flathub : le compte des exceptions concorde" "$ROOT" ./scripts/tests/flathub-exceptions-nombre-coherent.sh
# La feuille de route cite le tag que pointe réellement le manifeste Flathub.
# Assertion textuelle elle aussi, donc hors du bloc PyYAML ci-dessous.
run "flathub : tag cité par la feuille de route" "$ROOT" ./scripts/tests/flathub-tag-feuille-de-route.sh
# Le manifeste de mise à jour (latest.json du workflow Release) doit proposer les
# cibles deb/rpm : sans elles, une installation par paquet se rabat sur l'AppImage
# et échoue à l'installer. Contrôle conditionné à PyYAML (pas une dépendance du dépôt).
if python3 -c "import yaml" >/dev/null 2>&1; then
  run "manifeste maj (deb/rpm)" "$ROOT" ./scripts/tests/manifeste-maj.sh
  # L'étape « Couverture du front » de qualite.yml ne doit pas masquer l'échec
  # de Vitest dans un tube sans pipefail.
  run "qualité : échec vitest visible" "$ROOT" ./scripts/tests/qualite-couverture-front-echec.sh
  # Le job `fuzz` de securite.yml compile sur les PR : `check.sh` ne compile pas
  # le crate `fuzz` (hors espace de travail), une signature changée passerait.
  run "sécurité : fuzz compile sur PR" "$ROOT" ./scripts/tests/securite-fuzz-compile-pr.sh
  # Le job `fuzz` conserve le corpus enrichi par la couverture (`fuzz/corpus`,
  # ignoré par git) d'un passage à l'autre.
  run "sécurité : corpus de fuzz persistant" "$ROOT" ./scripts/tests/securite-fuzz-corpus-persistant.sh
  # Le manifeste Flathub accorde le son du bureau distant (--socket=pulseaudio)
  # et les consoles série (--device=all) : sans eux, ces deux fonctions sont
  # muettes dans le bac à sable. Les droits sont justifiés (RELEASE.md §8).
  run "flathub : son et série accordés" "$ROOT" ./scripts/tests/flathub-permissions-audio-serie.sh
  # Le .desktop Flathub déclare `StartupWMClass` égal au nom du binaire
  # (`avash-ui`), la classe que la fenêtre émet : sinon le bureau ne relie pas
  # la fenêtre à son entrée (icône générique, épinglage cassé).
  run "flathub : StartupWMClass = classe réelle" "$ROOT" ./scripts/tests/flathub-startupwmclass-classe-reelle.sh
  # Le `zap trash` du cask efface aussi l'état du cœur sous
  # `~/Library/Application Support/avash`, pas seulement celui de la webview.
  run "homebrew : zap efface l'état du cœur" "$ROOT" ./scripts/tests/homebrew-zap-etat-coeur.sh
  # rust-cache ne cache par défaut que `./target` : chaque job qui bâtit le
  # sidecar ou les serveurs de test les déclare dans `workspaces`.
  run "CI : rust-cache couvre le sidecar" "$ROOT" ./scripts/tests/ci-cache-sidecar.sh
  # Dans un bloc `files: |`, une ligne commençant par `#` fait partie de la
  # valeur : aucune liste de fichiers (`files`, `subject-path`) n'en porte.
  run "release : liste de fichiers sans commentaire" "$ROOT" ./scripts/tests/release-files-sans-commentaire.sh
  # Les prérequis d'avash-ui (web/dist, binaire du sidecar) sont fabriqués avant
  # le premier `cargo … --workspace`, et le dépôt du sidecar n'est pas tu par
  # `|| true`.
  run "check.sh : prerequis avant la section Rust" "$ROOT" ./scripts/tests/check-prerequis-avant-rust.sh
  # La clé privée de mise à jour automatique ne sert que dans le job `signer`,
  # qui ne compile ni n'installe rien : dans l'environnement du build (vite,
  # build.rs, macros procédurales), une dépendance compromise pourrait la lire.
  run "release : clé de signature hors du build" "$ROOT" ./scripts/tests/release-cle-signature-hors-build.sh
  # Les jobs qui signent et publient passent par l'environnement protégé
  # `release` : une approbation humaine précède l'usage de la clé.
  run "release : environnement protégé" "$ROOT" ./scripts/tests/release-environnement-protege.sh
  # La publication se construit à froid : aucun cache restauré, tauri-cli
  # installé à part, aucune fonctionnalité cargo, binaire vérifié.
  run "release : construite sans cache ni webdriver" "$ROOT" ./scripts/tests/release-construit-sans-cache.sh
  # Les binaires Linux publiés sont construits sur la base la plus ancienne
  # annoncée et vérifiés contre sa glibc.
  run "release : binaires Linux sur la glibc d'Ubuntu 22.04" "$ROOT" ./scripts/tests/release-linux-base-glibc.sh
  # Chaque release publie un rapport de vérification (durcissement des
  # binaires, avis de sécurité, antivirus), fait de contrôles qui ont tourné
  # sur les paquets publiés et qui savent refuser.
  run "release : rapport de vérification publié et attesté" "$ROOT" ./scripts/tests/release-rapport-verification.sh
  # Les outils installés en CI sont en version exacte : Dependabot ne voit pas
  # ces lignes, et une plage prendrait la dernière publiée.
  run "CI : outils en version exacte et cohérente" "$ROOT" ./scripts/tests/ci-outils-epingles.sh
  # Le GITHUB_TOKEN ne reste pas dans .git/config, lisible des actions tierces.
  run "CI : checkouts sans jeton persistant" "$ROOT" ./scripts/tests/checkout-sans-jeton-persistant.sh
  # Chaque verrou npm est surveillé par Dependabot ou exclu avec sa raison.
  run "Dependabot : chaque verrou surveillé ou exclu" "$ROOT" ./scripts/tests/dependabot-couvre-tous-les-verrous.sh
  # L'empreinte du manifeste winget vient d'un SHA256SUMS dont la provenance est
  # vérifiée.
  run "winget : provenance vérifiée avant l'empreinte" "$ROOT" ./scripts/tests/winget-manifeste-verifie-la-provenance.sh
  # Le binaire que télécharge l'action gitleaks a une version fixée ici.
  run "gitleaks : version du binaire fixée" "$ROOT" ./scripts/tests/gitleaks-binaire-epingle.sh
fi
# Le hook de pré-commit vérifie l'arbre de travail : avec un ajout partiel
# (git add -p, ou un fichier modifié après git add) l'index diverge de l'arbre,
# et le verdict ne refléterait pas le commit produit. Le hook refuse donc la
# divergence.
run "hook : refuse un index qui diverge de l'arbre" "$ROOT" ./scripts/tests/hook-pre-commit-isole-index.sh
# Le hook accepte le témoin de check.sh et rejoue tout dès que l'arbre a bougé :
# la porte ne tourne pas deux fois.
run "hook : accepte le témoin de check.sh" "$ROOT" ./scripts/tests/hook-pre-commit-temoin-check.sh
# Un port de serveur de test par scénario : deux scénarios sur le même port se
# le voleraient au premier SIGTERM.
run "e2e : un port de serveur de test par scénario" "$ROOT" ./scripts/tests/e2e-ports-uniques.sh
run "e2e : droits du sshd Windows par SID" "$ROOT" ./scripts/tests/e2e-sshd-windows-acl-par-sid.sh
# Un `target` ne maigrit jamais. Le balayage ne retire que ce que cargo
# n'énumère plus, et refuse de toucher à quoi que ce soit sans énumération.
run "target : le balayage ne retire que les unités périmées" "$ROOT" ./scripts/tests/balayer-target.sh
# Un test porté en échec doit rester visible : la porte imprime la sortie de
# cargo au lieu de mourir dans le tube qui compte les tests.
run "porté : un échec de test reste visible" "$ROOT" ./scripts/tests/porte-sidecar-echec-visible.sh
# Sous Windows, le sidecar s'appelle avash-rdp.exe et Tauri (externalBin)
# attend binaries/avash-rdp-<triple>.exe : la ligne de copie de release.sh se
# rejoue pour les deux suffixes.
run "release : suffixe .exe du sidecar (windows)" "$ROOT" ./scripts/tests/release-sidecar-suffixe-windows.sh
# La publication cherche dans son binaire les littéraux du serveur WebDriver
# embarqué : la garde doit rougir sur un binaire qui les porte.
run "release : la garde webdriver rougit sur un binaire qui le porte" "$ROOT" ./scripts/tests/garde-webdriver-binaire.sh
# Les captures du README viennent de conteneurs neutres : ni le compte, ni le
# trousseau, ni l'heure de la machine qui les lance.
run "captures : environnement neutre" "$ROOT" ./scripts/tests/captures-environnement-neutre.sh
# tracer-rdp.sh passe le mot de passe au sidecar par stdin : en argument, il
# resterait lisible dans /proc/<pid>/cmdline pendant toute la capture.
run "tracer-rdp : mot de passe au sidecar par stdin, pas en argument" "$ROOT" ./scripts/tests/tracer-rdp-mdp-par-stdin.sh
# Un argument de conteneur inconnu (« xcfe », « tout ») rend un code non nul et
# un usage, jamais un verdict vert sans contrôle joué ; conformite.sh refuse
# aussi le vert quand aucun contrôle n'a tourné.
run "conformite : argument de serveur inconnu refusé" "$ROOT" ./scripts/tests/conformite-argument-inconnu.sh
# Sous `set -euo pipefail`, l'affectation par grep qui ne trouve rien ou ne
# peut lire mountinfo ne doit pas sortir avant le repli
# `moi="$(hostname)"`.
run "conformite-rdp : repli hostname atteignable sous set -e" "$ROOT" ./scripts/tests/conformite-rdp-repli-hostname-atteignable.sh
# Dans un job conteneurisé, `hostname` n'est pas l'identifiant du conteneur :
# `down` détache par l'identifiant, sans quoi le réseau ne se supprime pas.
run "conformite-rdp : down détache par l'identifiant du conteneur" "$ROOT" ./scripts/tests/conformite-rdp-down-detache-par-identifiant.sh
# Les crates membres héritent version, edition et license du workspace, et
# les emplacements distincts (workspace, sidecar, tauri.conf.json,
# web/package.json) s'accordent.
run "release : version héritée du workspace et cohérente" "$ROOT" ./scripts/tests/version-heritee-et-coherente.sh
# Chaque lien relatif des docs de la racine se résout depuis leur dossier vers
# une cible existante (un `../` de trop sort du dépôt sur GitHub).
run "docs : liens relatifs de la racine valides" "$ROOT" ./scripts/tests/docs-liens-relatifs.sh
# Les trois portes obligatoires jouent les crates hors workspace, et
# CONTRIBUTING.md ne promet pas que le hook le fait.
run "docs : règle des portes cohérente avec le hook" "$ROOT" ./scripts/tests/portes-crates-hors-workspace.sh
# La somme des `it(` de e2e/specs fait foi : CONTRIBUTING.md et e2e/README.md
# la citent.
run "docs : compteur de scénarios e2e à jour" "$ROOT" ./scripts/tests/compteur-scenarios-e2e.sh
run "e2e : binaire désigné, banc hors de la suite" "$ROOT" ./scripts/tests/e2e-binaire-designe.sh
# e2e/README.md décrit les serveurs locaux comme le code les lance (onPrepare
# ne monte que le sshd, chaque spec RDP/VNC lance le sien) et dit où
# E2E_NO_RDP est posé.
run "docs : e2e/README, serveurs locaux et E2E_NO_RDP exacts" "$ROOT" ./scripts/tests/e2e-readme-serveurs-locaux.sh
# e2e/README.md énumère les browser.pause qui restent et pose la règle
# « jamais de pause fixe devant une assertion négative ».
run "docs : e2e/README, pauses conservées et règle assertion négative" "$ROOT" ./scripts/tests/e2e-readme-pauses-conservees.sh
# Les overrides d'e2e/package.json retirés ne reviennent pas sans raison
# écrite, le verrou ne contient aucune version vulnérable, et le README décrit
# les overrides qui restent.
run "docs : e2e/README, overrides et extract-zip évincé" "$ROOT" ./scripts/tests/e2e-readme-overrides.sh
# Les types de commit canoniques de `git log` sont documentés dans
# CONTRIBUTING.md, seule liste.
run "docs : types de commit alignés sur l'historique" "$ROOT" ./scripts/tests/commit-types-alignes.sh
# README.en.md porte une section Documentation aux mêmes cibles que celle de
# README.md.
run "docs : README.en.md porte la section Documentation" "$ROOT" ./scripts/tests/readme-en-section-documentation.sh
# L'étape 1 de RELEASE.md énumère tout ce qu'un tag emporte : fichiers de
# version, entrée `<release>` du metainfo, les deux Cargo.lock (builds
# --frozen), et les trois plateformes du workflow.
run "docs : RELEASE.md, emplacements de version complets" "$ROOT" ./scripts/tests/release-emplacements-version-complets.sh
# La commande de vérification de provenance donnée aux utilisateurs impose le
# workflow signataire, pas seulement le dépôt.
run "docs : vérification de provenance par le workflow signataire" "$ROOT" ./scripts/tests/provenance-verification-complete.sh
# La section des versions supportées de SECURITY.md ne porte pas de numéro
# périmé face à Cargo.toml.
run "docs : SECURITY.md, versions supportées sans numéro périmé" "$ROOT" ./scripts/tests/securite-versions-supportees.sh
# docs/architecture.md reprend trois vérités lues dans le code : formats de
# distribution, protocoles couverts, add-ons xterm déclarés.
run "docs : architecture.md, distribution/périmètre/add-ons à jour" "$ROOT" ./scripts/tests/architecture-distribution-et-perimetre.sh
# La feuille de route décrit l'import des bureaux RDP MobaXterm (signets `#91`,
# lus par crates/avash/src/import.rs) comme le code le fait.
run "docs : feuille de route, import RDP MobaXterm décrit" "$ROOT" ./scripts/tests/feuille-de-route-import-rdp.sh
# Les deux tableaux chiffrés de la feuille de route citent le décompte des
# `it(` et le relevé de docs/qualite.md.
run "docs : feuille de route, tableaux chiffrés accordés" "$ROOT" ./scripts/tests/feuille-de-route-compteurs-coherents.sh
# La ligne « Serveurs de test » de docs/qualite.md cite le total et les
# sous-comptes des `#[test]` des deux fichiers.
run "docs : qualité, sous-comptes des serveurs de test" "$ROOT" ./scripts/tests/qualite-serveurs-de-test-sous-comptes.sh
# cargo-audit ne lit sa config que dans .cargo/audit.toml : la liste des avis
# acceptés y est centralisée, sans --ignore résiduel, et deny.toml n'accepte
# rien d'inconnu de cette liste ni ne s'en écarte sans l'écrire.
run "audit : avis cargo-audit centralisés (.cargo/audit.toml)" "$ROOT" ./scripts/tests/audit-config-centralise.sh
run "audit : avis acceptés déclarés à OSV-Scanner" "$ROOT" ./scripts/tests/osv-avis-acceptes.sh
# Le fichier d'où sort le document VEX de chaque release liste exactement les
# avis que les outils acceptent.
run "audit : avis acceptés alignés avec le rapport (avis-acceptes.json)" "$ROOT" ./scripts/tests/avis-acceptes-alignes.sh
# Toute commande cargo de la CI porte --locked : sinon Cargo.lock serait
# réécrit sur l'exécuteur pendant que le SBOM attesté décrit le verrou commité.
run "CI : commandes cargo en --locked" "$ROOT" ./scripts/tests/ci-cargo-locked.sh
run "CI : avis de licence vérifiés" "$ROOT" ./scripts/tests/ci-avis-licences.sh
# L'archive de mise à jour macOS, fabriquée par script hors de tauri-cli, a
# la structure que le greffon updater installe.
run "release : archive de mise à jour macOS conforme" "$ROOT" ./scripts/tests/release-archive-macos-structure.sh
# flatpak-builder-tools est épinglé sur un commit et les sources générées
# sont confrontées aux verrous.
run "flathub : sources conformes aux verrous" "$ROOT" ./scripts/tests/flathub-sources-coherentes-avec-les-verrous.sh
# Un avis dont le titre contient « ECONNRESET » ne passe pas pour une panne
# du registre.
run "npm audit : un avis n'est jamais une panne" "$ROOT" ./scripts/tests/npm-audit-avis-non-confondu-avec-panne.sh
# Une commande Tauri synchrone s'exécute sur le fil principal : celles qui
# attendent le trousseau (KWallet, Secret Service) sont asynchrones, sinon la
# fenêtre ne se repeint plus.
run "IPC : trousseau hors du fil principal" "$ROOT" ./scripts/tests/commandes-trousseau-hors-fil-principal.sh
# La CSP pose base-uri et form-action, et connect-src n'admet que le
# WebSocket du sidecar.
run "CSP : directives fermées" "$ROOT" ./scripts/tests/csp-directives-fermees.sh
# Les permissions de la webview se limitent à ce que le front appelle.
run "capacités : permissions utilisées par le front" "$ROOT" ./scripts/tests/permissions-utilisees-par-le-front.sh
# Chaque justification de RUSTSEC-2023-0071 dit la vérité sur l'arbre qu'elle
# gouverne : avash signe le défi SSH avec une clé RSA privée, le sidecar tient
# rsa de picky pour du X.509.
run "audit : justification RUSTSEC-2023-0071 (Marvin) exacte" "$ROOT" ./scripts/tests/deny-justification-rsa-marvin.sh
# Sous Windows, le harnais e2e modifie le sshd du système (port 22) : ce chemin
# refuse de s'exécuter hors CI, sans quoi un `npm test` en terminal élevé
# écraserait les clés d'administration de la machine.
run "garde sshd windows (e2e)" "$ROOT" node --test scripts/tests/sshd-windows-garde.mjs
# Le harnais e2e remet à zéro le stockage web (langue, santé…) entre fichiers
# et le confine au bac à sable : sinon les scénarios fuient l'un sur l'autre et,
# avec XDG_DATA_HOME exporté, écrivent dans les données de l'utilisateur.
run "isolation stockage web (e2e)" "$ROOT" node --test scripts/tests/e2e-isolation-stockage-web.mjs
# Le harnais e2e ne touche jamais le vrai trousseau : AVASH_TROUSSEAU=memoire
# dans ENV_APP, dérogations simulées seulement.
run "trousseau simulé (e2e)" "$ROOT" node --test scripts/tests/e2e-trousseau-isole.mjs
# Les tests Rust des deux portes locales non plus.
run "tests hors trousseau du système" "$ROOT" ./scripts/tests/tests-hors-trousseau-systeme.sh
# Les processus RDP que les scénarios lancent eux-mêmes ont leur AVASH_HOME
# jetable : sinon ils épingleraient le certificat de test dans le
# rdp_known_hosts de l'utilisateur.
run "processus RDP isolé (e2e)" "$ROOT" node --test scripts/tests/e2e-sidecar-isole.mjs
# La relance du pilote WebDriver vit dans le lanceur (onWorkerStart), pas dans
# beforeSession (processus de travail) : là-bas la poignée tauriDriver vaut
# undefined, et un pilote orphelin garderait le port 4444.
run "relance pilote côté lanceur (e2e)" "$ROOT" node --test scripts/tests/e2e-relance-pilote-lanceur.mjs
# En CI, une référence visuelle absente fait rougir l'étape : autoSaveBaseline
# est off en CI (sinon un tag sans PNG refabrique sa référence et passe vert
# sans rien comparer), rouvert par VISUEL_INIT pour amorcer.
run "régression visuelle : rougit sans référence en CI (e2e)" "$ROOT" node --test scripts/tests/e2e-visuel-baseline-ci.mjs
# `waitForPort` : deux connexions successives ne prouvent pas le retour de la
# boucle d'acceptation (l'événement `connect` vient du backlog du noyau, sans
# accept() serveur) ; le commentaire et le README le disent.
run "waitForPort : justification honnête (e2e)" "$ROOT" node --test scripts/tests/e2e-waitforport-justification.mjs
# Le sshd du harnais est vérifié au démarrage : onPrepare attend le port et
# exige le fichier PID de notre sshd, et refuse un tauri-driver orphelin sur
# 4444. Sans cela, un sshd orphelin tenant le port 2223 servirait à sa place.
run "sshd vérifié au démarrage (e2e)" "$ROOT" node --test scripts/tests/e2e-sshd-verifie-au-demarrage.mjs
# Les scénarios de journal-doc.spec.js attendent que le shell ait rendu la
# main avant de taper la ligne suivante. La reconnaissance est une fonction
# pure, fixée ici sur les invites connues, dont `utilisateur@machine C:\…>` de
# cmd.exe derrière OpenSSH Server.
run "retour du shell reconnu (e2e)" "$ROOT" node --test scripts/tests/e2e-retour-du-shell.mjs
# Le bac à sable et les mkdtempSync des specs se suppriment : sur un tmpfs,
# chaque passage consommerait de la mémoire vive jusqu'au redémarrage.
run "nettoyage des temporaires (e2e)" "$ROOT" node --test scripts/tests/e2e-nettoyage-temporaires.mjs
# Le banc de mesures ne juge pas les chiffres qu'il relève, mais ce qu'il
# calcule (statistiques, verdict, ordre des exécutions) doit être juste : un
# comparateur faux bloquerait une PR saine ou laisserait passer une régression.
# t() échappe ses valeurs pour le HTML, tTexte() les rend brutes : ni tTexte()
# dans un innerHTML, ni t() à variables dans un textContent (« &amp; »).
run "i18n : valeurs échappées dans le HTML seulement" "$ROOT" node --test scripts/tests/i18n-html-echappe.test.mjs
# Le site ne pose en lien de téléchargement qu'une URL de version du dépôt en
# https : la réponse de l'API GitHub n'est pas prise telle quelle.
run "site : liens de téléchargement sûrs" "$ROOT" node --test scripts/tests/site-liens-telechargement.test.mjs
run "banc de mesures (calculs)" "$ROOT" node --test scripts/tests/banc-commun.test.mjs scripts/tests/banc-comparer.test.mjs scripts/tests/banc-lanceur.test.mjs
run "lint"             "$WEB" npx eslint .
# Le CSS vit dans index.html : stylelint le lit à travers postcss-html.
run "lint css"           "$WEB" npx stylelint index.html
# knip : fichiers jamais importés, exports jamais lus, dépendances jamais
# utilisées, que ni tsc ni ESLint ne voient.
run "code mort"          "$WEB" npx knip
run "typage"             "$WEB" npx tsc --noEmit
# Les dépendances du front vivent dans la webview, celles de la suite bout en
# bout sur la machine de développement : les deux arbres sont audités, au
# niveau « haute » et au-delà.
run "audit npm (front)"  "$WEB" "$ROOT/scripts/npm-audit.sh" high
# Les dépendances de la suite bout en bout ne tournent que sur la machine de
# test, jamais chez l'utilisateur : on ne bloque que sur « critique » (cf. la
# section « overrides » d'e2e/README.md).
run "audit npm (e2e)"    "$ROOT/e2e" "$ROOT/scripts/npm-audit.sh" critical tolerer-registre
run "tests"              "$WEB" npx vitest run
# Le build du front (`vite build`, web/dist) a lieu en tête, dans « Prérequis » :
# la section Rust en dépend. Ici la section Front ne garde que lint, tests et audit.

if [ "$QUICK" != "--quick" ]; then
  step "Build release"
  # Le sidecar (externalBin) et web/dist (frontendDist) sont déjà en place depuis
  # « Prérequis » : le build release final d'avash-ui n'a plus qu'à les embarquer.
  run "binaire Tauri"    "$ROOT" cargo build --locked --release -p avash-ui
fi

printf '\n\033[2mdurée totale : %d min %02d s\033[0m\n' $((SECONDS / 60)) $((SECONDS % 60))
if [ ${#FAILED[@]} -eq 0 ]; then
  # Témoin pour le hook de pré-commit : cet arbre vient d'être validé, le hook
  # n'a pas à rejouer clippy, tests, sidecar et front tant qu'il n'a pas bougé
  # d'un octet (empreinte par scripts/temoin-arbre.sh). Un --quick suffit, le
  # hook ne construit pas la release non plus.
  # Par `git rev-parse --git-path` : dans un worktree, `.git` est un fichier et
  # le témoin vit dans le dossier git propre à ce worktree.
  ./scripts/temoin-arbre.sh > "$(git rev-parse --git-path avash-temoin-check)" 2>/dev/null || true
  printf '\033[1;32m✓ Tout est vert.\033[0m\n'
  exit 0
fi
printf '\033[1;31m✗ %d étape(s) en échec :\033[0m\n' "${#FAILED[@]}"
printf '  - %s\n' "${FAILED[@]}"
exit 1
