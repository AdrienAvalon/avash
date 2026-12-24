// @vitest-environment jsdom
// Gestes sur plusieurs hôtes : la sélection part en un seul lot, le bandeau
// propose d'annuler, et un hôte se crée sans ouvrir de session.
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
const ligne = (cle: string) => document.querySelector<HTMLElement>(`#host-list [data-cle="${cle}"]`)!;
const clic = (cle: string, g: MouseEventInit = {}) =>
  ligne(cle).dispatchEvent(new MouseEvent("click", { bubbles: true, ...g }));
const bandeau = () => document.querySelector<HTMLButtonElement>("#toasts .avis-action");

async function confirmer(): Promise<void> {
  await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
  $id("confirm-ok").click();
}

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

describe("sélection multiple", () => {
  it("Ctrl+clic montre la barre et le compte ; Échap l'efface", () => {
    expect($id("selection-barre").hidden).toBe(true);
    clic("ssh:db-1", { ctrlKey: true });
    clic("rdp:r1", { ctrlKey: true });
    expect($id("selection-barre").hidden).toBe(false);
    expect($id("selection-compte").textContent).toBe("2 choisis");
    expect(ligne("ssh:db-1").getAttribute("aria-pressed")).toBe("true");
    ligne("ssh:db-1").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect($id("selection-barre").hidden).toBe(true);
    expect(ligne("ssh:db-1").hasAttribute("aria-pressed")).toBe(false);
  });

  it("Suppr envoie toute la sélection en un lot, puis « Annuler » la défait", async () => {
    clic("ssh:db-1", { ctrlKey: true });
    clic("rdp:r1", { ctrlKey: true });
    ligne("ssh:db-1").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    expect($id("confirm-box").textContent).toContain("db-1, bureau");
    await confirmer();
    await vi.waitFor(() => expect(appels("hotes_supprimer")).toEqual([{ alias: ["db-1"], bureaux: ["r1"] }]));
    await vi.waitFor(() => expect(bandeau()).not.toBeNull());
    expect($id("toasts").textContent).toContain("Supprimé : db-1, bureau");
    bandeau()!.click();
    await vi.waitFor(() => expect(appels("operation_annuler")).toEqual([{ id: 7 }]));
  });

  it("Suppr sur un hôte hors de la sélection ne vise que lui", async () => {
    clic("ssh:db-1", { ctrlKey: true });
    ligne("ssh:web-2").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    await confirmer();
    await vi.waitFor(() => expect(appels("hotes_supprimer")).toEqual([{ alias: ["web-2"], bureaux: [] }]));
  });

  it("refuser la confirmation ne supprime rien", async () => {
    ligne("ssh:web-2").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    $id("confirm-cancel").click();
    await Promise.resolve();
    expect(appels("hotes_supprimer")).toEqual([]);
  });

  it("« Déplacer » range la sélection, sauf les hôtes déjà dans le dossier", async () => {
    for (const c of ["ssh:db-1", "ssh:web-2", "rdp:r1"]) clic(c, { ctrlKey: true });
    $id("selection-deplacer").click();
    [...document.querySelectorAll<HTMLElement>("#move-list .move-row")].find((r) => r.textContent === "prod")!.click();
    await vi.waitFor(() => expect(appels("hotes_ranger")).toEqual([{ alias: ["web-2"], bureaux: ["r1"], dossier: "prod" }]));
  });
});

describe("dossiers", () => {
  const menu = (act: string) => {
    $id("folder-context").dataset.path = "prod";
    $id("folder-context").querySelector<HTMLElement>(`[data-act="${act}"]`)!.click();
  };

  it("un dossier se range dans un autre, jamais dans lui-même", async () => {
    menu("move");
    const lignes = [...document.querySelectorAll<HTMLButtonElement>("#move-list .move-row")];
    expect(lignes.map((l) => l.textContent)).not.toContain("prod");
    expect(lignes.map((l) => l.textContent)).not.toContain("prod/base");
    lignes.find((l) => l.textContent === "labo")!.click();
    await vi.waitFor(() => expect(appels("folder_rename")).toEqual([{ from: "prod", to: "labo/prod" }]));
  });

  it("supprimer un dossier et ses hôtes dit combien partent", async () => {
    menu("delete-all");
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    expect($id("confirm-box").textContent).toContain("tous ses hôtes (2)");
    await confirmer();
    await vi.waitFor(() => expect(appels("dossier_supprimer")).toEqual([{ chemin: "prod", avecHotes: true }]));
  });
});

