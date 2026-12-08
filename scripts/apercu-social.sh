#!/usr/bin/env bash
# Régénère docs/captures/apercu-social.png (et sa version anglaise dans
# docs/captures/en), l'image que montrent les réseaux et
# les messageries quand on y colle l'adresse de la vitrine (`og:image`).
#
# L'image est décrite ici, en SVG, avec la marque de icons/logo.svg, et rendue
# par rsvg-convert : elle se refait à chaque changement de marque.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
command -v rsvg-convert >/dev/null || { echo "✗ apercu-social : rsvg-convert introuvable" >&2; exit 1; }

tmp="$(mktemp --suffix=.svg)"
trap 'rm -f -- "$tmp"' EXIT

# rendre <sortie> <ligne 1> <ligne 2> <ligne des protocoles> <ligne des systèmes>
rendre() {
  cat > "$tmp" <<SVG
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 640" width="1280" height="640">
  <rect width="1280" height="640" fill="#0c0f14"/>
  <g transform="translate(140 170)">
    <rect width="300" height="300" rx="68" fill="#10141b" stroke="#283040" stroke-width="3"/>
    <polyline points="76,226 150,68 224,226" fill="none" stroke="#eef0f4" stroke-width="30" stroke-linecap="round" stroke-linejoin="round"/>
    <rect x="128" y="170" width="44" height="36" rx="8" fill="#4ade9f"/>
  </g>
  <g font-family="'Noto Sans', 'DejaVu Sans', sans-serif">
    <text x="540" y="258" font-size="118" font-weight="700" fill="#ffffff">Avash</text>
    <text x="544" y="322" font-size="34" fill="#c9cfda">$2</text>
    <text x="544" y="368" font-size="34" fill="#c9cfda">$3</text>
    <text x="544" y="442" font-size="25" fill="#4ade9f">$4</text>
    <text x="544" y="488" font-size="22" fill="#8690a1">$5</text>
  </g>
</svg>
SVG
  mkdir -p "$(dirname "$1")"
  rsvg-convert -w 1280 -h 640 "$tmp" -o "$1"
  echo "✓ apercu-social : $1 régénéré"
}

rendre docs/captures/apercu-social.png \
  "Le gestionnaire de connexions à distance" "ouvert, sûr et rapide" \
  "SSH · RDP · VNC · SFTP · port série" "Linux · Windows · macOS  ·  AGPL-3.0"
rendre docs/captures/en/apercu-social.png \
  "The open, secure and fast" "remote connection manager" \
  "SSH · RDP · VNC · SFTP · serial port" "Linux · Windows · macOS  ·  AGPL-3.0"
