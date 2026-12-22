// Un serveur rangé dans un dossier de production : cadre, mot « protégé », et
// une confirmation qui nomme la cible avant un collage de plusieurs lignes.
import {
  attendreSessionLive, confirmerFermeture, doubleCliquerHote, ecrirePressePapiers,
  findFolderRow, findHostRow, openCtx,
} from "./helpers.js";

const encadre = () => browser.execute(() => {
  const zone = document.getElementById("terminal");
  return zone.classList.contains("protege") && getComputedStyle(zone).borderTopWidth === "2px";
});
const basculer = async () => {
  await openCtx(await findFolderRow("prod"));
  await $('#folder-context [data-act="protect"]').click();
};

describe("Protection de la production", () => {
  before(async () => {
    await openCtx(await findHostRow("test-ssh"));
    await $('#host-context [data-act="move"]').click();
    await $("#move-modal").waitForDisplayed({ timeout: 5000 });
    await $("#move-new").setValue("prod");
    await $("#move-submit").click();
    await browser.waitUntil(async () => (await $(".folder-row .fcount").getProperty("textContent")) === "2",
      { timeout: 8000, timeoutMsg: "test-ssh n'est pas rangé dans prod" });
    await doubleCliquerHote("test-ssh");
    await attendreSessionLive();
  });

  it("encadre la session et l'écrit en tête", async () => {
    expect(await encadre()).toBe(true);
    expect(await $("#chemin .protege").getProperty("textContent")).toBe("protégé");
    // Le terminal tient dans son cadre : rien ne passe dessous.
    const deborde = await browser.execute(() => {
      const zone = document.getElementById("terminal").getBoundingClientRect();
      const ecran = document.querySelector("#terminal .xterm-screen").getBoundingClientRect();
      return ecran.bottom > zone.bottom - 2 || ecran.right > zone.right - 2;
    });
    expect(deborde).toBe(false);
  });

  it("nomme le serveur avant un collage de plusieurs lignes", async () => {
    await ecrirePressePapiers("echo un\necho deux\n");
    await openCtx(await $(".xterm"));
    await $('#term-context [data-act="paste"]').click();
    await $("#confirm-modal").waitForDisplayed({ timeout: 5000 });
    expect(await $("#confirm-title").getText()).toBe("Coller 2 lignes sur test-ssh, serveur protégé ?");
    await $("#confirm-cancel").click();
    await $("#confirm-modal").waitForDisplayed({ reverse: true, timeout: 5000 });
  });

  it("se retire et se remet par le menu du dossier, session ouverte", async () => {
    await basculer();
    await browser.waitUntil(async () => !(await encadre()), { timeout: 5000, timeoutMsg: "le cadre reste après « Ne plus protéger »" });
    await basculer();
    await browser.waitUntil(encadre, { timeout: 5000, timeoutMsg: "le cadre ne revient pas après « Protéger »" });
    await $(".tab .close").click();
    await confirmerFermeture();
  });
});
