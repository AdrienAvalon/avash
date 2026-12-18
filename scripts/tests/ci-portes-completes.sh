#!/usr/bin/env bash
# Contrôle reproductible : les portes de la CI valent sur chaque plateforme et
# ne se taisent pas.
#
#   1. tout job de ci.yml qui teste un paquet Rust (`cargo test -p X`, ou les
#      tests du processus RDP) le passe aussi à clippy en `-D warnings` : les
#      lints déclarés bloquants (`unwrap_used`, `expect_used`, pédant) ne
#      voient le code sous `cfg(windows)` ou `cfg(target_os = "macos")` que
#      dans les jobs Windows et macOS ;
#   2. aucun job dont un autre dépend (`needs`) ne lance `cargo audit` ni
#      `cargo deny` : la base d'avis se télécharge, et une panne ou un avis de
#      la nuit ne doit pas emporter le verdict des tests et la suite bout en
#      bout ;
#   3. l'étape de mutation de qualite.yml, jouée avec un faux `cargo`, rougit
#      quand cargo-mutants rend un code autre que 0, 2 ou 3, et quand aucun
#      mutant n'a été joué ; elle reste verte sur des survivants ; elle
#      passe à `--shard` l'éclat de la matrice, que le plan
#      (scripts/mutation-plan.py) compte de zéro comme cargo-mutants ;
#   4. le bilan de la campagne (scripts/mutation-bilan.py) compte un mutant
#      sans fonction englobante au lieu de planter, et rougit quand une
#      tranche attendue manque, groupe entier compris ;
#   5. sous Windows, aucune étape n'enchaîne plusieurs commandes de
#      construction ou de test sous PowerShell sans s'arrêter à la première
#      qui échoue : PowerShell est le shell par défaut de ces exécuteurs et
#      ne rend que le code de la dernière commande, si bien qu'un clippy
#      rouge suivi de tests verts passait pour un succès. L'étape tourne
#      sous bash, ou pose `$PSNativeCommandUseErrorActionPreference`.
set -euo pipefail
cd "$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - <<'PY'
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile

import yaml

echecs = []
ci = yaml.safe_load(open(".github/workflows/ci.yml", encoding="utf-8"))["jobs"]


def commandes(job):
    """(dossier, ligne) de chaque commande cargo du job."""
    for e in job.get("steps") or []:
        dossier = e.get("working-directory", ".")
        for ligne in str(e.get("run", "")).splitlines():
            ligne = ligne.split("#", 1)[0]
            if re.search(r"\bcargo\s+(test|clippy)\b", ligne):
                yield dossier, ligne


def cible(dossier, ligne):
    m = re.search(r"--manifest-path\s+(\S+)/Cargo\.toml", ligne)
    if m:
        return m.group(1)
    paquets = re.findall(r"-p\s+([\w-]+)", ligne)
    if "--workspace" in ligne:
        return "espace-de-travail"
    return ",".join(sorted(paquets)) if paquets else dossier


for nom, job in ci.items():
    testes, clippes = set(), set()
    for dossier, ligne in commandes(job):
        c = cible(dossier, ligne)
        if re.search(r"\bcargo\s+test\b", ligne):
            testes.update(c.split(",") if c != "espace-de-travail" else ["espace-de-travail"])
        elif "-D warnings" in ligne:
            clippes.update(c.split(",") if c != "espace-de-travail" else ["espace-de-travail"])
    # Les crates de l'espace de travail sont couvertes par un clippy --workspace.
    if "espace-de-travail" in clippes:
        clippes.update({"avash", "avash-ui"})
    for t in sorted(testes):
        if t in ("test-rdp-server", "test-vnc-server", "test-rdp-server/vendor/ironrdp-server") or t.startswith("$s"):
            continue
        if t not in clippes:
            echecs.append(f"ci.yml:{nom} teste « {t} » sans le passer à clippy -D warnings")

dependances = set()
for job in ci.values():
    n = job.get("needs") or []
    dependances.update([n] if isinstance(n, str) else n)
for nom in dependances:
    texte = "\n".join(str(e.get("run", "")) for e in ci[nom].get("steps") or [])
    if re.search(r"\bcargo\s+(audit|deny)\b", texte):
        echecs.append(f"ci.yml:{nom} lance cargo audit ou cargo deny alors qu'un autre job l'attend")

# 3. L'étape de mutation.
qualite = yaml.safe_load(open(".github/workflows/qualite.yml", encoding="utf-8"))["jobs"]["mutation"]
run = next(e["run"] for e in qualite["steps"] if e.get("name") == "Mutants")
MUTANT = {"scenario": {"Mutant": {"file": "a.rs", "function": {"function_name": "f"},
                                  "span": {"start": {"line": 1}}, "replacement": "()"}},
          "summary": "MissedMutant"}


