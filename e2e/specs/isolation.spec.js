// Chaque fichier de spécifications doit partir d'un état propre : celui semé par
// le harnais, et rien d'autre. Sans cela la suite dépend de son ordre d'exécution
// : un fichier qui crée un dossier ou déplace un hôte fausse les suivants.
// Ce scénario est le garde-fou de cette propriété.

import { readdirSync } from "node:fs";
import { join } from "node:path";
import { HOTES_SEMES } from "../wdio.conf.js";

describe("Isolation entre fichiers de tests", () => {
  it("l'état de départ est celui semé, sans reste des autres scénarios", async () => {
    // Attendre que la liste soit peuplée avant de juger de son contenu.
    await browser.waitUntil(
      async () => (await $$("#host-list .host")).length > 0,
      { timeout: 8000, timeoutMsg: "la liste d'hôtes reste vide" },
    );

    const dossiers = await browser.execute(() =>
      [...document.querySelectorAll("#host-list .folder-row .fname")].map((e) => e.textContent),
    );
    const hotes = await browser.execute(() =>
      [...document.querySelectorAll("#host-list .host .alias")].map((e) => e.textContent),
    );

    // Le harnais ne sème qu'un seul dossier : « prod » (il contient web-1).
    expect(dossiers.sort()).toEqual(["prod"]);
    // Et les hôtes semés : `test-ssh` n'existe que si le sshd local tourne.
    // L'attendu est dérivé du semage plutôt que réénoncé ici.
    expect(hotes.sort()).toEqual([...HOTES_SEMES].sort());
  });

  it("le dossier .ssh ne garde que la configuration semée et la clé du sshd", () => {
    // Ni known_hosts ni clé laissés par un fichier précédent : un premier
    // contact doit en être un dans chaque fichier.
    const restes = readdirSync(join(process.env.AVASH_E2E_SANDBOX, ".ssh"))
      .filter((n) => n !== "config" && !n.startsWith("test_client"));
    expect(restes).toEqual([]);
  });
});
