// @vitest-environment jsdom
// Fermé depuis l'écran des hôtes, un onglet y laisse : ni terminal qui surgit, ni
// barre d'une session cachée, en vue partagée aussi.
import { describe, it, expect, vi, beforeAll } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve([])) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
const muet = vi.hoisted(() => () => Promise.resolve(() => {}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false), isMinimized: () => Promise.resolve(false),
    onResized: muet, onCloseRequested: muet, onFocusChanged: muet, setFullscreen: () => Promise.resolve(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: muet }) }));

describe("fermer un onglet depuis l'écran des hôtes", () => {
  beforeAll(async () => {
    window.matchMedia = (() => ({ matches: false, media: "", addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
    Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]), ready: Promise.resolve(), add: () => {} } });
    window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
    document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
    await import("./main");
  });

  it("l'accueil et sa barre restent, l'onglet inactif d'un partage fermé", async () => {
    const { closeRdp, rdpSessions } = await import("./rdp");
    const partage = await import("./vue-partagee");
    const { montrerAccueil, accueilVisible } = await import("./calque");
    const { state } = await import("./etat");
    for (const id of [901, 902]) {
      const conteneur = document.createElement("div");
      const canvas = document.createElement("canvas");
      conteneur.appendChild(canvas);
      document.getElementById("terminal")!.appendChild(conteneur);
      const tab = document.createElement("div");
      tab.className = "tab";
      tab.dataset.id = String(id);
      document.getElementById("tabs")!.appendChild(tab);
      rdpSessions.set(id, { canvas, tab, ws: null, etat: "live" });
    }
    state.active = 901;
    partage.basculerPartage();
    expect(partage.vuePartagee()).toBe(true);
    montrerAccueil(true);
    closeRdp(902);
    expect(accueilVisible()).toBe(true);
    expect(rdpSessions.has(901)).toBe(true);
  });
});
