#!/usr/bin/env bash
# Le corps de la description AppStream doit décrire le produit tel qu'il est :
# c'est ce fichier que lisent les logithèques (GNOME Logiciels, Discover) et
# Flathub via /usr/share/metainfo, et le texte détaillé est ce que lit un
# utilisateur avant d'installer.
#
# Un protocole cité dans le résumé doit revenir dans le corps et les
# mots-clés, sans quoi un utilisateur qui cherche un client VNC écarterait
# Avash. À l'inverse, le VNC chiffré n'est promis que « quand le serveur
# l'offre » (VeNCrypt), comme partout ailleurs dans le dépôt : une surpromesse
# de sécurité dans la fiche serait pire qu'une omission, d'où le contrôle de
# la condition.
#
# Le contrôle ne code pas « VNC » en dur : il relit les protocoles du résumé et
# exige qu'ils reviennent dans le corps, langue par langue, et dans les mots-clés.
# Il compare ensuite les deux canaux ligne à ligne : résumé AppStream contre
# ShortDescription winget, corps AppStream contre Description winget, pour que
# la mise à jour d'un canal sans l'autre se voie.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import pathlib
import re
import sys
import xml.etree.ElementTree as ET

METAINFO = "packaging/dev.avash.app.metainfo.xml"
LANG = "{http://www.w3.org/XML/1998/namespace}lang"

# Les accès distants qu'un texte d'Avash peut citer, avec les écritures qui les
# désignent dans les deux langues. Un protocole absent de cette table ne serait
# pas contrôlé : la rallonger le jour où un canal s'ajoute.
PROTOCOLES = {
    "SSH": r"SSH",
    "RDP": r"RDP",
    "VNC": r"VNC",
    "SFTP": r"SFTP",
    "SPICE": r"SPICE",
    "Telnet": r"Telnet",
    "série": r"séri\w*|serial",
}

# Le VNC d'Avash n'est chiffré que si le serveur propose VeNCrypt ; sinon
# l'authentification VNC classique passe en clair, et le formulaire de connexion
# le dit à l'utilisateur (web/i18n.ts). Toute mention de VeNCrypt dans la fiche
# doit donc porter la même réserve que les README, mot pour mot.
CONDITION_VENCRYPT = {
    "fr": "quand le serveur l'offre",
    "en": "when the server offers it",
}

racine = ET.parse(METAINFO).getroot()

resumes = {(e.get(LANG) or "en"): (e.text or "") for e in racine.findall("summary")}
description = racine.find("description")
corps = {}
if description is not None:
    for p in description.findall("p"):
        langue = p.get(LANG) or "en"
        corps.setdefault(langue, []).append("".join(p.itertext()))

mots_cles = {(k.text or "").strip().lower() for k in racine.findall("keywords/keyword")}

echecs = []


def cites(texte):
    return {
        nom
        for nom, motif in PROTOCOLES.items()
        if re.search(rf"\b(?:{motif})\b", texte, re.IGNORECASE)
    }


if not resumes or not corps:
    echecs.append(f"{METAINFO} : résumé ou description introuvable")

attendus_toutes_langues = set()
corps_par_langue = {}
for langue, resume in sorted(resumes.items()):
    attendus = cites(resume)
    attendus_toutes_langues |= attendus
    paragraphes = corps.get(langue)
    if paragraphes is None:
        echecs.append(
            f"{METAINFO} : un résumé en « {langue} » sans description dans la "
            f"même langue"
        )
        continue
    texte = " ".join(paragraphes)
    corps_par_langue[langue] = cites(texte)
    for absent in sorted(attendus - corps_par_langue[langue]):
        echecs.append(
            f"{METAINFO} : le résumé « {langue} » annonce {absent} mais aucun "
            f"paragraphe de <description> en « {langue} » ne le mentionne ; la "
            f"fiche de la logithèque promet un protocole que son texte ignore"
        )

# La réserve sur VeNCrypt se vérifie paragraphe par paragraphe : c'est la phrase
# qui affirme le chiffrement qui doit la porter, pas un autre bout du texte.
for langue, paragraphes in sorted(corps.items()):
    for paragraphe in paragraphes:
        if not re.search(r"VeNCrypt", paragraphe, re.IGNORECASE):
            continue
        condition = CONDITION_VENCRYPT.get(langue)
        if condition is None:
            echecs.append(
                f"{METAINFO} : un paragraphe en « {langue} » cite VeNCrypt mais "
                f"aucune formulation conditionnelle n'est connue pour cette "
                f"langue ; ajouter la réserve des README à CONDITION_VENCRYPT"
            )
            continue
        if condition.lower() not in paragraphe.lower():
            echecs.append(
                f"{METAINFO} : un paragraphe en « {langue} » annonce le "
                f"chiffrement VeNCrypt sans la réserve « {condition} » ; le VNC "
                f"n'est chiffré que si le serveur le propose (README.md, "
                f"web/i18n.ts), et la fiche de la logithèque promettrait une "
                f"sécurité que l'application dément"
            )

# Les mots-clés servent la recherche des logithèques : chercher « vnc » doit
# ramener Avash, sinon la fiche existe mais reste introuvable. Tout protocole
# annoncé, dans le résumé comme dans le corps, a donc son mot-clé.
annonces_fiche = set(attendus_toutes_langues)
for protocoles in corps_par_langue.values():
    annonces_fiche |= protocoles
