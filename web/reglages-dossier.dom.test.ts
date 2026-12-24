// @vitest-environment jsdom
// Réglages SSH d'un dossier : la fenêtre, ce que la fiche d'hôte en montre, et
// l'annulation.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import { state } from "./etat";
import type { Host } from "./filters";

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

function hote(alias: string, folder: string): Host {
  return { alias, hostname: `${alias}.local`, user: "root", port: 22, identity_file: null, proxy_jump: null, tags: [], folder };
}


const $id = (id: string) => document.getElementById(id)!;
let renderHosts: () => void;

/** Le natif, réduit à ce que ces gestes lui demandent. */
let reponses: Record<string, unknown>;
const appels = (nom: string) => invoke.mock.calls.filter((c) => c[0] === nom).map((c) => c[1] as unknown);
const bandeau = () => document.querySelector<HTMLButtonElement>("#toasts .avis-action");

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  ({ renderHosts } = await import("./main"));
  (await import("./i18n")).setLangue("fr");
});

beforeEach(async () => {
  (await import("./selection")).viderSelection();
  $id("toasts").innerHTML = "";
  state.folders = ["prod", "prod/base", "labo"];
  state.hosts = [hote("db-1", "prod"), hote("web-1", "prod"), hote("web-2", "labo")];
  state.rdpHosts = [{ id: "r1", name: "bureau", host: "10.0.0.9", port: 3389, user: "u", width: 0, height: 0, folder: "" }];
  reponses = {
    list_hosts: state.hosts, rdp_hosts: state.rdpHosts, folders_list: state.folders,
    hotes_supprimer: { id: 7, avis: null }, hotes_ranger: { id: 8, avis: null }, dossier_supprimer: { id: 9, avis: null },
  };
  invoke.mockReset();
  invoke.mockImplementation((nom: string) => Promise.resolve(reponses[nom] ?? []));
  renderHosts();
});

const ETAT = {
  user: "deploy", identity_file: null, proxy_jump: "bastion",
  herite: { user: "root", identity_file: "~/.ssh/prod", proxy_jump: null },
  hotes: 2, rebonds: ["bastion"],
};
const champ = (id: string) => $id(id) as HTMLInputElement;

async function ouvrir(): Promise<void> {
  const { openFolderMenu } = await import("./dossiers");
  openFolderMenu("prod", new MouseEvent("contextmenu"));
  document.querySelector<HTMLElement>('#folder-context [data-act="settings"]')!.click();
  await vi.waitFor(() => expect($id("folder-settings-modal").classList.contains("open")).toBe(true));
}

describe("réglages SSH d'un dossier", () => {
  beforeEach(() => {
    reponses.dossier_reglages = ETAT;
    reponses.dossier_regler = { id: 12, avis: null };
  });

  it("montre ses valeurs, celles du parent en filigrane, et qui les suit", async () => {
    await ouvrir();
    expect($id("fr-modal-title").textContent).toBe("Réglages SSH de « prod »");
    expect([champ("fr-user").value, champ("fr-key").value, champ("fr-jump").value]).toEqual(["deploy", "", "bastion"]);
    expect(champ("fr-key").placeholder).toBe("~/.ssh/prod (dossier)");
    expect($id("fr-portee").textContent)
      .toBe("2 hôtes SSH concernés, sous-dossiers compris. Laissé de côté, car il sert de rebond : bastion.");
  });

  it("enregistre, recharge la liste et propose d'annuler", async () => {
    await ouvrir();
    champ("fr-user").value = "ops";
    $id("fr-submit").click();
    await vi.waitFor(() => expect(bandeau()).not.toBeNull());
    expect(appels("dossier_regler")).toEqual([{ chemin: "prod", user: "ops", keyPath: "", proxyJump: "bastion" }]);
    expect(appels("list_hosts")).toHaveLength(1);
    expect($id("folder-settings-modal").classList.contains("open")).toBe(false);
    bandeau()!.click();
    await vi.waitFor(() => expect(appels("operation_annuler")).toEqual([{ id: 12 }]));
  });

  it("garde la fenêtre ouverte et dit pourquoi une valeur est refusée", async () => {
    await ouvrir();
    invoke.mockImplementationOnce(() => Promise.reject(new Error("User ne doit pas contenir d'espace")));
    $id("fr-submit").click();
    await vi.waitFor(() => expect($id("fr-error").hidden).toBe(false));
    expect($id("fr-error").textContent).toContain("espace");
    expect($id("folder-settings-modal").classList.contains("open")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect($id("folder-settings-modal").classList.contains("open")).toBe(false);
  });

  it("n'annonce rien quand rien n'a changé", async () => {
    reponses.dossier_regler = { id: null, avis: null };
    await ouvrir();
    $id("fr-submit").click();
    await vi.waitFor(() => expect(appels("list_hosts")).toHaveLength(1));
    expect(bandeau()).toBeNull();
  });

  it("la fiche d'un hôte dit ce que son dossier lui donne", async () => {
    const { nouvelHote } = await import("./menu-hote");
    nouvelHote("prod");
    await vi.waitFor(() => expect(champ("e-user").placeholder).toBe("deploy (dossier)"));
    expect(champ("e-key").placeholder).toBe("~/.ssh/prod (dossier)");
    expect(champ("e-jump").placeholder).toBe("bastion (dossier)");
    // Le rebond du dossier, laissé de côté, ne montre que ce que le parent donne.
    reponses.host_get = hote("bastion", "prod");
    const { modifierHote } = await import("./menu-hote");
    modifierHote("ssh:bastion");
    await vi.waitFor(() => expect(champ("e-user").placeholder).toBe("root (dossier)"));
    expect(champ("e-jump").placeholder).toBe("bastion, deploy@10.0.0.1:2222");
    // Hors de tout dossier, la fiche suivante ne garde rien de la précédente.
    nouvelHote("");
    expect(champ("e-user").placeholder).toBe("");
    expect(champ("e-key").placeholder).toBe("~/.ssh/id_ed25519");
  });
});
