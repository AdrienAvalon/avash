#!/usr/bin/env python3
"""Éprouve le renouvellement des clés RC4 contre un serveur xrdp.

Pourquoi cet outil : en sécurité RDP standard (MS-RDPBCGR §5.3.7.1), chaque
sens de la session change de clé tous les 4096 paquets. Une erreur dans ce
calcul ne se voit ni à la connexion ni sur une capture d'écran : la session
s'ouvre, s'affiche, puis meurt après quelques minutes d'usage, quand le
serveur ne sait plus lire ce qu'on lui envoie (ou l'inverse). Les tests
unitaires comparent notre calcul à une transcription de la spécification ;
seul un serveur dit si elle est lue comme lui la lit.

Le processus RDP annonce chaque renouvellement sur sa sortie d'erreur quand
AVASH_RDP_STANDARD_TRACE est posé. On tape donc dans l'écran d'accueil de
xrdp (une lettre, puis son effacement : chaque frappe coûte un paquet au
client et quelques-uns au serveur, qui redessine le champ) jusqu'à ce que
les DEUX sens aient renouvelé leur clé, puis on exige que le serveur
redessine encore : il a donc compris une frappe chiffrée sous la nouvelle
clé, et nous avons compris sa réponse.

Sortie : « émission <paquet> réception <paquet> trames-après <n> ». Code 1 si
l'un des deux renouvellements n'arrive pas, ou si la session ne répond plus.
Dépend de python-websockets.

Usage : renouvellement-cles.py <port RDP> [secondes au plus]
Le serveur RDP est joint à CONFORMITE_HOTE (127.0.0.1 par défaut).
"""
import asyncio
import os
import re
import subprocess
import sys
import tempfile
import time

import websockets

# Touche « Q » physique (un « a » en AZERTY, un « q » ailleurs : peu importe)
# et retour arrière, en codes de balayage.
LETTRE, EFFACER = 0x10, 0x0E
EMISSION = re.compile(r"clé d'émission renouvelée au paquet (\d+)")
RECEPTION = re.compile(r"clé de réception renouvelée au paquet (\d+)")


def touche(code, enfoncee):
    return bytes([4]) + code.to_bytes(2, "little") + bytes([1 if enfoncee else 0])


async def eprouver(port, jeton, journal, secondes):
    """Rend (paquet d'émission, paquet de réception, trames reçues après)."""
    emission = reception = None
    apres = 0
    async with websockets.connect(f"ws://127.0.0.1:{port}", max_size=None) as ws:
        await ws.send(jeton.encode())
        fin = time.monotonic() + secondes
        sursis = None
        while time.monotonic() < fin:
            # Une rafale de frappes, puis on écoute : le serveur redessine.
            for code in (LETTRE, EFFACER) * 8:
                await ws.send(touche(code, True))
                await ws.send(touche(code, False))
            try:
                while True:
                    m = await asyncio.wait_for(ws.recv(), timeout=0.02)
                    if isinstance(m, (bytes, bytearray)) and m and m[0] in (2, 13):
                        await ws.send(bytes([6]))
                        if sursis is not None:
                            apres += 1
            except asyncio.TimeoutError:
                pass
            except websockets.exceptions.ConnectionClosed:
                break
            texte = journal()
            e, r = EMISSION.search(texte), RECEPTION.search(texte)
            emission = int(e.group(1)) if e else None
            reception = int(r.group(1)) if r else None
            if emission is not None and reception is not None:
                # Les deux clés ont changé : encore deux secondes d'échanges
                # sous les nouvelles clés, et l'on compte ce qui revient.
                if sursis is None:
                    sursis = time.monotonic() + 2
                elif time.monotonic() >= sursis and apres > 0:
                    break
    return emission, reception, apres


async def main():
    port_rdp = sys.argv[1]
    secondes = float(sys.argv[2]) if len(sys.argv) > 2 else 120
    env = dict(os.environ, AVASH_RDP_STANDARD_TRACE="1")
    with tempfile.TemporaryFile() as erreurs:
        p = subprocess.Popen(
            ["rdp-sidecar/target/release/avash-rdp", "--host", os.environ.get("CONFORMITE_HOTE", "127.0.0.1"),
             "--port", port_rdp, "-u", "essai", "--securite-rdp-standard",
             "--width", "1024", "--height", "768"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=erreurs, text=True, env=env)
        # Sans mot de passe, xrdp reste sur son écran d'accueil, qui redessine
        # chaque frappe : avec, la session s'ouvrirait (INFO_AUTOLOGON) et
        # les frappes n'y produiraient plus de trafic.
        p.stdin.write("\n")
        p.stdin.flush()
        annonce = (p.stdout.readline() or "").split()

        def journal():
            erreurs.seek(0)
            return erreurs.read().decode("utf-8", "replace")

        if len(annonce) != 2:
            print("  le processus n'a annoncé aucun point de connexion", file=sys.stderr)
            print(journal()[-600:], file=sys.stderr)
            p.kill()
            return 1
        try:
            emission, reception, apres = await eprouver(int(annonce[0]), annonce[1], journal, secondes)
            vivant = p.poll() is None
        finally:
            p.kill()
        if emission is None or reception is None or apres == 0 or not vivant:
            print(f"  émission={emission} réception={reception} trames-après={apres} vivant={vivant}", file=sys.stderr)
            print(journal()[-600:], file=sys.stderr)
            return 1
        print(f"émission {emission} réception {reception} trames-après {apres}")
        return 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
