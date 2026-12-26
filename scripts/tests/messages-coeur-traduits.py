#!/usr/bin/env python3
"""Garde : chaque phrase française du Rust qui peut atteindre l'utilisateur a
sa traduction dans web/messages-coeur-en.ts, et chaque entrée de ce
dictionnaire correspond encore à une phrase du Rust.

Le cœur écrit en français, l'interface traduit à l'affichage
(web/messages-coeur.ts). Une phrase ajoutée ou retouchée sans sa traduction
s'afficherait en français dans une interface anglaise, sans que rien d'autre ne
le signale.

Ce qui est relevé, hors tests, dans crates/avash, crates/avash-ui, rdp-sidecar
et ses paquets portés :
- toute chaîne passée à une fabrique d'erreur (`bail!`, `context`, `Err`…) ;
- toute autre chaîne en français (accent, élision, ponctuation, mots courants).

Les trous (`{}`, `{nom}`, `{e:#}`) se comparent sans leur nom : la clé du
dictionnaire les écrit `{}`.

Ce qui en sort est dit ici, avec sa raison : journaux `tracing` (JOURNAUX),
fichiers, fonctions et phrases exceptés (EXCEPTIONS). Une exception qui ne sert
plus est refusée comme une traduction morte.

Côté front, une erreur de `invoke` ne s'affiche pas sans `messageCoeur` : voir
AFFICHAGE_BRUT.

Usage : messages-coeur-traduits.py              (la garde)
        messages-coeur-traduits.py --auto-test  (elle refuse bien ce qu'elle doit)
        messages-coeur-traduits.py --manquants  (les phrases à traduire, en JSON)
"""
import json
import pathlib
import re
import sys

RACINE = pathlib.Path(__file__).resolve().parents[2]
DICTIONNAIRE = "web/messages-coeur-en.ts"
SOURCES = ("crates/avash/src", "crates/avash-ui/src", "rdp-sidecar/src", "rdp-sidecar/vendor")
PORTES = "rdp-sidecar/vendor"

# Macros et méthodes dont le texte va au journal de l'application, ou à une
# panique : jamais à l'interface.
JOURNAUX = {
    "trace!", "debug!", "info!", "warn!", "error!", "event!", "instrument",
    "trace_span!", "debug_span!", "info_span!", "warn_span!", "error_span!",
    "expect", "panic!", "unreachable!", "assert!", "assert_eq!", "assert_ne!",
    "debug_assert!", "debug_assert_eq!",
}
# Fabriques d'erreur : leur texte est relevé même s'il ne paraît pas français.
FABRIQUES = {
    "bail!", "anyhow!", "ensure!", "context", "with_context", "map_err", "Err",
    "ok_or", "ok_or_else", "refus", "Refus", "echec", "pdu_other_err!",
}
CONTEXTES_RUST = {"context", "with_context"}

BOITE = "boîte native, déjà composée dans la langue de l'interface (paramètre `anglais`)"
DOCUMENT = "texte d'un document généré, qui a sa propre langue (`textes.rs`)"
EXPORT = "diagnostic exporté dans un fichier, écrit en français pour un rapport de bogue"
VOCABULAIRE = "mot reconnu dans une sortie de terminal, jamais affiché"
TRACE = "trace de mise au point, écrite seulement sous une variable d'environnement ou un mode de rejeu"

