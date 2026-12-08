// Copier-coller dans une session SSH : le texte collé ne doit arriver qu'une
// fois, et le terminal garder le focus.
//
// - Ctrl+Maj+V : action par défaut empêchée, lecture par le plugin de Tauri,
//   un seul collage partout. Sinon, le collage natif du navigateur (WebView2 :
//   « coller en texte brut ») s'ajouterait à celui de l'interception, et sous
//   WebKitGTK, qui refuse la lecture, seul le collage natif passerait.
// - « Coller » du menu du clic droit passe aussi par le plugin
//   (navigator.clipboard est refusé sous WebKitGTK), et le clic sur l'entrée
//   du menu rend le focus à la zone de saisie du terminal.
//
// Le presse-papiers est rempli par le plugin de Tauri (`ecrirePressePapiers`),
// le texte tapé par `taperDansLeTerminal` : sous Windows et macOS, le serveur
// WebDriver embarqué ne synthétise que des événements, et doublait chaque
// caractère d'un `browser.keys`. Pas de lettre doublée dans le jeton : la
// frappe de tauri-driver en avale une.
import { doubleCliquerHote, ecouterSortiePty, attendreSessionLive, openCtx, resultatDeEcho, attendreShellCalme, ecrirePressePapiers, taperDansLeTerminal } from "./helpers.js";

const JETON = "kwazomeb";

async function focusDansLeTerminal() {
  return browser.execute(() => document.activeElement?.classList.contains("xterm-helper-textarea") === true);
}

describe("Copier-coller dans un terminal SSH", () => {
  before(async () => {
    await ecouterSortiePty();
    await doubleCliquerHote("test-ssh");
    await attendreSessionLive();
    await attendreShellCalme();
    await ecrirePressePapiers(JETON);
  });

  it("Ctrl+Maj+V colle une seule fois, et le terminal garde le focus", async () => {
    await $(".xterm textarea").click();
    await taperDansLeTerminal("echo A");
    await browser.keys(["Control", "Shift", "v"]);
    await browser.pause(800);
    expect(await focusDansLeTerminal()).toBe(true);
    expect(await resultatDeEcho("A", JETON)).toBe(JETON);
  });

  it("« Coller » du menu colle une seule fois, et rend le focus au terminal", async () => {
    await taperDansLeTerminal("echo B");
    await openCtx(await $(".xterm"));
    await $('#term-context [data-act="paste"]').click();
    await browser.waitUntil(focusDansLeTerminal,
      { timeout: 3000, timeoutMsg: "le terminal n'a pas retrouvé le focus après « Coller »" });
    await browser.pause(800);
    expect(await resultatDeEcho("B", JETON)).toBe(JETON);
  });
});
