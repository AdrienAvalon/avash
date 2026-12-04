#!/usr/bin/env python3
"""Enregistre une session de shell dans un pty, pour les rejeux du journal.

Usage : scripts/enregistrer-rejeu.py <bash|zsh|fish|fish-inconnue|pwsh|cmd|tmux|less|SHELL-avance> <sortie.json>

Le corpus des commandes de base (correctif de la 0.18.1, demandé par le
mainteneur le 30 novembre 2026) : chaque commande est tapée lettre à lettre
dans un vrai shell, et tout ce que le shell écrit est gardé tel quel. Le
fichier ne porte que les frappes (`["i", …]`), les collages (`["p", …]`) et
la sortie (`["o", …]`) : les `cmd` et les codes que le front note sont
ajoutés ensuite par le vrai capteur du front, rejoué sur un vrai xterm
(`web/journal-rejeux.dom.test.ts`, `AVASH_REJEUX_ECRIRE=1`).

Le shell tourne isolé (`unshare` : utilisateur, processus, montages) pour que
`ps aux` ne liste que la session, dans un répertoire personnel jetable, sans
fichier de configuration, avec l'intégration OSC 133 que la suite bout en
bout pose (bash : PS0 et PS1 ; zsh : preexec et precmd ; fish 4 : la sienne).
Le nom d'utilisateur est remplacé par `alicia`, de même longueur (les
colonnes de `CSI n C` restent justes). Les questions du terminal (DA1,
position, couleurs) reçoivent les réponses de xterm.js, notées comme frappes,
comme dans l'application.

`sudo` est une doublure (`rejeux-sudo`, ci-dessous) : la machine qui
enregistre n'en demande pas le mot de passe. Elle écrit la même invite que
sudo et lit sans écho, comme lui.

`pwsh` et `cmd` : la session passe par `ssh -tt` vers la VM Windows de test
(`AVASH_REJEU_SSH`, par défaut `~/VMs/ssh/config-vm-win11`, hôte
`vm-win11`), dont OpenSSH Server lance le shell de connexion (`DefaultShell`
du registre, à poser avant : PowerShell 5.1 ou cmd.exe) dans ConPTY. Les
octets reçus sont ceux qu'Avash reçoit d'un serveur Windows. 120 colonnes.

`fish-inconnue` : fish, un code tapé à `read -s` sous une invite que le
repérage ne connaît pas. `tmux` et `less` (décision de sécurité de la 0.18.1 : le repérage des
secrets reste actif dans l'écran alterné) : bash nu, sans intégration OSC
133, qui lance tmux (bash nu dedans, `read -s` à une invite inconnue, `less`
dans tmux, puis sortie de tmux), ou `less` parcouru au clavier (espace,
flèche, `q`) puis vim ; des commandes suivent dans les deux cas.
"""
import fcntl
import json
import os
import pty
import re
import select
import shutil
import struct
import sys
import termios
import time

SHELL, SORTIE = sys.argv[1], sys.argv[2]
# `<shell>-avance` : le même shell, préparé de même, joue le corpus des
# commandes tapées en avance (ticket #221) au lieu du corpus de base.
AVANCE = SHELL.endswith("-avance")
if AVANCE:
    SHELL = SHELL.removesuffix("-avance")
HOME = "/tmp/avash-corpus"
UTILISATEUR = os.environ.get("USER", "avalon")
MDP_SUDO = "Sudo-Temoin-42"

DOUBLURE_SUDO = """#!/bin/sh
# Doublure de sudo pour l'enregistrement : même invite, lecture sans écho.
printf '[sudo] password for %s: ' "$USER" >/dev/tty
stty -echo </dev/tty
read -r mdp </dev/tty
stty echo </dev/tty
printf '\\n' >/dev/tty
exec "$@"
"""


def preparer():
    shutil.rmtree(HOME, ignore_errors=True)
    os.makedirs(HOME + "/bin")
    os.makedirs(HOME + "/projet/src")
    with open(HOME + "/bin/sudo", "w") as f:
        f.write(DOUBLURE_SUDO)
    os.chmod(HOME + "/bin/sudo", 0o755)
    with open(HOME + "/notes.txt", "w") as f:
        f.write("".join(f"ligne {i}\n" for i in range(1, 36)))
    with open(HOME + "/court.txt", "w") as f:
        f.write("alpha\nbeta\ngamma\n")
    for n in ["main.rs", "lib.rs", "util.rs"]:
        with open(HOME + "/projet/src/" + n, "w") as f:
            f.write("fn main() {}\n")


