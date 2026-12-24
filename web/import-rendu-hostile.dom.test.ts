// @vitest-environment jsdom
// La fenêtre d'import montre des chaînes lues dans un fichier écrit par un
// autre outil (sessions PuTTY, MobaXterm.ini reçu) : elles restent du texte,
// jamais du balisage. Et une rafale d'avertissements tient en un bandeau.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

class StockageMemoire implements Storage {
  private m = new Map<string, string>();
  get length() { return this.m.size; }
  clear() { this.m.clear(); }
  getItem(k: string) { return this.m.get(k) ?? null; }
  key(i: number) { return [...this.m.keys()][i] ?? null; }
  removeItem(k: string) { this.m.delete(k); }
  setItem(k: string, v: string) { this.m.set(k, String(v)); }
}
Object.defineProperty(globalThis, "localStorage", { value: new StockageMemoire(), configurable: true });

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
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));

function corpsIndex(): string {
  const gabarit = document.createElement("template");
  gabarit.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  for (const script of gabarit.content.querySelectorAll("script")) script.remove();
  return gabarit.innerHTML;
}

beforeAll(async () => {
  window.matchMedia = ((): MediaQueryList =>
    ({ matches: false, media: "", addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
});

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue([]);
});

const HOSTILE = `"><img src=x id=injecte><b>gras</b>`;

describe("import : rendu des chaînes d'un fichier tiers", () => {
  it("un nom de session hostile reste du texte", async () => {
    invoke.mockImplementation((cmd: string) =>
      cmd === "import_scan"
        ? Promise.resolve({
            candidats: [{
              source: "mobaxterm", nom_origine: HOSTILE, ppk: null, remarques: [HOSTILE], doublon: HOSTILE,
              host: { alias: HOSTILE, hostname: HOSTILE, user: HOSTILE, port: 22, folder: HOSTILE, identity_file: HOSTILE, proxy_jump: null, tags: [] },
            }],
            bureaux: [{ source: "putty", nom_origine: HOSTILE, name: HOSTILE, host: HOSTILE, port: 3389, user: HOSTILE, folder: HOSTILE, doublon: null }],
            ignorees: 0, consultes: [HOSTILE],
          })
        : Promise.resolve([]));
    document.getElementById("import-btn")!.click();
    const liste = document.getElementById("import-list")!;
    await vi.waitFor(() => expect(liste.querySelectorAll(".import-row")).toHaveLength(2));
    expect(liste.querySelector("img, b, script")).toBeNull();
    expect(document.getElementById("injecte")).toBeNull();
    const [hote, bureau] = [...liste.querySelectorAll<HTMLElement>(".import-row")];
    expect(hote.querySelector<HTMLInputElement>("input[type=text]")!.value).toBe(HOSTILE);
    expect(bureau.querySelector<HTMLInputElement>("input[type=text]")!.value).toBe(HOSTILE);
    expect(hote.querySelector(".import-detail")!.textContent).toContain(HOSTILE);
    expect([...hote.querySelectorAll(".import-remarque")].some((r) => r.textContent === HOSTILE)).toBe(true);
    expect(hote.querySelector("input[type=checkbox]")!.getAttribute("aria-label")).toContain(HOSTILE);
  });

  it("une rafale d'avertissements à l'import tient en un bandeau", async () => {
    const avertissements = Array.from({ length: 150 }, (_, i) => `clé ${i} non convertie`);
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "import_scan") {
        return Promise.resolve({
          candidats: [{ source: "putty", nom_origine: "a", ppk: null, remarques: [], doublon: null,
            host: { alias: "a", hostname: "10.0.0.5", user: "u", port: 22, folder: "", proxy_jump: null, tags: [] } }],
          bureaux: [], ignorees: 0, consultes: [],
        });
      }
      if (cmd === "import_apply") return Promise.resolve({ hotes: 1, bureaux: 0, cles_converties: 0, avertissements });
      return Promise.resolve([]);
    });
    document.getElementById("toasts")!.replaceChildren();
    document.getElementById("import-btn")!.click();
    await vi.waitFor(() => expect(document.querySelectorAll("#import-list .import-row")).toHaveLength(1));
    document.getElementById("import-submit")!.click();
    await vi.waitFor(() => expect(document.querySelectorAll("#toasts .toast.erreur")).toHaveLength(1));
    const texte = document.querySelector("#toasts .toast.erreur")!.textContent!;
    expect(texte).toContain("clé 0 non convertie");
    expect(texte).toContain("147");
  });
});
