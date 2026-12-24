// @vitest-environment jsdom
// Les réglages rangés par alias suivent l'hôte : renommer garde l'exclusion du
// journal des commandes (sinon les commandes partiraient en clair sur le
// disque), supprimer l'oublie (un nouvel hôte du même nom n'en hérite pas).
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

let prefs: typeof import("./prefs");
let etat: typeof import("./etat");
const $id = (id: string) => document.getElementById(id) as HTMLInputElement;

beforeAll(async () => {
  window.matchMedia = ((): MediaQueryList =>
    ({ matches: false, media: "", addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
  prefs = await import("./prefs");
  etat = await import("./etat");
});

beforeEach(() => {
  localStorage.clear();
  invoke.mockClear();
  invoke.mockResolvedValue([]);
});

function renommer(ancien: string, nouveau: string) {
  $id("e-old").value = ancien;
  $id("e-alias").value = nouveau;
  $id("e-addr").value = "10.0.0.5";
  document.getElementById("edit-form")!.dispatchEvent(new Event("submit", { cancelable: true }));
}

describe("réglages par alias et renommage", () => {
  it("renommer un hôte exclu du journal garde son exclusion", async () => {
    prefs.setJournalGlobal(true);
    prefs.basculerJournalPour("coffre");
    expect(prefs.journalActifPour("coffre")).toBe(false);
    renommer("coffre", "coffre-prod");
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("host_update", expect.anything()));
    await vi.waitFor(() => expect(prefs.journalActifPour("coffre-prod")).toBe(false));
    expect(prefs.exceptionJournal("coffre")).toBeNull();
  });

  it("un renommage refusé par le cœur ne déplace rien", async () => {
    prefs.setJournalGlobal(true);
    prefs.basculerJournalPour("coffre");
    invoke.mockImplementation((cmd: string) => (cmd === "host_update" ? Promise.reject(new Error("alias pris")) : Promise.resolve([])));
    renommer("coffre", "autre");
    await vi.waitFor(() => expect($id("e-error").hidden).toBe(false));
    expect(prefs.exceptionJournal("coffre")).toBe(false);
    expect(prefs.exceptionJournal("autre")).toBeNull();
  });

  it("le logo du système suit aussi le renommage", async () => {
    etat.rememberOs("coffre", { id: "debian", name: "Debian" } as never);
    renommer("coffre", "coffre-prod");
    await vi.waitFor(() => expect(etat.osByHost.has("coffre-prod")).toBe(true));
    expect(etat.osByHost.has("coffre")).toBe(false);
  });

  it("supprimer un hôte oublie son exclusion", async () => {
    // Rien à annuler : l'oubli est immédiat.
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "hotes_supprimer" ? { id: null, avis: null } : []));
    prefs.setJournalGlobal(true);
    prefs.basculerJournalPour("coffre");
    etat.state.hosts = [{ alias: "coffre", hostname: "10.0.0.5", user: "ops", port: 22, folder: "" } as never];
    const menu = document.getElementById("host-context")!;
    menu.dataset.alias = "coffre";
    menu.querySelector<HTMLElement>('[data-act="delete"]')!.click();
    await vi.waitFor(() => expect(document.getElementById("confirm-modal")!.classList.contains("open")).toBe(true));
    document.getElementById("confirm-ok")!.click();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("hotes_supprimer", { alias: ["coffre"], bureaux: [] }));
    await vi.waitFor(() => expect(prefs.exceptionJournal("coffre")).toBeNull());
  });
});