ARGUMENTS = []


def jouer(code, mutants):
    with tempfile.TemporaryDirectory() as d:
        os.makedirs(f"{d}/bin")
        sortie = {"outcomes": [{"scenario": "Baseline", "summary": "Success"}] + [MUTANT] * mutants}
        with open(f"{d}/bin/cargo", "w") as f:
            f.write("#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" > arguments\nmkdir -p mutants/mutants.out\n"
                    f"printf '%s' '{json.dumps(sortie)}' > mutants/mutants.out/outcomes.json\nexit {code}\n")
        os.chmod(f"{d}/bin/cargo", 0o755)
        r = subprocess.run(["bash", "-e", "-c", run], cwd=d, capture_output=True, text=True,
                           env={"PATH": f"{d}/bin:" + os.environ["PATH"], "CIBLE": "-p avash", "FILTRES": "-f a.rs",
                                "TITRE": "essai", "TRANCHE": "1/2", "ECLAT": "0/2", "GITHUB_STEP_SUMMARY": f"{d}/resume"})
        with open(f"{d}/arguments", encoding="utf-8") as f:
            ARGUMENTS.append(f.read())
        return r.returncode


if jouer(2, 3) != 0:
    echecs.append("qualite.yml : l'étape de mutation rougit sur des survivants (code 2), qui sont une mesure")
for code in (1, 4, 70):
    if jouer(code, 3) == 0:
        echecs.append(f"qualite.yml : l'étape de mutation reste verte quand cargo-mutants rend {code}")
if jouer(0, 0) == 0:
    echecs.append("qualite.yml : l'étape de mutation reste verte sans aucun mutant joué")

# cargo-mutants compte les éclats de 0 à n-1 : la tranche 1 sur 2 est
# l'éclat 0/2. Passer la tranche à `--shard` perd le premier éclat et fait
# refuser le dernier.
if not all("--shard 0/2" in a for a in ARGUMENTS):
    echecs.append("qualite.yml : l'étape de mutation ne passe pas l'éclat de la matrice à --shard")
etape = next(e for e in qualite["steps"] if e.get("name") == "Mutants")
if etape["env"].get("ECLAT") != "${{ matrix.eclat }}":
    echecs.append("qualite.yml : ECLAT ne vient pas de matrix.eclat")
spec = importlib.util.spec_from_file_location("mutation_plan", "scripts/mutation-plan.py")
mutation_plan = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mutation_plan)
GROUPE = {"nom": "g", "titre": "g", "cible": "-p g", "fichiers": ["a.rs"], "par_tranche": 100}
for nombre, attendus in ((1, ["0/1"]), (100, ["0/1"]), (101, ["0/2", "1/2"]), (250, ["0/3", "1/3", "2/3"])):
    lignes = mutation_plan.decouper(GROUPE, nombre)
    if [l["eclat"] for l in lignes] != attendus:
        echecs.append(f"mutation-plan.py : {nombre} mutants par tranches de 100 ne donnent pas les éclats {attendus}")
    if [l["tranche"] for l in lignes] != [f"{k}/{len(attendus)}" for k in range(1, len(attendus) + 1)]:
        echecs.append(f"mutation-plan.py : les tranches de {nombre} mutants ne se lisent pas de 1 à {len(attendus)}")
    if [l["artefact"] for l in lignes] != [f"mutants-g-{k}-sur-{len(attendus)}" for k in range(1, len(attendus) + 1)]:
        echecs.append(f"mutation-plan.py : les artefacts de {nombre} mutants ne suivent pas le nom que lit le bilan")

# 4. Le bilan de la campagne.
SANS_FONCTION = {"scenario": {"Mutant": {"file": "b.rs", "function": None,
                                         "span": {"start": {"line": 7}}, "replacement": "true"}},
                 "summary": "MissedMutant"}
ATTRAPE = dict(MUTANT, summary="CaughtMutant")


