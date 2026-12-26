#!/usr/bin/env bash
# Contrôle reproductible : la publication vérifie, avant toute signature, que
# le tag poussé s'accorde avec le commit qu'il désigne (scripts/verifier-tag.sh).
#
#   1. le job `securite` de release.yml appelle scripts/verifier-tag.sh avec le
#      tag et `origin/main`, sur un checkout complet (fetch-depth: 0), et
#      `signer` comme `publier` attendent ce job ;
#   2. sur une copie des fichiers de version, le script accepte le tag de la
#      version déclarée, et refuse : un autre numéro, une pré-version, une
#      version désaccordée dans tauri.conf.json, un métainfo sans l'entrée
#      de la version, un commit hors de la branche donnée.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
echec=0
ko() { echo "  ✗ $*" >&2; echec=1; }

python3 - <<'PY' || echec=1
import sys, yaml
jobs = yaml.safe_load(open(".github/workflows/release.yml", encoding="utf-8"))["jobs"]
s = jobs["securite"]
ok = True
appel = [e for e in s["steps"] if "scripts/verifier-tag.sh" in str(e.get("run", ""))]
if not appel or '"$GITHUB_REF_NAME" origin/main' not in appel[0]["run"]:
    print("  ✗ release.yml : le job securite n'appelle pas scripts/verifier-tag.sh \"$GITHUB_REF_NAME\" origin/main", file=sys.stderr)
    ok = False
co = [e for e in s["steps"] if str(e.get("uses", "")).startswith("actions/checkout@")]
if not co or str((co[0].get("with") or {}).get("fetch-depth")) != "0":
    print("  ✗ release.yml : le checkout du job securite n'a pas tout l'historique (origin/main introuvable)", file=sys.stderr)
    ok = False
for j in ("signer", "publier"):
    if "securite" not in (jobs[j].get("needs") or []):
        print(f"  ✗ release.yml : {j} n'attend pas securite", file=sys.stderr)
        ok = False
sys.exit(0 if ok else 1)
PY

version="$(python3 -c 'import json; print(json.load(open("crates/avash-ui/tauri.conf.json", encoding="utf-8"))["version"])')"
copie="$(mktemp -d)"
trap 'rm -rf "$copie"' EXIT
for f in Cargo.toml crates/avash/Cargo.toml crates/avash-ui/Cargo.toml crates/avash-ui/tauri.conf.json \
         rdp-sidecar/Cargo.toml shell/Cargo.toml web/package.json packaging/dev.avash.app.metainfo.xml \
         scripts/verifier-tag.sh scripts/tests/version-heritee-et-coherente.sh; do
  mkdir -p "$copie/$(dirname "$f")"
  cp "$f" "$copie/$f"
done
git -C "$copie" init -q -b principale
git -C "$copie" -c user.name=essai -c user.email=essai@essai.invalid add -A
git -C "$copie" -c user.name=essai -c user.email=essai@essai.invalid commit -qm base
tag() { (cd "$copie" && bash scripts/verifier-tag.sh "$@") >/dev/null 2>&1; }

tag "v$version" principale || ko "verifier-tag.sh refuse v$version, la version déclarée, sur un commit de la branche"
if tag "v9.9.9"; then ko "verifier-tag.sh accepte v9.9.9 sur un dépôt en $version"; fi
if tag "v$version-rc.1"; then ko "verifier-tag.sh accepte une pré-version"; fi
cp "$copie/crates/avash-ui/tauri.conf.json" "$copie/sauve.json"
sed -i "0,/\"version\": \"$version\"/s//\"version\": \"0.0.1\"/" "$copie/crates/avash-ui/tauri.conf.json"
if tag "v$version"; then ko "verifier-tag.sh accepte un tauri.conf.json en 0.0.1 sous v$version"; fi
mv "$copie/sauve.json" "$copie/crates/avash-ui/tauri.conf.json"
cp "$copie/packaging/dev.avash.app.metainfo.xml" "$copie/sauve.xml"
sed -i "/<release version=\"$version\"/d" "$copie/packaging/dev.avash.app.metainfo.xml"
if tag "v$version"; then ko "verifier-tag.sh accepte un métainfo sans l'entrée $version"; fi
mv "$copie/sauve.xml" "$copie/packaging/dev.avash.app.metainfo.xml"
git -C "$copie" checkout -q --detach
git -C "$copie" -c user.name=essai -c user.email=essai@essai.invalid commit -q --allow-empty -m hors-branche
if tag "v$version" principale; then ko "verifier-tag.sh accepte un commit hors de la branche donnée"; fi
if tag "v$version" branche-absente; then ko "verifier-tag.sh accepte une branche introuvable"; fi

[ "$echec" = 0 ] && echo "  ✓ le tag est confronté aux versions déclarées, au métainfo et à main avant toute signature"
exit "$echec"
