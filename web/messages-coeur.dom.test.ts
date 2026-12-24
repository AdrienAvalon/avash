// @vitest-environment jsdom
// En anglais, une erreur du cœur s'affiche en anglais là où l'utilisateur la
// lit : notification, terminal, bandeau d'un bureau, formulaire. Ce qui la
// reconnaît (clé d'hôte changée, cause d'un échec) lit toujours l'original.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import type { Host } from "./filters";

// Node déclare un `localStorage` inerte que jsdom ne remplace pas (voir
// prefs.test.ts) : un stockage mémoire, avant tout import qui le lit.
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
const ecouteurs = vi.hoisted(() => new Map<string, (ev: { payload: unknown }) => void>());
const dialogues = vi.hoisted(() => ({
  askPassword: vi.fn(),
  askConfirm: vi.fn(),
  askText: vi.fn(() => Promise.resolve(null)),
  collerDansTerminal: vi.fn(() => Promise.resolve()),
  collerPressePapiers: vi.fn(() => Promise.resolve()),
  copierSelection: vi.fn(),
  intercepterCollageNatif: vi.fn(),
}));
const xt = vi.hoisted(() => {
  type Taille = { cols: number; rows: number };
  const terminaux: FauxTerminal[] = [];
  class FauxTerminal {
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    element: HTMLElement | null = null;
    touches: ((e: KeyboardEvent) => boolean) | null = null;
    surDonnees: ((d: string) => void) | null = null;
    surTaille: ((t: Taille) => void) | null = null;
    ecrits: { data: string; fin?: () => void }[] = [];
    constructor(o: Record<string, unknown>) { this.options = { ...o }; terminaux.push(this); }
    open(el: HTMLElement) {
      this.element = document.createElement("div");
      this.element.className = "xterm";
      const ta = document.createElement("textarea");
      ta.className = "xterm-helper-textarea";
      this.element.appendChild(ta);
      el.appendChild(this.element);
    }
    loadAddon(a: { activate(t: unknown): void }) { a.activate(this); }
    attachCustomKeyEventHandler(f: (e: KeyboardEvent) => boolean) { this.touches = f; }
    onData(f: (d: string) => void) { this.surDonnees = f; return { dispose() {} }; }
    onResize(f: (t: Taille) => void) { this.surTaille = f; return { dispose() {} }; }
    write(data: string, fin?: () => void) { this.ecrits.push({ data, fin }); }
    focus() { this.element?.querySelector("textarea")?.focus(); }
    dispose() { this.element?.remove(); this.element = null; }
    paste() {}
    getSelection() { return ""; }
    hasSelection() { return false; }
    clearSelection() {}
    // Ce que lit le capteur du journal des commandes (journal-capteur.ts).
    parser = { registerOscHandler: () => ({ dispose() {} }) };
    onWriteParsed() { return { dispose() {} }; }
    registerMarker() { return { line: 0, isDisposed: false, dispose() {} }; }
    buffer = (() => {
      const tampon = { type: "normal", cursorX: 0, cursorY: 0, baseY: 0, getLine: () => undefined };
      return { active: tampon, normal: tampon };
    })();
  }
  class FauxFit {
    t: FauxTerminal | null = null;
    activate(t: FauxTerminal) { this.t = t; }
    dispose() {}
    fit() { if (!this.t) return; this.t.cols += 1; this.t.surTaille?.({ cols: this.t.cols, rows: this.t.rows }); }
  }
  class FauxWebgl {
    activate() {}
    onContextLoss() { return { dispose() {} }; }
    dispose() {}
  }
  class FauxAddon { activate() {} dispose() {} }
  class FauxLiens { constructor(public gestionnaire: unknown) {} activate() {} dispose() {} }
  return { terminaux, FauxTerminal, FauxFit, FauxWebgl, FauxAddon, FauxLiens };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((nom: string, f: (ev: { payload: unknown }) => void) => { ecouteurs.set(nom, f); return Promise.resolve(() => {}); }),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false),
    minimize: vi.fn(),
    toggleMaximize: () => Promise.resolve(),
    close: vi.fn(),
    onResized: () => Promise.resolve(() => {}),
    onCloseRequested: () => Promise.resolve(() => {}), onFocusChanged: () => Promise.resolve(() => {}),
    startResizeDragging: vi.fn(),
    setFullscreen: () => Promise.resolve(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }) }));
vi.mock("./dialogues", () => ({ ...dialogues, MODALES_AU_DESSUS: ["confirm-modal", "ask-modal", "pass-modal"] }));
vi.mock("./xterm-charge", () => ({
  chargerXterm: () => Promise.resolve({
    Terminal: xt.FauxTerminal, FitAddon: xt.FauxFit, WebglAddon: xt.FauxWebgl,
    SearchAddon: xt.FauxAddon, SerializeAddon: xt.FauxAddon, WebLinksAddon: xt.FauxLiens,
  }),
}));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