# (fichier, fonction ou None pour tout le fichier) : raison.
EXCEPTIONS = {
    ("crates/avash/src/bin/avash.rs", None): "binaire en ligne de commande, qui reste en français",
    ("crates/avash-ui/src/main.rs", None): "écrit sur la sortie d'erreur avant l'ouverture de la fenêtre",
    ("crates/avash-ui/src/lib.rs", "rapporter_echec_lancement"): "échec de lancement, avant toute interface",
    ("crates/avash/src/journal/doc/textes.rs", None): DOCUMENT,
    ("crates/avash/src/journal/doc/nettoyage.rs", "tronquee"): DOCUMENT,
    ("crates/avash/src/journal/doc/bandeau.rs", "bandeau_svg"): DOCUMENT,
    ("crates/avash/src/journal/doc/masquage.rs", "nom_secret"): VOCABULAIRE,
    ("crates/avash/src/journal/doc/masquage.rs", "etiquette_secrete"): VOCABULAIRE,
    ("crates/avash/src/journal/secrets_terminal.rs", "est_signalement_de_focus"): VOCABULAIRE,
    ("crates/avash-ui/src/cle_hote.rs", "boite_question"): BOITE,
    ("crates/avash-ui/src/pret_agent.rs", "boite"): BOITE,
    ("crates/avash-ui/src/commands/terminal_local.rs", "boite"): BOITE,
    ("crates/avash-ui/src/suivi_secret.rs", "boite"): BOITE,
    ("crates/avash-ui/src/reprise_journal.rs", "boite"): BOITE,
    ("crates/avash-ui/src/vnc_clair.rs", "boite_question"): BOITE,
    ("crates/avash-ui/src/vnc_clair.rs", "boite_retenir"): BOITE,
    ("crates/avash-ui/src/rdp_standard.rs", "avertissement_cle_courte"): BOITE,
    ("crates/avash-ui/src/rdp_standard.rs", "boite_question"): BOITE,
    ("crates/avash-ui/src/rdp_standard.rs", "boite_retenir"): BOITE,
    ("crates/avash-ui/src/rdp.rs", "boutons_consentement"): BOITE,
    ("crates/avash-ui/src/rdp_reception.rs", "taille_annoncee"): BOITE,
    ("crates/avash-ui/src/rdp_reception.rs", "texte_consentement"): BOITE,
    ("crates/avash-ui/src/commands/journal_doc.rs", "avertissement_mots_de_passe"):
        "boîte native, composée dans la langue du document",
    ("crates/avash-ui/src/commands/diagnostic.rs", "variables_rapportees"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "collecter"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "session_windows_texte"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "session_graphique_unix"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "emballage"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "config_ssh"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "bureaux"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "tunnels"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "sidecar"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "agent"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "agent_windows_texte"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "composer"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "rapport"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "valeur_publique"): EXPORT,
    ("crates/avash-ui/src/commands/diagnostic.rs", "distribution_publique"): EXPORT,
    ("crates/avash-ui/src/journal.rs", "dernieres_lignes"): EXPORT,
    ("rdp-sidecar/src/egfx.rs", "inspecter_progressif"): TRACE,
    ("rdp-sidecar/src/egfx.rs", "inspecter_clearcodec"): TRACE,
    ("rdp-sidecar/src/egfx.rs", "journaliser"): TRACE,
    ("rdp-sidecar/src/magnetoscope.rs", None): TRACE,
}

FRAGMENT = "fragment cherché dans un message, jamais affiché seul"
DEBOGAGE = "forme `Debug` d'une structure, jamais affichée"
INTERNE = "clé interne (une boîte de confirmation à la fois), jamais affichée"
ANGLAIS = "déjà en anglais"
FILTRE = "nom d'un filtre de fichiers dans une boîte native, que le front ne voit pas"

