#!/usr/bin/env bash
# Contrôle reproductible : le TLS des bureaux distants ne se monte que par
# rdp-sidecar/src/tls_epingle.rs, qui vérifie la signature de la poignée de
# main.
#
# L'épinglage porte sur la clé publique du certificat, qui est publique : sans
# la preuve de possession de la clé privée, un interposeur rejoue le certificat
# d'un serveur connu et l'épinglage répond « connu ». `ironrdp-tls` ne vérifie
# pas cette signature dans son mode sans autorité (ni rien, d'ailleurs) et
# journalise les secrets de session sur demande de `SSLKEYLOGFILE`, binaire
# publié compris : il ne doit redevenir ni une dépendance ni un appel. Notre
# montage ne journalise ces secrets que hors profil release. Le test
# `tls_epingle::tests::un_certificat_rejoue_sans_sa_cle_privee_est_refuse`
# prouve le comportement ; cette garde empêche de le contourner à côté.
#
# Usage : rdp-tls-signature-verifiee.sh [racine]   (racine : pour le contrôle négatif)
set -euo pipefail
racine="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}"
cd "$racine"
echecs=0
refus() { echo "  ✗ $1" >&2; echecs=1; }

if grep -nE '^\s*ironrdp-tls\b' rdp-sidecar/Cargo.toml; then
  refus "rdp-sidecar/Cargo.toml dépend d'ironrdp-tls"
fi
if grep -rnE 'ironrdp_tls::' rdp-sidecar/src --include='*.rs' | grep -vE '^\S+:[0-9]+:\s*//'; then
  refus "rdp-sidecar/src appelle ironrdp_tls"
fi
# Le journal des secrets TLS : une seule ligne, sous cfg(debug_assertions).
journal=$(grep -rnE 'KeyLogFile' rdp-sidecar/src --include='*.rs' | grep -vE '^\S+:[0-9]+:\s*//' || true)
if [ -n "$journal" ]; then
  [ "$(printf '%s\n' "$journal" | wc -l)" -eq 1 ] && printf '%s' "$journal" | grep -q '^rdp-sidecar/src/tls_epingle\.rs:' \
    || refus "KeyLogFile hors de tls_epingle.rs, ou plusieurs fois : $journal"
  grep -B3 'KeyLogFile' rdp-sidecar/src/tls_epingle.rs | grep -q '#\[cfg(debug_assertions)\]' \
    || refus "KeyLogFile n'est pas réservé au profil de développement (cfg(debug_assertions))"
fi
# Un seul endroit construit une configuration cliente rustls.
ailleurs=$(grep -rlE 'with_custom_certificate_verifier|ClientConfig::builder' rdp-sidecar/src --include='*.rs' | grep -v '^rdp-sidecar/src/tls_epingle\.rs$' || true)
if [ -n "$ailleurs" ]; then
  refus "configuration TLS cliente montée hors de tls_epingle.rs : $ailleurs"
fi
# Et cet endroit vérifie bien les deux signatures.
for f in verify_tls12_signature verify_tls13_signature; do
  grep -qE "rustls::crypto::$f\(message, cert, dss, &self\.algos\)" rdp-sidecar/src/tls_epingle.rs \
    || refus "tls_epingle.rs ne délègue plus $f à rustls"
done
if grep -nE 'HandshakeSignatureValid::assertion' rdp-sidecar/src -r --include='*.rs'; then
  refus "une signature de poignée de main est acceptée d'office"
fi
[ "$echecs" -eq 0 ] || exit 1

# Contrôle négatif : la garde rougit sur une copie où l'appel revient.
if [ -z "${1:-}" ]; then
  tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/rdp-sidecar"
  cp -r rdp-sidecar/src "$tmp/rdp-sidecar/src"; cp rdp-sidecar/Cargo.toml "$tmp/rdp-sidecar/"
  printf '\nasync fn x(s: T) { let _ = ironrdp_tls::upgrade(s, "h").await; }\n' >> "$tmp/rdp-sidecar/src/connexion.rs"
  if "$0" "$tmp" >/dev/null 2>&1; then
    echo "  ✗ contrôle négatif : la garde n'a pas rougi sur un appel à ironrdp_tls" >&2; exit 1
  fi
fi
echo "  ✓ TLS des bureaux distants : signature de la poignée de main vérifiée, un seul montage"
