// @vitest-environment jsdom
// Le rafraîchissement de la fenêtre des tunnels (toutes les 1,5 s) ne recrée
// pas les lignes quand rien n'a changé : un clic dont l'appui et le
// relâchement encadrent un tic n'est pas perdu. Le trafic s'écrit en place.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import type { TunnelDef } from "./filters";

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


let mod: typeof import("./tunnels");
const def: TunnelDef = { id: "t1", alias: "srv", kind: "local", bind_port: 8080, target_host: "localhost", target_port: 80, name: "" };
let statut: unknown[] = [];

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockImplementation((cmd: string) =>
    Promise.resolve(cmd === "tunnel_defs" ? [def] : cmd === "tunnel_status" ? statut : []));
  await import("./main");
  mod = await import("./tunnels");
});

beforeEach(() => {
  statut = [];
});

const bouton = () => document.querySelector<HTMLButtonElement>('#tunnel-list [data-id="t1"] [data-act="toggle"]')!;

describe("fenêtre des tunnels : tic de rafraîchissement", () => {
  it("un tic à données inchangées garde le bouton sous le pointeur", async () => {
    vi.useFakeTimers();
    try {
      await mod.tunnelsOpen();
      const avant = bouton();
      avant.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
      await vi.advanceTimersByTimeAsync(1600);
      expect(avant.isConnected).toBe(true);
      expect(bouton()).toBe(avant);
    } finally {
      mod.tunnelsClose();
      vi.useRealTimers();
    }
  });

  it("le trafic d'un tunnel actif s'écrit en place, sans recréer la ligne", async () => {
    vi.useFakeTimers();
    try {
      statut = [{ id: "t1", bound_port: 8080, active: 1, total: 1, bytes_up: 10, bytes_down: 20, alive: true, last_error: null }];
      await mod.tunnelsOpen();
      const avant = bouton();
      const stats = () => document.querySelector('#tunnel-list [data-id="t1"] .tstats')!.textContent;
      const texteAvant = stats();
      statut = [{ id: "t1", bound_port: 8080, active: 2, total: 5, bytes_up: 5_000_000, bytes_down: 9_000_000, alive: true, last_error: null }];
      await vi.advanceTimersByTimeAsync(1600);
      expect(bouton()).toBe(avant);
      expect(stats()).not.toBe(texteAvant);
    } finally {
      mod.tunnelsClose();
      vi.useRealTimers();
    }
  });

  it("un changement d'état recrée la ligne", async () => {
    vi.useFakeTimers();
    try {
      await mod.tunnelsOpen();
      const avant = bouton();
      statut = [{ id: "t1", bound_port: 8080, active: 0, total: 0, bytes_up: 0, bytes_down: 0, alive: true, last_error: null }];
      await vi.advanceTimersByTimeAsync(1600);
      expect(bouton()).not.toBe(avant);
      expect(document.querySelector('#tunnel-list [data-id="t1"]')!.classList.contains("alive")).toBe(true);
    } finally {
      mod.tunnelsClose();
      vi.useRealTimers();
    }
  });
});
