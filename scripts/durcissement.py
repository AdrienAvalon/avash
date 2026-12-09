#!/usr/bin/env python3
"""Relève les protections de durcissement des binaires livrés.

    scripts/durcissement.py [--json sortie.json] <binaire>...

Lit les en-têtes ELF (Linux), PE (Windows) et Mach-O (macOS) avec la seule
bibliothèque standard : le même script tourne sur les trois exécuteurs de la
release, sans outil à installer ni à épingler.

Deux familles de propriétés :

- EXIGÉES : leur absence fait échouer le script (code 1), donc la release.
  Ce sont celles que l'éditeur de liens pose d'office aujourd'hui ; le
  contrôle existe pour qu'un changement de chaîne de construction ne les
  retire pas en silence.
- RELEVÉES : écrites dans le rapport telles quelles, sans jugement. Un
  binaire Rust n'a par exemple de canaris de pile que dans ses parties C.

Le rapport de vérification publié avec chaque release reprend la sortie JSON.
"""

import json
import struct
import sys

# ── ELF ─────────────────────────────────────────────────────────────────────
PT_DYNAMIC, PT_INTERP, PT_GNU_STACK, PT_GNU_RELRO = 2, 3, 0x6474E551, 0x6474E552
DT_NEEDED, DT_STRTAB, DT_SYMTAB, DT_RPATH, DT_BIND_NOW = 1, 5, 6, 15, 24
DT_RUNPATH, DT_FLAGS, DT_FLAGS_1, DT_STRSZ = 29, 30, 0x6FFFFFFB, 10
DF_BIND_NOW, DF_1_NOW, DF_1_PIE = 0x8, 0x1, 0x08000000


def elf(d):
    if d[4] != 2 or d[5] != 1:
        raise ValueError("ELF autre que 64 bits petit-boutiste")
    e_type, = struct.unpack_from("<H", d, 16)
    e_phoff, = struct.unpack_from("<Q", d, 32)
    e_phentsize, e_phnum = struct.unpack_from("<HH", d, 54)
    segments = []
    for i in range(e_phnum):
        p_type, p_flags, p_offset, p_vaddr, _, p_filesz = struct.unpack_from(
            "<IIQQQQ", d, e_phoff + i * e_phentsize
        )
        segments.append((p_type, p_flags, p_offset, p_vaddr, p_filesz))

    def hors_memoire(adresse):
        for p_type, _, p_offset, p_vaddr, p_filesz in segments:
            if p_type == 1 and p_vaddr <= adresse < p_vaddr + p_filesz:
                return p_offset + adresse - p_vaddr
        raise ValueError("adresse hors de tout segment chargé")

    dyn = {}
    for p_type, _, p_offset, _, p_filesz in segments:
        if p_type == PT_DYNAMIC:
            for o in range(p_offset, p_offset + p_filesz, 16):
                tag, val = struct.unpack_from("<QQ", d, o)
                if tag == 0:
                    break
                dyn.setdefault(tag, []).append(val)
    pile = [f for t, f, *_ in segments if t == PT_GNU_STACK]
    un = lambda tag: dyn.get(tag, [0])[0]
    maintenant = (
        DT_BIND_NOW in dyn or un(DT_FLAGS) & DF_BIND_NOW or un(DT_FLAGS_1) & DF_1_NOW
    )
    relro = any(t == PT_GNU_RELRO for t, *_ in segments)
    # Canaris : le binaire importe `__stack_chk_fail` s'il en contient.
    canaris = False
    chemins = []
    if DT_STRTAB in dyn and DT_STRSZ in dyn:
        debut = hors_memoire(un(DT_STRTAB))
        canaris = b"\0__stack_chk_fail\0" in d[debut - 1 : debut + un(DT_STRSZ)]
        for decalage in dyn.get(DT_RPATH, []) + dyn.get(DT_RUNPATH, []):
            fin = d.index(b"\0", debut + decalage)
            chemins += d[debut + decalage : fin].decode("utf-8", "replace").split(":")
    # Un chemin de recherche de bibliothèques n'est admis que relatif au
    # binaire lui-même (`$ORIGIN`, comme dans une AppImage) : un chemin vide,
    # relatif au dossier courant ou absolu ferait charger une bibliothèque
    # qu'Avash ne livre pas.
    rpath_sur = all(c.startswith(("$ORIGIN/", "${ORIGIN}/")) or c in ("$ORIGIN", "${ORIGIN}") for c in chemins)
    return {
        "format": "ELF",
        "exige": {
            "executable_independant_de_la_position": e_type == 3
            and (bool(un(DT_FLAGS_1) & DF_1_PIE) or any(t == PT_INTERP for t, *_ in segments)),
            "pile_non_executable": bool(pile) and not pile[0] & 1,
            "relro_complet": relro and bool(maintenant),
            "recherche_de_bibliotheques_sure": rpath_sur,
        },
        "releve": {"canaris_de_pile": canaris},
    }


