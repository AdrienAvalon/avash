// @vitest-environment jsdom
// Le menu contextuel du terminal (#term-context) passe par placerMenu comme les
// autres menus : posé aux coordonnées brutes du clic, il sortirait de l'écran
// près du bord. Ce test verrouille qu'il reste entièrement dans la fenêtre
// après un clic droit près du coin bas/droit.
import { describe, it, expect, beforeAll, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false),
    minimize: vi.fn(),
    toggleMaximize: () => Promise.resolve(),
    close: vi.fn(),
    onResized: () => Promise.resolve(() => {}),
    onCloseRequested: () => Promise.resolve(() => {}), onFocusChanged: () => Promise.resolve(() => {}),
    startResizeDragging: vi.fn(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
}));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

/** jsdom n'a pas matchMedia, que theme.ts (importé en cascade) appelle au chargement. */
function shimsNavigateur(): void {
  window.matchMedia = ((): MediaQueryList =>
    ({
      matches: false,
      media: "",
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }) as unknown as MediaQueryList) as typeof window.matchMedia;
}

let state: typeof import("./etat").state;

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  // Importer ./main d'abord fixe l'ordre d'évaluation du cycle main <-> menu-hote.
  await import("./main");
  await import("./terminal-outils");
  state = (await import("./etat")).state;
});

describe("menu contextuel du terminal maintenu dans la fenêtre", () => {
  it("ne déborde pas après un clic droit près du coin bas/droit", () => {
    // Fenêtre 1280x720, menu de 200x300 mesuré par getBoundingClientRect.
    Object.defineProperty(window, "innerWidth", { value: 1280, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 720, configurable: true });
    const menu = document.getElementById("term-context")!;
    menu.getBoundingClientRect = () =>
      ({ width: 200, height: 300, left: 0, top: 0, right: 0, bottom: 0, x: 0, y: 0, toJSON() {} }) as DOMRect;

    // Une session active : le gestionnaire sort tôt si state.active est null.
    // Une Map vide suffit (s?. reste indéfini, hasSel/enCours = false).
    state.active = 1;
    state.sessions.clear();

    // Clic droit à 30 px du bord droit et 20 px du bord bas.
    const terminal = document.getElementById("terminal")!;
    terminal.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 1250, clientY: 700 }),
    );

    const left = parseFloat(menu.style.left);
    const top = parseFloat(menu.style.top);
    // Sans placerMenu, left=1250/top=700 : le menu de 200x300 débordait à droite
    // (1450 > 1280) et en bas (1000 > 720).
    expect(left + 200).toBeLessThanOrEqual(1280);
    expect(top + 300).toBeLessThanOrEqual(720);
    expect(menu.classList.contains("open")).toBe(true);
  });

  // L'export asciicast relit le journal de session de l'onglet.
  // Un onglet qui n'a annoncé aucun journal voit les deux entrées grisées,
  // annoncées comme telles au lecteur d'écran, et un clic n'appelle rien.
  it("grise l'export asciicast d'un onglet sans journal", () => {
    state.active = 1;
    state.sessions.clear();
    const terminal = document.getElementById("terminal")!;
    terminal.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }));
    const menu = document.getElementById("term-context")!;
    for (const act of ["export-cast", "export-cast-frappes"]) {
      const el = menu.querySelector(`[data-act="${act}"]`) as HTMLElement;
      expect(el.classList.contains("disabled")).toBe(true);
      expect(el.getAttribute("aria-disabled")).toBe("true");
    }
    invoke.mockClear();
    (menu.querySelector('[data-act="export-cast"]') as HTMLElement).click();
    expect(invoke).not.toHaveBeenCalledWith("journal_exporter_asciicast", expect.anything());
  });

  // « Copier » grisé se dit au lecteur d'écran (aria-disabled), et seulement
  // quand il n'y a rien à copier.
  it("copier_est_aria_disabled_sans_selection_et_actif_avec", () => {
    const element = document.createElement("div");
    document.getElementById("terminal")!.appendChild(element);
    let selection = "";
    state.sessions.clear();
    state.sessions.set(1, { id: 1, term: { element, getSelection: () => selection }, tab: document.createElement("div") } as never);
    state.active = 1;
    const copier = document.querySelector<HTMLElement>('#term-context [data-act="copy"]')!;
    element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }));
    expect(copier.getAttribute("aria-disabled")).toBe("true");
    selection = "ls -l";
    element.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }));
    expect(copier.getAttribute("aria-disabled")).toBe("false");
    state.sessions.clear();
    element.remove();
  });
});