# Phrases exceptées une à une, sous leur forme sans nom de trou : raison.
PHRASES_EXCEPTEES = {
    "ne porte pas l'identifiant": FRAGMENT,
    "absente du trousseau": FRAGMENT,
    "types de sécurité inconnus": FRAGMENT,
    " LA CLÉ D'HÔTE A CHANGÉ pour ": FRAGMENT,
    "Nouvelle empreinte présentée :\n": FRAGMENT,
    "Ancienne clé : ligne ": FRAGMENT,
    "<{} octets masqués>": DEBOGAGE,
    "<masqué>": DEBOGAGE,
    "Tuiles({} en cours d'affinage)": DEBOGAGE,
    "clé {}:{}": INTERNE,
    "réception {}": INTERNE,
    "CredSSP": ANGLAIS,
    "write all": ANGLAIS,
    "read frame by hint": ANGLAIS,
    "Archive zip chiffrée (AES-256)": FILTRE,
    "Clé du journal Avash": FILTRE,
    "Host {}": "directive de ~/.ssh/config citée telle quelle",
    "Téléchargements": "nom du dossier de l'ordinateur, traduit par le système",
    "au revoir": "motif de déconnexion envoyé au serveur SSH",
    "AVASH_E2E_DOSSIER_DOC ne désigne pas un dossier absolu existant": "suite de bout en bout seulement",
    "AVASH_E2E_TERMINAL_LOCAL ne vaut pas 1": "suite de bout en bout seulement",
    "[ligne de trace retirée : elle contenait le mot de passe]\n": "écrite dans le fichier de traces",
    "rejeu : {} acceptés, {} graphiques refusés, {} hors périmètre, {} rectangles, empreinte {}": TRACE,
    "image : {} ({}×{})": TRACE,
    "capture : {}": TRACE,
    "affichage : {}": TRACE,
    "canaux statiques : dvc={} clip={} io={} user={}": TRACE,
    "egfx : {} [{}] ({} o) {}": TRACE,
    " lignes omises": DOCUMENT,
    "affichage : suspension {}, rafraîchissement {}": TRACE,
    "enregistrement : {} (0600, plafond {} octets)": TRACE,
}


class Refus(Exception):
    """Une source ou un dictionnaire que la garde ne sait pas lire."""


# ---------- Lecture du Rust ----------

CHAINE_BRUTE = re.compile(r'(b|c)?r(#*)"')
CHAINE = re.compile(r'(b|c)?"')
CARACTERE = re.compile(r"b?'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'")
DUREE_DE_VIE = re.compile(r"'\w+")
MOT = re.compile(r"(?:r#)?[^\W\d]\w*")
NOMBRE = re.compile(r"\d\w*(?:\.\d\w*)?")
ECHAPPEMENT = re.compile(r"\\(u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)", re.S)
SIMPLES = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def sans_echappement(s):
    """Le texte d'une chaîne Rust : suites de ligne recollées, échappements lus."""
    def lire(m):
        g = m.group(1)
        if g[0] == "u" and len(g) > 1:
            return chr(int(g[2:-1].replace("_", ""), 16))
        if g[0] == "x" and len(g) > 1:
            return chr(int(g[1:], 16))
        return SIMPLES[g]

    return ECHAPPEMENT.sub(lire, re.sub(r"\\\r?\n\s*", "", s))


def lexemes(src):
    """Rend la suite des (genre, texte, position), commentaires retirés."""
    i, n, suite = 0, len(src), []
    while i < n:
        c = src[i]
        if c.isspace():
            i += 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            prof, i = 1, i + 2
            while prof and i < n:
                if src.startswith("/*", i):
                    prof, i = prof + 1, i + 2
                elif src.startswith("*/", i):
                    prof, i = prof - 1, i + 2
                else:
                    i += 1
        elif m := CHAINE_BRUTE.match(src, i):
            fin = '"' + m.group(2)
            j = src.index(fin, m.end())
            if not m.group(1):
                suite.append(("chaine", src[m.end():j], i))
            i = j + len(fin)
        elif m := CHAINE.match(src, i):
            j = m.end()
            while src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            if not m.group(1):
                suite.append(("chaine", sans_echappement(src[m.end():j]), i))
            i = j + 1
        elif m := CARACTERE.match(src, i) or DUREE_DE_VIE.match(src, i):
            i = m.end()
        elif m := MOT.match(src, i):
            suite.append(("mot", m.group(0), i))
            i = m.end()
        elif m := NOMBRE.match(src, i):
            i = m.end()
        else:
            suite.append(("signe", c, i))
            i += 1
    return suite


