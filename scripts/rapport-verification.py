#!/usr/bin/env python3
"""Assemble le rapport de vérification publié avec chaque release.

    scripts/rapport-verification.py --tag vX.Y.Z --depot proprietaire/depot \\
        --commit <sha> --execution <url> --date <ISO 8601> \\
        --paquets paquets.json --controles controles.json \\
        --antivirus antivirus.json --avis scripts/avis-acceptes.json \\
        --empreintes SHA256SUMS --dossier <sortie>

Écrit dans <sortie> :

- avash-<tag>-verification.md   : le rapport, à lire ;
- avash-<tag>-verification.json : les mêmes faits, pour un outil ;
- avash-<tag>.openvex.json      : les avis acceptés, au format OpenVEX.

Le script n'analyse rien : il met en forme ce que les contrôles ont produit
(scripts/verifier-paquets.py, scripts/virustotal.py, le job `verification`
de release.yml). Il refuse un paquet dont l'empreinte diffère entre deux
sources : le rapport doit décrire les fichiers publiés, pas d'autres.

Ce rapport dit quels contrôles automatiques ont tourné sur ces fichiers
précis, et avec quel résultat. Ce n'est pas un audit indépendant.
"""

import argparse
import json
import os
import sys

EXIGE = {
    "executable_independant_de_la_position": "adresses aléatoires (PIE)",
    "pile_non_executable": "pile non exécutable",
    "relro_complet": "RELRO complet",
    "recherche_de_bibliotheques_sure": "recherche de bibliothèques sûre",
    "aslr": "ASLR",
    "aslr_haute_entropie": "ASLR à haute entropie",
    "dep": "DEP",
}
RELEVE = {
    "canaris_de_pile": "canaris de pile",
    "control_flow_guard": "Control Flow Guard",
    "signature_de_code": "signature de code",
    "runtime_durci": "runtime durci",
}


def lire(chemin):
    with open(chemin, encoding="utf-8") as f:
        return json.load(f)


def oui_non(v):
    return "oui" if v else "non"


def markdown(r):
    tag, depot = r["version"], r["depot"]
    wf = f"{depot}/.github/workflows/release.yml"
    l = []
    a = l.append
    a(f"# Avash {tag[1:]} : rapport de vérification")
    a("")
    a("Ce rapport est produit par la chaîne de publication. Il dit quels contrôles")
    a("automatiques ont tourné sur les fichiers de cette version, et avec quel")
    a("résultat. Il est joint à la release, couvert par `SHA256SUMS` et attesté")
    a("avec les binaires. Ce n'est pas un audit indépendant.")
    a("")
    a("## Identité")
    a("")
    a(f"- Version : `{tag}`")
    a(f"- Commit : `{r['commit']}`")
    a(f"- Construction : {r['execution']}")
    a(f"- Date : {r['date']}")
    a("")
    a("## Paquets")
    a("")
    a("| Fichier | SHA256 |")
    a("| --- | --- |")
    for p in r["paquets"]:
        a(f"| `{p['fichier']}` | `{p['sha256']}` |")
    a("")
    a("## Binaires livrés")
    a("")
    a("Chaque paquet est ouvert tel qu'il se télécharge, et ses binaires lus un à")
    a("un. Une protection exigée absente arrête la publication ; les propriétés")
    a("relevées sont données telles quelles.")
    for p in r["paquets"]:
        a("")
        a(f"### `{p['fichier']}`")
        a("")
        a("| Binaire | Format | Protections exigées | Relevé | glibc exigée | Sans WebDriver |")
        a("| --- | --- | --- | --- | --- | --- |")
        for b in p["binaires"]:
            exige = ", ".join(EXIGE.get(k, k) for k in b["exige"])
            releve = ", ".join(f"{RELEVE.get(k, k)} : {oui_non(v)}" for k, v in b["releve"].items())
            glibc = b.get("glibc_maximale") or "sans objet"
            wd = oui_non(b["sans_webdriver"]) if "sans_webdriver" in b else "sans objet"
            a(f"| `{b['fichier']}` | {b['format']} | {exige} | {releve} | {glibc} | {wd} |")
    a("")
    a("## Contrôles avant publication")
    a("")
    a("Tous sont bloquants : la publication n'a lieu que s'ils réussissent.")
    a("")
    a("| Contrôle | Résultat | Détail |")
    a("| --- | --- | --- |")
    for c in r["controles"]:
        a(f"| {c['nom']} | {c['resultat']} | {c.get('detail', '')} |")
    a("")
    a("## Avis de sécurité acceptés")
    a("")
    if r["avis"]:
        a("Les dépendances portent ces avis connus. Chacun a été examiné ; aucun")
        a(f"n'atteint le code livré. Les mêmes faits sont dans `avash-{tag}.openvex.json`.")
        a("")
        a("| Avis | Paquet | Composant | Pourquoi Avash n'est pas touché |")
        a("| --- | --- | --- | --- |")
        for v in r["avis"]:
            a(f"| {v['id']} | {v['paquet']} | {v['composant']} | {v['explication']} |")
    else:
        a("Aucun avis accepté : les dépendances ne portent aucun avis connu.")
    a("")
    a("## Analyse antivirus (VirusTotal)")
    a("")
    a("Résultat à la date du rapport, donné tel quel. Un binaire neuf, sans")
    a("signature d'éditeur, peut attirer des détections heuristiques ; le lien")
    a("montre l'analyse à jour.")
    a("")
    a("| Fichier | Résultat | Analyse |")
    a("| --- | --- | --- |")
    for f in r["antivirus"]:
        if f["etat"] == "analysé":
            n = f["malveillant"] + f["suspect"]
            res = f"{n} signalement(s) sur {f['moteurs']} moteurs"
            if f["signalements"]:
                res += " : " + ", ".join(f["signalements"])
        else:
            res = f["etat"]
        a(f"| `{f['fichier']}` | {res} | [lien]({f['lien']}) |")
    a("")
    a("## Vérifier soi-même")
    a("")
    a("Depuis le dossier de téléchargement :")
    a("")
    a("```sh")
    a("# Le fichier est celui de la release.")
    a("sha256sum --ignore-missing -c SHA256SUMS")
    a("# Il a été construit par ce dépôt, à ce tag, par la chaîne de publication.")
    a(f"gh attestation verify <fichier> --repo {depot} \\")
    a(f"  --signer-workflow {wf} \\")
    a(f"  --source-ref refs/tags/{tag} --deny-self-hosted-runners")
    a("# Ce rapport aussi.")
    a(f"gh attestation verify avash-{tag}-verification.md --repo {depot} \\")
    a(f"  --signer-workflow {wf} \\")
    a(f"  --source-ref refs/tags/{tag} --deny-self-hosted-runners")
    a("```")
    a("")
    a(f"La nomenclature logicielle (`avash-{tag}.spdx.json`) liste les bibliothèques")
    a("embarquées. L'analyse antivirus se rouvre sur virustotal.com avec l'empreinte")
    a("SHA256 du fichier téléchargé.")
    a("")
    return "\n".join(l)


