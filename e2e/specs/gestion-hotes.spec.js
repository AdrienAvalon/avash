import { readFileSync } from "node:fs";
import { join } from "node:path";
import { attendreDossier, findFolderRow, findHostRow, openCtx } from "./helpers.js";

const config = () => readFileSync(join(process.env.AVASH_E2E_SANDBOX, ".ssh", "config"), "utf8");
/** Le bloc d'un hôte tel qu'il est écrit, vide s'il n'existe pas. */
const bloc = (alias) =>
  config().split(/\r?\n(?=Host )/).find((b) => b.split(/\r?\n/)[0].trim() === `Host ${alias}`) ?? "";
const attendre = (condition, message) =>
  browser.waitUntil(async () => condition(), { timeout: 10000, timeoutMsg: message });

const remplir = (champs) =>
  browser.execute((c) => {
    for (const [id, valeur] of Object.entries(c)) document.getElementById(id).value = valeur;
    document.getElementById("edit-form").requestSubmit();
  }, champs);
const choisirAuMenu = (menu, acte) =>
  browser.execute((m, a) => document.querySelector(`#${m} [data-act="${a}"]`).click(), menu, acte);
/** Ctrl+clic, envoyé à la ligne : tous les pilotes ne tiennent pas une touche
 *  enfoncée d'un clic à l'autre. */
const ctrlClic = async (alias) =>
  browser.execute(
    (el) => el.dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true })),
    await findHostRow(alias),
  );
const confirmer = async () => {
  await $("#confirm-ok").waitForDisplayed({ timeout: 5000 });
  await $("#confirm-ok").click();
};

describe("Gérer les hôtes", () => {
  it("ajoute un hôte dans un dossier sans ouvrir de session", async () => {
    await openCtx(await findFolderRow("prod"));
    await choisirAuMenu("folder-context", "host");
    await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
    await remplir({ "e-alias": "neuf", "e-addr": "10.77.0.1", "e-user": "ops", "e-port": "2207" });
    await attendre(() => bloc("neuf").includes("10.77.0.1"), "l'hôte n'est pas dans ~/.ssh/config");
    expect(bloc("neuf")).toMatch(/Port 2207/);
    expect(bloc("neuf")).toMatch(/#Folder: prod/);
    // Sous Windows, la ligne a pris plus de huit secondes à paraître : on
    // attend plus longtemps, et l'essai dit le temps mis et ce que la page
    // montrait.
    const debut = Date.now();
    try {
      await findHostRow("neuf", 20000);
    } catch (e) {
      const vu = await browser.execute(() => ({
        fiche: document.getElementById("edit-modal").classList.contains("open"),
        erreur: document.getElementById("e-error").textContent,
        lignes: [...document.querySelectorAll("#host-list [data-cle]")].map((l) => l.dataset.cle),
        avis: document.getElementById("toasts").textContent,
      }));
      throw new Error(`« neuf » absent après 20 s ; la page montre ${JSON.stringify(vu)}`, { cause: e });
    }
    if (Date.now() - debut > 2000) console.log(`ligne du nouvel hôte affichée en ${Date.now() - debut} ms`);
    expect(await $$(".tab").length).toBe(0);
  });

  it("modifie un hôte et le renomme sans perdre le reste", async () => {
    await openCtx(await findHostRow("neuf"));
    await choisirAuMenu("host-context", "edit");
    await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
    await remplir({ "e-alias": "vitrine", "e-addr": "10.77.0.2" });
    await attendre(() => bloc("vitrine").includes("10.77.0.2"), "la modification n'est pas écrite");
    expect(bloc("neuf")).toBe("");
    expect(bloc("vitrine")).toMatch(/Port 2207/);
    expect(bloc("vitrine")).toMatch(/#Folder: prod/);
  });

  it("supprime deux hôtes d'un coup, puis annule : le fichier revient à l'octet près", async () => {
    const avant = config();
    await ctrlClic("vitrine");
    await ctrlClic("db-1");
    expect(await $("#selection-compte").getText()).toBe("2 choisis");
    await $("#selection-supprimer").click();
    await confirmer();
    await attendre(() => bloc("vitrine") === "" && bloc("db-1") === "", "les deux hôtes sont encore là");
    expect(bloc("web-1")).not.toBe("");
    await $("#toasts .avis-action").waitForDisplayed({ timeout: 5000 });
    await $("#toasts .avis-action").click();
    await attendre(() => config() === avant, "l'annulation n'a pas rendu le fichier");
    await findHostRow("db-1");
  });

  it("range deux hôtes dans un dossier neuf en une fois", async () => {
    await ctrlClic("vitrine");
    await ctrlClic("db-1");
    await $("#selection-deplacer").click();
    await $("#move-modal").waitForDisplayed({ timeout: 5000 });
    await $("#move-new").setValue("lot");
    await $("#move-submit").click();
    await attendre(
      () => /#Folder: lot/.test(bloc("vitrine")) && /#Folder: lot/.test(bloc("db-1")),
      "les deux hôtes ne sont pas dans le dossier",
    );
    // Le fichier est écrit avant que la liste ne soit relue.
    await attendreDossier("lot");
  });

  it("supprime un dossier et ses hôtes, après l'avoir dit", async () => {
    await openCtx(await findFolderRow("lot"));
    await choisirAuMenu("folder-context", "delete-all");
    await $("#confirm-ok").waitForDisplayed({ timeout: 5000 });
    expect(await $("#confirm-box").getText()).toMatch(/tous ses hôtes \(2\)/);
    await confirmer();
    await attendre(() => bloc("vitrine") === "" && bloc("db-1") === "", "les hôtes du dossier sont encore là");
    expect(bloc("web-1")).not.toBe("");
  });

  it("garde ses avis à droite de la colonne dans une fenêtre étroite", async () => {
    const long = "web-1-au-nom-bien-trop-long-pour-tenir-dans-sa-colonne";
    const avant = await browser.getWindowSize();
    await browser.setWindowSize(640, 480);
    try {
      await openCtx(await findHostRow("web-1"));
      await choisirAuMenu("host-context", "edit");
      await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
      await remplir({ "e-alias": long });
      await attendre(() => bloc(long) !== "", "le renommage n'est pas écrit");
      await attendre(
        () => browser.execute((nom) => document.getElementById("toasts").textContent.includes(nom), long),
        "l'avis du renommage n'est pas paru",
      );
      const bords = await browser.execute(() => ({
        avis: Math.min(...[...document.querySelectorAll("#toasts .toast")].map((t) => t.getBoundingClientRect().left)),
        colonne: document.querySelector(".sidebar").getBoundingClientRect().right,
      }));
      expect(bords.avis).toBeGreaterThanOrEqual(bords.colonne);
      // Le clic est refusé si l'avis couvre le bouton (clics.js).
      await $("#parametres-btn").click();
      await $("#parametres-modal").waitForDisplayed({ timeout: 5000 });
      await browser.keys("Escape");
      await $("#parametres-modal").waitForDisplayed({ reverse: true, timeout: 5000 });
    } finally {
      await browser.setWindowSize(avant.width, avant.height);
    }
  });
});
