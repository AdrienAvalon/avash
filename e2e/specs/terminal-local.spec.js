// Terminal local : un shell du poste dans un onglet. La connexion directe en
// mode Local liste les shells que le cœur propose et ouvre celui qu'on
// valide ; la palette ouvre le shell par défaut sans passer par la liste. Le
// scénario tape une commande, lit son résultat, quitte le shell (fin normale,
// pas une coupure) et le relance. Aucun serveur : il tourne sur les trois
// systèmes, avec le shell que chacun propose d'abord.
import {
  attendreSessionLive, attendreShellCalme, ecouterSortiePty, fermerOngletActif, resultatDeEcho, sortiePty,
  taperDansLeTerminal,
} from "./helpers.js";

describe("Terminal local : un shell du poste dans un onglet", () => {
  const libelle = () => browser.execute(() => document.querySelector(".tab.active .label")?.textContent ?? "");

  /** `echo <préfixe><jeton>` tapé au clavier : le shell en rend le résultat
   *  seul sur sa ligne, dans tous ceux qu'un poste propose. Jeton sans lettre
   *  doublée : la saisie synthétique en perd parfois une. */
  async function echoRevient(prefixe, jeton) {
    await attendreShellCalme();
    await taperDansLeTerminal(`echo ${prefixe}${jeton}`);
    expect(await resultatDeEcho(prefixe, jeton)).toBe(jeton);
  }

  it("le mode Local liste les shells du poste et ouvre celui qu'on valide", async () => {
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await browser.execute(() => {
      const r = document.querySelector('input[name="proto"][value="local"]');
      r.checked = true;
      r.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await browser.waitUntil(async () => !(await $("#m-local-row").getAttribute("hidden")) && (await $("#m-addr-row").getAttribute("hidden")) !== null,
      { timeout: 3000, timeoutMsg: "le formulaire n'est pas passé en mode Local" });
    // Un shell du poste s'ouvre, il ne se joint pas : le bouton le dit.
    expect(await $("#m-submit").getProperty("textContent")).toBe("Ouvrir");

    // La liste vient du cœur : au moins un shell, dont celui que la liste
    // présente choisi.
    let shells = [];
    await browser.waitUntil(async () => {
      shells = await browser.execute(() =>
        [...document.querySelectorAll("#m-local-shell option")].map((o) => ({ nom: o.textContent, choisi: o.selected })));
      return shells.length > 0;
    }, { timeout: 10000, timeoutMsg: "le cœur n'a proposé aucun shell" });
    const choisi = shells.find((s) => s.choisi);
    expect(choisi).toBeDefined();

    await ecouterSortiePty();
    await $("#m-submit").click();
    await attendreSessionLive("le terminal local");
    // Le libellé porte « (local) » : aucun alias d'hôte ne s'y confond.
    expect(await libelle()).toBe(`${choisi.nom} (local)`);
    // Ni SFTP ni barre de sécurité : aucun hôte distant derrière l'onglet.
    expect(await $("#sftp-toggle").isEnabled()).toBe(false);
    expect((await $$(".tab")).length).toBe(1);

    await echoRevient("L", "local7f3b");
  });

  it("quitter le shell termine l'onglet sans coupure, et Entrée le relance", async () => {
    await taperDansLeTerminal("exit");
    await browser.keys("Enter");
    await browser.waitUntil(async () => (await $$(".state.closed")).length === 1, {
      timeout: 10000,
      timeoutMsg: `l'onglet n'est pas passé à « terminé » après exit ; le terminal disait :\n${(await sortiePty()).slice(-400)}`,
    });
    // Une fin normale : ni « coupée », ni perte de port.
    expect(await browser.execute(() => document.querySelector(".tab.dead")?.title)).toBe("Session terminée");

    // Le focus est resté sur le terminal de l'onglet : Entrée y relance le
    // même shell, dans le même onglet.
    await taperDansLeTerminal("");
    await browser.keys("Enter");
    await attendreSessionLive("le terminal local relancé");
    expect((await $$(".tab")).length).toBe(1);
    expect((await $$(".state.closed")).length).toBe(0);
    await echoRevient("R", "relance7f3b");

    await fermerOngletActif({ vivant: true });
    await browser.waitUntil(async () => (await $$(".tab")).length === 0,
      { timeout: 5000, timeoutMsg: "l'onglet du terminal local ne s'est pas fermé" });
  });

  it("la palette ouvre le shell par défaut, sans passer par le formulaire", async () => {
    await browser.keys(["Control", "k"]);
    const champ = await $("#palette-input");
    await champ.waitForDisplayed({ timeout: 5000 });
    await champ.setValue("Terminal local");
    const entree = await $("#palette-results .item");
    await entree.waitForDisplayed({ timeout: 5000 });
    expect(await entree.$(".name").getProperty("textContent")).toBe("Terminal local");
    await entree.click();

    await attendreSessionLive("le terminal local de la palette");
    expect(await libelle()).toContain(" (local)");
    expect(await $("#manual-modal").isDisplayed()).toBe(false);
    await echoRevient("P", "palet7f3b");

    await fermerOngletActif({ vivant: true });
    await browser.waitUntil(async () => (await $$(".tab")).length === 0,
      { timeout: 5000, timeoutMsg: "l'onglet du terminal local ne s'est pas fermé" });
  });
});
