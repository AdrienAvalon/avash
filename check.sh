#!/usr/bin/env bash
# Validation complète d'Avash : cœur, interface, front.
# Usage : ./check.sh [--quick] [--strict]
#   --quick   saute le build release (plus rapide en boucle de dev)
#   --strict  un contrôle sauté faute d'outil (cargo-audit, cargo-deny, PyYAML,
#             gitleaks) est un échec ; scripts/release.sh le pose
#
# Un contrôle sauté s'affiche en jaune et le verdict final le nomme : la porte
# n'écrit alors pas le témoin du hook de pré-commit, et ne dit jamais « Tout
# est vert ».
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CORE="$ROOT/crates/avash"
UI="$ROOT/crates/avash-ui"
WEB="$ROOT/web"
SIDECAR="$ROOT/rdp-sidecar"
SHELL_UNIX="$ROOT/shell"
SERVEUR_RDP="$ROOT/test-rdp-server"
SERVEUR_VNC="$ROOT/test-vnc-server"
QUICK=""
STRICT=0
for a in "$@"; do
  case "$a" in
    --quick) QUICK=--quick ;;
    --strict) STRICT=1 ;;
    *) echo "usage : ./check.sh [--quick] [--strict]" >&2; exit 2 ;;
  esac
done
FAILED=()
SAUTES=()