def fin_groupe(suite, i):
    """i suit un signe ouvrant : rend l'indice qui suit le signe fermant."""
    prof = 1
    while prof:
        genre, texte, _ = suite[i]
        if genre == "signe":
            prof += texte in "([{"
            prof -= texte in ")]}"
        i += 1
    return i


def est_de_test(attribut):
    s = " ".join(t for _, t, _ in attribut)
    return s == "test" or s.endswith(":: test") or s.startswith(
        ("cfg ( test )", "cfg ( all ( test", "cfg ( any ( test"))


def sans_tests(suite):
    """Retire les éléments sous `#[cfg(test)]` et `#[test]`, et les attributs
    (sauf `#[error("…")]`, dont le texte s'affiche)."""
    garde, i, n = [], 0, len(suite)

    def attribut(k):
        """Rend (début, fin) de l'attribut ouvert en k, ou None."""
        if suite[k][:2] != ("signe", "#"):
            return None
        d = k + 1 + (k + 1 < n and suite[k + 1][1] == "!")
        if d >= n or suite[d][:2] != ("signe", "["):
            return None
        return d + 1, fin_groupe(suite, d + 1)

    while i < n:
        a = attribut(i)
        if a is None:
            garde.append(suite[i])
            i += 1
            continue
        corps = suite[a[0]:a[1] - 1]
        i = a[1]
        if not est_de_test(corps):
            if corps and corps[0][1] == "error":
                garde += corps
            continue
        while i < n and (a := attribut(i)):
            i = a[1]
        # L'élément finit au premier « ; » ou « , » hors groupe, ou au bloc.
        while i < n:
            genre, texte, _ = suite[i]
            if genre == "signe" and texte in ")]}":
                break
            i += 1
            if genre == "signe" and texte in "([{":
                i = fin_groupe(suite, i)
                if texte == "{":
                    break
            elif genre == "signe" and texte in ";,":
                break
    return garde


def chaines(src):
    """Rend les (texte, ligne, appels englobants, fonction) d'un source Rust."""
    suite = sans_tests(lexemes(src))
    pile, fonction, trouvees = [], None, []
    for k, (genre, texte, pos) in enumerate(suite):
        if genre == "mot" and texte == "fn" and k + 1 < len(suite):
            fonction = suite[k + 1][1]
        elif genre == "signe" and texte in "([{":
            nom = ""
            if k > 1 and suite[k - 1][1] == "!":
                nom = suite[k - 2][1] + "!"
            elif k and texte == "(" and suite[k - 1][0] == "mot":
                nom = suite[k - 1][1]
            pile.append(nom)
        elif genre == "signe" and texte in ")]}":
            if pile:
                pile.pop()
        elif genre == "chaine":
            appels = [x for x in pile if x][-3:]
            trouvees.append((texte, src.count("\n", 0, pos) + 1, appels, fonction))
    return trouvees


# ---------- Ce qui doit être traduit ----------

TROU = re.compile(r"\{\{|\}\}|\{[^{}]*\}")
# Accent, élision, ou espace devant une ponctuation double.
FORT = re.compile(r"[àâçéèêëîïôùûœ«»]|\b(?:[ldnsqcj]|qu)['’][a-zé]|[a-z)] [:;?!](?: |$)", re.I)
COURANTS = re.compile(
    r"\b(?:le|la|les|un|une|des|du|de|au|aux|et|ou|est|sont|pas|ne|sur|pour|par|avec|sans|dans|ce|cette|ces|"
    r"votre|vous|nom|impossible|introuvable|illisible|invalide|refus|lecture|ouverture|fichier|dossier|serveur|"
    r"poste|vide|octets|lignes|mot|passe|en|que|qui|plus|aucun|aucune|inconnu|inconnue)\b", re.I)


def forme(texte):
    """La phrase, trous anonymes : la clé du dictionnaire."""
    return TROU.sub(lambda m: m.group(0) if m.group(0) in ("{{", "}}") else "{}", texte)


