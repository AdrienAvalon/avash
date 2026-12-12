// Contrôle reproductible de la garde du sshd SYSTÈME sous Windows.
//
// Sous Windows, `preparerSshdWindows` (e2e/wdio.conf.js) démarre le service
// sshd du SYSTÈME, remplace le contenu de
// C:\ProgramData\ssh\administrators_authorized_keys par la clé du bac à sable,
// réécrit ses ACL et redémarre le service. Lancé par un `npm test` dans un
// terminal élevé, il ferait perdre les clés d'administration de la machine et
// laisserait la clé de test autorisée sur son port 22.
//
// La garde doit refuser ce chemin hors CI (ou E2E_SSHD_SYSTEME posé en
// connaissance de cause), AVANT tout démarrage de service : on le vérifie ici
// en constatant que l'erreur levée nomme bien E2E_SSHD_SYSTEME, et non l'échec
// tardif d'un `Start-Service` (powershell) qui prouverait que le chemin système
// a déjà été emprunté.
import test from "node:test";
import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { join } from "node:path";

// Éviter que l'import du harnais ne crée un vrai bac à sable temporaire : on lui
// en désigne un (jamais créé sur le disque, la garde tranche avant tout accès).
process.env.AVASH_E2E_SANDBOX ??= join(tmpdir(), "avash-e2e-garde-test");

test("preparerSshdWindows refuse de modifier le sshd système hors CI", async () => {
  const { CI, E2E_SSHD_SYSTEME } = process.env;
  delete process.env.CI;
  delete process.env.E2E_SSHD_SYSTEME;
  try {
    const { preparerSshdWindows } = await import("../../e2e/wdio.conf.js");
    assert.equal(
      typeof preparerSshdWindows,
      "function",
      "preparerSshdWindows doit être exporté pour être vérifiable",
    );
    assert.throws(
      () => preparerSshdWindows("clef.pub"),
      /E2E_SSHD_SYSTEME/,
      "sans garde, le chemin Windows écrase administrators_authorized_keys du système au lieu de refuser",
    );
  } finally {
    if (CI !== undefined) process.env.CI = CI;
    if (E2E_SSHD_SYSTEME !== undefined) process.env.E2E_SSHD_SYSTEME = E2E_SSHD_SYSTEME;
  }
});

test("la clé de test ne s'accumule pas d'une suite interrompue à l'autre", async () => {
  const { mkdtempSync, writeFileSync, readFileSync, existsSync, rmSync } = await import("node:fs");
  const { ecrireCleDeTest } = await import("../../e2e/wdio.conf.js");
  const d = mkdtempSync(join(tmpdir(), "avash-autorisees-"));
  try {
    const autorisees = join(d, "administrators_authorized_keys");
    const admin = "ssh-ed25519 AAAAadmin admin@poste";
    writeFileSync(autorisees, `${admin}\n`);
    // Première suite : sauvegarde de l'origine, clé marquée ajoutée.
    const sauvegarde = ecrireCleDeTest(autorisees, "ssh-ed25519 AAAAtest essai");
    assert.equal(readFileSync(sauvegarde, "utf8"), `${admin}\n`);
    assert.match(readFileSync(autorisees, "utf8"), /AAAAtest essai avash-e2e/);
    // Interrompue : la sauvegarde reste, le fichier garde la clé. La suite
    // suivante ne doit ni écraser la sauvegarde ni empiler une seconde clé.
    ecrireCleDeTest(autorisees, "ssh-ed25519 AAAAneuve essai");
    assert.equal(readFileSync(sauvegarde, "utf8"), `${admin}\n`, "la sauvegarde d'origine a été écrasée par le fichier pollué");
    const lignes = readFileSync(autorisees, "utf8").trim().split("\n");
    assert.deepEqual(lignes, [admin, "ssh-ed25519 AAAAneuve essai avash-e2e"]);
    // Une ligne marquée orpheline, sans sauvegarde, est retirée aussi.
    rmSync(sauvegarde);
    writeFileSync(autorisees, `${admin}\nssh-ed25519 AAAAvieille x avash-e2e\n`);
    ecrireCleDeTest(autorisees, "ssh-ed25519 AAAAtest essai");
    assert.ok(!readFileSync(autorisees, "utf8").includes("AAAAvieille"));
    assert.ok(existsSync(sauvegarde));
  } finally {
    rmSync(d, { recursive: true, force: true });
  }
});
