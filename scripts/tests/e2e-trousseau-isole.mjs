// Contrôle reproductible : la suite bout en bout ne touche jamais le VRAI
// trousseau de la machine. Sans AVASH_TROUSSEAU dans ENV_APP, l'application
// pilotée prendrait le trousseau réel et y écrirait les clés du journal des
// sessions (journal-keyring, journal-index-head) sous le service « avash ».
//
// Ce test importe le vrai harnais et exige : (1) ENV_APP pose
// AVASH_TROUSSEAU=memoire, même quand l'environnement du lanceur dit autre
// chose ; (2) chaque fichier de scénarios reçoit un trousseau SIMULÉ
// (mémoire, panne ou oublieux), jamais un environnement sans la variable ;
// (3) chaque configuration WebdriverIO de e2e/ hérite du harnais, et chaque
// `env:` du harnais vient d'ENV_APP.
import test from "node:test";
import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";

const racine = join(import.meta.dirname, "..", "..");
const sandbox = mkdtempSync(join(tmpdir(), "avash-e2e-trousseau-"));
process.env.AVASH_E2E_SANDBOX = sandbox;
test.after(() => rmSync(sandbox, { recursive: true, force: true }));
// Un lanceur qui hérite d'un environnement « vrai trousseau » : la suite doit
// l'écraser, pas le transmettre.
process.env.AVASH_TROUSSEAU = "";

const { ENV_APP, envAppPour, TROUSSEAU_DES_SPECS, ACCORD_LOCAL_DES_SPECS, signatureEnv } = await import("../../e2e/wdio.conf.js");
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

test("l'accord au terminal local ne va qu'aux fichiers qui ouvrent un shell", () => {
  // Posée pour toute la suite, la variable ferait passer tous les scénarios
  // avec un cœur qui ouvre un shell sans rien demander : le refus ne serait
  // plus jamais essayé sur la vraie application.
  assert.equal(ENV_APP.AVASH_E2E_TERMINAL_LOCAL, undefined, "ENV_APP ne doit pas poser AVASH_E2E_TERMINAL_LOCAL");
  assert.deepEqual([...ACCORD_LOCAL_DES_SPECS], ["terminal-local.spec.js"]);
  const specs = readdirSync(join(racine, "e2e", "specs")).filter((f) => f.endsWith(".spec.js"));
  assert.ok(specs.includes("terminal-sans-accord.spec.js"), "le scénario du refus a disparu");
  for (const spec of specs) {
    const env = envAppPour([join(racine, "e2e", "specs", spec)]);
    const attendu = ACCORD_LOCAL_DES_SPECS.has(spec) ? "1" : undefined;
    assert.equal(env.AVASH_E2E_TERMINAL_LOCAL, attendu, `${spec} : accord au terminal local inattendu`);
  }
  for (const spec of ACCORD_LOCAL_DES_SPECS) assert.ok(specs.includes(spec), `${spec} n'existe pas`);
  // Le pilote se relance quand l'accord change d'un fichier au suivant : sans
  // cela l'application suivante hériterait de la variable.
  const sans = envAppPour([join(racine, "e2e", "specs", "terminal-sans-accord.spec.js")]);
  const avec = envAppPour([join(racine, "e2e", "specs", "terminal-local.spec.js")]);
  assert.notEqual(signatureEnv(sans), signatureEnv(avec), "la relance du pilote ne voit pas l'accord changer");
  assert.match(readFileSync(join(racine, "e2e", "wdio.conf.js"), "utf8"), /if \(signatureEnv\(env\) !== envDuPilote\)/,
    "onWorkerStart ne compare plus la signature de l'environnement");
  // Le scénario du refus est joué après un fichier qui a l'accord : c'est là
  // qu'un accord resté dans l'environnement se verrait.
  const ordre = [...specs].sort();
  for (const spec of ACCORD_LOCAL_DES_SPECS) {
    assert.ok(ordre.indexOf(spec) < ordre.indexOf("terminal-sans-accord.spec.js"),
      `terminal-sans-accord.spec.js doit être joué après ${spec}`);
  }
  assert.match(readFileSync(join(racine, "e2e", "specs", "terminal-sans-accord.spec.js"), "utf8"),
    /not\.toContain\("AVASH_E2E_TERMINAL_LOCAL"\)/, "le scénario du refus ne vérifie plus l'absence de la variable");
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
    // Deux motifs séparés, ici comme plus bas : une alternance dont une
    // seule branche est ancrée se lit mal (CodeQL,
    // js/regex/missing-regexp-anchor).
    const declareEnv = (l) => /^\s*env[:,]/.test(l) || /[{,]\s*env:/.test(l);
    for (const ligne of texte.split("\n").filter(declareEnv)) {
      const vientDEnvApp = /ENV_APP|envAppPour\(/.test(ligne) || /^\s*env,\s*$/.test(ligne);
      assert.ok(vientDEnvApp, `${conf} : un environnement qui ne vient pas d'ENV_APP : « ${ligne.trim()} »`);
    }
  }
});

test("l'environnement entier du lanceur n'est repris qu'une fois, dans ENV_APP", () => {
  // `const env = process.env` (ou `{ ...process.env }`) puis `env,` en
  // raccourci passerait la garde ligne à ligne ci-dessus. Tout
  // usage de `process.env` comme objet entier (ni `.NOM` ni `[…]` derrière),
  // dans les configurations comme dans les scénarios, est refusé, sauf le
  // `...process.env,` qui ouvre ENV_APP, avant AVASH_TROUSSEAU.
  const fichiers = [];
  const parcourir = (d) => {
    for (const n of readdirSync(d)) {
      const p = join(d, n);
      if (n === "node_modules" || n.startsWith(".")) continue;
      if (statSync(p).isDirectory()) parcourir(p);
      else if (n.endsWith(".js") || n.endsWith(".mjs")) fichiers.push(p);
    }
  };
  parcourir(join(racine, "e2e"));
  let ouvertures = 0;
  for (const f of fichiers) {
    const lignes = readFileSync(f, "utf8").split("\n");
    lignes.forEach((l, i) => {
      if (!/process\.env(?![.\[\w])/.test(l) || /^\s*\/\//.test(l)) return;
      const ouverture = f.endsWith(join("e2e", "wdio.conf.js")) && /^\s*\.\.\.process\.env,\s*$/.test(l);
      assert.ok(ouverture, `${f}:${i + 1} reprend l'environnement entier hors d'ENV_APP : « ${l.trim()} »`);
      ouvertures += 1;
    });
  }
  assert.equal(ouvertures, 1, "ENV_APP doit s'ouvrir par ...process.env, une seule fois");
  // Et la ligne d'AVASH_TROUSSEAU vient après, pour l'écraser.
  const conf = readFileSync(join(racine, "e2e", "wdio.conf.js"), "utf8");
  assert.ok(conf.indexOf("...process.env,") < conf.indexOf('AVASH_TROUSSEAU: "memoire"'),
    "AVASH_TROUSSEAU doit suivre ...process.env dans ENV_APP");
});
