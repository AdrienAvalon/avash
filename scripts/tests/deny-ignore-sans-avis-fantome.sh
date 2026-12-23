#!/usr/bin/env bash
# Contrôle reproductible : chaque avis nommé dans la liste `ignore` de deny.toml
# doit correspondre à un paquet réel du graphe.
#
# Une entrée que cargo-deny ne rencontre jamais (`advisory-not-detected`) ne
# protège rien, et son commentaire décrirait une vigilance qui n'existe pas :
# un garde-fou qui ment est pire qu'un garde-fou absent. Le jour où un avis
# ignoré cesse de s'appliquer (dépendance retirée, correctif remonté), l'entrée
# disparaît plutôt que de rester à dormir dans la configuration.
set -uo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

if ! cargo deny --version >/dev/null 2>&1; then
  # 77 : contrôle sauté (check.sh le dit, et en fait un échec sous --strict).
  echo "cargo-deny absent"
  exit 77
fi

echec=0
for cible in "." "rdp-sidecar"; do
  # Sans couleur : la CI en force une, et ses codes coupent les mots cherchés.
  sortie="$( (cd "$cible" && cargo deny --color never check advisories) 2>&1 || true)"
  # Sans son bilan (« advisories ok » ou « advisories FAILED »), cargo-deny n'a
  # rien contrôlé : base d'avis injoignable, configuration refusée. Le silence
  # se lirait sinon comme « aucun avis fantôme ».
  if ! grep -qE 'advisories (ok|FAILED)' <<<"$sortie"; then
    echo "  ✗ $cible : cargo-deny n'a pas rendu de bilan :" >&2
    tail -5 <<<"$sortie" | sed 's/^/      /' >&2
    echec=1
    continue
  fi
  # cargo-deny encadre l'entrée fautive : l'identifiant arrive quelques lignes
  # après l'en-tête de l'avertissement, avec le chemin et le numéro de ligne.
  fantomes="$(grep -A6 'advisory-not-detected' <<<"$sortie" | grep -oE 'RUSTSEC-[0-9]{4}-[0-9]{4}' | sort -u || true)"
  if [ -n "$fantomes" ]; then
    echo "  ✗ $cible/deny.toml ignore des avis que cargo-deny ne rencontre pas :" >&2
    sed 's/^/      /' <<<"$fantomes" >&2
    echo "      retirer l'entrée (elle ne protège rien) plutôt que de la laisser prétendre le contraire" >&2
    echec=1
  fi
done

if [ "$echec" -ne 0 ]; then
  echo "✗ deny-ignore : deny.toml décrit une protection qui n'agit pas." >&2
  exit 1
fi
echo "✓ deny-ignore : tout avis ignoré correspond à un paquet réel du graphe"