# Ce que chaque shell tape pour poser l'intégration OSC 133 (codes de retour).
INIT = {
    "bash": ["PS0='\\e]133;C\\a'; PS1='\\[\\e]133;D;$?\\a\\]\\u:\\w$ '"],
    "zsh": [
        "preexec() { print -n '\\e]133;C\\a' }; precmd() { print -n \"\\e]133;D;$?\\a\" }; PS1='%n:%~%# '",
    ],
    "fish": [],
    "bash-nu": [],
    "tmux": [],
    "less": [],
    "fish-inconnue": [],
    "pwsh": [],
    "cmd": [],
}

ARGV = {
    "bash": ["bash", "--norc", "-i"],
    "bash-nu": ["bash", "--norc", "-i"],
    "zsh": ["zsh", "-f", "-i"],
    "fish": ["fish", "--no-config", "--private"],
    "tmux": ["bash", "--norc", "-i"],
    "fish-inconnue": ["fish", "--no-config", "--private"],
    "less": ["bash", "--norc", "-i"],
}
MDP_TMUX = "Code-Temoin-58"
MDP_FISH = "Cle-Temoin-37"
WINDOWS = SHELL in ("pwsh", "cmd")
SSH_CONFIG = os.environ.get("AVASH_REJEU_SSH", os.path.expanduser("~/VMs/ssh/config-vm-win11"))
MDP_WINDOWS = "Saisie-Temoin-73"
MDP_INCONNU = "Code-Inconnu-64"

# Le corpus : (genre, texte). `cmd` tapée puis Entrée ; `ctrlc` : tapée,
# Entrée, Ctrl+C une seconde après ; `abandon` : tapée puis Ctrl+C sans
# Entrée ; `plein` : tapée, puis les touches qui quittent l'application ;
# `colle` : un collage de plusieurs lignes, puis Entrée si le shell attend ;
# `lignes` : plusieurs lignes tapées l'une après l'autre (suite, here-doc) ;
# `sudo` : la commande, puis le mot de passe tapé sans écho.
def corpus_windows(shell):
    if shell == "pwsh":
        return [
            ("cmd", "echo bonjour le monde"),
            ("cmd", "Get-Location"),
            ("cmd", "cd C:\\Windows"),
            ("cmd", "Get-ChildItem -Name win.ini"),
            ("cmd", "Get-Content win.ini"),
            ("cmd", "cd ~"),
            ("cmd", "1..30"),
            ("cmd", "Select-String -Path C:\\Windows\\win.ini -Pattern fonts"),
            ("cmd", "ehco faute"),
            ("cmd", "$env:DEMO = 'valeur-demo'"),
            ("cmd", "$env:DEMO"),
            ("cmd", "echo un; echo deux"),
            ("cmd", "Get-ChildItem C:\\absent 2>&1 | Out-Null; $?"),
            ("secret", ("$x = Read-Host -AsSecureString -Prompt Password", MDP_WINDOWS)),
            # Une invite d'une langue inconnue du repérage : seule l'absence
            # d'écho (des étoiles) la trahit.
            ("secret", ("$y = Read-Host -AsSecureString -Prompt Code", MDP_INCONNU)),
            ("cmd", "echo fin"),
        ]
    return [
        ("cmd", "echo bonjour le monde"),
        ("cmd", "cd"),
        ("cmd", "cd C:\\Windows"),
        ("cmd", "dir /b win.ini"),
        ("cmd", "type win.ini"),
        ("cmd", "cd %USERPROFILE%"),
        ("cmd", "for /l %i in (1,1,30) do @echo %i"),
        ("cmd", "ehco faute"),
        ("cmd", "set DEMO=valeur-demo"),
        ("cmd", "echo %DEMO%"),
        ("cmd", "echo un & echo deux"),
        ("cmd", "dir C:\\absent"),
        ("secret", ("set /p x=Password: ", MDP_WINDOWS)),
        ("cmd", "echo fin"),
    ]


