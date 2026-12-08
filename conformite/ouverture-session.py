#!/usr/bin/env python3
"""Ouvre une vraie session sur un xrdp en sécurité RDP standard.

Pourquoi cet outil : les autres contrôles des conteneurs s'arrêtent à l'écran
d'accueil de xrdp. Pour un transport qui chiffre lui-même chaque paquet
(MS-RDPBCGR §5.3), ce n'est pas assez : il faut que les frappes du mot de
passe arrivent intactes au serveur, que la session s'ouvre, que le serveur de
canaux (presse-papiers, son, lecteur) démarre et que le bureau se dessine, le
tout à travers RC4.

On tape donc le mot de passe du compte d'essai dans l'écran d'accueil, puis
Entrée, et l'on compte les trames reçues ensuite. La disposition est forcée
en français (`--layout fr`) pour que les codes de balayage envoyés donnent
les caractères voulus quelle que soit la machine. C'est l'appelant
(`conformite.sh`) qui lit dans le journal du serveur qu'une session s'est
ouverte, ou a été rejointe, à cet instant ; ce script dit seulement ce qu'il
a vu.

Sortie : « trames-après-entrée <n> ». Code 1 si le processus meurt, ou si le
bureau ne se dessine pas.
Dépend de python-websockets.

Usage : ouverture-session.py <port RDP>
Le serveur RDP est joint à CONFORMITE_HOTE (127.0.0.1 par défaut).
"""
import asyncio
import os
import subprocess
import sys
import time

import websockets

# Compte d'essai des conteneurs (voir scripts/conformite-rdp.sh).
SAISIE = "essai-mot-de-passe"
# Positions physiques des touches en AZERTY, en codes de balayage.
CODES = {"e": 0x12, "s": 0x1F, "a": 0x10, "i": 0x17, "m": 0x27, "o": 0x18,
         "t": 0x14, "d": 0x20, "p": 0x19, "-": 0x07}
ENTREE = 0x1C
# Après Entrée, le serveur doit redessiner : un bureau neuf en envoie des
# dizaines, une session déjà ouverte que l'on rejoint (second passage sur le
# même conteneur) quelques-unes, pleines. Ce seuil écarte seulement le cas où
# rien ne revient ; c'est le journal du serveur qui dit si la session est là.
TRAMES_ATTENDUES = 5


def touche(code, enfoncee):
    return bytes([4]) + code.to_bytes(2, "little") + bytes([1 if enfoncee else 0])


async def ecouter(ws, secondes, assez=None):
    """Accuse les trames pendant `secondes` (ou jusqu'à `assez`) et les compte."""
    trames = 0
    fin = time.monotonic() + secondes
    while time.monotonic() < fin and (assez is None or trames < assez):
        try:
            m = await asyncio.wait_for(ws.recv(), timeout=0.2)
        except asyncio.TimeoutError:
            continue
        except websockets.exceptions.ConnectionClosed:
            break
        if isinstance(m, (bytes, bytearray)) and m and m[0] in (2, 13):
            trames += 1
            await ws.send(bytes([6]))
    return trames


async def main():
    p = subprocess.Popen(
        ["rdp-sidecar/target/release/avash-rdp", "--host", os.environ.get("CONFORMITE_HOTE", "127.0.0.1"),
         "--port", sys.argv[1], "-u", "essai", "--securite-rdp-standard", "--layout", "fr",
         "--width", "1024", "--height", "768"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    # Le mot de passe donné au processus n'ouvre rien ici : xrdp le redemande
    # à son écran d'accueil, où on le tape.
    p.stdin.write("\n")
    p.stdin.flush()
    annonce = (p.stdout.readline() or "").split()
    if len(annonce) != 2:
        print("  le processus n'a annoncé aucun point de connexion", file=sys.stderr)
        p.kill()
        return 1
    try:
        async with websockets.connect(f"ws://127.0.0.1:{annonce[0]}", max_size=None) as ws:
            await ws.send(annonce[1].encode())
            await ecouter(ws, 3)  # l'écran d'accueil
            for c in SAISIE:
                await ws.send(touche(CODES[c], True))
                await ws.send(touche(CODES[c], False))
                await asyncio.sleep(0.03)
            await ws.send(touche(ENTREE, True))
            await ws.send(touche(ENTREE, False))
            trames = await ecouter(ws, 40, assez=TRAMES_ATTENDUES)
            trames += await ecouter(ws, 3)
        vivant = p.poll() is None
    finally:
        p.kill()
    if not vivant or trames < TRAMES_ATTENDUES:
        print(f"  trames-après-entrée={trames} vivant={vivant}", file=sys.stderr)
        return 1
    print(f"trames-après-entrée {trames}")
    return 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
