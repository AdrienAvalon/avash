#!/usr/bin/env python3
"""Vérifie qu'un bureau distant continue de se rafraîchir, y compris après un
changement de taille de la fenêtre.

Pourquoi cet outil : regarder la première image ne suffit pas, c'est la mire
de connexion de xrdp ; un écran figé après ouverture de session ou changement
de taille ne se voit qu'en ouvrant la session et en redimensionnant.

xrdp (0.9.21, Debian 12) tient un client dont le `clientBuild` ne dépasse pas
419 pour incapable de changer de définition : à une demande Display Control,
il redimensionne sa session et son serveur X sans envoyer ni Deactivate All ni
Demand Active. Le client garde l'ancienne image, à l'ancienne taille, et n'y
reçoit plus que les zones qui changent.

Ce que fait le contrôle, branché comme l'interface :

1. ouvre la session (mot de passe tapé dans la mire de xrdp, disposition
   américaine imposée pour que les codes de touches soient ceux qu'on écrit) ;
2. lance l'animation donnée par `--animer` (une commande locale, qui fait
   écrire l'heure dans un terminal du bureau distant) et exige que l'image
   reçue change, seconde après seconde ;
3. demande une autre taille (`[5]`, comme l'interface quand sa fenêtre change)
   et exige que la nouvelle taille soit annoncée (`[1]`), que le nouveau
   bureau soit repeint en entier et que l'image continue de changer pendant
   vingt secondes.

Avec `--a-la-mire`, une demande de taille part d'abord pendant que xrdp montre
sa mire de connexion, avant le mot de passe : la nouvelle taille doit être
annoncée et la mire repeinte. L'interface peut envoyer cette demande d'elle-même
peu après la connexion (onglet SSH actif à l'ouverture du bureau) ; à cet
écran, xrdp repeint sans attendre la fin de la renégociation, et la session
doit survivre.

Sortie : une ligne de mesures. Code 1, avec la raison sur l'erreur standard,
dès qu'une exigence manque. Dépend de python-websockets.

Usage : rafraichissement.py <port RDP> --animer "<commande>" [--acces "<options>"] [--a-la-mire]
`--acces` remplace `--sans-nla` par d'autres options du processus RDP : pour un
serveur en sécurité RDP standard, l'accord et la clé sur laquelle
il porte (`--securite-rdp-standard --cle-rdp-standard rsa:<empreinte>`).
Le mot de passe du compte « essai » est lu dans CONFORMITE_MDP, le serveur est
joint à CONFORMITE_HOTE (comme mesure-trames.py).
"""
import argparse
import asyncio
import os
import shlex
import subprocess
import sys
import tempfile
import time

import websockets

# Codes de touches (jeu 1) d'un clavier américain, pour taper le mot de passe.
TOUCHES = dict(zip("1234567890-", range(0x02, 0x0D)))
TOUCHES.update(zip("qwertyuiop", range(0x10, 0x1A)))
TOUCHES.update(zip("asdfghjkl", range(0x1E, 0x27)))
TOUCHES.update(zip("zxcvbnm", range(0x2C, 0x33)))
ENTREE, ECHAP = 0x1C, 0x01

DEPART = (1024, 768)
# Taille demandée pendant que xrdp montre encore sa mire de connexion.
A_LA_MIRE = (1100, 700)
ARRIVEE = (1280, 800)
# Bornes, en secondes. Larges : un exécuteur d'intégration chargé met
# plusieurs secondes à ouvrir un bureau GNOME rendu sans carte graphique.
DELAI_MIRE = 30
DELAI_BUREAU = 90
DELAI_TAILLE = 20
DUREE_AVANT = 8
DUREE_APRES = 20


class Echec(Exception):
    """Une exigence du contrôle n'est pas tenue."""


