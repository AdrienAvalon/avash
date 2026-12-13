#!/usr/bin/env python3
"""Garde : rien d'autre que du HTML écrit dans le code n'entre dans le DOM
par `innerHTML`, `outerHTML`, `srcdoc` ou `insertAdjacentHTML` ; les autres
puits HTML (`setHTMLUnsafe`, `document.write`, `parseFromString`,
`createContextualFragment`) ne sont pas employés du tout.

Dans l'interface (web/*.ts, tests exclus), chacune de ces affectations ne peut
contenir que :
- des chaînes littérales (gabarits fixes, ou vide pour vider un élément) ;
- des appels `ic(...)` (icônes SVG du code) et `t(...)` (texte des
  dictionnaires, dont `t` échappe les variables pour le HTML) ;
- des `+` et des parenthèses qui les assemblent.

Toute autre valeur (un nom, un identifiant, un nombre reçu) passe par
`textContent` ou par des nœuds créés à la main : un oubli d'échappement ne peut
plus ouvrir d'injection de HTML.

Usage : innerhtml-sans-valeur.py [fichier...]   (défaut : web/*.ts hors tests)
        innerhtml-sans-valeur.py --auto-test    (la garde refuse bien ce qu'elle doit)
"""
import pathlib
import re
import sys

CIBLE = re.compile(r"\.(?:innerHTML|outerHTML|srcdoc)\s*\+?=(?!=)|\.insertAdjacentHTML\s*\(")
# Puits que l'interface n'emploie pas : tout usage est refusé.
PROSCRITS = re.compile(r"\.setHTMLUnsafe\s*\(|\bdocument\.write(?:ln)?\s*\(|\.parseFromString\s*\(|\.createContextualFragment\s*\(")
APPEL_PERMIS = re.compile(r"(?<![\w.$])(?:ic|t)\s*\(")


def fin_chaine(src, i):
    """Rend l'indice qui suit la chaîne « ' » ou « " » ouverte en i."""
    q = src[i]
    i += 1
    while i < len(src):
        if src[i] == "\\":
            i += 2
            continue
        if src[i] == q:
            return i + 1
        i += 1
    raise ValueError("chaîne non fermée")


def fin_appel(src, i):
    """i pointe sur « ( » : rend l'indice qui suit la « ) » appariée."""
    prof = 0
    while i < len(src):
        c = src[i]
        if c in "'\"":
            i = fin_chaine(src, i)
            continue
        if c == "`":
            i, _ = gabarit(src, i)
            continue
        if c == "(":
            prof += 1
        elif c == ")":
            prof -= 1
            if prof == 0:
                return i + 1
        i += 1
    raise ValueError("appel non fermé")


def gabarit(src, i):
    """i pointe sur « ` » : rend (indice après la « ` » fermante, [expressions])."""
    exprs = []
    i += 1
    while i < len(src):
        c = src[i]
        if c == "\\":
            i += 2
            continue
        if c == "`":
            return i + 1, exprs
        if src.startswith("${", i):
            j = i + 2
            prof = 1
            while prof:
                d = src[j]
                if d in "'\"":
                    j = fin_chaine(src, j)
                    continue
                if d == "`":
                    j, _ = gabarit(src, j)
                    continue
                prof += d == "{"
                prof -= d == "}"
                j += 1
            exprs.append(src[i + 2 : j - 1])
            i = j
            continue
        i += 1
    raise ValueError("gabarit non fermé")


def expression_permise(expr):
    """Une expression est permise si, appels ic()/t() et chaînes retirés, il ne
    reste que des « + », des parenthèses et des blancs."""
    reste = []
    i = 0
    while i < len(expr):
        c = expr[i]
        if c in "'\"":
            i = fin_chaine(expr, i)
            continue
        if c == "`":
            i, exprs = gabarit(expr, i)
            if not all(expression_permise(e) for e in exprs):
                return False
            continue
        m = APPEL_PERMIS.match(expr, i)
        if m and (i == 0 or not (expr[i - 1].isalnum() or expr[i - 1] in "_.$")):
            i = fin_appel(expr, m.end() - 1)
            continue
        reste.append(c)
        i += 1
    return re.fullmatch(r"[\s+()]*", "".join(reste)) is not None


def valeur_affectee(src, i, insertion):
    """Rend le texte de la valeur écrite : jusqu'au « ; » (ou fin de ligne sans
    suite) pour une affectation, jusqu'à la « ) » pour insertAdjacentHTML (son
    second argument)."""
    debut = i
    prof = 1 if insertion else 0
    while i < len(src):
        c = src[i]
        if c in "'\"":
            i = fin_chaine(src, i)
            continue
        if c == "`":
            i, _ = gabarit(src, i)
            continue
        if c in "([{":
            prof += 1
        elif c in ")]}":
            prof -= 1
            if insertion and prof == 0:
                args = src[debut:i]
                # Le premier argument (la position) est une chaîne : on le saute.
                k = 0
                while k < len(args) and args[k] in " \t\n":
                    k += 1
                if k < len(args) and args[k] in "'\"":
                    k = fin_chaine(args, k)
                return args[k:].lstrip().removeprefix(",")
            if prof < 0:
                return src[debut:i]
        elif c == ";" and prof == 0 and not insertion:
            return src[debut:i]
        i += 1
    return src[debut:i]


