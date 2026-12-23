// Connexion SSH de bout en bout : double-clic sur l'hôte « test-ssh » semé,
// servi par le sshd local (auth par clé). Valide la chaîne UI → russh → PTY.
import { attendreSessionLive, ctrlTab, doubleCliquerHote, ecouterSortiePty, fermerOngletActif, resultatDeEcho, sortiePty, taperDansLeTerminal } from "./helpers.js";
import { EMBARQUE, WINDOWS } from "../wdio.conf.js";

describe("SSH : connexion réelle (sshd local)", () => {
  it("double-clic sur test-ssh ouvre une session live", async () => {
    await ecouterSortiePty();
    await doubleCliquerHote("test-ssh");
    // .state.live => pty_open a réussi (connexion + auth par clé + shell ouvert).
    await attendreSessionLive();
    // L'accueil s'efface au profit du terminal.
    await browser.waitUntil(async () => !(await $("#terminal-empty").isDisplayed()),
      { timeout: 5000, timeoutMsg: "accueil encore visible" });
  });

  // Le rendu DOM (Linux) met sa police dans des <style> que la CSP refuse ;
  // styles-xterm.ts les relaie, sans quoi le terminal prend la police
  // proportionnelle de l'interface. Sous WebGL (Windows), rien à lire ici.
  it("le terminal garde sa police à chasse fixe", async function () {
    const etat = await browser.execute(() => {
      const lignes = document.querySelector("#terminal .xterm-rows");
      if (!lignes || getComputedStyle(lignes).display === "none") return null;
      const cs = getComputedStyle(lignes);
      // Deux mots de même longueur, un étroit et un large : à chasse fixe,
      // ils occupent la même largeur.
      const mesure = (texte) => {
        const s = document.createElement("span");
        s.textContent = texte;
        lignes.appendChild(s);
        const l = s.getBoundingClientRect().width;
        s.remove();
        return l;
      };
      return { famille: cs.fontFamily, etroit: mesure("iiiiiiiiii"), large: mesure("WWWWWWWWWW") };
    });
    // Rendu WebGL : pas de lignes DOM à mesurer. Le scénario se dit sauté, pas
    // réussi.
    if (etat === null) this.skip();
    expect(etat.famille).toContain("Avash Mono");
    expect(Math.abs(etat.etroit - etat.large)).toBeLessThan(1);
  });

  // Sous le rendu DOM, les couleurs 24 bits passent par un attribut `style`
  // que la CSP refuse. On écrit un mot dans une couleur qu'aucun thème ne
  // contient et on relit sa couleur calculée. Le mot arrive par l'événement
  // de sortie du terminal : le taper passerait par les guillemets et barres
  // obliques du clavier simulé, peu fiables d'un pilote à l'autre.
  it("le terminal affiche les couleurs 24 bits", async function () {
    await browser.waitUntil(() => browser.execute(() => typeof window.__idPty === "number"),
      { timeout: 10000, timeoutMsg: "aucune sortie du terminal n'a été vue" });
    const ecrire = () => browser.execute(() => window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
      event: "pty-output",
      payload: { id: window.__idPty, data: "\r\n\x1b[38;2;18;52;86mCOULVRAIE\x1b[0m\r\n" },
    }));
    await ecrire();
    const lire = () => browser.execute(() => {
      const lignes = document.querySelector("#terminal .xterm-rows");
      if (!lignes || getComputedStyle(lignes).display === "none") return null;
      return [...lignes.querySelectorAll("span")]
        .filter((s) => s.textContent.includes("COULVRAIE"))
        .map((s) => getComputedStyle(s).color);
    });
    // Rendu WebGL : pas de lignes DOM à relire ; sauté, pas réussi.
    if ((await lire()) === null) this.skip();
    // Réécrit à chaque essai : un shell qui efface l'écran en s'installant
    // (fish, une invite riche) emporterait un mot écrit une seule fois.
    await browser.waitUntil(async () => {
      if ((await lire()).includes("rgb(18, 52, 86)")) return true;
      await ecrire();
      return false;
    }, {
      interval: 400,
      timeout: 8000,
      timeoutMsg: `le mot n'a pas sa couleur 24 bits : ${JSON.stringify(await lire())}`,
    });
  });

  // xterm voit Ctrl+Tab avant l'application et l'enverrait au shell en
  // tabulation (« ec » complété en « echo »). Un seul onglet ici : le shell ne
  // doit rien recevoir, et dit que « ec » n'est pas une commande.
  it("Ctrl+Tab ne tabule pas dans le shell", async () => {
    await taperDansLeTerminal("ec");
    await ctrlTab();
    await browser.keys("Enter");
    const introuvable = /ec: (command )?not found|command not found: ec|unknown command: ec/i;
    await browser.waitUntil(async () => introuvable.test(await sortiePty()), {
      timeout: 10000,
      timeoutMsg: "« ec » a été complété : Ctrl+Tab est parti au shell",
    });
  });

  // Ctrl+B (préfixe de tmux) va au shell, terminal focalisé, pas au panneau
  // SFTP. readline, zsh et fish le lient à « un caractère en arrière » :
  // « echo mk », Ctrl+B, « zv » affiche « mzvk » (confisqué : « mkzv »).
  it("Ctrl+B atteint le shell distant", async () => {
    await taperDansLeTerminal("echo mk");
    await browser.keys(["Control", "b"]);
    await taperDansLeTerminal("zv");
    await browser.keys("Enter");
    // Le serveur WebDriver embarqué (Windows, macOS) ne synthétise que keydown
    // et keyup, sans le code de touche d'où xterm tire le caractère de
    // contrôle : le shell n'y reçoit jamais 0x02. On y vérifie seulement que
    // l'application n'a pas confisqué la touche.
    if (!EMBARQUE) {
      await browser.waitUntil(async () => (await sortiePty()).includes("mzvk"), {
        timeout: 10000,
        timeoutMsg: "Ctrl+B n'a pas atteint le shell distant",
      });
    }
    // Le panneau fait toujours partie de la page, replié : son ouverture tient
    // à la classe `open` (voir `sftpToggle` et sftp.spec.js), pas à sa
    // visibilité, que WebDriver voit vraie même panneau fermé.
    expect((await $("#sftp-panel").getAttribute("class")) ?? "").not.toContain("open");
  });

  // Reconnexion après une coupure : le chemin traverse des gardes délicates
  // (identifiant d'onglet réutilisé, éviction par époque côté Rust,
  // `pty-closed` d'une session terminée). Le serveur ferme la session,
  // l'onglet passe à « terminé », Entrée reconnecte dans le même onglet, et la
  // frappe va à la nouvelle session.
  it("une session terminée par le serveur se reconnecte à Entrée", async () => {
    await taperDansLeTerminal("exit");
    await browser.keys("Enter");
    await browser.waitUntil(async () => (await $$(".state.closed")).length === 1, {
      timeout: 10000,
      timeoutMsg: `l'onglet n'est pas passé à « terminé » après exit ; le terminal disait :\n${(await sortiePty()).slice(-400)}`,
    });
    expect((await $$(".state.live")).length).toBe(0);
    // Le focus est resté sur le terminal de l'onglet : Entrée y relance.
    await taperDansLeTerminal("");
    await browser.keys("Enter");
    await attendreSessionLive("session SSH reconnectée");
    // Toujours un seul onglet : la reconnexion réutilise le sien.
    expect((await $$(".tab")).length).toBe(1);
    expect((await $$(".state.closed")).length).toBe(0);
    // La frappe atteint la nouvelle session : l'écho revient. Jeton sans
    // lettre doublée : la saisie synthétique de WebKitWebDriver en perd une.
    const jeton = "relance7f3b";
    await taperDansLeTerminal(`echo R${jeton}`);
    expect(await resultatDeEcho("R", jeton)).toBe(jeton);
  });

  // Tuer le processus du serveur coupe le transport sans un mot : l'onglet dit
  // « coupée », là où `exit` disait « terminée ».
  it("une connexion coupée se distingue d'une session quittée", async function () {
    // Le shell de Windows n'a pas de `$PPID`.
    if (WINDOWS) this.skip();
    // Par le canal du terminal : la saisie synthétique perdrait un des deux l.
    await browser.execute(() => window.__TAURI_INTERNALS__.invoke("pty_write", { id: window.__idPty, data: "kill -9 $PPID\r" }));
    const mot = $(".tab .mot");
    await browser.waitUntil(async () => (await mot.getProperty("textContent")) === "coupée", {
      timeout: 10000,
      timeoutMsg: `l'onglet ne dit pas « coupée » ; le terminal disait :\n${(await sortiePty()).slice(-400)}`,
    });
    expect(await $(".tab").getAttribute("title")).toBe("Connexion coupée.");
    await taperDansLeTerminal("");
    await browser.keys("Enter");
    await attendreSessionLive("session SSH reconnectée après une coupure");
  });

  // Fermer une session vivante se confirme : Ctrl+W par réflexe readline, ou
  // la croix visée de travers, tuerait ce qui tourne dedans.
  it("fermer un onglet vivant demande confirmation", async () => {
    await browser.keys(["Control", "w"]);
    const modale = await $("#confirm-modal");
    await modale.waitForDisplayed({ timeout: 5000, timeoutMsg: "Ctrl+W a fermé une session vivante sans rien demander" });
    await $("#confirm-cancel").click();
    await modale.waitForDisplayed({ reverse: true, timeout: 5000 });
    // Renoncer garde la session, vivante.
    expect((await $$(".tab")).length).toBe(1);
    expect((await $$(".state.live")).length).toBe(1);
    // La croix aussi demande ; confirmer ferme.
    await fermerOngletActif({ vivant: true });
    await browser.waitUntil(async () => (await $$(".tab")).length === 0, {
      timeout: 5000,
      timeoutMsg: "l'onglet confirmé ne s'est pas fermé",
    });
  });
});