class Bureau:
    """L'image reçue, et ce qu'on en mesure."""

    def __init__(self, ws):
        self.ws = ws
        self.taille = None
        self.image = None
        self.couvert = None
        self.derniere_trame = time.monotonic()
        self.plein_depuis = None
        # Secondes (entières, depuis `origine`) où un pixel au moins a changé.
        self.origine = time.monotonic()
        self.secondes_changees = set()

    def redimensionner(self, largeur, hauteur):
        self.taille = (largeur, hauteur)
        self.image = bytearray(largeur * hauteur * 4)
        self.couvert = bytearray(largeur * hauteur)

    def repartir(self):
        """Remet les mesures à zéro (pas l'image)."""
        self.origine = time.monotonic()
        self.secondes_changees = set()
        self.couvert = bytearray(len(self.couvert))
        self.plein_depuis = None

    def part_couverte(self):
        return sum(self.couvert) / len(self.couvert)

    def peindre(self, m):
        """Applique une trame [2] ou [13] ; dit si un pixel a changé."""
        largeur, hauteur = self.taille
        n, p = (1, 1) if m[0] == 2 else (m[1], 2)
        change = False
        for _ in range(n):
            x, y, l, h = (int.from_bytes(m[p + k:p + k + 2], "little") for k in (0, 2, 4, 6))
            p += 8
            if x + l > largeur or y + h > hauteur:
                raise Echec(f"rectangle {l}x{h}+{x}+{y} hors de l'image {largeur}x{hauteur}")
            for ligne in range(h):
                d = ((y + ligne) * largeur + x) * 4
                neuf = m[p:p + l * 4]
                if self.image[d:d + l * 4] != neuf:
                    self.image[d:d + l * 4] = neuf
                    change = True
                c = (y + ligne) * largeur + x
                self.couvert[c:c + l] = b"\x01" * l
                p += l * 4
        return change

    async def ecouter(self, duree, jusqu_a=None):
        """Reçoit pendant `duree` secondes, ou jusqu'à ce que `jusqu_a()` soit
        vrai. Rend la nouvelle taille si un `[1]` est arrivé, sinon None."""
        fin = time.monotonic() + duree
        annonce = None
        while time.monotonic() < fin and not (jusqu_a and jusqu_a()):
            try:
                m = await asyncio.wait_for(self.ws.recv(), timeout=0.2)
            except asyncio.TimeoutError:
                continue
            except websockets.exceptions.ConnectionClosed as e:
                raise Echec("le processus RDP a fermé la session") from e
            if not isinstance(m, (bytes, bytearray)) or not m:
                continue
            if m[0] == 1 and len(m) >= 5:
                annonce = (int.from_bytes(m[1:3], "little"), int.from_bytes(m[3:5], "little"))
                self.redimensionner(*annonce)
            elif m[0] == 3:
                raise Echec("erreur du processus RDP : " + bytes(m[1:]).decode("utf-8", "replace"))
            elif m[0] in (2, 13) and self.image is not None:
                self.derniere_trame = time.monotonic()
                if self.peindre(m):
                    self.secondes_changees.add(int(time.monotonic() - self.origine))
                await self.ws.send(bytes([6]))
        return annonce

    async def touche(self, code):
        for appui in (1, 0):
            await self.ws.send(bytes([4]) + code.to_bytes(2, "little") + bytes([appui]))
        await asyncio.sleep(0.03)

    def calme_depuis(self, secondes):
        return time.monotonic() - self.derniere_trame >= secondes

    def bureau_pret(self):
        """Le bureau est peint, et au repos. Ou peint depuis assez longtemps :
        une session reprise, où l'animation d'un passage précédent tourne
        encore, ne se calme jamais."""
        if self.part_couverte() <= 0.9:
            return False
        if self.plein_depuis is None:
            self.plein_depuis = time.monotonic()
        return self.calme_depuis(4) or time.monotonic() - self.plein_depuis >= 12


