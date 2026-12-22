// L'écran des hôtes sur la vraie application : recherche, clavier, session
// ouverte depuis le tableau, retour par « Hôtes ».
import { attendreSessionLive, confirmerFermeture } from "./helpers.js";

const noms = () =>
  browser.execute(() => [...document.querySelectorAll("#hotes-corps tr th")].map((n) => n.textContent));
const attendreNoms = async (voulus) => {
  let vus = [];
  await browser.waitUntil(async () => {
    vus = await noms();
    return JSON.stringify(vus) === JSON.stringify(voulus);
  }, { timeout: 8000, timeoutMsg: "le tableau ne montre pas les hôtes attendus" })
    .catch((e) => { throw new Error(`${e.message} : ${JSON.stringify(vus)}`, { cause: e }); });
};
const focus = () => browser.execute(() => document.activeElement?.dataset?.cle ?? document.activeElement?.id ?? "");

describe("Écran des hôtes", () => {
  it("remplace l'accueil et montre les hôtes semés", async () => {
    await expect($("#ecran-hotes")).toBeDisplayed();
    await expect($("#empty-connect")).not.toBeDisplayed();
    expect((await noms()).sort()).toEqual(["db-1", "test-ssh", "web-1"]);
  });

  it("cherche dans le nom, l'adresse et le dossier à la fois", async () => {
    await $("#hotes-q").setValue("web prod");
    await attendreNoms(["web-1"]);
    expect(await $("#hotes-corps mark").getText()).toBe("web");
  });

  it("se parcourt aux flèches depuis la recherche", async () => {
    await $("#hotes-q").setValue("1");
    await browser.waitUntil(async () => (await noms()).length >= 2, { timeout: 8000 });
    await $("#hotes-q").click();
    await browser.keys("ArrowDown");
    const premiere = await focus();
    expect(premiere).toMatch(/^ssh:/);
    await browser.keys("ArrowDown");
    expect(await focus()).not.toBe(premiere);
    await browser.keys("Home");
    await browser.keys("ArrowUp");
    expect(await focus()).toBe("hotes-q");
  });

  it("une adresse inconnue ouvre la connexion directe déjà remplie", async () => {
    await $("#hotes-q").setValue("ada@10.200.0.5:2222");
    await $("#hotes-joindre").waitForDisplayed({ timeout: 8000 });
    await $("#hotes-joindre").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    expect(await $("#m-addr").getValue()).toBe("10.200.0.5");
    expect(await $("#m-port").getValue()).toBe("2222");
    expect(await $("#m-user").getValue()).toBe("ada");
    await $("#m-cancel").click();
  });

  it("Entrée dans la recherche ouvre l'hôte trouvé, qui passe en tête ensuite", async () => {
    await $("#hotes-q").setValue("test-ssh");
    await attendreNoms(["test-ssh"]);
    await $("#hotes-q").click();
    await browser.keys("Enter");
    await attendreSessionLive();
    await expect($("#ecran-hotes")).not.toBeDisplayed();

    // « Hôtes » ramène le tableau sans fermer la session ; l'onglet la reprend.
    await $("#hotes-btn").click();
    await expect($("#ecran-hotes")).toBeDisplayed();
    expect(await $("#hotes-q").getValue()).toBe("");
    await browser.waitUntil(async () => (await noms())[0] === "test-ssh", {
      timeout: 8000, timeoutMsg: "l'hôte qui vient de servir n'est pas en tête",
    });
    await $(".tab").click();
    await expect($("#ecran-hotes")).not.toBeDisplayed();
    await $(".tab .close").click();
    await confirmerFermeture();
    await expect($("#ecran-hotes")).toBeDisplayed();
  });
});
