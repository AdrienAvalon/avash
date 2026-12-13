#!/usr/bin/env python3
"""Vérifie qu'un exécutable signé par Authenticode est exactement le binaire
non signé transmis, plus une signature valide du signataire attendu.

    authenticode-verifier.py --signataire NOM <non_signé> <signé> [<non_signé> <signé> ...]

Pour chaque paire :
  1. le non signé ne porte aucune signature (table des certificats vide) ;
  2. le signé ne diffère de lui que par ce qu'ajoute une signature : la somme
     de contrôle et l'entrée « sécurité » de l'en-tête, au plus 7 octets nuls
     d'alignement, puis la table des certificats, en fin de fichier ;
  3. `osslsigncode verify` accepte la signature (chaîne de confiance et
     horodatage, autorités de AUTHENTICODE_CAFILE, par défaut celles du
     système), et le premier certificat de signataire porte NOM.

Le service de signature reçoit le binaire par un artefact d'Actions, que tout
job de l'exécution peut remplacer : sans la règle 2, il signerait ce qu'on lui
a substitué, et la publication livrerait un binaire signé qui n'est pas celui
que la construction a vérifié.
"""
import os
import re
import struct
import subprocess
import sys

CAFILE = os.environ.get("AUTHENTICODE_CAFILE", "/etc/ssl/certs/ca-certificates.crt")


def champs(donnees, nom):
    """Positions de la somme de contrôle et de l'entrée « sécurité » d'un PE."""
    if donnees[:2] != b"MZ" or len(donnees) < 0x40:
        raise ValueError(f"{nom} : pas un exécutable PE (en-tête MZ absent)")
    pe = struct.unpack_from("<I", donnees, 0x3C)[0]
    if donnees[pe:pe + 4] != b"PE\0\0":
        raise ValueError(f"{nom} : signature PE absente")
    opt = pe + 24
    magie = struct.unpack_from("<H", donnees, opt)[0]
    if magie == 0x10B:
        repertoires = opt + 96
    elif magie == 0x20B:
        repertoires = opt + 112
    else:
        raise ValueError(f"{nom} : en-tête optionnel inconnu ({magie:#x})")
    nombre = struct.unpack_from("<I", donnees, repertoires - 4)[0]
    if nombre < 5:
        raise ValueError(f"{nom} : pas d'entrée « sécurité » dans les répertoires de données")
    securite = repertoires + 4 * 8
    return opt + 64, securite


def normaliser(donnees, somme, securite):
    d = bytearray(donnees)
    d[somme:somme + 4] = b"\0" * 4
    d[securite:securite + 8] = b"\0" * 8
    return bytes(d)


def comparer(non_signe, signe):
    a = open(non_signe, "rb").read()
    b = open(signe, "rb").read()
    somme, securite = champs(a, non_signe)
    if champs(b, signe) != (somme, securite):
        raise ValueError(f"{signe} : en-têtes différents de ceux de {non_signe}")
    if struct.unpack_from("<II", a, securite) != (0, 0):
        raise ValueError(f"{non_signe} : porte déjà une signature")
    debut, taille = struct.unpack_from("<II", b, securite)
    if taille == 0:
        raise ValueError(f"{signe} : aucune signature")
    if debut + taille != len(b):
        raise ValueError(f"{signe} : la table des certificats n'est pas en fin de fichier")
    if debut < len(a) or debut - len(a) > 7 or debut % 8 or b[len(a):debut].strip(b"\0"):
        raise ValueError(f"{signe} : le contenu ne s'arrête pas où s'arrête {non_signe} (octets ajoutés hors alignement)")
    if normaliser(a, somme, securite) != normaliser(b[:len(a)], somme, securite):
        raise ValueError(f"{signe} : contenu différent de {non_signe}")


def signataire(signe, attendu):
    r = subprocess.run(["osslsigncode", "verify", "-CAfile", CAFILE, "-TSA-CAfile", CAFILE, "-in", signe],
                       capture_output=True, text=True)
    sortie = r.stdout + r.stderr
    if r.returncode != 0:
        raise ValueError(f"{signe} : signature refusée par osslsigncode\n{sortie}")
    bloc = sortie.split("Signer's certificate:", 1)
    sujet = re.search(r"Subject:\s*(.+)", bloc[1]) if len(bloc) == 2 else None
    if not sujet or not re.search(rf"(?:^|[/,=]\s*){re.escape(attendu)}(?:$|[/,])", sujet.group(1).strip()):
        trouve = sujet.group(1).strip() if sujet else "aucun"
        raise ValueError(f"{signe} : signataire « {trouve} », attendu « {attendu} »")


def main(args):
    if len(args) < 4 or args[0] != "--signataire" or len(args[2:]) % 2:
        print(__doc__, file=sys.stderr)
        return 2
    attendu, paires = args[1], args[2:]
    echecs = 0
    for non_signe, signe in zip(paires[::2], paires[1::2]):
        try:
            comparer(non_signe, signe)
            signataire(signe, attendu)
            print(f"  ✓ {os.path.basename(signe)} : binaire transmis, signé par {attendu}")
        except (OSError, ValueError) as e:
            print(f"::error::{e}", file=sys.stderr)
            echecs += 1
    return 1 if echecs else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
