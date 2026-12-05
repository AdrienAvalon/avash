// L'hôte « doom » de la connexion directe : un onglet de terminal sans aucune
// connexion, où tourne un jeu. Le scénario vérifie qu'il s'ouvre, qu'il rend
// des images, qu'il réagit au clavier et qu'il se ferme sans rien laisser.
import { fermerOngletActif } from "./helpers.js";

const images = () => browser.execute(() => Number(document.querySelector(".xterm")?.dataset.images ?? 0));

describe("Connexion directe — hôte local sans connexion", () => {
  it("ouvre l'onglet, rend des images et suit le clavier", async () => {
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await $("#m-addr").setValue("doom");
    // Sans utilisateur : l'adresse seule suffit, rien n'est demandé.
    await $("#m-submit").click();
    await browser.waitUntil(async () => (await $$(".state.live")).length === 1,
      { timeout: 30000, timeoutMsg: "l'onglet n'est jamais devenu vivant" });
    expect(await $(".tab .label").getProperty("textContent")).toBe("doom");
    // Ni SFTP ni journal : aucun hôte derrière l'onglet.
    expect(await $("#sftp-toggle").isEnabled()).toBe(false);
    await browser.waitUntil(async () => (await images()) > 10,
      { timeout: 20000, timeoutMsg: "le jeu n'a rendu aucune image" });

    // Entrée ouvre le menu, qui se dessine : de nouvelles images arrivent.
    await browser.execute(() => document.querySelector(".xterm-helper-textarea")?.focus());
    const avant = await images();
    await browser.keys("Enter");
    await browser.waitUntil(async () => (await images()) > avant,
      { timeout: 10000, timeoutMsg: "le jeu n'a pas réagi au clavier" });
    if (process.env.AVASH_E2E_CAPTURE) {
      for (let i = 0; i < 3; i++) {
        await browser.keys("Enter");
        await browser.pause(500);
      }
      await browser.pause(3000);
      await browser.saveScreenshot(process.env.AVASH_E2E_CAPTURE);
    }
  });

  it("se ferme comme un onglet ordinaire", async () => {
    await fermerOngletActif({ vivant: true });
    await browser.waitUntil(async () => (await $$(".tab")).length === 0,
      { timeout: 8000, timeoutMsg: "l'onglet ne s'est pas fermé" });
  });
});