/** Renomme « de » en « vers » par le menu du dossier. */
async function renommerDossier(de: string, vers: string): Promise<void> {
  $id("folder-context").dataset.path = de;
  $id("folder-context").querySelector<HTMLElement>('[data-act="rename"]')!.click();
  await vi.waitFor(() => expect($id("ask-modal").classList.contains("open")).toBe(true));
  ($id("ask-input") as HTMLInputElement).value = vers;
  $id("ask-form").dispatchEvent(new Event("submit", { cancelable: true }));
  await vi.waitFor(() => expect(appels("folder_rename")).toHaveLength(1));
}

describe("protection d'un dossier renommé", () => {
  it("reste aussi à l'ancien dossier quand un bloc à plusieurs noms y demeure", async () => {
    const p = await import("./protection");
    p.basculerProtection("labo");
    // Le natif déplace ce qu'il peut : web-2 reste.
    reponses.list_hosts = [hote("web-2", "labo"), hote("db-1", "agence")];
    await renommerDossier("labo", "agence");
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("web-2"));
    expect([p.dossierProtege("labo"), p.dossierProtege("agence")]).toEqual([true, true]);
  });

  it("quitte l'ancien dossier quand tout a suivi", async () => {
    const p = await import("./protection");
    p.oublierProtection("agence");
    if (!p.dossierProtege("labo")) p.basculerProtection("labo");
    reponses.list_hosts = [hote("web-2", "agence")];
    reponses.folders_list = ["agence"];
    await renommerDossier("labo", "agence");
    await vi.waitFor(() => expect(p.dossierProtege("labo")).toBe(false));
    expect(p.dossierProtege("agence")).toBe(true);
  });

  it("demeure quand le dossier supprimé garde un hôte", async () => {
    const p = await import("./protection");
    if (!p.dossierProtege("labo")) p.basculerProtection("labo");
    reponses.dossier_supprimer = { id: null, avis: null };
    reponses.folders_list = [];
    $id("folder-context").dataset.path = "labo";
    $id("folder-context").querySelector<HTMLElement>('[data-act="delete"]')!.click();
    await confirmer();
    await vi.waitFor(() => expect(appels("dossier_supprimer")).toHaveLength(1));
    await new Promise((r) => setTimeout(r, 0));
    expect(p.dossierProtege("labo")).toBe(true);
  });
});

describe("ce qui dépend d'un hôte", () => {
  it("la question de suppression dit qui passe par lui", async () => {
    reponses.hotes_cites = { hotes: ["web-1"], dossiers: ["prod"], tunnels: ["5432"] };
    ligne("ssh:db-1").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    expect(appels("hotes_cites")).toEqual([{ alias: ["db-1"] }]);
    expect($id("confirm-box").textContent).toContain("web-1, dossier « prod », tunnel « 5432 »");
    $id("confirm-cancel").click();
  });

  it("un dossier qui part avec ses hôtes ne se plaint pas de lui-même", async () => {
    reponses.hotes_cites = { hotes: [], dossiers: ["prod", "prod/base"], tunnels: [] };
    $id("folder-context").dataset.path = "prod";
    $id("folder-context").querySelector<HTMLElement>('[data-act="delete-all"]')!.click();
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    expect(appels("hotes_cites")).toHaveLength(1);
    expect($id("confirm-box").textContent).not.toContain("ne pourra plus se connecter");
    $id("confirm-cancel").click();
  });

  it("Suppr pressée deux fois pendant la lecture ne pose la question qu'une fois", async () => {
    let lire: (v: unknown) => void = () => {};
    reponses.hotes_cites = new Promise((r) => { lire = r; });
    for (let i = 0; i < 2; i++) ligne("ssh:db-1").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    lire(null);
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    $id("confirm-cancel").click();
    await new Promise((r) => setTimeout(r, 20));
    expect($id("confirm-modal").classList.contains("open")).toBe(false);
    expect(appels("hotes_cites")).toHaveLength(1);
  });
});