def a_traduire(texte, appels, porte):
    nu, garni = TROU.sub("", texte), TROU.sub("x", texte)
    if set(appels) & JOURNAUX or not re.search(r"[^\W\d_]{2,}", re.sub(r"\[AVASH_\w+\]", "", nu)):
        return False
    if FORT.search(garni):
        return True
    if porte:  # l'amont est en anglais : seules nos phrases comptent
        return len({m.lower() for m in COURANTS.findall(nu)}) > 1
    if set(appels) & FABRIQUES:
        return True
    return " " in nu.strip() and COURANTS.search(nu) is not None and not re.search(r"\b(?:the|of|is|to)\b", nu)


def sources():
    for base in SOURCES:
        for p in sorted((RACINE / base).rglob("*.rs")):
            r = p.relative_to(RACINE)
            if p.stem.startswith("test") or p.stem.endswith("_tests") or {"testutil", "tests_lib", "tests", "benches", "examples"} & set(r.parts):
                continue
            yield r.as_posix(), p.read_text(encoding="utf-8")


def relever(fichiers):
    """Rend (toutes les formes, {forme: [lieu, …]} à traduire, formes de
    contexte, exceptions qui ont servi)."""
    toutes, requises, contextes, servies = set(), {}, set(), set()
    for nom, src in fichiers:
        for texte, ligne, appels, fonction in chaines(src):
            f = forme(texte)
            toutes.add(f)
            if not a_traduire(texte, appels, nom.startswith(PORTES)):
                continue
            exceptee = next((c for c in ((nom, None), (nom, fonction)) if c in EXCEPTIONS), None)
            if exceptee is None and f in PHRASES_EXCEPTEES:
                exceptee = f
            if exceptee is not None:
                servies.add(exceptee)
                continue
            requises.setdefault(f, []).append(f"{nom}:{ligne}")
            if set(appels) & CONTEXTES_RUST:
                contextes.add(f)
    return toutes, requises, contextes, servies


# ---------- Lecture du dictionnaire ----------

ENTREE = re.compile(r'^  ("(?:[^"\\]|\\.)*"): ("(?:[^"\\]|\\.)*"),$')
TROU_EN = re.compile(r"\{(\d*)(?::([a-zA-Z]))?\}")
GENRES = set("nsdhpmM")


def dictionnaire(src):
    """Rend {table: {clé: traduction}} : une entrée par ligne, en chaînes JSON."""
    tables, courante = {}, None
    for no, ligne in enumerate(src.split("\n"), 1):
        if m := re.match(r"export const (\w+): Record<string, string> = \{$", ligne):
            courante = tables.setdefault(m.group(1), {})
        elif ligne == "};":
            courante = None
        elif courante is not None and ligne.strip() and not ligne.lstrip().startswith("//"):
            m = ENTREE.match(ligne)
            if not m:
                raise Refus(f"{DICTIONNAIRE}:{no} : entrée illisible (une par ligne, entre guillemets doubles)")
            cle, valeur = json.loads(m.group(1)), json.loads(m.group(2))
            if any(cle in t for t in tables.values()):
                raise Refus(f"{DICTIONNAIRE}:{no} : clé en double : {cle!r}")
            courante[cle] = valeur
    if set(tables) != {"CONTEXTES", "MESSAGES"}:
        raise Refus(f"{DICTIONNAIRE} : tables attendues CONTEXTES et MESSAGES, lues {sorted(tables)}")
    return tables


def defaut_de_traduction(cle, valeur):
    """Ce qui cloche dans une traduction, ou None."""
    trous = cle.replace("{{", "").replace("}}", "").count("{}")
    cites, suivant = [], 0
    for m in TROU_EN.finditer(valeur.replace("{{", "").replace("}}", "")):
        if m.group(2) and m.group(2) not in GENRES:
            return f"genre de trou inconnu « {m.group(2)} »"
        cites.append(int(m.group(1)) if m.group(1) else suivant)
        suivant += 1
    if sorted(cites) != list(range(trous)):
        return f"{trous} trous dans la phrase, la traduction cite {cites}"
    if cle.count("\n") != valeur.count("\n"):
        return "les retours à la ligne ne concordent pas"
    if FORT.search(TROU_EN.sub("x", valeur)):
        return "la traduction contient du français"
    return None


