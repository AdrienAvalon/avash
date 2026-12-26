// L'écran des hôtes sur la vraie application : recherche, clavier, session
// ouverte depuis le tableau, retour par « Tous ».
import { attendreSessionLive, confirmerFermeture, openCtx } from "./helpers.js";
import { EMBARQUE, HOTES_SEMES, LOCAL_SERVERS } from "../wdio.conf.js";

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
/** Le pilote rend la main avant que la page ait traité la touche : on attend. */
const attendreFocus = (juste, quoi) => browser.waitUntil(async () => juste(await focus()), { timeout: 5000, timeoutMsg: quoi });

/** Le serveur WebDriver embarqué ne traduit pas Origine : on y forge la touche. */
const origine = () => EMBARQUE
  ? browser.execute(() => { document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", code: "Home", bubbles: true, cancelable: true })); })
  : browser.keys("Home");

describe("Écran des hôtes", () => {
  it("la liste des dossiers défile seule : les sessions restent en vue", async () => {
    const vue = await browser.execute(() => {
      const liste = document.getElementById("host-list");
      const gabarit = liste.firstElementChild;
      const ajouts = Array.from({ length: 60 }, () => liste.appendChild(gabarit.cloneNode(true)));
      liste.scrollTop = 400;
      const haut = document.getElementById("titre-sessions").getBoundingClientRect().top;
      const outils = document.getElementById("keys-btn").getBoundingClientRect().bottom;
      const defile = liste.scrollTop;
      const tous = document.getElementById("hotes-btn").getBoundingClientRect();
      const entiere = tous.height >= 28 && liste.getBoundingClientRect().top >= tous.bottom;
      ajouts.forEach((a) => a.remove());
      return { defile, haut, outils, entiere, fenetre: window.innerHeight };
    });
    expect(vue.defile).toBeGreaterThan(100);
    expect(vue.haut).toBeGreaterThan(0);
    // « Tous » garde sa hauteur : la liste ne l'écrase ni ne la recouvre.
    expect(vue.entiere).toBe(true);
    expect(vue.outils).toBeLessThan(vue.fenetre);
  });

  it("remplace l'accueil et montre les hôtes semés", async () => {
    await expect($("#ecran-hotes")).toBeDisplayed();
    await expect($("#empty-connect")).not.toBeDisplayed();
    expect((await noms()).sort()).toEqual(HOTES_SEMES);
  });

  it("cherche dans le nom, l'adresse et le dossier à la fois", async () => {
    await $("#hotes-q").setValue("web prod");
    await attendreNoms(["web-1"]);
    // « we » suffit déjà à ne garder que lui : la marque dit que toute la
    // saisie est passée.
    await browser.waitUntil(async () => browser.execute(() => document.querySelector("#hotes-corps mark")?.textContent === "web"),
      { timeout: 8000, timeoutMsg: "le texte cherché n'est pas marqué" });
  });

  it("se parcourt aux flèches depuis la recherche", async () => {
    await $("#hotes-q").setValue("1");
    await browser.waitUntil(async () => (await noms()).length >= 2, { timeout: 8000 });
    await $("#hotes-q").click();
    await browser.keys("ArrowDown");
    await attendreFocus((f) => f.startsWith("ssh:"), "↓ ne descend pas dans le tableau");
    const premiere = await focus();
    await browser.keys("ArrowDown");
    await attendreFocus((f) => f.startsWith("ssh:") && f !== premiere, "↓ ne passe pas à la ligne suivante");
    await origine();
    await attendreFocus((f) => f === premiere, "Début ne revient pas à la première ligne");
    await browser.keys("ArrowUp");
    await attendreFocus((f) => f === "hotes-q", "↑ ne remonte pas à la recherche");
  });

  it("garde une recherche dans la colonne de gauche, la retrouve et la supprime", async () => {
    // Recherchée à chaque lecture : le clic redessine la ligne, et sous
    // WebView2 un élément périmé se lit « sans attribut » au lieu d'échouer.
    const vue = () => $("#vues .ligne-cote");
    await $("#hotes-q").setValue("web prod");
    await attendreNoms(["web-1"]);
    await $("#hotes-garder").click();
    await $("#ask-modal").waitForDisplayed({ timeout: 5000 });
    expect(await $("#ask-input").getValue()).toBe("web prod");
    await $("#ask-input").setValue("Web de production");
    await $("#ask-submit").click();
    await vue().waitForDisplayed({ timeout: 5000 });
    await expect(vue().$(".compte")).toHaveText("1");
    await expect($("#hotes-garder")).not.toBeDisplayed();

    // « Tous » quitte la vue ; elle survit à un rechargement et se retrouve.
    await $("#hotes-btn").click();
    await browser.waitUntil(async () => (await noms()).length === HOTES_SEMES.length, { timeout: 8000, timeoutMsg: "« Tous » garde la recherche de la vue" });
    // Le rechargement n'est joué que par tauri-driver (Linux) : par le serveur
    // WebDriver embarqué (Windows, macOS), il coupe parfois la session de
    // pilotage. Il peut rendre la main avant d'avoir eu lieu : la marque posée
    // sur l'ancienne page dit quand la nouvelle a pris sa place. Sans elle, le
    // clic irait à la page qui s'en va.
    if (!EMBARQUE) {
      await browser.execute(() => { window.__avantRechargement = true; });
      await browser.refresh();
      await browser.waitUntil(
        async () => browser.execute(() => window.__avantRechargement !== true && document.readyState === "complete").catch(() => false),
        { timeout: 30000, timeoutMsg: "la page n'a pas été rechargée" },
      );
    }
    await vue().waitForDisplayed({ timeout: 15000 });
    await vue().click();
    await attendreNoms(["web-1"]);
    expect(await $("#hotes-titre").getProperty("textContent")).toBe("Web de production");
    await expect(vue()).toHaveAttribute("aria-current", "true");

    await openCtx(await vue());
    await $('#vue-context [data-act="delete"]').waitForDisplayed({ timeout: 5000 });
    await $('#vue-context [data-act="delete"]').click();
    await expect($("#panneau-vues")).not.toBeDisplayed();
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

  it("Entrée dans la recherche ouvre l'hôte trouvé, qui passe en tête ensuite", async function () {
    // Sans serveur local, `test-ssh` n'est pas semé.
    if (!LOCAL_SERVERS) this.skip();
    await $("#hotes-q").setValue("test-ssh");
    await attendreNoms(["test-ssh"]);
    await $("#hotes-q").click();
    await browser.keys("Enter");
    await attendreSessionLive();
    await expect($("#ecran-hotes")).not.toBeDisplayed();

    // « Tous » ramène le tableau sans fermer la session ; l'onglet la reprend.
    await $("#hotes-btn").click();
    await expect($("#ecran-hotes")).toBeDisplayed();
    expect(await $("#hotes-q").getValue()).toBe("");
    await browser.waitUntil(async () => (await noms())[0] === "test-ssh", {
      timeout: 8000, timeoutMsg: "l'hôte qui vient de servir n'est pas en tête",
    });

    // Rien de la session cachée dessous ne prend la souris. Le rendu WebGL
    // (Windows, macOS) y pose un calque transparent ; le rendu DOM n'en a pas,
    // on en ajoute donc un, au plus haut. Un clic du pilote ne le verrait pas :
    // il vise l'élément, pas ce qui le recouvre.
    const recouverts = await browser.execute(() => {
      const calque = document.createElement("div");
      calque.style.cssText = "position:absolute;inset:0;z-index:2147483647";
      document.querySelector("#terminal .xterm-screen").append(calque);
      const perdus = ["#hotes-q", "#hotes-genres button", "#hotes-verifier", "#hotes-corps tr[data-cle]"].filter((s) => {
        const e = document.querySelector(s);
        const b = e.getBoundingClientRect();
        return !e.contains(document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2));
      });
      calque.remove();
      return perdus;
    });
    expect(recouverts).toEqual([]);
    // La suite entière refuse de cliquer ce que la souris n'atteindrait pas.
    await browser.execute(() => {
      const calque = document.createElement("div");
      calque.id = "calque-d-essai";
      calque.style.cssText = "position:fixed;inset:0;z-index:2147483647";
      document.body.append(calque);
    });
    await expect($("#hotes-verifier").click()).rejects.toThrow("calque-d-essai");
    await browser.execute(() => document.getElementById("calque-d-essai").remove());
    // Ni le clavier : Tab ne mène pas au terminal caché, où la frappe suivante
    // partirait au serveur.
    await browser.execute(() => document.querySelector("#hotes-corps tr[data-cle]").focus());
    for (let i = 0; i < 4; i++) await browser.keys("Tab");
    expect(await browser.execute(() => !!document.activeElement?.closest("#terminal"))).toBe(false);
    await $(".tab").click();
    await expect($("#ecran-hotes")).not.toBeDisplayed();
    await $(".tab .close").click();
    await confirmerFermeture();
    await expect($("#ecran-hotes")).toBeDisplayed();
  });
});
