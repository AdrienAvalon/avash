#!/usr/bin/env bash
# Contrôle reproductible : le point « Flathub » de docs/feuille-de-route.md ne
# cite pas un tag de manifeste périmé : un lecteur croirait éprouvé le
# manifeste d'aujourd'hui alors qu'une version antérieure l'a été.
#
# La règle : si ce point cite le moindre tag `vX.Y.Z`, le tag courant du
# manifeste doit être parmi eux. Une rédaction sans aucun numéro de version
# reste permise, mais un numéro cité doit rester confrontable au manifeste : à
# la prochaine publication qui bouge le tag, ce contrôle rougit et force la
# mise à jour de la phrase.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

MANIFESTE="packaging/flathub/io.github.AdrienAvalon.avash.yml"
FEUILLE="docs/feuille-de-route.md"

python3 - "$MANIFESTE" "$FEUILLE" <<'PY'
import re
import sys

chemin_manifeste, chemin_feuille = sys.argv[1:3]


def lire(chemin):
    return open(chemin, encoding="utf-8").read()


manifeste = lire(chemin_manifeste)
feuille = lire(chemin_feuille)

echecs = []

# Le tag de la source git du manifeste. Relu textuellement : l'assertion l'est
# aussi, et le contrôle doit tourner sans PyYAML.
tags_manifeste = re.findall(r"^\s*tag:\s*['\"]?(v[0-9][^'\"\s]*)", manifeste, re.M)
if not tags_manifeste:
    echecs.append(
        f"{chemin_manifeste} : aucune ligne « tag: vX.Y.Z » lisible, le tag "
        "annoncé par la feuille de route n'est plus confrontable au manifeste"
    )

# Le point « Flathub » de l'axe distribution, jusqu'au point de liste suivant.
debut = feuille.find("\n- **Flathub**")
if debut == -1:
    echecs.append(
        f"{chemin_feuille} : point « Flathub » introuvable, le tag qu'il "
        "annonce n'est plus vérifiable"
    )
    point = ""
else:
    fin = feuille.find("\n- **", debut + 1)
    point = feuille[debut : fin if fin != -1 else len(feuille)]

tags_cites = re.findall(r"\bv[0-9]+\.[0-9]+\.[0-9]+\b", point)
if tags_cites and tags_manifeste:
    courant = tags_manifeste[0]
    if courant not in tags_cites:
        echecs.append(
            f"{chemin_feuille} (point Flathub) cite le ou les tags "
            + ", ".join(sorted(set(tags_cites)))
            + f" mais jamais {courant}, le tag vers lequel pointe aujourd'hui "
            f"{chemin_manifeste} : le lecteur croit éprouvé un manifeste qui a "
            "changé de version depuis"
        )

if echecs:
    for e in echecs:
        print("  ✗", e, file=sys.stderr)
    sys.exit(1)

print(
    "  ✓ docs/feuille-de-route.md (point Flathub) : le tag cité est celui vers "
    "lequel pointe le manifeste"
)
PY
