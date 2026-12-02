// Contrôle reproductible : les scénarios bout en bout qui lancent eux-mêmes
// le processus RDP (`avash-rdp`) ne touchent jamais le VRAI fichier de
// confiance de l'utilisateur (`rdp_known_hosts`).
//
// Trouvé le 2 décembre 2026 (tour 1 de la relecture adverse des tickets RDP) :
// ces scénarios lançaient le processus avec l'environnement du lanceur, donc
// sans AVASH_HOME. Il épinglait le certificat du serveur de test dans le
// fichier réel du poste, et un certificat régénéré faisait ensuite échouer le
// scénario (« le certificat de 127.0.0.1:33896 a changé »).
//
// Ce test exige : (1) que `envSidecarIsole()` pose un AVASH_HOME neuf, jetable,
// autre que celui du lanceur, avec le trousseau simulé ; (2) que chaque
// lancement de `avash-rdp` dans e2e/specs passe cet environnement. Contre les
// scénarios d'avant, (2) échoue.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const racine = join(import.meta.dirname, "..", "..");
// Le harnais crée son bac à sable à l'import : un jetable, effacé ensuite.
const sandbox = mkdtempSync(join(tmpdir(), "avash-e2e-sidecar-garde-"));
process.env.AVASH_E2E_SANDBOX = sandbox;
test.after(() => rmSync(sandbox, { recursive: true, force: true }));

test("envSidecarIsole pose un AVASH_HOME jetable et le trousseau simulé", async () => {
  process.env.AVASH_HOME = "/home/quelquun";
  const { envSidecarIsole } = await import("../../e2e/specs/sidecar-isole.js");
  const a = envSidecarIsole();
  const b = envSidecarIsole();
  assert.notEqual(a.AVASH_HOME, "/home/quelquun", "AVASH_HOME du lanceur transmis");
  assert.ok(a.AVASH_HOME.startsWith(tmpdir()), a.AVASH_HOME);
  assert.notEqual(a.AVASH_HOME, b.AVASH_HOME, "un bac à sable par lancement");
  assert.equal(a.AVASH_TROUSSEAU, "memoire");
  rmSync(a.AVASH_HOME, { recursive: true, force: true });
  rmSync(b.AVASH_HOME, { recursive: true, force: true });
});

test("chaque lancement de avash-rdp dans les scénarios passe l'environnement isolé", () => {
  const specs = readdirSync(join(racine, "e2e", "specs")).filter((f) => f.endsWith(".js"));
  let lancements = 0;
  for (const spec of specs) {
    const texte = readFileSync(join(racine, "e2e", "specs", spec), "utf8");
    // Chaque `spawn(` dont la commande est le binaire du processus RDP.
    const appels = texte.split("spawn(").slice(1).filter((a) => a.trimStart().startsWith("resolve(\"../rdp-sidecar/target/release/avash-rdp\")"));
    for (const appel of appels) {
      lancements += 1;
      const jusquaFin = appel.slice(0, appel.indexOf(");") + 1);
      assert.match(jusquaFin, /env:\s*envSidecarIsole\(\)/, `${spec} : avash-rdp lancé sans envSidecarIsole()`);
    }
  }
  assert.ok(lancements >= 4, `lancements de avash-rdp introuvables (${lancements})`);
});
