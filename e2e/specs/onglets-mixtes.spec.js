// Onglets SSH et RDP côte à côte : fermer l'un ne doit pas emporter l'autre.
//
// Une session SSH et un bureau RDP ouverts : fermer le SSH doit laisser le
// bureau utilisable, sans reconnexion.
import { startRdpServer, waitForPort, findHostRow, attendreBureauConnecte, doubleCliquer, confirmerFermeture } from "./helpers.js";
const RDP_PORT = 33893;
let srv;

describe("Onglets mixtes SSH + RDP", () => {
  before(async () => { srv = startRdpServer(RDP_PORT); await waitForPort(RDP_PORT); });
  after(() => { if (srv) srv.kill(); });

  it("fermer la session SSH rend la main au bureau RDP, utilisable", async () => {
    // 1. Un bureau RDP.
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await browser.execute(() => {
      const r = document.querySelector('input[name="proto"][value="rdp"]');
      r.checked = true; r.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await $("#m-addr").setValue("127.0.0.1");
    await $("#m-port").setValue(String(RDP_PORT));
    await $("#m-user").setValue("test");
    await $("#m-password").setValue("test");
    await $("#m-submit").click();
    await attendreBureauConnecte();

    // 2. Une session SSH réelle par-dessus, qui devient l'onglet actif.
    const ligne = await findHostRow("test-ssh");
    await doubleCliquer(ligne);
    await browser.waitUntil(async () => (await $$(".tab")).length === 2,
      { timeout: 20000, timeoutMsg: "second onglet absent" });
    await browser.waitUntil(
      async () => browser.execute(() => {
        const c = document.querySelector(".rdp-container");
        return c ? getComputedStyle(c).display === "none" : false;
      }),
      { timeout: 8000, timeoutMsg: "le bureau RDP aurait dû être masqué par le SSH" },
    );

    // 3. On ferme l'onglet SSH, celui qui est actif.
    await browser.execute(() => {
      const actif = document.querySelector(".tab.active .close");
      actif.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    });
    // La session SSH n'est pas forcément déjà live : la question ne vient que si
    // elle l'est.
    if (await browser.execute(() => !!document.querySelector("#confirm-modal.open"))) await confirmerFermeture();

    // 4. Le bureau doit redevenir visible et redevenir l'onglet actif.
    await browser.waitUntil(
      async () => browser.execute(() => {
        const c = document.querySelector(".rdp-container");
        return !!c && getComputedStyle(c).display !== "none";
      }),
      { timeout: 8000, timeoutMsg: "le bureau RDP n'a pas été réaffiché" },
    );
    expect(await $(".tab.active").isExisting()).toBe(true);
    // Et il doit être utilisable : le canvas prend le focus clavier, sans quoi
    // les frappes ne partent nulle part.
    const focalise = await browser.execute(() =>
      document.activeElement?.tagName === "CANVAS");
    expect(focalise).toBe(true);
    // Enfin, la session ne doit pas s'être fermée pendant l'opération.
    expect(await $(".rdp-closed").isExisting()).toBe(false);
  });

  // Dans une fenêtre étroite, ou dépliée, la barre de sécurité d'un onglet SSH
  // prend au terminal des lignes qu'un bureau garde. Si le bureau mesure sa
  // zone pendant qu'elle est encore là, il négocie moins puis redemande la bonne taille ([5]) :
  // une renégociation inutile, que certains xrdp supportent mal (écran figé,
  // session fermée sur la mire de connexion).
  it("un onglet SSH actif ne fausse ni la taille demandée au retour, ni celle d'un bureau qu'on ouvre", async () => {
    // Relève chaque [5] envoyé par la page (largeur, hauteur, échelle), et la taille du canevas de tout
    // bureau à l'instant où il entre dans la page (celle qu'il va négocier).
    await browser.execute(() => {
      const releve = (window.__tailles = { demandes: [], ouvertures: [] });
      const envoi = WebSocket.prototype.send;
      WebSocket.prototype.send = function (d) {
        const u = ArrayBuffer.isView(d) ? new Uint8Array(d.buffer, d.byteOffset, d.byteLength) : null;
        if (u && u.length >= 5 && u[0] === 5) releve.demandes.push([u[1] | (u[2] << 8), u[3] | (u[4] << 8)]);
        return envoi.call(this, d);
      };
      new MutationObserver((mutations) => {
        for (const m of mutations) for (const n of m.addedNodes) {
          const c = n instanceof HTMLElement && n.classList.contains("rdp-container") ? n.querySelector("canvas") : null;
          if (c) releve.ouvertures.push([c.width, c.height]);
        }
      }).observe(document.getElementById("terminal"), { childList: true });
    });
    // La taille qu'un bureau doit demander : toute la zone, telle qu'elle est
    // quand il est l'onglet actif (même calcul que `tailleBureau`).
    const zone = () => browser.execute(() => {
      const r = document.getElementById("terminal").getBoundingClientRect();
      const l = Math.round(r.width * window.devicePixelRatio);
      return [l - (l % 2), Math.round(r.height * window.devicePixelRatio)];
    });
    const attendue = await zone();
    // Fermé, le panneau de fichiers ne garde que son trait de bordure.
    expect(await browser.execute(() => document.getElementById("sftp-panel").offsetWidth)).toBeLessThanOrEqual(1);

    // Un onglet SSH par-dessus : sa barre de sécurité passe à la ligne.
    await doubleCliquer(await findHostRow("test-ssh"));
    await browser.waitUntil(async () => (await $$(".tab")).length === 2, { timeout: 20000, timeoutMsg: "onglet SSH absent" });
    await browser.waitUntil(async () => browser.execute(() => !document.getElementById("barre-securite").hidden),
      { timeout: 8000, timeoutMsg: "la barre de sécurité SSH ne s'est pas affichée" });
    // Sur une ligne, elle tient dans la barre du bas : la zone ne bouge pas.
    expect(Math.abs((await zone())[1] - attendue[1])).toBeLessThan(8);
    // Sa propre ligne, comme dans une fenêtre étroite, quelle que soit la nôtre.
    await browser.execute(() => { document.getElementById("barre-securite").style.flexBasis = "100%"; });
    await browser.waitUntil(async () => (await zone())[1] < attendue[1] - 8,
      { timeout: 8000, timeoutMsg: "la barre sur sa propre ligne ne rogne pas la zone" });

    // Retour au bureau : le serveur de test garde sa taille, donc le bureau
    // redemande la sienne toutes les trois secondes ; ce doit toujours être
    // celle de la zone entière.
    await browser.execute(() => { window.__tailles.demandes.length = 0; document.querySelectorAll(".tab")[0].click(); });
    // Au moins une demande de taille après le retour : sans elle, la boucle
    // ci-dessous ne vérifierait rien.
    await browser.waitUntil(async () => browser.execute(() => window.__tailles.demandes.length > 0),
      { timeout: 8000, timeoutMsg: "aucune demande de taille après le retour au bureau" });
    expect(await zone()).toEqual(attendue);
    for (const [l, h] of await browser.execute(() => window.__tailles.demandes)) {
      expect(Math.abs(l - attendue[0])).toBeLessThan(8);
      expect(Math.abs(h - attendue[1])).toBeLessThan(8);
    }

    // Un second bureau, ouvert pendant que l'onglet SSH est actif.
    await browser.execute(() => document.querySelectorAll(".tab")[1].click());
    await browser.waitUntil(async () => browser.execute(() => !document.getElementById("barre-securite").hidden),
      { timeout: 8000, timeoutMsg: "la barre de sécurité SSH n'est pas revenue" });
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await browser.execute(() => {
      const r = document.querySelector('input[name="proto"][value="rdp"]');
      r.checked = true; r.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await $("#m-addr").setValue("127.0.0.1");
    await $("#m-port").setValue(String(RDP_PORT));
    await $("#m-user").setValue("test");
    await $("#m-password").setValue("test");
    await $("#m-submit").click();
    await browser.waitUntil(async () => browser.execute(() => window.__tailles.ouvertures.length > 0),
      { timeout: 20000, timeoutMsg: "le second bureau ne s'est pas ouvert" });
    const [l, h] = (await browser.execute(() => window.__tailles.ouvertures))[0];
    expect(Math.abs(l - attendue[0])).toBeLessThan(8);
    expect(Math.abs(h - attendue[1])).toBeLessThan(8);
  });
});