def verifier(fichiers, src_dictionnaire):
    toutes, requises, contextes, servies = relever(fichiers)
    tables = dictionnaire(src_dictionnaire)
    connues = tables["CONTEXTES"] | tables["MESSAGES"]
    for f, lieux in sorted(requises.items()):
        if f not in connues:
            yield f"{lieux[0]} : sans traduction dans {DICTIONNAIRE} : {f!r}"
    for f in sorted(contextes & set(tables["MESSAGES"])):
        yield f"{requises[f][0]} : contexte anyhow, à ranger dans CONTEXTES (une cause le suit) : {f!r}"
    for f, v in connues.items():
        if f not in toutes:
            yield f"{DICTIONNAIRE} : ne correspond plus à aucune phrase du Rust : {f!r}"
        elif d := defaut_de_traduction(f, v):
            yield f"{DICTIONNAIRE} : {d} : {f!r}"
    for e in [*EXCEPTIONS, *PHRASES_EXCEPTEES]:
        if e not in servies:
            yield f"exception qui ne sert plus : {e!r}"


# ---------- Le front ----------

# Une erreur attrapée montrée telle quelle : elle passe par `messageCoeur`.
AFFICHAGE_BRUT = re.compile(
    r"(?:\be: |notifyErreur\(|\bnotify\(|keyFeedback\(|\.textContent = )String\((?:e|ex|err|fe)\)")


def affichages_bruts(nom, src):
    for no, ligne in enumerate(src.split("\n"), 1):
        if AFFICHAGE_BRUT.search(ligne) and not ligne.lstrip().startswith(("//", "*")):
            yield f"{nom}:{no} : erreur affichée sans messageCoeur() : {ligne.strip()[:110]}"


def front():
    for p in sorted((RACINE / "web").glob("*.ts")):
        if ".test." not in p.name and not p.name.endswith(".d.ts"):
            yield p.relative_to(RACINE).as_posix(), p.read_text(encoding="utf-8")


# ---------- Auto-test ----------

RUST = '''
//! « Commentaire » jamais relevé.
fn a() -> Result<()> { bail!("Port occupe") }
fn b() { f().with_context(|| format!("Lecture de {}", p.display()))?; }
fn c() { tracing::warn!("journal refusé : {e}"); }
#[cfg(test)]
mod t { fn d() { bail!("Une phrase \\
  de test"); } }
fn e() -> String { format!("clé {nom:?} déjà là, \\
    {{gardée}}") }
#[error("Le serveur n'offre rien.")]
struct X;
const Y: &str = "nothing to translate";
'''
EN_JUSTE = '''export const CONTEXTES: Record<string, string> = {
  "Lecture de {}": "Reading {}",
};
export const MESSAGES: Record<string, string> = {
  // un commentaire
  "Port occupe": "Port in use",
  "clé {} déjà là, {{gardée}}": "key {} already there, {{kept}}",
  "Le serveur n'offre rien.": "The server offers nothing.",
};
'''
# (ce qui est changé, par quoi, ce que la garde doit en dire)
MUTATIONS = [
    ('  "Port occupe": "Port in use",\n', "", "sans traduction"),
    ('  "Le serveur n\'offre rien.": "The server offers nothing.",\n', "", "sans traduction"),
    ('"Lecture de {}": "Reading {}"', '"Lecture du {}": "Reading {}"', "ne correspond plus"),
    ("Reading {}", "Reading", "la traduction cite"),
    ("Reading {}", "Reading {:z}", "genre de trou inconnu"),
    ("Port in use", "Port occupé", "contient du français"),
    ("Port in use", "Port\\nin use", "retours à la ligne"),
    ('  "Port occupe"', '  "Lecture de {}": "x {}",\n  "Port occupe"', "clé en double"),
    ('  "Port occupe": "Port in use",', "  'Port occupe': 'Port in use',", "entrée illisible"),
    ('  "Lecture de {}": "Reading {}",\n', "", "sans traduction"),
]