def openvex(r):
    tag, depot = r["version"], r["depot"]
    return {
        "@context": "https://openvex.dev/ns/v0.2.0",
        "@id": f"https://github.com/{depot}/releases/download/{tag}/avash-{tag}.openvex.json",
        "author": "Avash",
        "timestamp": r["date"],
        "version": 1,
        "statements": [
            {
                "vulnerability": {
                    "name": v["id"],
                    "@id": f"https://rustsec.org/advisories/{v['id']}.html",
                },
                "products": [{"@id": f"pkg:github/{depot}@{tag}"}],
                "status": v["statut"],
                "justification": v["justification"],
                "impact_statement": v["explication"],
            }
            for v in r["avis"]
        ],
    }


def main():
    p = argparse.ArgumentParser()
    for nom in ("tag", "depot", "commit", "execution", "date", "paquets", "controles", "antivirus", "avis", "empreintes", "dossier"):
        p.add_argument(f"--{nom}", required=True)
    a = p.parse_args()

    paquets = lire(a.paquets)
    antivirus = lire(a.antivirus)
    # Les deux sources décrivent les mêmes fichiers, aux mêmes empreintes.
    vus = {f["fichier"]: f["sha256"] for f in paquets}
    if vus != {f["fichier"]: f["sha256"] for f in antivirus}:
        print("::error::Les paquets vérifiés et les paquets soumis à l'antivirus diffèrent.")
        return 1
    # Et ce sont ceux de la release : chaque paquet est dans SHA256SUMS, sous
    # la même empreinte, et aucun paquet de SHA256SUMS n'a échappé au contrôle.
    publies = {}
    with open(a.empreintes, encoding="utf-8") as f:
        for ligne in f:
            empreinte, nom = ligne.split()
            if not nom.endswith(".spdx.json"):
                publies[nom.lstrip("*")] = empreinte
    if vus != publies:
        print("::error::Les paquets vérifiés ne sont pas ceux de SHA256SUMS.")
        return 1
    if not paquets or any(not f["binaires"] for f in paquets):
        print("::error::Rapport refusé : un paquet n'a aucun binaire vérifié.")
        return 1

    r = {
        "version": a.tag,
        "depot": a.depot,
        "commit": a.commit,
        "execution": a.execution,
        "date": a.date,
        "paquets": paquets,
        "controles": lire(a.controles),
        "avis": lire(a.avis)["avis"],
        "antivirus": antivirus,
    }
    os.makedirs(a.dossier, exist_ok=True)
    base = os.path.join(a.dossier, f"avash-{a.tag}")
    with open(f"{base}-verification.json", "w", encoding="utf-8") as f:
        json.dump(r, f, ensure_ascii=False, indent=2)
        f.write("\n")
    with open(f"{base}-verification.md", "w", encoding="utf-8") as f:
        f.write(markdown(r))
    with open(f"{base}.openvex.json", "w", encoding="utf-8") as f:
        json.dump(openvex(r), f, ensure_ascii=False, indent=2)
        f.write("\n")
    print(f"Rapport écrit : {base}-verification.md")
    return 0


if __name__ == "__main__":
    sys.exit(main())