def corpus_avance(shell):
    """Les commandes tapées pendant que la précédente tourne encore (#221)."""
    fish = shell == "fish"
    tics = (
        "for i in 1 2 3 4 5 6 7 8; echo tic $i; sleep 0.25; end"
        if fish
        else "for i in 1 2 3 4 5 6 7 8; do echo tic $i; sleep 0.25; done"
    )
    return [
        ("cmd", "echo avant"),
        # Le cas du ticket : la commande en cours écrit encore après la frappe.
        ("avance", ("sleep 2; echo termine", ["echo avance"])),
        # Le contre-exemple du ticket : rien n'est écrit après la frappe.
        ("avance", ("sleep 2", ["echo seule"])),
        # Deux commandes d'avance, la seconde finie de taper à l'invite ou
        # non, selon la vitesse de la machine qui enregistre.
        ("avance", ("sleep 2; echo fini", ["echo un", "echo deux"])),
        # Deux commandes d'avance, tapées entières avant la fin.
        ("avance", ("sleep 3", ["echo trois", "echo quatre"])),
        # La variante : la sortie coupe l'écho en pleine frappe.
        ("avance", (tics, ["echo coupee"])),
        # Le mot de passe tapé sans écho va à sudo, la ligne suivante au
        # shell : la première ne doit jamais être notée, la seconde oui.
        ("sudo-avance", ("sudo sleep 2", "echo apres-sudo")),
        ("cmd", "echo fin"),
    ]


def corpus(shell):
    if AVANCE:
        return corpus_avance(shell)
    if shell in ("pwsh", "cmd"):
        return corpus_windows(shell)
    if shell == "tmux":
        return [
            ("cmd", "echo avant-tmux"),
            ("plein", ("tmux -f /dev/null -L avash-rejeu", [])),
            ("cmd", "pwd"),
            ("cmd", "ls"),
            ("cmd", "echo bonjour le monde"),
            ("cmd", "cd projet"),
            ("cmd", "ls -la"),
            ("secret", ("read -s -p 'Code : ' x; echo", MDP_TMUX)),
            ("cmd", "echo fin-dans-tmux"),
            ("plein", ("less ../notes.txt", ["q"])),
            ("cmd", "cd"),
            ("plein", ("exit", [])),
            ("cmd", "echo apres-tmux"),
            ("cmd", "ls"),
        ]
    if shell == "fish-inconnue":
        # Relecture adverse de la 0.18.1 (F7) : sous fish, un code tapé à une
        # invite que le repérage ne connaît pas (« Clé : »), masqué par
        # `read -s` (fish écrit des puces à la place).
        return [
            ("cmd", "echo avant"),
            ("secret", ("read -s -P 'Clé : ' x", MDP_FISH)),
            ("cmd", "echo fin"),
        ]
    if shell == "less":
        return [
            ("cmd", "echo avant"),
            ("plein", ("less notes.txt", [" ", "j", "\x1b[B", "\x1b[A", "G", "q"])),
            ("cmd", "echo apres-less"),
            ("cmd", "ls"),
            ("plein", ("vim -u NONE -N notes.txt", ["j", "\x1b[B", ":", "q", "\r"])),
            ("cmd", "echo apres-vim"),
            ("cmd", "pwd"),
        ]
    fish = shell == "fish"
    c = [
        ("cmd", "pwd"),
        ("cmd", "ls"),
        ("cmd", "ls -la"),
        ("cmd", "cd projet"),
        ("cmd", "cd src"),
        ("cmd", "cd .."),
        ("cmd", "cd /tmp/avash-corpus/projet/src"),
        ("cmd", "cd -"),
        ("cmd", "cd ~"),
        ("cmd", "cat court.txt"),
        ("cmd", "cat notes.txt"),
        ("cmd", "head -n 3 notes.txt"),
        ("cmd", "tail -n 2 notes.txt"),
        ("cmd", "grep beta court.txt"),
        ("cmd", "grep zeta court.txt"),
        ("cmd", "find projet -name '*.rs'"),
        ("cmd", "wc -l notes.txt"),
        ("cmd", "echo bonjour le monde"),
        ("cmd", "printf '%s-%s\\n' un deux"),
        ("cmd", "mkdir essai"),
        ("cmd", "touch essai/vide.txt"),
        ("cmd", "cp court.txt essai/copie.txt"),
        ("cmd", "mv essai/copie.txt essai/deplace.txt"),
        ("cmd", "ls essai"),
        ("cmd", "rm essai/deplace.txt"),
        ("cmd", "chmod 600 essai/vide.txt"),
        ("cmd", "ls -l essai"),
        ("cmd", "ps aux"),
        ("cmd", "df -h ."),
        ("cmd", "du -sh projet"),
        ("cmd", "free -m"),
        ("cmd", "uname -s"),
        ("cmd", "whoami"),
        ("cmd", "id -un"),
        ("cmd", "set -x DEMO valeur-demo" if fish else "export DEMO=valeur-demo"),
        ("cmd", "env | grep DEMO"),
        ("cmd", "which ls"),
        ("cmd", "type cd"),
        ("cmd", "history" if not fish else "history | head -n 3"),
        ("cmd", "cat notes.txt | grep 'ligne 3' | wc -l"),
        ("cmd", "echo premier > sortie.txt"),
        ("cmd", "echo second >> sortie.txt"),
        ("cmd", "cat sortie.txt"),
        ("cmd", "ls absent 2>&1"),
        ("cmd", "true && echo et-reussi"),
        ("cmd", "false || echo ou-repris"),
        ("cmd", "echo un; echo deux"),
        ("cmd", "fish -c 'cd projet; pwd'" if fish else "(cd projet && pwd)"),
        ("cmd", "pwd"),
    ]
    if not fish:
        c.append(("lignes", ["cat <<FIN", "ligne du document", "FIN"]))
    c += [
        ("lignes", ["echo debut \\", "suite"]),
        ("colle", "echo colle-un\necho colle-deux\n"),
        ("ctrlc", "sleep 30"),
        ("abandon", "echo jamais-lancee"),
        ("cmd", "touch essai/rien"),
        ("sudo", "sudo echo ok-sudo"),
        ("cmd", "ls --color=always projet"),
        ("cmd", "grep --color=always beta court.txt"),
        ("cmd", "printf '\\033[1;31mrouge\\033[0m \\033[38;5;208morange\\033[0m \\033[38;2;10;200;30mvert\\033[0m\\n'"),
        ("plein", ("less notes.txt", "q")),
        ("plein", ("vim -u NONE -N notes.txt", ":q\r")),
        ("plein", ("top", "q")),
        ("cmd", "echo fin"),
    ]
    return c