def bilan(tranches, plan=None, base="Success", brut=None):
    """Joue le bilan sur des tranches {nom d'artefact: issues}. `base` est le
    verdict de la ligne de base de chaque tranche ; `brut`, s'il est donné,
    remplace le contenu de chaque outcomes.json."""
    with tempfile.TemporaryDirectory() as d:
        for nom, issues in tranches.items():
            os.makedirs(f"{d}/tranches/{nom}")
            with open(f"{d}/tranches/{nom}/outcomes.json", "w") as f:
                if brut is not None:
                    f.write(brut)
                else:
                    json.dump({"outcomes": [{"scenario": "Baseline", "summary": base}] + issues}, f)
        env = dict(os.environ)
        env.pop("MUTATION_PLAN", None)
        if plan is not None:
            env["MUTATION_PLAN"] = json.dumps({"include": plan})
        r = subprocess.run([sys.executable, os.path.abspath("scripts/mutation-bilan.py")], cwd=d,
                           capture_output=True, text=True, env=env)
        return r.returncode, r.stdout


code, texte = bilan({"mutants-g-1-sur-2": [ATTRAPE, SANS_FONCTION], "mutants-g-2-sur-2": [ATTRAPE]})
if code != 0 or "b.rs:7 (hors fonction) : true" not in texte:
    echecs.append("mutation-bilan.py : un mutant sans fonction englobante n'est pas listé parmi les survivants")
if "| g | 2/2 | 2 | 1 | 0 | 0 | 66.7 % |" not in texte:
    echecs.append("mutation-bilan.py : le score d'un groupe complet n'est pas la part des mutants attrapés")
if bilan({"mutants-g-1-sur-2": [ATTRAPE]})[0] == 0:
    echecs.append("mutation-bilan.py : reste vert quand une tranche manque")
PLAN = [{"nom": "g", "tranche": "1/1"}, {"nom": "h", "tranche": "1/1"}]
if bilan({"mutants-g-1-sur-1": [ATTRAPE]}, PLAN)[0] == 0:
    echecs.append("mutation-bilan.py : reste vert quand un groupe du plan n'a rendu aucune tranche")
if bilan({"mutants-g-1-sur-1": [ATTRAPE], "mutants-h-1-sur-1": [ATTRAPE]}, PLAN)[0] != 0:
    echecs.append("mutation-bilan.py : rougit alors que toutes les tranches du plan sont là")
# Une tranche arrivée n'est pas une tranche mesurée : l'artefact part aussi
# quand le job a rougi.
if bilan({"mutants-g-1-sur-2": [], "mutants-g-2-sur-2": [ATTRAPE]}, base="Failure")[0] == 0:
    echecs.append("mutation-bilan.py : compte comme reçue une tranche dont la ligne de base a échoué")
code, texte = bilan({"mutants-g-1-sur-1": [ATTRAPE]}, brut='{"outcomes": [')
if code == 0 or "| g | 0/1 |" not in texte:
    echecs.append("mutation-bilan.py : un outcomes.json coupé n'est pas rendu comme une tranche manquante")
COMPTE = [{"nom": "g", "tranche": "1/1", "mutants": 2}]
if bilan({"mutants-g-1-sur-1": [ATTRAPE]}, COMPTE)[0] == 0:
    echecs.append("mutation-bilan.py : reste vert quand un groupe a jugé moins de mutants que le plan n'en compte")
if bilan({"mutants-g-1-sur-1": [ATTRAPE, ATTRAPE]}, COMPTE)[0] != 0:
    echecs.append("mutation-bilan.py : rougit alors que le groupe a jugé tous les mutants du plan")

# 5. Sous Windows, un échec au milieu d'une étape l'arrête.
NATIVE = re.compile(r"^\s*(cargo|npm|npx|node|openssl)\b")
for chemin in sorted(os.listdir(".github/workflows")):
    if not chemin.endswith((".yml", ".yaml")):
        continue
    flux = yaml.safe_load(open(f".github/workflows/{chemin}", encoding="utf-8"))
    for nom, job in (flux.get("jobs") or {}).items():
        sur_windows = "windows" in str(job.get("runs-on"))
        for e in job.get("steps") or []:
            script = str(e.get("run", ""))
            shell = e.get("shell")
            # Hors d'un job Windows, seule une étape qui demande PowerShell est visée.
            if shell == "bash" or not (sur_windows or shell in ("pwsh", "powershell")):
                continue
            natives = [l for l in script.splitlines() if NATIVE.match(l)]
            if len(natives) > 1 and "$PSNativeCommandUseErrorActionPreference = $true" not in script:
                echecs.append(
                    f"{chemin}:{nom} : l'étape « {e.get('name')} » enchaîne {len(natives)} commandes sous "
                    "PowerShell sans s'arrêter à la première qui échoue"
                )

if echecs:
    for e in echecs:
        print(f"  ✗ {e}", file=sys.stderr)
    sys.exit(1)
print("  ✓ clippy -D warnings partout où l'on teste, audits hors du chemin des tests, mutation qui ne se tait pas")
PY
