// Contrôle reproductible : le harnais et les specs suppriment leurs fichiers
// temporaires en fin de course.
//
// Le bac à sable créé par onPrepare (clé privée cliente, clé d'hôte, sshd.log,
// sshd_config) et les mkdtempSync des specs (sftp, rdp-fichiers, vnc-tls,
// serie, rdp-lecteur) occuperaient sinon /tmp ; sur un tmpfs, chaque passage
// consommerait de la mémoire vive jusqu'au redémarrage, et la clé privée
// resterait sur la machine. La garde exige que onComplete supprime le bac à
// sable (sauf E2E_GARDER_SANDBOX pour le débogage) et que chaque spec concernée
// efface sa racine temporaire dans un `after`, sur le modèle de
// rdp-lecteur.spec.js.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const ici = dirname(fileURLToPath(import.meta.url));
const racine = resolve(ici, "../..");
const lire = (rel) => readFileSync(resolve(racine, rel), "utf8");

const conf = lire("e2e/wdio.conf.js");

test("onComplete supprime le bac à sable, sauf E2E_GARDER_SANDBOX", () => {
  // Le corps de onComplete : de sa clé jusqu'à la fermeture de l'objet config.
  const debut = conf.indexOf("onComplete:");
  assert.ok(debut !== -1, "onComplete doit exister dans wdio.conf.js");
  const corps = conf.slice(debut);
  // supprimerDossier (e2e/specs/helpers.js) est récursive et forcée, et
  // réessaie sur EBUSY, que rmSync ne réessaie pas.
  assert.match(corps, /rmSync\(sandbox,\s*\{\s*recursive:\s*true,\s*force:\s*true[^}]*\}\)|supprimerDossier\(sandbox\b/,
    "onComplete doit supprimer le bac à sable (supprimerDossier(sandbox) ou rmSync(sandbox, { recursive, force }))");
  assert.match(corps, /E2E_GARDER_SANDBOX/,
    "onComplete doit conserver le bac à sable si E2E_GARDER_SANDBOX est posé (débogage)");
});

// Chaque spec : la variable racine de sa mkdtempSync doit être effacée dans un
// `after`. On vérifie la présence d'un `after(` et d'un rmSync récursif+forcé sur
// cette variable, sur le modèle de rdp-lecteur.spec.js:after.
for (const { fichier, variable } of [
  { fichier: "e2e/specs/sftp.spec.js", variable: "racine" },
  { fichier: "e2e/specs/rdp-fichiers.spec.js", variable: "racine" },
  { fichier: "e2e/specs/vnc-tls.spec.js", variable: "dossierCert" },
  { fichier: "e2e/specs/serie.spec.js", variable: "dossier" },
]) {
  test(`${fichier} : sa racine temporaire est nettoyée dans un after`, () => {
    const src = lire(fichier);
    assert.match(src, /after\(/,
      `${fichier} doit avoir un hook after pour nettoyer ses temporaires`);
    const motif = new RegExp(`rmSync\\(${variable},\\s*\\{\\s*recursive:\\s*true,\\s*force:\\s*true\\s*\\}\\)`);
    assert.match(src, motif,
      `${fichier} doit supprimer ${variable} (rmSync récursif et forcé) en fin de suite`);
  });
}
