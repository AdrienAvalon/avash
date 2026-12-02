// L'environnement des processus RDP (`avash-rdp`) que les scénarios lancent
// eux-mêmes, sans passer par l'application : celui de l'application pilotée
// (ENV_APP, bac à sable et trousseau simulé), avec un AVASH_HOME neuf et
// jetable par lancement.
//
// Trouvé le 2 décembre 2026 (relecture adverse des tickets RDP) : lancés avec
// l'environnement du lanceur, ces processus écrivaient le certificat du
// serveur de test dans le VRAI `rdp_known_hosts` de l'utilisateur, et un
// certificat régénéré faisait échouer le scénario suivant. Gardé par
// scripts/tests/e2e-sidecar-isole.mjs.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ENV_APP } from "../wdio.conf.js";

const crees = [];
process.on("exit", () => {
  for (const d of crees) rmSync(d, { recursive: true, force: true });
});

/** Un environnement neuf pour un lancement de `avash-rdp`. */
export function envSidecarIsole() {
  const foyer = mkdtempSync(join(tmpdir(), "avash-e2e-sidecar-"));
  crees.push(foyer);
  return { ...ENV_APP, AVASH_HOME: foyer, AVASH_TROUSSEAU: "memoire" };
}
