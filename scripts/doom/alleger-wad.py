#!/usr/bin/env python3
"""Allège freedoom1.wad pour l'hôte « doom » d'Avash : premier épisode seul,
sons et musiques vidés (l'onglet n'a pas de son), démos des autres épisodes
remplacées par la première. Usage : alleger-wad.py entrée.wad sortie.wad"""
import re
import struct
import sys

CARTE = {"THINGS", "LINEDEFS", "SIDEDEFS", "VERTEXES", "SEGS", "SSECTORS",
         "NODES", "SECTORS", "REJECT", "BLOCKMAP"}


def main(entree: str, sortie: str) -> None:
    d = open(entree, "rb").read()
    assert d[:4] == b"IWAD", "IWAD attendu"
    n, table = struct.unpack("<II", d[4:12])
    lumps = []
    for i in range(n):
        pos, taille, nom = struct.unpack("<II8s", d[table + 16 * i: table + 16 * i + 16])
        lumps.append((nom.rstrip(b"\0").decode("ascii"), d[pos:pos + taille]))
    demo1 = next(c for nom, c in lumps if nom == "DEMO1")
    gardes = []
    episode = None  # épisode de la carte en cours de lecture
    for nom, contenu in lumps:
        if re.fullmatch(r"E\dM\d", nom):
            episode = nom[1]
        elif nom not in CARTE:
            episode = None
        if episode is not None and episode != "1":
            continue
        if re.fullmatch(r"DEMO[2-4]", nom):
            contenu = demo1
        elif nom.startswith(("D_", "DS", "DP")) and nom not in ("DSTRINGS",):
            contenu = b""
        gardes.append((nom, contenu))
    corps = bytearray()
    entrees = bytearray()
    for nom, contenu in gardes:
        entrees += struct.pack("<II8s", 12 + len(corps), len(contenu), nom.encode("ascii"))
        corps += contenu
    with open(sortie, "wb") as f:
        f.write(b"IWAD" + struct.pack("<II", len(gardes), 12 + len(corps)) + corps + entrees)
    print(f"{len(lumps)} -> {len(gardes)} lumps, {len(d)} -> {12 + len(corps) + len(entrees)} octets")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