const hote: Host = { alias: "web", hostname: "10.0.0.1", user: "root", port: 22, identity_file: null, proxy_jump: null, tags: [], folder: "" };
const appels = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd);
const avis = () => [...document.querySelectorAll("#toasts .toast")].map((x) => x.textContent).join("\n");
const ecrit = () => xt.terminaux.at(-1)!.ecrits.map((e) => e.data).join("");
/** Un refus du cœur : `invoke` rejette avec un texte, pas avec une `Error`. */
// eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
const refus = (message: string) => () => Promise.reject(message);
/** Le cœur : `reponses` par commande, des listes vides pour ce qui énumère. */
function coeur(reponses: Record<string, () => Promise<unknown>>): void {
  invoke.mockImplementation((cmd: string) =>
    reponses[cmd]?.() ?? Promise.resolve(["list_hosts", "rdp_hosts", "folders_list", "onglets_memorises", "snippet_list", "tunnel_defs", "tunnel_status"].includes(cmd) ? [] : undefined));
}

let main: typeof import("./main");
let rdp: typeof import("./rdp");

beforeAll(async () => {
  window.__AVASH_LANGUE = "en";
  window.matchMedia = ((q: string): MediaQueryList =>
    ({ matches: false, media: q, addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]), ready: Promise.resolve() } });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class { observe() {} disconnect() {} };
  HTMLCanvasElement.prototype.getContext = (() => null) as typeof HTMLCanvasElement.prototype.getContext;
  document.body.innerHTML = corpsIndex();
  coeur({});
  main = await import("./main");
  rdp = await import("./rdp");
});

beforeEach(() => {
  document.getElementById("toasts")!.replaceChildren();
});

describe("une erreur du cœur, interface en anglais", () => {
  it("se traduit dans une notification venue d'un événement", () => {
    ecouteurs.get("trousseau-indisponible")!({ payload: { message: "Le trousseau du système ne répond pas (Unlock dismissed). Les mots de passe mémorisés ne peuvent pas être relus : saisissez-les." } });
    expect(avis()).toContain("The system keyring is not responding (Unlock dismissed). Saved passwords cannot be read: type them in.");
  });

  it("se traduit dans le terminal, texte du serveur neutralisé", async () => {
    coeur({ pty_open: refus("Le serveur demande « \x1b[2JCode », qui n'est pas un mot de passe (la réponse s'afficherait en clair). Avash ne sait pas encore répondre à une authentification à plusieurs facteurs.") });
    await main.openSession(hote);
    expect(ecrit()).toContain("The server asks for “ [2JCode”, which is not a password");
    expect(ecrit()).not.toContain("\x1b[2J");
    expect(ecrit()).not.toContain("Le serveur demande");
  });

  it("une cause reconnue l'est dans le message d'origine, le détail est traduit", async () => {
    coeur({ pty_open: refus("Authentification échouée pour root. Le serveur propose encore : publickey.") });
    await main.openSession(hote);
    expect(ecrit()).toContain("Technical detail: Authentication failed for root. The server still offers: publickey.");
  });

  it("une clé d'hôte changée pose toujours sa question, l'alerte en anglais", async () => {
    invoke.mockClear();
    coeur({
      pty_open: refus("[AVASH_HOST_KEY_CHANGED] LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.1:22.\n\nSoit le serveur a été réinstallé, soit quelqu'un intercepte la connexion.\n\nNouvelle empreinte présentée :\nSHA256:abc\n\nAncienne clé : ligne 3 de ~/.ssh/known_hosts."),
      ssh_accord_cle_changee: () => Promise.resolve(false),
    });
    await main.openSession(hote);
    expect(appels("ssh_accord_cle_changee")).toHaveLength(1);
    expect(ecrit()).toContain("THE HOST KEY HAS CHANGED for 10.0.0.1:22. Either the server was reinstalled, or someone is intercepting the connection.");
    expect(ecrit()).toContain("Old key: line 3 of ~/.ssh/known_hosts.");
    expect(ecrit()).not.toContain("AVASH_");
  });

  it("se traduit dans le bandeau d'un bureau fermé, diagnostic compris", async () => {
    coeur({
      rdp_open: refus("Le serveur VNC demande un mot de passe, et aucun n'a été donné."),
      rdp_diagnostic: () => Promise.resolve("connecté : 1280x800\nError: lecture PDU\n\nCaused by:\n    early eof"),
    });
    await rdp.openRdp({ host: "10.0.0.9", port: 5900, user: "", password: "", vnc: true });
    const zone = () => document.querySelector(".rdp-closed-diag")?.textContent ?? "";
    await vi.waitFor(() => expect(zone()).toContain("early eof"));
    expect(zone()).toBe("The VNC server asks for a password, and none was given.\nError: reading a PDU\n\nCaused by:\n    early eof");
  });

  it("se traduit sous un formulaire", async () => {
    coeur({ snippet_save: refus("Le snippet a besoin d'un nom.") });
    document.getElementById("snippet-form")!.dispatchEvent(new Event("submit", { cancelable: true }));
    await vi.waitFor(() => expect(document.getElementById("sn-error")!.textContent).toBe("The snippet needs a name."));
  });
});
