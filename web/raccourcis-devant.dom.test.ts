// @vitest-environment jsdom
// Un onglet ouvert derrière (« Rouvrir ») rend la vue et le clavier tels quels.
import { describe, it, expect, vi, beforeEach } from "vitest";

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
import indexHtml from "./index.html?raw";

function navigateurDeTest(): void {
  window.matchMedia = (() => ({ matches: false, media: "", addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]), ready: Promise.resolve(), add: () => {} } });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
}

describe("ce qu'on a sous les yeux", () => {
  beforeEach(() => {
    navigateurDeTest();
    document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
  });

  it("la recherche ouverte, son texte et le clavier reviennent", async () => {
    await import("./main");
    const { devant } = await import("./raccourcis");
    document.getElementById("terminal-empty")!.style.display = "none";
    const barre = document.getElementById("term-search")!;
    const champ = document.getElementById("term-search-input") as HTMLInputElement;
    barre.classList.add("open");
    champ.value = "erreur";
    champ.focus();
    const avant = devant();
    // Ce que fait l'ouverture d'un onglet.
    barre.classList.remove("open");
    champ.blur();
    champ.value = "";
    avant.remettre();
    expect(barre.classList.contains("open")).toBe(true);
    expect(champ.value).toBe("erreur");
    expect(document.activeElement).toBe(champ);
  });

  it("l'écran des hôtes rend inerte aussi le panneau de fichiers", async () => {
    const { montrerAccueil } = await import("./calque");
    montrerAccueil(true);
    expect(document.getElementById("sftp-panel")!.hasAttribute("inert")).toBe(true);
    montrerAccueil(false);
    expect(document.getElementById("sftp-panel")!.hasAttribute("inert")).toBe(false);
  });
});