def auto_test():
    exceptions, EXCEPTIONS_SAUVEES = dict(EXCEPTIONS), dict(PHRASES_EXCEPTEES)
    EXCEPTIONS.clear()
    PHRASES_EXCEPTEES.clear()
    rates = []

    def dire(src_rust, src_en):
        try:
            return list(verifier([("crates/avash/src/x.rs", src_rust)], src_en))
        except Refus as e:
            return [str(e)]

    try:
        if e := dire(RUST, EN_JUSTE):
            rates.append(f"refuse à tort un dictionnaire juste : {e}")
        for avant, apres, attendu in MUTATIONS:
            assert avant in EN_JUSTE, avant
            if not any(attendu in e for e in dire(RUST, EN_JUSTE.replace(avant, apres))):
                rates.append(f"laisse passer {avant!r} -> {apres!r}")
        deplacee = EN_JUSTE.replace('  "Lecture de {}": "Reading {}",\n', "").replace(
            '  // un commentaire', '  "Lecture de {}": "Reading {}",')
        if not any("CONTEXTES" in e for e in dire(RUST, deplacee)):
            rates.append("laisse passer un contexte rangé dans MESSAGES")
        EXCEPTIONS[("crates/avash/src/x.rs", "absente")] = "essai"
        if not any("exception qui ne sert plus" in e for e in dire(RUST, EN_JUSTE)):
            rates.append("laisse passer une exception morte")
        for brut in ('notifyErreur(tTexte("cle", { e: String(e) }));', "notifyErreur(String(err));", "x.textContent = String(e);"):
            if not list(affichages_bruts("x.ts", brut)):
                rates.append(f"laisse passer {brut!r}")
        if list(affichages_bruts("x.ts", 'notifyErreur(tTexte("cle", { e: messageCoeur(e) }));\nconst msg = String(e);')):
            rates.append("refuse à tort un affichage traduit")
    finally:
        EXCEPTIONS.clear()
        EXCEPTIONS.update(exceptions)
        PHRASES_EXCEPTEES.update(EXCEPTIONS_SAUVEES)
    for r in rates:
        print(f"  ✗ auto-test : la garde {r}", file=sys.stderr)
    if not rates:
        print(f"  ✓ auto-test : {len(MUTATIONS) + 5} écarts refusés")
    return 1 if rates else 0


def main(args):
    if args == ["--auto-test"]:
        return auto_test()
    src = (RACINE / DICTIONNAIRE)
    if args == ["--manquants"]:
        _, requises, contextes, _ = relever(sources())
        tables = dictionnaire(src.read_text(encoding="utf-8")) if src.exists() else {"CONTEXTES": {}, "MESSAGES": {}}
        connues = tables["CONTEXTES"] | tables["MESSAGES"]
        json.dump([{"phrase": f, "contexte": f in contextes, "lieux": l} for f, l in requises.items() if f not in connues],
                  sys.stdout, ensure_ascii=False, indent=1)
        return 0
    try:
        texte = src.read_text(encoding="utf-8")
        trouves = list(verifier(sources(), texte))
        nombre = sum(len(t) for t in dictionnaire(texte).values())
    except Refus as e:
        trouves, nombre = [str(e)], 0
    for nom, s in front():
        trouves += affichages_bruts(nom, s)
    for t in trouves:
        print(f"  ✗ {t}", file=sys.stderr)
    if trouves:
        return 1
    print(f"  ✓ {nombre} phrases du Rust traduites, aucune morte")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
