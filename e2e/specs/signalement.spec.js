// « Signaler un problème » dans l'application réelle : le rapport préparé par le
// cœur ne nomme aucun hôte de la configuration, et ce qui se copie est ce qui se
// lit. La page des signalements ne s'ouvre pas ici.
import { userInfo } from "node:os";
import { HOTES_SEMES } from "../wdio.conf.js";
import { lirePressePapiers } from "./helpers.js";

describe("Signaler un problème", () => {
  it("prépare un rapport sans nom de serveur, que l'on relit et copie", async () => {
    await $("#parametres-btn").click();
    await $("#param-signaler").waitForDisplayed({ timeout: 5000 });
    await $("#param-signaler").click();
    const technique = await $("#signaler-technique");
    await browser.waitUntil(async () => (await technique.getValue()).includes("version"), { timeout: 15000, timeoutMsg: "les détails techniques n'arrivent pas" });
    const texte = await technique.getValue();
    for (const su of [...HOTES_SEMES, "10.0.0.1", "deploy", userInfo().username]) {
      expect(texte.split(/[^\p{L}\p{N}_.-]+/u)).not.toContain(su);
    }
    await $("#signaler-fait").setValue("un essai");
    await $("#signaler-copier").click();
    await browser.waitUntil(async () => (await lirePressePapiers()).includes("un essai"), { timeout: 8000, timeoutMsg: "le rapport n'est pas dans le presse-papiers" });
    expect(await lirePressePapiers()).toContain(texte.trim().split("\n")[0]);
    await $("#signaler-fermer").click();
    await $("#signaler-modal").waitForDisplayed({ reverse: true, timeout: 5000 });
  });
});
