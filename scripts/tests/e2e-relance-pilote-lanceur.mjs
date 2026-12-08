// Contrôle reproductible : la relance du pilote WebDriver vit dans le LANCEUR.
//
// `relancerPiloteSiMort` (e2e/wdio.conf.js) ne doit pas tourner dans
// `beforeSession`, hook du PROCESSUS DE TRAVAIL (@wdio/runner) : la poignée
// `tauriDriver` et le compteur `relances` sont posés par onPrepare dans le
// LANCEUR (@wdio/cli). Dans le travailleur, `tauriDriver` vaut undefined (le
// kill ne tue rien), `relances` repart de zéro à chaque fichier, et le
// tauri-driver relancé appartient au travailleur : onComplete (lanceur) ne le
// tuerait jamais et un pilote orphelin garderait le port 4444.
//
// La relance vit donc dans le hook de lanceur `onWorkerStart`. Ce test le
// vérifie sans dépendre d'un vrai tauri-driver : (1) `onWorkerStart` existe ;
// (2) hors chemin embarqué, `beforeSession` ne touche pas au pilote : il se
// contente de resemer le bac à sable et rend la main aussitôt.
import test from "node:test";
import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { mkdtempSync } from "node:fs";

// Bac à sable réel désigné : l'import ne doit pas en créer un autre, et
// `beforeSession` (via seedSandbox) écrit dedans.
const sandbox = mkdtempSync(join(tmpdir(), "avash-e2e-relance-"));
process.env.AVASH_E2E_SANDBOX = sandbox;
// On force le chemin NON embarqué (celui du pilote tauri-driver) : c'est lui
// que le contrôle vise ; le chemin embarqué lance l'application autrement.
delete process.env.E2E_EMBARQUE;

const { config } = await import("../../e2e/wdio.conf.js");

test("la relance du pilote est un hook de lanceur (onWorkerStart), pas de travailleur", () => {
  // onWorkerStart tourne dans @wdio/cli avant chaque travailleur, là où vivent
  // la poignée tauriDriver et relances.
  assert.equal(typeof config.onWorkerStart, "function",
    "onWorkerStart (hook de lanceur) doit porter la vérification/relance du pilote");
});

test("beforeSession ne relance plus le pilote depuis le travailleur", async (t) => {
  // Sous Windows ou en embarqué, beforeSession lance l'application lui-même :
  // ce test ne vise que le chemin tauri-driver.
  if (process.platform === "win32" || config.port === 4445) {
    t.skip("chemin embarqué : pas de pilote tauri-driver à relancer ici");
    return;
  }
  // Sans pilote sur 4444, une relance depuis beforeSession boucle ~20 s avant
  // de lever. beforeSession ne doit que resemer le bac à sable et rendre la
  // main en quelques millisecondes, sans jamais spawner de tauri-driver.
  const debut = Date.now();
  await config.beforeSession();
  const ecoule = Date.now() - debut;
  assert.ok(ecoule < 5000,
    `beforeSession ne doit pas piloter la relance (rendu en ${ecoule} ms ; une relance pilotée ici bloquerait ~20 s pilote absent)`);
});
