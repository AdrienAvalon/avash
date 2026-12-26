// Terminal local : un shell du poste dans un onglet. La connexion directe en
// mode Local liste les shells que le cœur propose et ouvre celui qu'on
// valide ; la palette ouvre le shell par défaut sans passer par la liste. Le
// scénario tape une commande, lit son résultat, quitte le shell (fin normale,
// pas une coupure) et le relance. Aucun serveur : il tourne sur les trois
// systèmes, avec le shell que chacun propose d'abord.
//
// Le shell livré avec Avash n'est proposé que s'il est à côté de
// l'application : le dernier scénario le vérifie dans les deux cas, et ouvre
// ce shell quand il est là.
import { existsSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { APP } from "../wdio.conf.js";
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

  it("le shell livré avec Avash n'est proposé qu'à côté de l'application, et ses commandes répondent", async () => {
    const livre = existsSync(join(dirname(APP), process.platform === "win32" ? "avash-shell.exe" : "avash-shell"));
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await browser.execute(() => {
      const r = document.querySelector('input[name="proto"][value="local"]');
      r.checked = true;
      r.dispatchEvent(new Event("change", { bubbles: true }));
    });
    let noms = [];
    await browser.waitUntil(async () => {
      noms = await browser.execute(() => [...document.querySelectorAll("#m-local-shell option")].map((o) => o.textContent));
      return noms.length > 0;
    }, { timeout: 10000, timeoutMsg: "le cœur n'a proposé aucun shell" });
    if (!livre) {
      // Un paquet qui ne le livre pas ne le propose pas.
      expect(noms).not.toContain("Shell Avash");
      await $("#m-cancel").click();
      return;
    }
    // Il s'ajoute aux shells du poste, sans passer devant eux.
    expect(noms).toContain("Shell Avash");
    expect(noms[0]).not.toBe("Shell Avash");
    // Un poste dont les fichiers de démarrage laisseraient une trace : ce
    // shell n'en lit aucun.
    const personnel = process.env.AVASH_E2E_SANDBOX;
    const demarrages = [".bashrc", ".brushrc"].map((f) => join(personnel, f));
    for (const f of demarrages) writeFileSync(f, "export AVASH_E2E_DEMARRAGE=lu\n");
    await browser.execute(() => {
      const liste = document.getElementById("m-local-shell");
      liste.value = [...liste.options].find((o) => o.textContent === "Shell Avash").value;
      liste.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await ecouterSortiePty();
    await $("#m-submit").click();
    await attendreSessionLive("le shell livré avec Avash");
    expect(await libelle()).toBe("Shell Avash (local)");

    await echoRevient("I", "incorp7f3b");
    // Ses commandes sont les siennes, pas celles du poste, et un tube les relie.
    await attendreShellCalme();
    await taperDansLeTerminal("echo K$(type -t sort)");
    expect(await resultatDeEcho("K", "builtin")).toBe("builtin");
    await attendreShellCalme();
    await taperDansLeTerminal("echo T$(seq 3 | sort -r | head -n 1)x");
    expect(await resultatDeEcho("T", "3x")).toBe("3x");
    // Aucun fichier d'historique : la variable qui le désigne est vide.
    await attendreShellCalme();
    await taperDansLeTerminal("echo H${HISTFILE:-vide}7");
    expect(await resultatDeEcho("H", "vide7")).toBe("vide7");
    // Ni fichier de démarrage du poste.
    await attendreShellCalme();
    await taperDansLeTerminal("echo R${AVASH_E2E_DEMARRAGE:-non}5");
    expect(await resultatDeEcho("R", "non5")).toBe("non5");
    // Une commande qui en lance une autre trouve celles du shell.
    await attendreShellCalme();
    await taperDansLeTerminal("echo X$(echo rel4 | xargs printf %s)9");
    expect(await resultatDeEcho("X", "rel49")).toBe("rel49");

    await fermerOngletActif({ vivant: true });
    await browser.waitUntil(async () => (await $$(".tab")).length === 0,
      { timeout: 5000, timeoutMsg: "l'onglet du shell livré ne s'est pas fermé" });
    // La session finie, rien n'a été écrit dans le dossier personnel.
    expect(existsSync(join(personnel, ".brush_history"))).toBe(false);
    for (const f of demarrages) rmSync(f);
  });
});
