// Fin de session VNC voulue : le serveur ferme proprement le flux (sa session
// a pris fin). Rien ne doit surgir : l'onglet passe « terminé », une ligne
// discrète rappelle les gestes, et Entrée sur le bureau reconnecte.
import { startVncServer, waitForPort, attendreBureauConnecte } from "./helpers.js";
const VNC_PORT = 35906;
let srv;
let journal = "";

async function connecterVnc() {
  await $("#manual-btn").click();
  await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
  await browser.execute(() => {
    const r = document.querySelector('input[name="proto"][value="vnc"]');
    r.checked = true;
    r.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await $("#m-addr").setValue("127.0.0.1");
  await $("#m-port").setValue(String(VNC_PORT));
  await $("#m-password").setValue("test");
  await $("#m-submit").click();
}

describe("VNC : fin de session voulue", () => {
  before(async function () {
    // Sous Windows, le serveur de test est tué sans recevoir de signal : il
    // ne peut pas fermer ses connexions proprement, et des données non lues
    // les réinitialisent (RST). La fermeture propre ne s'y simule pas ainsi.
    if (process.platform === "win32") this.skip();
    srv = startVncServer(VNC_PORT, (ligne) => { journal += ligne; });
    await waitForPort(VNC_PORT);
  });
  after(() => { if (srv) srv.kill(); });

  it("une fermeture propre ne fait rien surgir, et Entrée reconnecte", async () => {
    await connecterVnc();
    await attendreBureauConnecte("le bureau VNC");
    // Le serveur s'arrête : à SIGTERM, son relais ferme chaque connexion
    // proprement (test-vnc-server/src/relais.rs). Le noyau seul ne le
    // garantit pas : des octets reçus et pas encore lus, et c'est une
    // réinitialisation.
    srv.kill("SIGTERM");
    try {
      await $(".rdp-fin").waitForExist({ timeout: 15000 });
    } catch (e) {
      const vu = await browser.execute(() => [...document.querySelectorAll(".rdp-closed, .toast")].map((el) => el.textContent).join(" | "));
      throw new Error(`aucune ligne de fin ; à l'écran : ${vu} ; journal du serveur : ${journal.replace(/\n/g, " / ")}`, { cause: e });
    }
    expect(await $(".rdp-closed").isExisting()).toBe(false);
    expect(await $(".toast").isExisting()).toBe(false);
    expect(await $(".tab.active .state.closed").isExisting()).toBe(true);

    srv = startVncServer(VNC_PORT, (ligne) => { journal += ligne; });
    await waitForPort(VNC_PORT);
    await browser.execute(() => document.querySelector(".rdp-container canvas").focus());
    await browser.keys("Enter");
    await attendreBureauConnecte("le bureau VNC reconnecté");
    expect(await $(".rdp-fin").isExisting()).toBe(false);
    expect((await $$(".tab")).length).toBe(1);
  });
});
