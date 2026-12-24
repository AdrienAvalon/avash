// @vitest-environment jsdom
// Un mot de passe ne reste pas dans un champ caché une fois la fenêtre
// fermée : déploiement de clé (refusé puis Échap) et fiche d'un bureau. Et ce
// que dit un déploiement refusé.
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

const champ = (id: string) => document.getElementById(id) as HTMLInputElement;

describe("un déploiement de clé refusé", () => {
  const refuser = async (message: string): Promise<string> => {
    const cles = await import("./cles");
    // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
    invoke.mockImplementation((cmd: string) => (cmd === "key_deploy" ? Promise.reject(message) : Promise.resolve([])));
    await cles.keysOpen();
    await cles.deploySubmit(new Event("submit"));
    return document.getElementById("k-error")!.textContent;
  };

  it("dit le mot de passe refusé, sans le marqueur du cœur", async () => {
    const { t } = await import("./i18n");
    const dit = await refuser("[AVASH_PASSWORD_REFUSED] Authentification échouée pour root.");
    expect(dit).toBe(t("cles-mdp-refuse"));
  });

  it("dit la clé d'hôte changée, et où l'accepter", async () => {
    const { t } = await import("./i18n");
    const dit = await refuser("[AVASH_HOST_KEY_CHANGED] LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.7:22.");
    expect(dit).not.toContain("[AVASH_");
    expect(dit).toContain("10.0.0.7:22");
    expect(dit).toContain(t("cles-cle-hote-changee"));
  });
});

describe("mots de passe effacés à la fermeture", () => {
  it("un déploiement de clé refusé puis la fenêtre fermée ne laisse pas le mot de passe", async () => {
    const cles = await import("./cles");
    invoke.mockImplementation((cmd: string) => (cmd === "key_deploy" ? Promise.reject(new Error("hôte inconnu")) : Promise.resolve([])));
    await cles.keysOpen();
    champ("d-addr").value = "10.0.0.5";
    champ("d-user").value = "root";
    champ("d-password").value = "secret-de-test";
    await cles.deploySubmit(new Event("submit"));
    // Fenêtre encore ouverte : la saisie reste, pour corriger l'adresse.
    expect(champ("d-password").value).toBe("secret-de-test");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(champ("d-password").value).toBe("");
  });

  it("la fiche d'un bureau fermée ne garde pas le mot de passe saisi", async () => {
    const rdp = await import("./rdp");
    document.getElementById("rdp-edit-modal")!.classList.add("open");
    champ("re-password").value = "secret-de-test";
    rdp.closeEditRdp();
    expect(champ("re-password").value).toBe("");
  });
});