async def controler(ws, mdp, animer, a_la_mire=False, directe=False):
    b = Bureau(ws)
    # La mire de connexion de xrdp (ou, en ouverture directe, le bureau) :
    # attendre qu'elle soit peinte et au repos.
    if await b.ecouter(DELAI_MIRE, lambda: b.taille is not None) is None:
        raise Echec("aucune annonce de taille : la connexion n'a pas abouti")
    if b.taille != DEPART:
        raise Echec(f"taille négociée {b.taille}, demandée {DEPART}")
    if not directe:
        await b.ecouter(DELAI_MIRE, lambda: b.part_couverte() > 0.9 and b.calme_depuis(1.5))
    if a_la_mire and not directe:
        await ws.send(bytes([5]) + A_LA_MIRE[0].to_bytes(2, "little") + A_LA_MIRE[1].to_bytes(2, "little"))
        await b.ecouter(DELAI_TAILLE, lambda: b.taille == A_LA_MIRE)
        if b.taille != A_LA_MIRE:
            raise Echec(
                f"à la mire de connexion, taille {A_LA_MIRE[0]}x{A_LA_MIRE[1]} demandée, "
                f"jamais annoncée en {DELAI_TAILLE} s"
            )
        await b.ecouter(DELAI_MIRE, lambda: b.part_couverte() > 0.9 and b.calme_depuis(1.5))
        if b.part_couverte() <= 0.9:
            raise Echec(f"la mire de connexion n'a été repeinte qu'à {b.part_couverte():.0%} après le changement de taille")
    if not directe:
        for c in mdp:
            await b.touche(TOUCHES[c])
        await b.touche(ENTREE)
    # Le bureau : la mire s'efface (ou la session s'ouvre d'elle-même), puis
    # l'écran se calme.
    b.repartir()
    await b.ecouter(DELAI_BUREAU, b.bureau_pret)
    if b.part_couverte() <= 0.9:
        raise Echec("le bureau ne s'est pas affiché" + ("" if directe else " après la mire de connexion"))
    # GNOME ouvre sa session sur la vue d'ensemble, où les fenêtres ne sont
    # que des vignettes : Échap la quitte, et ne fait rien ailleurs.
    await b.touche(ECHAP)
    await b.ecouter(2)
    subprocess.run(shlex.split(animer), check=True, stdout=subprocess.DEVNULL)

    b.repartir()
    await b.ecouter(DUREE_AVANT)
    avant = len(b.secondes_changees)
    if avant < DUREE_AVANT // 2:
        raise Echec(f"avant tout redimensionnement, l'image n'a changé que {avant} s sur {DUREE_AVANT}")

    # Le changement de taille, tel que l'interface le demande.
    await ws.send(bytes([5]) + ARRIVEE[0].to_bytes(2, "little") + ARRIVEE[1].to_bytes(2, "little"))
    t0 = time.monotonic()
    annonce = await b.ecouter(DELAI_TAILLE, lambda: b.taille == ARRIVEE)
    if b.taille != ARRIVEE:
        raise Echec(
            f"taille {ARRIVEE[0]}x{ARRIVEE[1]} demandée, jamais annoncée en {DELAI_TAILLE} s "
            f"(dernière annonce : {annonce}) : le bureau distant a changé de taille sans que "
            "l'image suive, l'écran reste figé hors des zones repeintes"
        )
    delai = time.monotonic() - t0
    b.repartir()
    await b.ecouter(DUREE_APRES)
    apres, couvert = len(b.secondes_changees), b.part_couverte()
    if couvert < 0.9:
        raise Echec(f"après le redimensionnement, {couvert:.0%} seulement du bureau a été repeint")
    if apres < DUREE_APRES * 3 // 4:
        raise Echec(f"après le redimensionnement, l'image n'a changé que {apres} s sur {DUREE_APRES}")
    return avant, delai, apres, couvert


async def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("port")
    ap.add_argument("--animer", required=True)
    ap.add_argument("--acces", default="--sans-nla")
    ap.add_argument("--a-la-mire", action="store_true")
    # Avec le mot de passe, le processus ouvre la session lui-même
    # (INFO_AUTOLOGON) ; sans, xrdp montre sa mire et on l'y tape.
    ap.add_argument("--ouverture-directe", action="store_true")
    a = ap.parse_args()
    mdp = os.environ.get("CONFORMITE_MDP", "")
    if not mdp or any(c not in TOUCHES for c in mdp):
        print("  CONFORMITE_MDP absent, ou hors des touches connues", file=sys.stderr)
        return 1
    # Un répertoire de configuration jetable : l'empreinte TLS d'un conteneur
    # reconstruit ne doit ni être refusée ni rester chez l'utilisateur.
    with tempfile.TemporaryDirectory() as maison:
        p = subprocess.Popen(
            ["rdp-sidecar/target/release/avash-rdp", "--host", os.environ.get("CONFORMITE_HOTE", "127.0.0.1"),
             "--port", a.port, "-u", "essai", *shlex.split(a.acces), "--sans-son", "--layout", "us",
             "--width", str(DEPART[0]), "--height", str(DEPART[1])],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            env={**os.environ, "AVASH_HOME": maison})
        p.stdin.write((mdp if a.ouverture_directe else "") + "\n")
        p.stdin.flush()
        annonce = (p.stdout.readline() or "").split()
        try:
            if len(annonce) != 2:
                raise Echec("le processus n'a annoncé aucun point de connexion")
            port, jeton = annonce
            async with websockets.connect(f"ws://127.0.0.1:{port}", max_size=None) as ws:
                await ws.send(jeton.encode())  # binaire, comme l'interface
                avant, delai, apres, couvert = await controler(ws, mdp, a.animer, a.a_la_mire, a.ouverture_directe)
        except Echec as e:
            # Un processus qui a fermé la session de lui-même écrit sa raison
            # en sortant : lui laisser le temps de la dire avant de le tuer.
            try:
                p.wait(timeout=2)
            except subprocess.TimeoutExpired:
                p.kill()
            journal = (p.stderr.read() or "").strip().splitlines()[-6:]
            print(f"  {e}", file=sys.stderr)
            for ligne in journal:
                print(f"    {ligne}", file=sys.stderr)
            return 1
        finally:
            p.kill()
    print(f"{avant}/{DUREE_AVANT} {delai:.1f} {apres}/{DUREE_APRES} {couvert:.0%}")
    return 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
