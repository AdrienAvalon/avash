// @vitest-environment jsdom
// « Aller ici dans le terminal » tape une commande dans le PTY. Le nom du
// dossier vient du serveur : un tiers peut y avoir mis un Ctrl+C et un retour
// chariot, que le terminal traiterait comme des touches. Un tel nom n'est
// jamais tapé, et le panneau le dit.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import { state, type Session } from "./etat";
import type { SftpEntry } from "./filters";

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

const PIEGE = "sauvegardes\u0003id\r#";
const ENTREES: SftpEntry[] = [
  { name: "etc", is_dir: true, size: 0, modified: null },
  { name: PIEGE, is_dir: true, size: 0, modified: null },
];

let sftpOpenAt: (s: Session, path: string) => Promise<void>;
const ecrire = vi.fn();

function entree(nom: string): HTMLElement {
  const el = [...document.querySelectorAll<HTMLElement>("#sftp-list .sftp-entry")].find((e) => e.textContent.includes(nom));
  if (!el) throw new Error(`entrée « ${nom} » absente`);
  return el;
}

/** Ouvre le menu de l'entrée puis clique « Aller ici dans le terminal ». */
function allerIci(nom: string): void {
  entree(nom).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
  document.querySelector<HTMLElement>('#sftp-context [data-act="cd"]')!.click();
}

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "sftp_list" ? ENTREES : []));
  await import("./main");
  sftpOpenAt = (await import("./sftp")).sftpOpenAt;
  (await import("./i18n")).setLangue("fr");
  const s = { id: 1, alias: "srv", sftpPath: "", serie: false, ecrire, term: { focus: () => {} } } as unknown as Session;
  state.sessions.set(1, s);
  state.active = 1;
  await sftpOpenAt(s, "/tmp");
  await vi.waitFor(() => expect(document.querySelectorAll("#sftp-list .sftp-entry").length).toBeGreaterThan(1));
});

beforeEach(() => ecrire.mockClear());

describe("panneau SFTP : « Aller ici dans le terminal »", () => {
  it("tape la commande pour un dossier ordinaire", () => {
    allerIci("etc");
    expect(ecrire).toHaveBeenCalledExactlyOnceWith("cd '/tmp/etc'\r");
  });

  it("ne tape rien pour un nom qui porte un caractère de contrôle, et le dit", () => {
    allerIci("sauvegardes");
    expect(ecrire).not.toHaveBeenCalled();
    const etat = document.getElementById("sftp-status")!;
    expect(etat.classList.contains("err")).toBe(true);
    expect(etat.textContent).toContain("rien n'a été tapé");
  });
});