def en_commentaire(src, pos):
    """La cible est-elle sur une ligne de commentaire (`//`, ou `*` d'un bloc) ?
    Seule la valeur qui suit une cible est découpée : le reste du fichier
    (expressions régulières comprises) n'est jamais lu comme du code."""
    debut = src.rfind("\n", 0, pos) + 1
    tete = src[debut:pos].lstrip()
    return tete.startswith(("//", "*", "/*"))


def ecarts(nom, src):
    for m in PROSCRITS.finditer(src):
        if not en_commentaire(src, m.start()):
            ligne = src.count("\n", 0, m.start()) + 1
            yield f"{nom}:{ligne} : puits HTML proscrit dans l'interface : {m.group(0).strip('.( ')}"
    for m in CIBLE.finditer(src):
        if en_commentaire(src, m.start()):
            continue
        insertion = m.group(0).startswith(".insertAdjacentHTML")
        valeur = valeur_affectee(src, m.end(), insertion)
        if not expression_permise(valeur):
            ligne = src.count("\n", 0, m.start()) + 1
            yield f"{nom}:{ligne} : valeur hors gabarit, ic() ou t() : {' '.join(valeur.split())[:120]}"


ECHANTILLONS_REFUSES = [
    'el.innerHTML = `<b>${nom}</b>`;',
    'el.innerHTML = "<p>" + alias + "</p>";',
    'el.innerHTML = `<input data-id="${x.id}">`;',
    'el.innerHTML = `${ic("x")}${valeur}`;',
    'el.innerHTML += texte;',
    'el.outerHTML = html;',
    'el.insertAdjacentHTML("beforeend", `<li>${n}</li>`);',
    'el.innerHTML = tTexte("cle");',
    'el.innerHTML = `${t("a") + nom}`;',
    'el.innerHTML = x.t("cle");',
    'cadre.srcdoc = page;',
    'el.setHTMLUnsafe("<b>x</b>");',
    'document.write("<p>");',
    'new DOMParser().parseFromString(svg, "image/svg+xml");',
    'document.createRange().createContextualFragment(html);',
]
ECHANTILLONS_ADMIS = [
    'el.innerHTML = "";',
    'el.innerHTML = `<span class="a"></span>`;',
    'el.innerHTML = ic("folder");',
    'el.innerHTML = ic(ouvert ? "a" : "b");',
    'el.innerHTML = `<p>${t("cle", { n: liste.length })}</p>` +\n  `<p>${t(c ? "a" : "b")}</p>`;',
    'el.insertAdjacentHTML("beforeend", `<li>${t("x")}</li>`);',
    "// el.innerHTML = valeur;  (commentaire)\nel.innerHTML = '';",
    "const r = /[&<>\"']/g;\nel.innerHTML = ic(\"x\");",
]


def auto_test():
    rate = 0
    for s in ECHANTILLONS_REFUSES:
        if not list(ecarts("échantillon", s)):
            print(f"  ✗ la garde laisse passer : {s}", file=sys.stderr)
            rate += 1
    for s in ECHANTILLONS_ADMIS:
        e = list(ecarts("échantillon", s))
        if e:
            print(f"  ✗ la garde refuse à tort : {s} ({e[0]})", file=sys.stderr)
            rate += 1
    if rate:
        return 1
    print(f"  ✓ {len(ECHANTILLONS_REFUSES)} échantillons refusés, {len(ECHANTILLONS_ADMIS)} admis")
    return 0


def main(args):
    if args == ["--auto-test"]:
        return auto_test()
    racine = pathlib.Path(__file__).resolve().parents[2]
    fichiers = [pathlib.Path(a) for a in args] or sorted(
        p for p in (racine / "web").glob("*.ts") if ".test." not in p.name and not p.name.endswith(".d.ts")
    )
    trouves = []
    for f in fichiers:
        trouves += ecarts(str(f.relative_to(racine)) if f.is_absolute() else str(f), f.read_text(encoding="utf-8"))
    for e in trouves:
        print(f"  ✗ {e}", file=sys.stderr)
    if trouves:
        print("  Passer la valeur par textContent ou par des nœuds créés à la main.", file=sys.stderr)
        return 1
    print(f"  ✓ {len(fichiers)} fichiers : innerHTML sans valeur insérée")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