# ── PE ──────────────────────────────────────────────────────────────────────
def pe(d):
    o, = struct.unpack_from("<I", d, 0x3C)
    if d[o : o + 4] != b"PE\0\0":
        raise ValueError("signature PE absente")
    caracteristiques, = struct.unpack_from("<H", d, o + 22)
    magique, = struct.unpack_from("<H", d, o + 24)
    if magique != 0x20B:
        raise ValueError("PE autre que PE32+ (64 bits)")
    dll, = struct.unpack_from("<H", d, o + 24 + 70)
    return {
        "format": "PE",
        "exige": {
            # ASLR : l'option, et des relocations présentes pour qu'elle serve.
            "aslr": bool(dll & 0x40) and not caracteristiques & 0x1,
            "aslr_haute_entropie": bool(dll & 0x20),
            "dep": bool(dll & 0x100),
        },
        "releve": {"control_flow_guard": bool(dll & 0x4000)},
    }


# ── Mach-O ──────────────────────────────────────────────────────────────────
MH_PIE, MH_ALLOW_STACK_EXECUTION, LC_CODE_SIGNATURE = 0x200000, 0x20000, 0x1D


def macho_tranche(d, base):
    filetype, ncmds, _, drapeaux = struct.unpack_from("<IIII", d, base + 12)
    o = base + 32
    runtime_durci = False
    signe = False
    for _ in range(ncmds):
        cmd, taille = struct.unpack_from("<II", d, o)
        if cmd == LC_CODE_SIGNATURE:
            signe = True
            dataoff, = struct.unpack_from("<I", d, o + 8)
            s = base + dataoff
            magique, _, n = struct.unpack_from(">III", d, s)
            if magique == 0xFADE0CC0:
                for i in range(n):
                    _, decalage = struct.unpack_from(">II", d, s + 12 + 8 * i)
                    if struct.unpack_from(">I", d, s + decalage)[0] == 0xFADE0C02:
                        cs, = struct.unpack_from(">I", d, s + decalage + 12)
                        runtime_durci = bool(cs & 0x10000)
        o += taille
    return {
        "exige": {
            "executable_independant_de_la_position": filetype != 2 or bool(drapeaux & MH_PIE),
            "pile_non_executable": not drapeaux & MH_ALLOW_STACK_EXECUTION,
        },
        "releve": {"signature_de_code": signe, "runtime_durci": runtime_durci},
    }


def macho(d):
    magique, = struct.unpack_from(">I", d, 0)
    if magique in (0xCAFEBABE, 0xCAFEBABF):  # binaire universel : chaque tranche
        n, = struct.unpack_from(">I", d, 4)
        large = magique == 0xCAFEBABF
        tranches = []
        for i in range(n):
            if large:
                decalage, = struct.unpack_from(">Q", d, 8 + 32 * i + 8)
            else:
                decalage, = struct.unpack_from(">I", d, 8 + 20 * i + 8)
            tranches.append(macho_tranche(d, decalage))
        r = {"exige": {}, "releve": {}}
        for famille in r:
            for cle in tranches[0][famille]:
                r[famille][cle] = all(t[famille][cle] for t in tranches)
    else:
        r = macho_tranche(d, 0)
    return {"format": "Mach-O", **r}


def analyser(chemin):
    with open(chemin, "rb") as f:
        d = f.read()
    if d[:4] == b"\x7fELF":
        return elf(d)
    if d[:2] == b"MZ":
        return pe(d)
    if d[:4] in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf"):
        return macho(d)
    raise ValueError("ni ELF, ni PE, ni Mach-O 64 bits")


def main(argv):
    sortie = None
    if argv[:1] == ["--json"]:
        sortie, argv = argv[1], argv[2:]
    if not argv:
        print(f"usage : {sys.argv[0]} [--json sortie.json] <binaire>...", file=sys.stderr)
        return 2
    echec = False
    resultats = []
    for chemin in argv:
        try:
            r = analyser(chemin)
        except (OSError, ValueError, struct.error, IndexError) as e:
            print(f"::error::{chemin} : illisible ({e})")
            echec = True
            continue
        manquants = [k for k, v in r["exige"].items() if not v]
        resultats.append({"fichier": chemin.replace("\\", "/").rsplit("/", 1)[-1], **r})
        etat = "manque " + ", ".join(manquants) if manquants else "conforme"
        releve = ", ".join(f"{k}={'oui' if v else 'non'}" for k, v in r["releve"].items())
        print(f"  {chemin} ({r['format']}) : {etat} ; relevé : {releve}")
        if manquants:
            print(f"::error::{chemin} : protection exigée absente ({', '.join(manquants)})")
            echec = True
    if sortie:
        with open(sortie, "w", encoding="utf-8") as f:
            json.dump(resultats, f, ensure_ascii=False, indent=2)
            f.write("\n")
    return 1 if echec else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
