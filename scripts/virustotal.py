#!/usr/bin/env python3
"""Soumet les paquets d'une release à VirusTotal et relève le verdict.

    VIRUSTOTAL_API_KEY=… scripts/virustotal.py --json sortie.json <paquet>...

Pour chaque fichier : recherche par empreinte SHA256 ; s'il est inconnu,
envoi, puis attente de la fin de l'analyse. La sortie JSON porte, par
fichier, l'état, le nombre de moteurs, ceux qui le signalent, et le lien
public vers l'analyse (https://www.virustotal.com/gui/file/<sha256>), que
chacun peut rouvrir avec l'empreinte du fichier qu'il a téléchargé.

Ce contrôle INFORME, il ne bloque pas : le script sort toujours en 0.
Un binaire neuf et sans signature d'éditeur attire des faux positifs
heuristiques, et une panne du service ne doit pas retenir une release. Le
rapport publie le résultat tel quel, détections comprises ; sans clé, ou si
le service ne répond pas, il le dit (« non soumis », « erreur »,
« analyse en cours ») au lieu de se taire.

La clé ne sort jamais du script : ni dans la sortie, ni dans les messages
d'erreur. L'interface publique admet 4 requêtes par minute : une requête
toutes les 16 secondes.
"""

import hashlib
import http.client
import json
import os
import sys
import time
import urllib.error
import urllib.request
import uuid

API = "https://www.virustotal.com/api/v3"
PAS = 16  # secondes entre deux requêtes (quota public : 4 par minute)
ATTENTE_MAX = 25 * 60  # secondes laissées aux analyses pour se terminer
DIRECT_MAX = 32 * 1024 * 1024  # au-delà, l'envoi passe par une URL dédiée

_derniere = 0.0


def requete(cle, methode, url, corps=None, type_contenu=None):
    """Une requête cadencée ; renvoie (code HTTP, JSON ou None)."""
    global _derniere
    attente = _derniere + PAS - time.monotonic()
    if attente > 0:
        time.sleep(attente)
    _derniere = time.monotonic()
    r = urllib.request.Request(url, data=corps, method=methode)
    r.add_header("x-apikey", cle)
    r.add_header("accept", "application/json")
    if type_contenu:
        r.add_header("content-type", type_contenu)
    try:
        # nosemgrep: python.lang.security.audit.dynamic-urllib-use-detected.dynamic-urllib-use-detected -- adresses https fixes de l'API, construites ici
        with urllib.request.urlopen(r, timeout=600) as rep:
            return rep.status, json.load(rep)
    except urllib.error.HTTPError as e:
        return e.code, None


def sha256(chemin):
    h = hashlib.sha256()
    with open(chemin, "rb") as f:
        for bloc in iter(lambda: f.read(1 << 20), b""):
            h.update(bloc)
    return h.hexdigest()


def formulaire(chemin):
    limite = uuid.uuid4().hex
    with open(chemin, "rb") as f:
        contenu = f.read()
    nom = os.path.basename(chemin).replace('"', "")
    corps = (
        f'--{limite}\r\nContent-Disposition: form-data; name="file"; filename="{nom}"\r\n'
        "Content-Type: application/octet-stream\r\n\r\n"
    ).encode() + contenu + f"\r\n--{limite}--\r\n".encode()
    return corps, f"multipart/form-data; boundary={limite}"


def verdict(stats, resultats):
    signalements = sorted(
        moteur
        for moteur, r in (resultats or {}).items()
        if r.get("category") in ("malicious", "suspicious")
    )
    return {
        "etat": "analysé",
        "moteurs": sum(v for k, v in stats.items() if k in ("malicious", "suspicious", "undetected", "harmless")),
        "malveillant": stats.get("malicious", 0),
        "suspect": stats.get("suspicious", 0),
        "signalements": signalements,
    }


def main(argv):
    if len(argv) < 3 or argv[0] != "--json":
        print(f"usage : {sys.argv[0]} --json sortie.json <paquet>...", file=sys.stderr)
        return 2
    sortie, paquets = argv[1], sorted(argv[2:], key=os.path.basename)
    cle = os.environ.get("VIRUSTOTAL_API_KEY", "").strip()
    fiches = []
    for p in paquets:
        e = sha256(p)
        fiches.append({
            "fichier": os.path.basename(p),
            "sha256": e,
            "lien": f"https://www.virustotal.com/gui/file/{e}",
            "etat": "non soumis",
            "_chemin": p,
        })

    if not cle:
        print("Aucune clé VirusTotal : fichiers non soumis.")
    else:
        en_cours = {}
        for f in fiches:
            try:
                code, corps = requete(cle, "GET", f"{API}/files/{f['sha256']}")
                attributs = (corps or {}).get("data", {}).get("attributes", {})
                if code == 200 and attributs.get("last_analysis_results"):
                    f.update(verdict(attributs.get("last_analysis_stats", {}), attributs["last_analysis_results"]))
                    continue
                if code not in (200, 404):
                    f["etat"] = f"erreur (recherche : HTTP {code})"
                    continue
                url = f"{API}/files"
                if os.path.getsize(f["_chemin"]) > DIRECT_MAX:
                    code, corps = requete(cle, "GET", f"{API}/files/upload_url")
                    if code != 200:
                        f["etat"] = f"erreur (URL d'envoi : HTTP {code})"
                        continue
                    url = corps["data"]
                donnees, type_contenu = formulaire(f["_chemin"])
                code, corps = requete(cle, "POST", url, donnees, type_contenu)
                if code != 200:
                    f["etat"] = f"erreur (envoi : HTTP {code})"
                    continue
                en_cours[corps["data"]["id"]] = f
                f["etat"] = "analyse en cours"
                print(f"  envoyé : {f['fichier']}")
            except (OSError, ValueError, KeyError, http.client.HTTPException) as e:
                # Le type seul : un message d'erreur réseau peut citer l'URL.
                f["etat"] = f"erreur ({type(e).__name__})"

        echeance = time.monotonic() + ATTENTE_MAX
        while en_cours and time.monotonic() < echeance:
            for identifiant, f in list(en_cours.items()):
                try:
                    code, corps = requete(cle, "GET", f"{API}/analyses/{identifiant}")
                except (OSError, ValueError, http.client.HTTPException):
                    continue
                attributs = (corps or {}).get("data", {}).get("attributes", {})
                if code == 200 and attributs.get("status") == "completed":
                    f.update(verdict(attributs.get("stats", {}), attributs.get("results")))
                    del en_cours[identifiant]

    for f in fiches:
        del f["_chemin"]
        detail = ""
        if f["etat"] == "analysé":
            detail = f" : {f['malveillant'] + f['suspect']} signalement(s) sur {f['moteurs']} moteurs"
            if f["signalements"]:
                detail += " (" + ", ".join(f["signalements"]) + ")"
                print(f"::warning::VirusTotal : {f['fichier']}{detail}")
        print(f"  {f['fichier']} : {f['etat']}{detail}")
    with open(sortie, "w", encoding="utf-8") as fd:
        json.dump(fiches, fd, ensure_ascii=False, indent=2)
        fd.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
