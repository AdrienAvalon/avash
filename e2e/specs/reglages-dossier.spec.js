// Les réglages SSH d'un dossier : un hôte sans clé à lui se connecte avec celle
// du dossier, écrite dans ~/.ssh/config, et « Annuler » rend le fichier.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  attendreSessionLive, confirmerFermeture, doubleCliquerHote, findFolderRow, findHostRow, openCtx,
} from "./helpers.js";

const config = () => readFileSync(join(process.env.AVASH_E2E_SANDBOX, ".ssh", "config"), "utf8").replaceAll("\r\n", "\n");
const attendre = (condition, message) =>
  browser.waitUntil(async () => condition(), { timeout: 10000, timeoutMsg: message });
const choisirAuMenu = (menu, acte) =>
  browser.execute((m, a) => document.querySelector(`#${m} [data-act="${a}"]`).click(), menu, acte);
const remplir = (formulaire, champs) =>
  browser.execute((f, c) => {
    for (const [id, valeur] of Object.entries(c)) document.getElementById(id).value = valeur;
    document.getElementById(f).requestSubmit();
  }, formulaire, champs);
const ouvrirReglages = async () => {
  await openCtx(await findFolderRow("labo"));
  await choisirAuMenu("folder-context", "settings");
  await $("#folder-settings-modal").waitForDisplayed({ timeout: 5000 });
};
// Le bandeau s'affiche un peu après l'écriture du fichier : on l'attend, puis on
// y clique, sur « Annuler » ou sur lui-même pour le fermer.
const cliquerAvisRegle = (cible) =>
  browser.waitUntil(() => browser.execute((c) => {
    const avis = [...document.querySelectorAll("#toasts .toast")].find((b) => b.textContent.includes("Réglages SSH enregistrés"));
    const element = c ? avis?.querySelector(c) : avis;
    element?.click();
    return Boolean(element);
  }, cible), { timeout: 5000, timeoutMsg: "le bandeau des réglages ne s'affiche pas" });
const BLOC = "# Avash-Folder-Settings: labo\nHost test-ssh\n";

describe("Réglages SSH d'un dossier", () => {
  let cle;

  before(async () => {
    cle = /IdentityFile "?([^"\n]+test_client)/.exec(config())[1];
    await openCtx(await findHostRow("test-ssh"));
    await $('#host-context [data-act="move"]').click();
    await $("#move-modal").waitForDisplayed({ timeout: 5000 });
    await $("#move-new").setValue("labo");
    await $("#move-submit").click();
    await attendre(() => config().includes("#Folder: labo"), "test-ssh n'est pas rangé dans labo");
    await openCtx(await findHostRow("test-ssh"));
    await choisirAuMenu("host-context", "edit");
    await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
    await remplir("edit-form", { "e-key": "" });
    await attendre(() => !config().includes("test_client"), "l'hôte garde sa clé");
  });

  it("écrit la clé du dossier, et l'hôte s'y connecte avec", async () => {
    await ouvrirReglages();
    expect(await $("#fr-portee").getText()).toContain("1 hôte SSH");
    await remplir("folder-settings-form", { "fr-key": cle });
    await attendre(() => config().includes(BLOC) && config().includes(cle), "le bloc du dossier n'est pas écrit");
    // Fermé ici : même texte que celui du retrait, il n'annulerait plus rien.
    await cliquerAvisRegle(null);
    await doubleCliquerHote("test-ssh");
    await attendreSessionLive();
    await $(".tab .close").click();
    await confirmerFermeture();
  });

  it("montre dans la fiche de l'hôte ce que le dossier lui donne", async () => {
    await openCtx(await findHostRow("test-ssh"));
    await choisirAuMenu("host-context", "edit");
    await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
    await browser.waitUntil(async () => (await $("#e-key").getAttribute("placeholder")) === `${cle} (dossier)`,
      { timeout: 5000, timeoutMsg: "la fiche ne montre pas la clé du dossier" });
    expect(await $("#e-key").getValue()).toBe("");
    await $("#e-cancel").click();
  });

  it("refuse une valeur dangereuse, puis se retire et s'annule", async () => {
    const avant = config();
    await ouvrirReglages();
    await remplir("folder-settings-form", { "fr-user": "a b" });
    await $("#fr-error").waitForDisplayed({ timeout: 5000 });
    expect(config()).toBe(avant);
    await remplir("folder-settings-form", { "fr-user": "", "fr-key": "" });
    await attendre(() => !config().includes("Avash-Folder-Settings"), "le bloc vidé reste");
    await cliquerAvisRegle(".avis-action");
    await attendre(() => config() === avant, "« Annuler » n'a pas rendu le fichier");
  });
});