step() { printf '\n\033[1;36m▸ %s\033[0m\n' "$1"; }
ok()   { printf '  \033[32m✓\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; }
bad()  { printf '  \033[31m✗\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; FAILED+=("$1"); }
# Un contrôle qui n'a pas pu tourner : jamais compté vert.
saute() { # saute <libellé> <raison>
  if [ "$STRICT" = 1 ]; then
    bad "$1" " (sauté : $2)"
  else
    printf '  \033[33m~\033[0m %s\033[2m (sauté : %s)\033[0m\n' "$1" "$2"
    SAUTES+=("$1 ($2)")
  fi
}

# Durée d'une étape, affichée quand elle dépasse la seconde : dit où va le temps
# de la porte.
duree() { # <secondes> -> " (Ns)" ou rien
  [ "$1" -ge 2 ] && printf ' (%ds)' "$1"
}

# Sortie de l'étape en cours, relue en cas d'échec. Sous TMPDIR quand il est
# posé : /tmp peut être petit ou monté ailleurs.
JOURNAL_ETAPE="${TMPDIR:-/tmp}/avash-check.$$"

# Une commande qui sort en 77 n'a pas pu conclure (outil absent) : elle est
# comptée sautée, avec la dernière ligne qu'elle a écrite pour raison.
run() { # run <libellé> <répertoire> <commande...>
  local label="$1" dir="$2" code; shift 2
  if [ ! -d "$dir" ]; then bad "$label (répertoire absent : $dir)"; return; fi
  local debut=$SECONDS
  (cd "$dir" && "$@" >"$JOURNAL_ETAPE" 2>&1)
  code=$?
  if [ "$code" = 0 ]; then
    ok "$label" "$(duree $((SECONDS - debut)))"
  elif [ "$code" = 77 ]; then
    saute "$label" "$(tail -1 "$JOURNAL_ETAPE")"
  else
    bad "$label" "$(duree $((SECONDS - debut)))"
    tail -25 "$JOURNAL_ETAPE" | sed 's/^/      /'
  fi
  rm -f "$JOURNAL_ETAPE"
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
run "format"             "$SIDECAR" cargo fmt --check
run "clippy"             "$SIDECAR" cargo clippy --locked --all-targets -- -D warnings

# Le shell incorporé est lui aussi hors de l'espace de travail : ses
# dépendances (brush, uutils) n'entrent pas dans le verrou de l'application.
# Ses tests lancent le binaire sur de vrais scripts.
step "Shell incorporé (hors workspace)"
run "tests"              "$SHELL_UNIX" cargo test --locked
run "format"             "$SHELL_UNIX" cargo fmt --check
run "clippy"             "$SHELL_UNIX" cargo clippy --locked --all-targets -- -D warnings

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
  # Le shell incorporé, de même : son verrou, sa liste (shell/.cargo/audit.toml).
  run "audit shell"        "$SHELL_UNIX" cargo audit --deny unsound
  # Les verrous qui ne partent dans aucun binaire (serveurs de test, fuzzing,
  # verrous autonomes des paquets portés) s'auditent aussi : le Scorecard les lit.
  run "audit verrous de test" "$ROOT" ./scripts/audit-verrous-de-test.sh
else
  saute "audit securite" "cargo-audit absent : cargo install cargo-audit --version 0.22.2 --locked"
fi

# cargo-audit ne voit que les vulnérabilités déclarées. cargo-deny ferme trois
# autres portes : une licence inattendue arrivant par une dépendance
# transitive, une dépendance en joker qui rend la construction imprévisible,
# et une source hors du registre officiel.
#   cargo install cargo-deny --version 0.20.2 --locked
if cargo deny --version >/dev/null 2>&1; then
  run "licences et sources"  "$ROOT"    cargo deny --locked check advisories licenses bans sources
  run "licences (RDP)"       "$SIDECAR" cargo deny --locked check advisories licenses bans sources
  run "licences (shell)"     "$SHELL_UNIX" cargo deny --locked check advisories licenses bans sources
  # Chaque avis ignoré par deny.toml correspond à un paquet réel du graphe.
  run "deny.toml sans avis fantôme" "$ROOT" ./scripts/tests/deny-ignore-sans-avis-fantome.sh
else
  saute "licences et sources" "cargo-deny absent : cargo install cargo-deny --version 0.20.2 --locked"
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
# Les gardes du dépôt (sources, workflows, documentation, emballage) vivent
# dans scripts/gardes.sh, que le job `gardes` de ci.yml joue aussi.
. "$ROOT/scripts/gardes.sh"
gardes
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
if [ ${#FAILED[@]} -eq 0 ] && [ ${#SAUTES[@]} -ne 0 ]; then
  # Rien n'a échoué, mais tout n'a pas tourné : pas de témoin, le hook
  # rejouera ; le verdict nomme ce qui manque.
  printf '\033[1;33m~ Vert, mais %d contrôle(s) SAUTÉ(S) :\033[0m\n' "${#SAUTES[@]}"
  printf '  - %s\n' "${SAUTES[@]}"
  printf '\033[33m  ./check.sh --strict en fait des échecs ; le témoin du hook n'\''est pas écrit.\033[0m\n'
  exit 0
fi
if [ ${#FAILED[@]} -eq 0 ]; then
  # Témoin pour le hook de pré-commit : cet arbre vient d'être validé, le hook
  # n'a pas à rejouer clippy, tests, sidecar et front tant qu'il n'a pas bougé
  # d'un octet (empreinte par scripts/temoin-arbre.sh). Un --quick suffit, le
  # hook ne construit pas la release non plus.
  # Chemins absolus : check.sh peut être lancé d'un autre dossier
  # (scripts/release.sh l'appelle par "$ROOT/check.sh"). Par `git rev-parse
  # --git-path` : dans un worktree, `.git` est un fichier et le témoin vit
  # dans le dossier git propre à ce worktree.
  if ! "$ROOT/scripts/temoin-arbre.sh" > "$(git -C "$ROOT" rev-parse --path-format=absolute --git-path avash-temoin-check)"; then
    printf '\033[33m  témoin du hook non écrit : le hook de pré-commit rejouera la porte.\033[0m\n'
  fi
  printf '\033[1;32m✓ Tout est vert.\033[0m\n'
  exit 0
fi
printf '\033[1;31m✗ %d étape(s) en échec :\033[0m\n' "${#FAILED[@]}"
printf '  - %s\n' "${FAILED[@]}"
exit 1
