#!/usr/bin/env python3
"""Mesure le trafic de trames RDP en se branchant comme le fait l'interface.

Pourquoi cet outil : une **union englobante** des zones modifiées fait de deux
poussières aux coins opposés un rectangle plein écran. Ni les tests unitaires,
qui ne regardent pas le fil, ni l'interface ne le montrent ; seule la mesure
du trafic le révèle.

Contre un xrdp, même parcours de souris, 20 secondes :

    union englobante   6 trames,  6 rectangles, 8,39 Mo
    fusion sélective   9 trames, 20 rectangles, 4,36 Mo

Moitié moins d'octets, et davantage de trames livrées.

Sortie : « trames rectangles octets ». Code 1 si rien n'a été reçu.
Dépend de python-websockets.

Usage : mesure-trames.py <port RDP> <secondes> [options du processus…]
Sans options, le processus est lancé avec --sans-nla (les xrdp de test ne
font pas NLA) ; les options données le remplacent, par exemple
--securite-rdp-standard pour un serveur qui ne parle que l'ancienne sécurité.
Le serveur RDP est joint à CONFORMITE_HOTE (127.0.0.1 par défaut ; « docker » dans
un job de CI où les conteneurs tournent dans un démon à part). Le processus, lui, est
toujours local.
"""
import asyncio
import os
import subprocess
import sys
import time

import websockets

COINS = [(60, 60), (1200, 60), (1200, 740), (60, 740), (640, 400)]


async def mesurer(port, token, secondes):
    total = trames = rects = 0
    async with websockets.connect(f"ws://127.0.0.1:{port}", max_size=None) as ws:
        await ws.send(token.encode())  # binaire, comme l'interface
        fin = time.monotonic() + secondes
        i, prochain = 0, time.monotonic()
        while time.monotonic() < fin:
            if time.monotonic() >= prochain:
                # Animer la session : sans mouvement, un bureau au repos
                # n'envoie presque rien et la mesure ne dit rien.
                x, y = COINS[i % len(COINS)]
                i += 1
                prochain = time.monotonic() + 0.4
                await ws.send(bytes([1]) + x.to_bytes(2, "little") + y.to_bytes(2, "little"))
            try:
                m = await asyncio.wait_for(ws.recv(), timeout=0.3)
            except (asyncio.TimeoutError, websockets.exceptions.ConnectionClosed):
                continue
            if not isinstance(m, (bytes, bytearray)) or not m:
                continue
            if m[0] == 2:      # trame à un seul rectangle
                total, trames, rects = total + len(m), trames + 1, rects + 1
                await ws.send(bytes([6]))
            elif m[0] == 13:   # trame à plusieurs rectangles
                total, trames, rects = total + len(m), trames + 1, rects + m[1]
                await ws.send(bytes([6]))
    return total, trames, rects


async def main():
    port_rdp, secondes = sys.argv[1], float(sys.argv[2])
    # Le processus RDP lit le mot de passe sur l'entrée standard (première
    # ligne), jamais en argument. L'entrée reste ouverte ensuite : sa fin
    # signifie « l'interface a disparu » et fait sortir le processus.
    p = subprocess.Popen(
        ["rdp-sidecar/target/release/avash-rdp", "--host", os.environ.get("CONFORMITE_HOTE", "127.0.0.1"),
         "--port", port_rdp,
         "-u", "essai", *(sys.argv[3:] or ["--sans-nla"]),
         "--width", "1280", "--height", "800"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    # Sans mot de passe, xrdp reste sur sa mire de connexion : la scène
    # mesurée est la même d'une fois sur l'autre (le mot de passe ouvrirait la
    # session, INFO_AUTOLOGON, et la mesure dépendrait du bureau).
    p.stdin.write("\n")
    p.stdin.flush()
    annonce = (p.stdout.readline() or "").split()
    if len(annonce) != 2:
        print("  le processus n'a annoncé aucun point de connexion", file=sys.stderr)
        p.kill()
        return 1
    port, token = annonce
    try:
        total, trames, rects = await mesurer(int(port), token, secondes)
    finally:
        p.kill()
    if trames == 0:
        print("  aucune trame reçue", file=sys.stderr)
        return 1
    print(f"{trames} {rects} {total}")
    return 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