for proto in sorted(annonces_fiche):
    if proto.lower() not in mots_cles:
        echecs.append(
            f"{METAINFO} : {proto} est annoncé dans la fiche mais absent de "
            f"<keywords> ; une recherche « {proto.lower()} » ne trouve pas Avash"
        )

# Winget décrit le même produit : une divergence de liste signale que l'un des
# deux canaux a été mis à jour sans l'autre. Les manifestes winget ne sont pas
# suivis par le dépôt : ils naissent de scripts/winget-manifeste.sh, après la
# publication, à partir des textes écrits dans le script. C'est donc ce texte
# source qui se compare à la fiche AppStream, un bloc par langue.
GENERATEUR = pathlib.Path("scripts/winget-manifeste.sh")


class Locale:
    """Texte d'un manifeste de langue, tel que le script l'écrira."""

    def __init__(self, nom, texte):
        self.name = nom
        self.texte = texte

    def read_text(self, encoding="utf-8"):
        return self.texte

    def __str__(self):
        return f"{GENERATEUR} ({self.name})"


source = GENERATEUR.read_text(encoding="utf-8") if GENERATEUR.is_file() else ""
locales = [
    Locale(f"winget.locale.{m.group(1)}.yaml", m.group(2))
    for m in re.finditer(
        r'^cat > "\$dossier/\$id\.locale\.([A-Za-z-]+)\.yaml" <<EOF\n(.*?)^EOF$',
        source,
        re.MULTILINE | re.DOTALL,
    )
]
if not locales:
    echecs.append(
        f"{GENERATEUR} n'écrit aucun manifeste de langue : aucun texte winget "
        f"à comparer à {METAINFO}"
    )


def bloc_description(texte):
    trouve = re.search(
        r"^Description:\s*\|-?\s*\n((?:[ \t]+.*(?:\n|$))+)", texte, re.MULTILINE
    )
    return trouve.group(1) if trouve else None


for locale in locales:
    texte = locale.read_text(encoding="utf-8")
    langue = locale.name.split(".locale.")[1].split(".yaml")[0].split("-")[0]
    court = re.search(r"^ShortDescription:\s*(.+)$", texte, re.MULTILINE)
    if court is None:
        echecs.append(f"{locale} : pas de ShortDescription")
    else:
        annonces = cites(court.group(1))
        for manquant in sorted(annonces - attendus_toutes_langues):
            echecs.append(
                f"{locale} annonce {manquant} alors que le résumé AppStream de "
                f"{METAINFO} ne le cite pas : les deux canaux divergent"
            )
        for manquant in sorted(attendus_toutes_langues - annonces):
            echecs.append(
                f"{METAINFO} annonce {manquant} alors que le ShortDescription de "
                f"{locale} ne le cite pas : les deux canaux divergent"
            )

    # Le texte long de winget est le pendant du corps de <description> : une
    # fonction ajoutée à l'un sans l'autre ne se verrait pas.
    long = bloc_description(texte)
    if long is None:
        echecs.append(f"{locale} : pas de bloc Description")
        continue
    if langue not in corps_par_langue:
        echecs.append(
            f"{locale} est en « {langue} » mais {METAINFO} n'a pas de "
            f"<description> dans cette langue : rien à comparer"
        )
        continue
    annonces = cites(long)
    for manquant in sorted(annonces - corps_par_langue[langue]):
        echecs.append(
            f"{locale} décrit {manquant} dans sa Description alors que les "
            f"paragraphes « {langue} » de {METAINFO} l'ignorent : la fiche de "
            f"la logithèque décrit un produit plus étroit que celui de winget"
        )
    for manquant in sorted(corps_par_langue[langue] - annonces):
        echecs.append(
            f"{METAINFO} décrit {manquant} en « {langue} » alors que la "
            f"Description de {locale} l'ignore : les deux canaux divergent"
        )

# L'enregistrement des sessions est coupé par défaut : tant qu'il l'est, aucun
# texte de présentation ne le dit permanent.
reglages = pathlib.Path("crates/avash/src/journal/reglages.rs").read_text(encoding="utf-8")
defaut = re.search(r"impl Default for Reglages \{.*?enregistrer: (true|false)", reglages, re.S)
if defaut is None:
    echecs.append("reglages.rs : valeur par défaut de l'enregistrement introuvable")
elif defaut.group(1) == "false":
    permanent = re.compile(
        r"toujours journalis|always logged|: chaque session SSH et série est journalisée"
        r"|: every SSH and serial session is logged",
        re.I,
    )
    for nom in (METAINFO, "README.md", "README.en.md", "site/index.html", "site/en/index.html"):
        texte = " ".join(pathlib.Path(nom).read_text(encoding="utf-8").replace("**", "").split())
        texte = texte.replace(" :", ":")
        for trouve in permanent.finditer(texte):
            echecs.append(f"{nom} dit l'enregistrement permanent (« {trouve.group()} »), il est coupé par défaut")

if echecs:
    for e in echecs:
        print("  ✗", e, file=sys.stderr)
    sys.exit(1)

print(
    "  ✓ description AppStream, mots-clés et winget couvrent "
    + ", ".join(sorted(annonces_fiche))
    + " ; la mention VeNCrypt reste conditionnelle"
)
PY