REPONSES = [
    # (question, réponse de xterm.js)
    (re.compile(r"\x1b\[0?c"), lambda m: "\x1b[?1;2c"),
    (re.compile(r"\x1b\[6n"), lambda m: "\x1b[1;1R"),
    (re.compile(r"\x1b\]11;\?(\x07|\x1b\\)"), lambda m: "\x1b]11;rgb:1e1e/1e1e/2e2e" + m.group(1)),
    (re.compile(r"\x1b\]10;\?(\x07|\x1b\\)"), lambda m: "\x1b]10;rgb:d4d4/d4d4/d4d4" + m.group(1)),
]


def main():
    if not WINDOWS:
        preparer()
    argv = ARGV.get(SHELL)
    pid, fd = pty.fork()
    if pid == 0 and WINDOWS:
        os.execvp("ssh", ["ssh", "-tt", "-F", SSH_CONFIG, "vm-win11"])
    if pid == 0:
        env = {
            "HOME": HOME,
            "TERM": "xterm-256color",
            "PATH": HOME + "/bin:/usr/bin:/bin",
            "LANG": "C.UTF-8",
            "USER": UTILISATEUR,
            "LOGNAME": UTILISATEUR,
            "SHELL": "/usr/bin/bash",
        }
        os.chdir(HOME)
        iso = ["unshare", "--user", "--map-current-user", "--pid", "--fork", "--mount-proc"]
        os.execvpe(iso[0], iso + argv, env)
    colonnes = 120 if WINDOWS else 100
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, colonnes, 0, 0))
    ev = []
    etat = {"colle": False, "fini": False}

    def ecrire(texte, genre="i"):
        os.write(fd, texte.encode())
        ev.append([genre, texte])

    def lire(calme=0.6, maxi=6.0):
        """Lit jusqu'à `calme` secondes sans rien, au plus `maxi`."""
        debut = time.time()
        dernier = time.time()
        while time.time() - debut < maxi and time.time() - dernier < calme:
            r, _, _ = select.select([fd], [], [], 0.05)
            if not r:
                continue
            try:
                d = os.read(fd, 65536)
            except OSError:
                etat["fini"] = True
                return
            dernier = time.time()
            s = d.decode("utf-8", "replace").replace(UTILISATEUR, "alicia")
            if WINDOWS:
                # Le compte et la machine de la VM de test, anonymisés.
                s = s.replace("Quickemu", "Alicia01").replace("quickemu", "alicia01")
                s = re.sub(r"WIN-[0-9A-Z]{11}", "WIN-ALICIA01234", s)
            ev.append(["o", s])
            if "\x1b[?2004h" in s:
                etat["colle"] = True
            if "\x1b[?2004l" in s:
                etat["colle"] = False
            for motif, reponse in REPONSES:
                for m in motif.finditer(s):
                    ecrire(reponse(m))

    def taper(texte, pause=0.08):
        for ch in texte:
            ecrire(ch)
            lire(calme=pause, maxi=pause * 4)

    lire(calme=3.0 if WINDOWS else 1.5, maxi=15 if WINDOWS else 8)
    for ligne in INIT[SHELL]:
        taper(ligne, pause=0.01)
        ecrire("\r")
        lire()
    # L'initialisation ne fait pas partie du corpus : on repart de l'invite
    # qu'elle a posée, rejouée telle quelle.
    if INIT[SHELL]:
        derniere = "".join(d for g, d in ev if g == "o")
        invite = derniere[derniere.rfind("\x1b]133;D") :]
        ev.clear()
        ev.append(["o", invite])
    for genre, texte in corpus(SHELL):
        if genre == "cmd":
            taper(texte)
            ecrire("\r")
            lire()
        elif genre == "avance":
            cmd, suivantes = texte
            taper(cmd)
            ecrire("\r")
            lire(calme=0.3, maxi=0.4)
            for suivante in suivantes:
                taper(suivante, pause=0.06)
                ecrire("\r")
                lire(calme=0.1, maxi=0.2)
            lire(calme=1.2, maxi=8)
        elif genre == "sudo-avance":
            cmd, suivante = texte
            taper(cmd)
            ecrire("\r")
            lire(calme=0.8)
            taper(MDP_SUDO, pause=0.05)
            ecrire("\r")
            lire(calme=0.3, maxi=0.4)
            taper(suivante, pause=0.06)
            ecrire("\r")
            lire(calme=1.2, maxi=8)
        elif genre == "lignes":
            for l in texte:
                taper(l)
                ecrire("\r")
                lire()
        elif genre == "colle":
            corps = texte.replace("\n", "\r")
            if etat["colle"]:
                corps = "\x1b[200~" + corps + "\x1b[201~"
            ecrire(corps, "p")
            lire(calme=1.0)
            if etat["colle"]:
                # Le shell a inséré le collage sans l'exécuter : Entrée.
                ecrire("\r")
                lire(calme=1.0)
        elif genre == "ctrlc":
            taper(texte)
            ecrire("\r")
            lire(calme=1.0, maxi=1.2)
            ecrire("\x03")
            lire()
        elif genre == "abandon":
            taper(texte)
            ecrire("\x03")
            lire()
        elif genre == "plein":
            cmd, quitter = texte
            taper(cmd)
            ecrire("\r")
            lire(calme=1.5, maxi=4)
            # Une touche par événement, comme xterm.js les envoie : une flèche
            # (`ESC [ B`) part d'un bloc.
            for ch in quitter:
                ecrire(ch)
                lire(calme=0.3, maxi=1)
            lire(calme=1.0)
        elif genre == "secret":
            cmd, mdp = texte
            taper(cmd)
            ecrire("\r")
            lire(calme=1.0)
            taper(mdp, pause=0.08)
            ecrire("\r")
            lire(calme=1.0)
        elif genre == "sudo":
            taper(texte)
            ecrire("\r")
            lire(calme=0.8)
            taper(MDP_SUDO, pause=0.05)
            ecrire("\r")
            lire()
        if etat["fini"]:
            sys.exit(f"le shell s'est arrêté pendant {texte!r}")
    with open(SORTIE, "w") as f:
        f.write("[\n")
        f.write(",\n".join(json.dumps(e, ensure_ascii=False) for e in ev))
        f.write("\n]\n")
    if WINDOWS:
        ecrire("exit\r")
        lire(calme=1.0, maxi=3)
    os.kill(pid, 9)
    if not WINDOWS:
        shutil.rmtree(HOME, ignore_errors=True)


main()
