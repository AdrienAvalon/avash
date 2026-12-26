#!/usr/bin/env bash
# Contrôle reproductible : chaque neutralisation connue de la chaîne de
# publication fait rougir la garde qui la tient.
#
# Une garde qui reste verte quand on retire ce qu'elle protège ne protège
# rien. Sur une copie du dépôt, chaque mutation ci-dessous (un fichier, un
# texte remplacé) est appliquée seule, la garde nommée est jouée, et elle doit
# sortir en erreur ; la copie est rétablie avant la mutation suivante. Une
# mutation dont le texte d'origine a disparu est une erreur : la liste suit le
# dépôt.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
copie="$(mktemp -d)"
trap 'rm -rf "$copie"' EXIT
# Fichiers suivis et nouveaux, sans les ignorés (target, node_modules).
(cd "$ROOT" && git ls-files -co --exclude-standard -z | xargs -0 tar -cf - 2>/dev/null) | tar -xf - -C "$copie"
git -C "$copie" init -q
git -C "$copie" add -A

GARDES_IMBRIQUEES=1 python3 - "$copie" <<'PY'
import os
import subprocess
import sys

copie = sys.argv[1]
R, P, W, L, C, M = (
    ".github/workflows/release.yml", ".github/workflows/ci.yml", ".github/workflows/securite.yml",
    ".github/workflows/qualite.yml", "crates/avash-ui/tauri.conf.json", "scripts/tests/",
)
# (libellé, fichier, texte d'origine, texte muté, garde attendue rouge)
MUTATIONS = [
    ("signer exécute l'outil sans vérifier son empreinte", R,
     "      # Avant toute exécution : le binaire qui recevra la clé est celui que\n      # le job outil-signature a construit, les fichiers à signer ceux des\n      # jobs de construction.\n      - name: Empreintes transmises par les jobs producteurs",
     "      - name: Autre", "release-empreintes-transmises.sh"),
    ("l'outil de signature ne transmet plus son empreinte", R,
     "    permissions: {}\n    outputs:\n      empreintes: ${{ steps.empreintes.outputs.empreintes }}\n    steps:\n      - uses: dtolnay",
     "    permissions: {}\n    steps:\n      - uses: dtolnay", "release-empreintes-transmises.sh"),
    ("une empreinte inconnue est acceptée", R,
     'if ! grep -qxF -- "$ligne" "$attendues"; then', "if false; then", "release-empreintes-transmises.sh"),
    ("publier ne lit plus les empreintes des signatures", R,
     "          EMPREINTES_SIGNATURES: ${{ needs.signer.outputs.empreintes }}\n", "", "release-empreintes-transmises.sh"),
    ("fuzz || true", R, "run: DUREE=30 fuzz/fuzz.sh", "run: DUREE=30 fuzz/fuzz.sh || true", "release-publier-attend-securite.sh"),
    ("gitleaks en continue-on-error", R, "      - name: Secrets dans l'historique (gitleaks)\n",
     "      - name: Secrets dans l'historique (gitleaks)\n        continue-on-error: true\n", "release-publier-attend-securite.sh"),
    ("signer n'attend plus securite", R, "needs: [build, securite, verification, outil-signature]",
     "needs: [build, verification, outil-signature]", "release-publier-attend-securite.sh"),
    ("signer n'attend plus la vérification", R, "needs: [build, securite, verification, outil-signature]",
     "needs: [build, securite, outil-signature]", "release-publier-attend-securite.sh"),
    ("alerte CodeQL ouverte non bloquante", R,
     "à corriger ou à classer avant de publier.\"\n            exit 1", "à corriger ou à classer avant de publier.\"",
     "release-rapport-verification.sh"),
    ("API CodeQL en échec lue comme zéro", R, 'if ! gh api --paginate', 'if ! true || gh api --paginate',
     "release-rapport-verification.sh"),
    ("action sur un tag mobile", R, "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1\n        with: { fetch-depth: 0",
     "actions/checkout@v7\n        with: { fetch-depth: 0", "workflows-moindre-privilege.sh"),
    ("droits d'écriture au niveau du workflow", R, "permissions:\n  contents: read\n\njobs:",
     "permissions:\n  contents: write\n\njobs:", "workflows-moindre-privilege.sh"),
    ("signer en write-all", R, "    environment: release\n    permissions: {}\n", "    environment: release\n    permissions: write-all\n",
     "workflows-moindre-privilege.sh"),
    ("pull_request_target", P, "  pull_request:\n", "  pull_request_target:\n", "workflows-moindre-privilege.sh"),
    ("titre de PR interpolé dans un script", P, "        run: ./scripts/guard.sh",
     '        run: echo "${{ github.event.pull_request.title }}" && ./scripts/guard.sh', "workflows-moindre-privilege.sh"),
    ("Release déclenchée sur main", R, '    tags: ["v[0-9]+.[0-9]+.[0-9]+"]',
     '    tags: ["v[0-9]+.[0-9]+.[0-9]+"]\n    branches: [main]', "workflows-moindre-privilege.sh"),
    ("outil tiers dans le job qui publie", R,
     "      # Les bundles, leurs signatures, et ce que les jobs de vérification, de\n",
     "      - uses: anchore/sbom-action@dfcb83b97731532d72be422cbc51ee64adb6fd56 # v0.24.4\n      # Les bundles, leurs signatures, et ce que les jobs de vérification, de\n",
     "workflows-moindre-privilege.sh"),
    ("job sans délai", R, "    timeout-minutes: 30\n    # L'événement autant", "    # L'événement autant", "workflows-moindre-privilege.sh"),
    ("securite.yml en lecture globale", W, "permissions:\n  contents: read\n\njobs:", "permissions: read-all\n\njobs:",
     "workflows-moindre-privilege.sh"),
    ("tag non confronté aux versions", R, '        run: scripts/verifier-tag.sh "$GITHUB_REF_NAME" origin/main\n',
     "        run: echo sans contrôle\n", "release-tag-accorde-aux-versions.sh"),
    ("latest.json sans contrôle de version", R, '              if numerote and f"_{version}_" not in nom:',
     "              if False:", "manifeste-maj.sh"),
    ("version publiée sans essai", R, "--prerelease --latest=false", "--latest", "promotion-apres-essai.sh"),
    ("essai écourté sans le dire", "scripts/promouvoir-version.sh", '[ "${URGENCE:-false}" = true ] || arreter', ": || arreter",
     "promotion-apres-essai.sh"),
    ("promotion sans relire les empreintes", "scripts/promouvoir-version.sh", "sha256sum --strict -c SHA256SUMS", "true",
     "promotion-apres-essai.sh"),
    ("urgence figée", ".github/workflows/promouvoir.yml", "URGENCE: ${{ inputs.urgence }}", "URGENCE: true", "promotion-apres-essai.sh"),
    ("urgence par défaut", ".github/workflows/promouvoir.yml", "default: false", "default: true", "promotion-apres-essai.sh"),
    ("promotions croisées", ".github/workflows/promouvoir.yml", "concurrency:\n  group: promouvoir\n  cancel-in-progress: false\n", "",
     "promotion-apres-essai.sh"),
    ("version rendue publique par release.yml", R, "          gh release create ", "          gh release edit x --latest; gh release create ",
     "promotion-apres-essai.sh"),
    ("provenance de n'importe quel workflow", "scripts/promouvoir-version.sh",
     '    --signer-workflow "$depot/.github/workflows/release.yml" \\\n', "", "promotion-apres-essai.sh"),
    ("paquet manquant accepté", "scripts/promouvoir-version.sh", '[ "$paquets" -eq 7 ]', '[ "$paquets" -ge 0 ]', "promotion-apres-essai.sh"),
    ("fichier étranger accepté", "scripts/promouvoir-version.sh", '|| arreter "fichier étranger', '|| echo "fichier étranger',
     "promotion-apres-essai.sh"),
    ("compilateur de la publication flottant", R, "        with:\n          toolchain: 1.100.1\n\n      - name: Front",
     "\n      - name: Front", "ci-outils-epingles.sh"),
    ("nightly du jour", W, "          toolchain: nightly-2026-12-01", "          toolchain: nightly", "ci-outils-epingles.sh"),
    ("clippy retiré du job Windows", P, "          cargo clippy --locked -p avash --all-targets -- -D warnings\n      # Le pseudo-terminal",
     "      # Le pseudo-terminal", "ci-portes-completes.sh"),
    ("clippy du pseudo-terminal retiré du job Windows", P,
     "          cargo clippy --locked -p avash-pty --all-targets -- -D warnings\n          cargo test --locked -p avash-pty --all-targets\n      # Sous dérogation : les tests du trousseau écrivent dans\n      # le vrai Gestionnaire",
     "          cargo test --locked -p avash-pty --all-targets\n      # Sous dérogation : les tests du trousseau écrivent dans\n      # le vrai Gestionnaire",
     "ci-portes-completes.sh"),
    ("audit cargo dans le job qu'attend la suite bout en bout", P, "      - name: \"Rust : build release\"\n",
     "      - name: audit\n        run: cargo audit\n      - name: \"Rust : build release\"\n", "ci-portes-completes.sh"),
    ("mutation qui se tait", L, "$FILTRES -o mutants || code=$?", "$FILTRES -o mutants || true", "ci-portes-completes.sh"),
    ("tranche passée à --shard à la place de l'éclat", L, '${ECLAT:+--shard "$ECLAT"}', '${TRANCHE:+--shard "$TRANCHE"}',
     "ci-portes-completes.sh"),
    ("éclats de mutation comptés de un", "scripts/mutation-plan.py", '"eclat": f"{k - 1}/{tranches}"',
     '"eclat": f"{k}/{tranches}"', "ci-portes-completes.sh"),
    ("bilan de mutation qui accepte une tranche manquante", "scripts/mutation-bilan.py",
     "        sys.exit(1)\n\n\nif __name__", "        sys.exit(0)\n\n\nif __name__", "ci-portes-completes.sh"),
    ("bilan de mutation qui plante sur un mutant sans fonction", "scripts/mutation-bilan.py",
     '(mutant.get("function") or {}).get("function_name")', 'mutant["function"]["function_name"]', "ci-portes-completes.sh"),
    ("bilan de mutation qui compte une tranche à la ligne de base en échec", "scripts/mutation-bilan.py",
     'if any(i.get("summary") != "Success" for i in bases):', "if False:", "ci-portes-completes.sh"),
    ("bilan de mutation qui ne compare pas ses issues au plan", "scripts/mutation-bilan.py",
     'ecart = g["mutants"] is not None and g["lus"] != g["mutants"]', "ecart = False", "ci-portes-completes.sh"),
    ("étape Windows qui ne s'arrête pas à un clippy rouge", P,
     "        working-directory: rdp-sidecar\n        shell: bash\n", "        working-directory: rdp-sidecar\n",
     "ci-portes-completes.sh"),
    ("étape PowerShell qui laisse passer une commande en échec", P,
     "          $PSNativeCommandUseErrorActionPreference = $true\n          New-Item", "          New-Item",
     "ci-portes-completes.sh"),
    ("palier rapide vert sur une référence inconnue", "scripts/verif-rapide.sh",
     'if ! git -C "$ROOT" rev-parse --verify --quiet "$DEPUIS^{commit}" >/dev/null; then', "if false; then",
     "verif-rapide-reference-inconnue.sh"),
    ("clé publique de mise à jour remplacée", C, '"pubkey": "dW50', '"pubkey": "QUFB', "configuration-publication.sh"),
    ("adresse de mise à jour en http", C, '"https://github.com/AdrienAvalon/avash/releases/latest/download/latest.json"',
     '"http://exemple.invalid/latest.json"', "configuration-publication.sh"),
    ("symboles livrés", "Cargo.toml", "strip = true", "strip = false", "configuration-publication.sh"),
    ("informations de mise au point en release", "rdp-sidecar/Cargo.toml", "strip = true\n", "strip = true\ndebug = true\n",
     "configuration-publication.sh"),
    ("dépôt git inconnu admis", "deny.toml", 'unknown-git = "deny"', 'unknown-git = "allow"', "configuration-publication.sh"),
    ("licence GPL-2.0-only admise", "deny.toml", '"CDLA-Permissive-2.0",', '"CDLA-Permissive-2.0", "GPL-2.0-only",',
     "configuration-publication.sh"),
    ("PKGBUILD désaccordé du .SRCINFO", "packaging/aur/avash/PKGBUILD", "pkgver=", "pkgver=0.0.1\n#", "configuration-publication.sh"),
    ("hook qui accepte un fichier non suivi", "scripts/hooks/pre-commit", 'if [ -n "$non_suivis" ]; then', "if false; then",
     "hook-pre-commit-temoin-check.sh"),
    ("check.sh dit vert avec des contrôles sautés", "check.sh", "if [ ${#FAILED[@]} -eq 0 ] && [ ${#SAUTES[@]} -ne 0 ]; then",
     "if false; then", "check-controles-sautes-visibles.sh"),
    ("la CI ne joue plus les tests des serveurs de test", P,
     '            cargo test --locked --manifest-path "$s/Cargo.toml"\n', "", "portes-crates-hors-workspace.sh"),
    ("check.sh ne joue plus les tests du serveur VNC", "check.sh",
     'run "tests serveur VNC"  "$SERVEUR_VNC" cargo test --locked\n', "", "portes-crates-hors-workspace.sh"),
    ("une garde que seule la porte locale appelle", "scripts/gardes.sh",
     '  run "TLS des bureaux : signature vérifiée" "$ROOT" ./scripts/tests/rdp-tls-signature-verifiee.sh\n', "",
     "gardes-toutes-appelees.sh"),
    ("une réponse coupée de VirusTotal plante", "scripts/virustotal.py",
     "KeyError, http.client.HTTPException)", "KeyError)", "release-rapport-verification.sh"),
    ("portes-amont conclut sans l'amont", "scripts/portes-amont.sh", 'if [ "$illisibles" -ne 0 ] || [ "$compares" -eq 0 ]; then',
     "if false; then", "portes-amont-registre-injoignable.sh"),
]

muettes = []
for libelle, fichier, avant, apres, garde in MUTATIONS:
    chemin = os.path.join(copie, fichier)
    origine = open(chemin, encoding="utf-8").read()
    if avant not in origine:
        muettes.append(f"{libelle} : texte d'origine introuvable dans {fichier} (liste à mettre à jour)")
        continue
    open(chemin, "w", encoding="utf-8").write(origine.replace(avant, apres, 1))
    try:
        r = subprocess.run(["bash", os.path.join(copie, "scripts/tests", garde)], cwd=copie,
                           capture_output=True, text=True, timeout=300,
                           env=dict(os.environ, GARDES_IMBRIQUEES="1"))
        if r.returncode == 0:
            muettes.append(f"{libelle} : {garde} reste verte")
    finally:
        open(chemin, "w", encoding="utf-8").write(origine)

if muettes:
    for m in muettes:
        print(f"  ✗ {m}", file=sys.stderr)
    sys.exit(1)
print(f"  ✓ {len(MUTATIONS)} neutralisations de la chaîne, chacune vue par sa garde")
PY
