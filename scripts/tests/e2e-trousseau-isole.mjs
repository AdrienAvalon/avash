// Contrôle reproductible : la suite bout en bout ne touche jamais le VRAI
// trousseau de la machine.
//
// Trouvé le 28 novembre 2026 (tâche 10 du journal de session, phase 2) : la
// suite complète, lancée sur le poste du mainteneur, écrivait les clés du
// journal des sessions (journal-keyring, journal-index-head) dans son Secret
// Service, sous le service « avash » de l'application installée. Rien dans
// ENV_APP ne posait AVASH_TROUSSEAU : l'application pilotée prenait le
// trousseau réel. Il a fallu effacer ces entrées à la main.
//
// Ce test importe le vrai harnais et exige : (1) ENV_APP pose
// AVASH_TROUSSEAU=memoire, même quand l'environnement du lanceur dit autre
// chose ; (2) chaque fichier de scénarios reçoit un trousseau SIMULÉ
// (mémoire, panne ou oublieux), jamais un environnement sans la variable ;
// (3) chaque configuration WebdriverIO de e2e/ hérite du harnais, et chaque
// `env:` du harnais vient d'ENV_APP. Contre le harnais d'avant, (1) échoue.
import test from "node:test";
import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";

const racine = join(import.meta.dirname, "..", "..");
const sandbox = mkdtempSync(join(tmpdir(), "avash-e2e-trousseau-"));
process.env.AVASH_E2E_SANDBOX = sandbox;
test.after(() => rmSync(sandbox, { recursive: true, force: true }));
// Un lanceur qui hérite d'un environnement « vrai trousseau » : la suite doit
// l'écraser, pas le transmettre.
process.env.AVASH_TROUSSEAU = "";

const { ENV_APP, envAppPour, TROUSSEAU_DES_SPECS } = await import("../../e2e/wdio.conf.js");
const SIMULES = new Set(["memoire", "panne", "oublieux"]);

test("ENV_APP pose le trousseau simulé en mémoire, quel que soit l'environnement du lanceur", () => {
  assert.equal(ENV_APP.AVASH_TROUSSEAU, "memoire",
    "ENV_APP doit poser AVASH_TROUSSEAU=memoire : sans lui, l'application pilotée écrit dans le trousseau réel");
});

test("chaque fichier de scénarios reçoit un trousseau simulé", () => {
  assert.equal(typeof envAppPour, "function", "le harnais doit exposer envAppPour");
  const specs = readdirSync(join(racine, "e2e", "specs")).filter((f) => f.endsWith(".spec.js"));
  assert.ok(specs.length > 10, "fichiers de scénarios introuvables");
  for (const spec of specs) {
    const env = envAppPour([join(racine, "e2e", "specs", spec)]);
    assert.ok(SIMULES.has(env.AVASH_TROUSSEAU), `${spec} : trousseau « ${env.AVASH_TROUSSEAU} » non simulé`);
  }
  for (const [spec, mode] of Object.entries(TROUSSEAU_DES_SPECS)) {
    assert.ok(SIMULES.has(mode), `${spec} : dérogation « ${mode} » non simulée`);
  }
  // Un mode hors des simulations ne passe jamais, même déclaré par erreur.
  TROUSSEAU_DES_SPECS["garde-du-test.spec.js"] = "reel";
  assert.throws(() => envAppPour(["e2e/specs/garde-du-test.spec.js"]), /non simulé/);
  delete TROUSSEAU_DES_SPECS["garde-du-test.spec.js"];
});

test("chaque configuration WebdriverIO hérite du harnais, chaque env vient d'ENV_APP", () => {
  const confs = readdirSync(join(racine, "e2e")).filter((f) => /^wdio.*\.conf\.js$/.test(f));
  assert.ok(confs.includes("wdio.conf.js"));
  for (const conf of confs) {
    const texte = readFileSync(join(racine, "e2e", conf), "utf8");
    if (conf !== "wdio.conf.js") {
      assert.match(texte, /from "\.\/wdio\.conf\.js"/, `${conf} doit hériter du harnais (ENV_APP)`);
      assert.doesNotMatch(texte, /\bspawn\(|\benv:/, `${conf} lance un processus hors du harnais`);
      continue;
    }
    for (const ligne of texte.split("\n").filter((l) => /^\s*env[:,]|[{,]\s*env:/.test(l))) {
      assert.match(ligne, /ENV_APP|envAppPour\(|^\s*env,\s*$/,
        `${conf} : un environnement qui ne vient pas d'ENV_APP : « ${ligne.trim()} »`);
    }
  }
});
