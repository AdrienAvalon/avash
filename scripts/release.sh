#!/usr/bin/env bash
# Construit les binaires de distribution d'Avash et produit de quoi les
# vérifier (checksums SHA-256 + signature GPG détachée).
#
# Linux  : produit une AppImage (un seul fichier, copier-coller, exécutable).
# Windows: à lancer SUR Windows, produit l'installeur NSIS (.exe) et, si un
#          certificat Authenticode est configuré, le binaire est signé.
#
# La signature de code Windows (qui évite les alertes SmartScreen/antivirus)
# nécessite un certificat de l'utilisateur, voir RELEASE.md. Ce script ne
# fabrique aucune confiance : il automatise, il ne remplace pas le certificat.
#
# Usage : ./scripts/release.sh [--sign-gpg <KEYID>]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
UI="$ROOT/crates/avash-ui"
OUT="$ROOT/dist-release"
GPG_KEY=""

while [ $# -gt 0 ]; do
  case "$1" in
    --sign-gpg) GPG_KEY="${2:?--sign-gpg exige un identifiant de clé}"; shift 2 ;;
    *) echo "Option inconnue : $1" >&2; exit 2 ;;
  esac
done

step() { printf '\n\033[1;36m▸ %s\033[0m\n' "$1"; }

# 1) Qualité avant tout : on ne release pas du code non validé. --strict : un
#    contrôle sauté faute d'outil (cargo-audit, cargo-deny, PyYAML, gitleaks)
#    arrête la publication au lieu de passer pour vert.
step "Validation complète (check.sh --strict)"
"$ROOT/check.sh" --strict

# 1.5) Sidecar RDP (projet séparé, hors workspace) : construit et déposé sous
#      le nom attendu par Tauri (externalBin) pour être embarqué à côté de l'exe.
# Compilation répétable : la date qu'OpenSSL inscrit dans le processus RDP est
# celle du commit, comme dans le workflow de publication (RELEASE.md).
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git -C "$ROOT" log -1 --format=%ct)}"

step "Build du sidecar RDP (avash-rdp)"
TRIPLE="$(rustc -vV | sed -n 's/host: //p')"
# Sous Windows le binaire s'appelle avash-rdp.exe et Tauri (externalBin)
# attend binaries/avash-rdp-$TRIPLE.exe : on aligne le suffixe sur la cible,
# comme EXE_SUFFIX côté cœur (rdp.rs).
EXT=""
case "$TRIPLE" in *windows*) EXT=.exe ;; esac
( cd "$ROOT/rdp-sidecar" && cargo build --locked --release )
mkdir -p "$UI/binaries"
cp -v "$ROOT/rdp-sidecar/target/release/avash-rdp$EXT" "$UI/binaries/avash-rdp-$TRIPLE$EXT"

# 1.6) Shell incorporé (projet séparé lui aussi) : seuls les paquets Windows
#      le livrent (crates/avash-ui/tauri.windows.conf.json).
case "$TRIPLE" in *windows*)
  step "Build du shell incorporé (avash-shell)"
  ( cd "$ROOT/shell" && cargo build --locked --release )
  cp -v "$ROOT/shell/target/release/avash-shell$EXT" "$UI/binaries/avash-shell-$TRIPLE$EXT"
  ;;
esac

# 2) Build des bundles pour la plateforme courante.
step "Build des bundles Tauri"
if ! cargo tauri --version >/dev/null 2>&1; then
  echo "cargo-tauri absent. Installe-le : cargo install tauri-cli --version 2.11.4 --locked" >&2
  exit 1
fi

# Construction SANS la clé de signature : createUpdaterArtifacts est coupé, Tauri
# ne signe rien et ne la réclame pas. `cargo tauri build` exécute vite, chaque
# build.rs et chaque macro procédurale ; la clé dans l'environnement serait
# lisible par n'importe laquelle de ces dépendances. La signature vient après,
# par `signer sign`, seule commande à lire la clé.
# Les bundles d'une version précédente restent dans target/ : sans ce ménage,
# la collecte ramasserait aussi les deb et rpm d'une version antérieure.
rm -rf "$ROOT/target/release/bundle"
# NO_STRIP : le strip embarqué par linuxdeploy ne gère pas .relr.dyn (libs récentes).
# `-- --locked` va à cargo : le binaire est fait du Cargo.lock commité.
( cd "$UI" && NO_STRIP=1 cargo tauri build --config '{"bundle":{"createUpdaterArtifacts":false}}' -- --locked )

# 2.5) Signature des artefacts de mise à jour, à côté de chacun (<fichier>.sig).
#      La clé vit hors du dépôt ; son chemin vient de AVASH_UPDATER_KEY et elle
#      n'est lue que par la commande qui signe. Sans elle, on continue : un
#      binaire non signé reste utilisable en local, il ne peut simplement pas
#      servir de mise à jour. La phrase de passe vient de
#      TAURI_SIGNING_PRIVATE_KEY_PASSWORD, sinon tauri-cli la demande au terminal.
step "Signature des artefacts de mise à jour"
CLE_MAJ="${AVASH_UPDATER_KEY:-}"
if [ -n "$CLE_MAJ" ] && [ -f "$CLE_MAJ" ]; then
  echo "  clé de signature : $CLE_MAJ"
  while IFS= read -r -d '' f; do
    cargo tauri signer sign -f "$CLE_MAJ" "$f" >/dev/null
    echo "  signé : $(basename "$f")"
  done < <(find "$ROOT/target/release/bundle" -type f \( -name '*.AppImage' -o -name '*-setup.exe' -o -name '*.app.tar.gz' \) -print0)
else
  echo "  ⚠ clé de signature absente (AVASH_UPDATER_KEY) : artefacts non signés" >&2
fi

# 3) Rassembler les artefacts dans dist-release/.
step "Collecte des artefacts"
rm -rf "$OUT"; mkdir -p "$OUT"
BUNDLE="$ROOT/target/release/bundle"
found=0
while IFS= read -r -d '' f; do
  cp -v "$f" "$OUT/"; found=1
done < <(find "$BUNDLE" -type f \( -name '*.AppImage' -o -name '*.deb' -o -name '*.rpm' -o -name '*-setup.exe' -o -name '*.msi' \) -print0 2>/dev/null)
[ "$found" -eq 1 ] || { echo "Aucun artefact trouvé sous $BUNDLE" >&2; exit 1; }

# 4) Checksums SHA-256 : l'intégrité vérifiable sur n'importe quelle machine
#    (y compris une machine de vérification hors ligne).
step "Empreintes SHA-256"
( cd "$OUT" && sha256sum -- * > SHA256SUMS && cat SHA256SUMS )

# 5) Signature GPG détachée (authenticité). Facultative mais recommandée sous
#    Linux (l'AppImage n'a pas d'équivalent SmartScreen).
if [ -n "$GPG_KEY" ]; then
  step "Signature GPG ($GPG_KEY)"
  ( cd "$OUT" && gpg --local-user "$GPG_KEY" --armor --detach-sign --output SHA256SUMS.asc SHA256SUMS )
  echo "Vérification : gpg --verify SHA256SUMS.asc SHA256SUMS"
fi

step "Terminé"
echo "Artefacts prêts dans : $OUT"
ls -lh "$OUT"