describe("modifier un hôte", () => {
  const enregistrer = (ancien: string, nouveau: string) => {
    ($id("e-old") as HTMLInputElement).value = ancien;
    ($id("e-alias") as HTMLInputElement).value = nouveau;
    ($id("e-addr") as HTMLInputElement).value = "10.0.0.5";
    $id("edit-form").dispatchEvent(new Event("submit", { cancelable: true }));
  };

  it("un renommage réussi se dit avec son avis ; l'annuler rend les réglages à l'ancien nom", async () => {
    const prefs = await import("./prefs");
    prefs.setJournalGlobal(true);
    if (prefs.journalActifPour("db-1")) prefs.basculerJournalPour("db-1");
    reponses.host_update = { id: 12, avis: null, alertes: [{ genre: "secret-non-deplace", detail: "bus absent" }] };
    // Les fichiers reviennent, pas le mot de passe : les réglages suivent quand même.
    reponses.operation_annuler = "Hôtes rétablis, mais un mot de passe n'a pas pu être rendu au trousseau : il sera redemandé.";
    const onglet = document.createElement("div");
    onglet.innerHTML = '<span class="label">db-1</span>';
    const session = {
      id: 1, alias: "db-1", tab: onglet, etat: "live", closed: false,
      term: { element: onglet, focus: () => {} }, fit: { fit: () => {} },
    };
    state.sessions.set(1, session as never);
    enregistrer("db-1", "base");
    await vi.waitFor(() => expect(bandeau()).not.toBeNull());
    expect(appels("onglets_memoriser").length).toBeGreaterThan(0);
    // L'onglet ouvert suit : sous l'ancien nom, il ne serait plus exclu du journal.
    expect([session.alias, onglet.textContent]).toEqual(["base", "base"]);
    expect($id("edit-modal").classList.contains("open")).toBe(false);
    expect($id("toasts").textContent).toContain("bus absent");
    expect(prefs.journalActifPour("base")).toBe(false);
    bandeau()!.click();
    await vi.waitFor(() => expect(prefs.exceptionJournal("base")).toBeNull());
    expect(prefs.journalActifPour("db-1")).toBe(false);
    expect(session.alias).toBe("db-1");
    expect($id("toasts").textContent).toContain("il sera redemandé");
    state.sessions.clear();
    expect(appels("operation_annuler")).toEqual([{ id: 12 }]);
  });

  it("une valeur sans effet se dit, sans proposer d'annuler", async () => {
    reponses.host_update = { id: null, avis: null, alertes: [{ genre: "sans-effet", champ: "User", voulu: "alice", effectif: "root" }] };
    enregistrer("db-1", "db-1");
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("« User alice »"));
    expect($id("toasts").textContent).toContain("« root »");
    expect(bandeau()).toBeNull();
  });
});

describe("nouvel hôte", () => {
  it("s'enregistre dans le dossier choisi sans ouvrir de session", async () => {
    $id("folder-context").dataset.path = "labo";
    $id("folder-context").querySelector<HTMLElement>('[data-act="host"]')!.click();
    expect($id("edit-modal-title").textContent).toBe("Nouvel hôte");
    ($id("e-alias") as HTMLInputElement).value = "neuf";
    ($id("e-addr") as HTMLInputElement).value = "10.0.0.7";
    $id("edit-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await vi.waitFor(() => expect(appels("host_save")).toHaveLength(1));
    expect(appels("host_save")[0]).toMatchObject({ alias: "neuf", addr: "10.0.0.7", folder: "labo", port: null });
    await vi.waitFor(() => expect($id("edit-modal").classList.contains("open")).toBe(false));
    expect(appels("session_open")).toEqual([]);
  });

  it("un bureau passe à sa propre fiche, adresse et dossier gardés", () => {
    $id("hotes-nouveau").click();
    ($id("e-addr") as HTMLInputElement).value = "10.0.0.8";
    const type = $id("e-type") as HTMLSelectElement;
    type.value = "vnc";
    type.dispatchEvent(new Event("change"));
    expect($id("edit-modal").classList.contains("open")).toBe(false);
    expect($id("rdp-edit-modal").classList.contains("open")).toBe(true);
    expect($id("rdp-edit-modal-title").textContent).toBe("Nouvel hôte");
    expect(($id("re-addr") as HTMLInputElement).value).toBe("10.0.0.8");
    expect(($id("re-port") as HTMLInputElement).value).toBe("5900");
    $id("re-cancel").click();
  });
});

describe("réglages d'un hôte supprimé", () => {
  it("un seul « Annuler » s'affiche, celui de la dernière opération", async () => {
    const { annoncer } = await import("./gestion-hotes");
    const premiere = vi.fn();
    annoncer({ id: 1, avis: null }, "première", premiere);
    annoncer({ id: 2, avis: null }, "seconde");
    expect(document.querySelectorAll("#toasts .avis-action")).toHaveLength(1);
    expect($id("toasts").textContent).toContain("seconde");
    expect(premiere).toHaveBeenCalledTimes(1);
    bandeau()!.click();
    await vi.waitFor(() => expect(appels("operation_annuler")).toEqual([{ id: 2 }]));
  });

  it("ne partent qu'une fois le bandeau « Annuler » refermé", async () => {
    const prefs = await import("./prefs");
    prefs.setJournalGlobal(true);
    prefs.basculerJournalPour("web-2");
    ligne("ssh:web-2").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    reponses.list_hosts = state.hosts.filter((h) => h.alias !== "web-2");
    await confirmer();
    await vi.waitFor(() => expect(bandeau()).not.toBeNull());
    expect(prefs.exceptionJournal("web-2")).toBe(false);
    state.hosts = state.hosts.filter((h) => h.alias !== "web-2");
    bandeau()!.closest<HTMLElement>(".toast")!.click();
    expect(prefs.exceptionJournal("web-2")).toBeNull();
  });
});
