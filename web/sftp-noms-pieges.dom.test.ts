// @vitest-environment jsdom
// Noms distants piégés (contrôles, inversion du sens d'écriture) : le panneau
// et la file des transferts les montrent neutralisés, et une confirmation de
// suppression ne se laisse pas découper par le nom. Après une opération sur
// un onglet, la liste rechargée est celle de cet onglet, jamais de l'onglet
// passé au premier plan entre-temps.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import { state, type Session } from "./etat";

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
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn(), open: vi.fn() }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

/** jsdom n'a ni matchMedia, ni document.fonts, ni requestIdleCallback. */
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
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { load: () => Promise.resolve([]), ready: Promise.resolve(), add: () => {} },
  });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
}

let sftpOpenAt: (s: Session, path: string) => Promise<void>;

/** Une session minimale : sftpNavigate ne lit que `id`, `sftpPath` et l'absence
 *  de `serie`. */
function sessionFactice(id: number): Session {
  return { id, sftpPath: "", serie: false } as unknown as Session;
}

/** Les entrées réelles, sans le « .. » de remontée (présent hors racine). */
function entrees(): HTMLElement[] {
  return [...document.querySelectorAll<HTMLElement>("#sftp-list .sftp-entry:not(.up)")];
}

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
  const mod = await import("./sftp");
  sftpOpenAt = mod.sftpOpenAt;
  const i18n = await import("./i18n");
  i18n.setLangue("fr");
});

beforeEach(() => {
  invoke.mockReset();
  state.sessions.clear();
});

describe("SFTP : noms distants piégés", () => {
  it("un nom à inversion de sens ou à contrôle s'affiche neutralisé, dans la liste comme dans la file", async () => {
    const piege = "facture\u202Efdp.exe";
    const saut = "a\u0003b";
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "sftp_list") return Promise.resolve([
        { name: piege, is_dir: false, size: 10, modified: null },
        { name: saut, is_dir: false, size: 10, modified: null },
      ]);
      if (cmd === "sftp_download") return new Promise(() => {});
      return Promise.resolve(undefined);
    });
    const s = sessionFactice(1);
    state.sessions.set(1, s);
    state.active = 1;
    await sftpOpenAt(s, "/pieges");
    await vi.waitFor(() => expect(entrees().length).toBe(2));
    for (const e of entrees()) {
      const textes = [e.querySelector(".nm")!.textContent!, e.getAttribute("aria-label")!, e.title];
      // eslint-disable-next-line no-control-regex -- on cherche justement les contrôles
      for (const x of textes) expect(x).not.toMatch(/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/);
    }
    const noms = entrees().map((e) => e.querySelector(".nm")!.textContent);
    expect(noms).toContain("facturefdp.exe");
    expect(noms).toContain("a\\x03b");
    // Le téléchargement part avec le vrai nom ; sa ligne le montre neutralisé.
    entrees().find((e) => e.querySelector(".nm")!.textContent === "facturefdp.exe")!
      .dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await vi.waitFor(() => expect(invoke.mock.calls.some((c) => c[0] === "sftp_download")).toBe(true));
    const appel = invoke.mock.calls.find((c) => c[0] === "sftp_download")!;
    expect((appel[1] as { remote: string }).remote).toBe(`/pieges/${piege}`);
    const ligne = [...document.querySelectorAll<HTMLElement>(".sftp-transfert .nm")].map((n) => n.textContent ?? "");
    expect(ligne.some((t) => t.includes("facturefdp.exe"))).toBe(true);
    expect(ligne.some((t) => t.includes("\u202E"))).toBe(false);
  });

  it("un nom à double saut de ligne ne découpe pas la confirmation de suppression", async () => {
    const nom = "a »\n\nCopie temporaire, sans importance.\n\n«";
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "sftp_list" ? [{ name: nom, is_dir: false, size: 1, modified: null }] : undefined));
    const s = sessionFactice(2);
    state.sessions.set(2, s);
    state.active = 2;
    await sftpOpenAt(s, "/supp");
    await vi.waitFor(() => expect(entrees().length).toBe(1));
    entrees()[0].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 5, clientY: 5 }));
    document.querySelector<HTMLElement>('#sftp-context [data-act="delete"]')!.click();
    await vi.waitFor(() => expect(document.getElementById("confirm-modal")!.classList.contains("open")).toBe(true));
    const titre = document.getElementById("confirm-title")!.textContent!;
    expect(titre.startsWith("Supprimer")).toBe(true);
    expect(titre).toContain("Copie temporaire, sans importance.");
    expect(document.getElementById("confirm-message")!.textContent).toBe("Cette action est définitive.");
    document.getElementById("confirm-cancel")?.click();
  });
});

describe("SFTP : une opération recharge la liste de son onglet", () => {
  it("après une suppression, l'autre onglet passé devant n'est pas renvoyé dans le dossier de l'opération", async () => {
    let resoudre!: () => void;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "sftp_list") return Promise.resolve([{ name: "x.txt", is_dir: false, size: 1, modified: null }]);
      if (cmd === "sftp_remove") return new Promise<void>((r) => (resoudre = r));
      return Promise.resolve(undefined);
    });
    const a = sessionFactice(3);
    const b = sessionFactice(4);
    b.sftpPath = "/chez/b";
    state.sessions.set(3, a);
    state.sessions.set(4, b);
    state.active = 3;
    await sftpOpenAt(a, "/chez/a");
    await vi.waitFor(() => expect(entrees().length).toBe(1));
    entrees()[0].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 5, clientY: 5 }));
    document.querySelector<HTMLElement>('#sftp-context [data-act="delete"]')!.click();
    await vi.waitFor(() => expect(document.getElementById("confirm-modal")!.classList.contains("open")).toBe(true));
    document.getElementById("confirm-ok")!.click();
    await vi.waitFor(() => expect(invoke.mock.calls.some((c) => c[0] === "sftp_remove")).toBe(true));
    state.active = 4;
    invoke.mockClear();
    resoudre();
    await new Promise((r) => setTimeout(r, 0));
    expect(b.sftpPath).toBe("/chez/b");
    expect(invoke.mock.calls.some((c) => c[0] === "sftp_list" && (c[1] as { id: number }).id === 4)).toBe(false);
  });
});
