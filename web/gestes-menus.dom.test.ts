// @vitest-environment jsdom
// Les gestes des menus d'un hôte et d'un dossier, de bout en bout jusqu'à ce
// que reçoit le natif : une entrée qui en ferait plus que ce qu'elle dit
// (supprimer aussi les hôtes) se verrait ici.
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
    journal_reglages: { hotes_non_enregistres: [] },
  };
  invoke.mockReset();
  invoke.mockImplementation((nom: string) => Promise.resolve(reponses[nom] ?? []));
  renderHosts();
});

const ouverte = (id: string) => $id(id).classList.contains("open");
const champ = (id: string) => $id(id) as HTMLInputElement;
const avis = () => $id("toasts").textContent;
const envoyer = (id: string) => $id(id).dispatchEvent(new Event("submit", { cancelable: true, bubbles: true }));

function menuDossier(chemin: string, act: string): void {
  $id("folder-context").dataset.path = chemin;
  $id("folder-context").querySelector<HTMLElement>(`[data-act="${act}"]`)!.click();
}
function menuHote(alias: string, act: string): void {
  $id("host-context").dataset.alias = alias;
  $id("host-context").querySelector<HTMLElement>(`[data-act="${act}"]`)!.click();
}
/** Répond à la boîte de saisie. */
async function repondre(texte: string): Promise<void> {
  await vi.waitFor(() => expect(ouverte("ask-modal")).toBe(true));
  champ("ask-input").value = texte;
  envoyer("ask-form");
}
/** Laisse passer ce qui serait parti à tort. */
const calme = () => new Promise((r) => setTimeout(r, 20));

const FICHES = ["edit-modal", "rdp-edit-modal", "move-modal", "folder-settings-modal", "tunnels-modal", "snippets-modal", "confirm-modal", "ask-modal"];
beforeEach(async () => {
  // Une question sans réponse retiendrait les suivantes, posées en file.
  for (const q of ["confirm", "ask"]) if (ouverte(`${q}-modal`)) $id(`${q}-cancel`).click();
  await calme();
  for (const f of FICHES) $id(f).classList.remove("open");
  invoke.mockClear();
});

describe("menu d'un dossier", () => {
  // Les deux entrées se suivent dans le menu, et l'une perd des hôtes.
  it("« Supprimer le dossier » rend ses hôtes et n'annonce aucun départ", async () => {
    menuDossier("prod", "delete");
    await vi.waitFor(() => expect(ouverte("confirm-modal")).toBe(true));
    expect($id("confirm-box").textContent).not.toContain("tous ses hôtes");
    await confirmer();
    await vi.waitFor(() => expect(appels("dossier_supprimer")).toEqual([{ chemin: "prod", avecHotes: false }]));
    expect(appels("hotes_cites")).toEqual([]);
    expect(appels("hotes_supprimer")).toEqual([]);
  });

  it("un bureau rangé là compte parmi les hôtes qui partent, pas ceux d'à côté", async () => {
    state.rdpHosts = [{ ...state.rdpHosts[0], folder: "prod/base" }];
    state.hosts = [...state.hosts, hote("prod-bis-1", "prod-bis")];
    menuDossier("prod", "delete-all");
    await vi.waitFor(() => expect(ouverte("confirm-modal")).toBe(true));
    expect($id("confirm-box").textContent).toContain("tous ses hôtes (3)");
    expect(appels("hotes_cites")).toEqual([{ alias: ["db-1", "web-1"] }]);
  });

  it("créer un sous-dossier, ou un dossier à la racine", async () => {
    menuDossier("prod", "new");
    await repondre("  neuf ");
    await vi.waitFor(() => expect(appels("folder_create")).toEqual([{ path: "prod/neuf" }]));
    $id("new-folder-btn").click();
    await repondre("seul");
    await vi.waitFor(() => expect(appels("folder_create")[1]).toEqual({ path: "seul" }));
  });

  it("une création refusée se dit", async () => {
    invoke.mockImplementation((nom: string) => (nom === "folder_create" ? Promise.reject(new Error("disque plein")) : Promise.resolve(reponses[nom] ?? [])));
    menuDossier("prod", "new");
    await repondre("neuf");
    await vi.waitFor(() => expect(avis()).toContain("disque plein"));
  });

  it("renommer garde le parent ; le même nom ne fait rien ; un nom pris se refuse", async () => {
    menuDossier("prod/base", "rename");
    await vi.waitFor(() => expect(ouverte("ask-modal")).toBe(true));
    expect(champ("ask-input").value).toBe("base");
    await repondre("socle");
    await vi.waitFor(() => expect(appels("folder_rename")).toEqual([{ from: "prod/base", to: "prod/socle" }]));
    menuDossier("prod/base", "rename");
    await repondre("base");
    await calme();
    menuDossier("labo", "rename");
    await repondre("prod");
    await vi.waitFor(() => expect(avis()).toContain("prod"));
    await calme();
    expect(appels("folder_rename")).toHaveLength(1);
  });

  it("un renommage refusé se dit et ne déplace pas la protection", async () => {
    const p = await import("./protection");
    if (!p.dossierProtege("labo")) p.basculerProtection("labo");
    invoke.mockImplementation((nom: string) => (nom === "folder_rename" ? Promise.reject(new Error("fichier tenu")) : Promise.resolve(reponses[nom] ?? [])));
    menuDossier("labo", "rename");
    await repondre("agence");
    await vi.waitFor(() => expect(avis()).toContain("fichier tenu"));
    expect([p.dossierProtege("labo"), p.dossierProtege("agence")]).toEqual([true, false]);
    p.basculerProtection("labo");
  });

  it("protéger bascule ce dossier seul", async () => {
    const p = await import("./protection");
    const avant = [p.dossierProtege("labo"), p.dossierProtege("prod")];
    menuDossier("labo", "protect");
    expect([p.dossierProtege("labo"), p.dossierProtege("prod")]).toEqual([!avant[0], avant[1]]);
    menuDossier("labo", "protect");
    expect(p.dossierProtege("labo")).toBe(avant[0]);
  });

  it("« Nouvel hôte ici » et « Réglages » ouvrent leur fenêtre pour ce dossier", async () => {
    menuDossier("prod/base", "host");
    expect(ouverte("edit-modal")).toBe(true);
    expect(champ("e-old").value).toBe("");
    expect($id("edit-form").dataset.folder).toBe("prod/base");
    reponses.dossier_reglages = { user: "deploy", identity_file: null, proxy_jump: "bastion", herite: { user: "root", identity_file: "~/.ssh/prod", proxy_jump: null }, hotes: 2, rebonds: ["bastion"], };
    menuDossier("prod/base", "settings");
    await vi.waitFor(() => expect(ouverte("folder-settings-modal")).toBe(true));
    expect(appels("dossier_reglages")).toContainEqual({ chemin: "prod/base" });
  });
});

describe("fenêtre « Déplacer »", () => {
  it("un dossier neuf se tape : rien à envoyer tant que le champ est vide", async () => {
    menuHote("web-2", "move");
    expect(ouverte("move-modal")).toBe(true);
    const ligneActuelle = document.querySelector<HTMLButtonElement>('#move-list [aria-current="true"]')!;
    expect([ligneActuelle.disabled, ligneActuelle.textContent.includes("labo")]).toEqual([true, true]);
    const bouton = $id("move-submit") as HTMLButtonElement;
    expect(bouton.disabled).toBe(true);
    champ("move-new").value = "   ";
    champ("move-new").dispatchEvent(new Event("input"));
    expect(bouton.disabled).toBe(true);
    envoyer("move-form");
    expect($id("move-error").hidden).toBe(false);
    champ("move-new").value = " neuf/ici ";
    champ("move-new").dispatchEvent(new Event("input"));
    expect(bouton.disabled).toBe(false);
    envoyer("move-form");
    await vi.waitFor(() => expect(appels("hotes_ranger")).toEqual([{ alias: ["web-2"], bureaux: [], dossier: "neuf/ici" }]));
    expect(ouverte("move-modal")).toBe(false);
  });

  it("un rangement refusé se dit", async () => {
    invoke.mockImplementation((nom: string) => (nom === "hotes_ranger" ? Promise.reject(new Error("fichier tenu")) : Promise.resolve(reponses[nom] ?? [])));
    menuHote("web-2", "move");
    [...document.querySelectorAll<HTMLElement>("#move-list .move-row")].find((r) => r.textContent === "prod")!.click();
    await vi.waitFor(() => expect(avis()).toContain("fichier tenu"));
  });
});

describe("menu d'un hôte", () => {
  it("chaque entrée fait ce qu'elle dit, pour cet hôte", async () => {
    const { epingle } = await import("./epingles").then((m) => ({ epingle: (a: string) => m.estEpingle(`ssh:${a}`) }));
    const avant = epingle("web-2");
    menuHote("web-2", "pin");
    expect([epingle("web-2"), epingle("web-1")]).toEqual([!avant, false]);
    menuHote("web-2", "pin");

    const { journalActifPour } = await import("./prefs");
    const actif = journalActifPour("web-2");
    menuHote("web-2", "journal");
    expect(journalActifPour("web-2")).toBe(!actif);
    expect(avis()).toContain("web-2");
    menuHote("web-2", "journal");

    menuHote("web-2", "tunnels");
    await vi.waitFor(() => expect(ouverte("tunnels-modal")).toBe(true));
    $id("tunnels-modal").classList.remove("open");

    menuHote("web-2", "delete");
    await confirmer();
    await vi.waitFor(() => expect(appels("hotes_supprimer")).toEqual([{ alias: ["web-2"], bureaux: [] }]));
    for (const muet of ["password_forget", "host_get", "pty_open"]) expect(appels(muet)).toEqual([]);
  });

  it("« Oublier le mot de passe » vise cette adresse, et un échec se dit", async () => {
    menuHote("web-2", "forget");
    await vi.waitFor(() => expect(appels("password_forget")).toEqual([{ alias: "web-2", addr: "web-2.local", port: 22, user: "root" }]));
    await vi.waitFor(() => expect(avis()).toContain("web-2"));
    $id("toasts").innerHTML = "";
    invoke.mockImplementation((nom: string) => (nom === "password_forget" ? Promise.reject(new Error("trousseau verrouillé")) : Promise.resolve(reponses[nom] ?? [])));
    menuHote("web-2", "forget");
    await vi.waitFor(() => expect(document.querySelector("#toasts .erreur")?.textContent).toContain("trousseau verrouillé"));
  });

  it("un hôte parti entre-temps n'agit sur aucun autre", async () => {
    for (const act of ["connect", "edit", "delete", "forget", "move"]) menuHote("disparu", act);
    await calme();
    expect(["pty_open", "host_get", "hotes_supprimer", "password_forget"].flatMap(appels)).toEqual([]);
    expect(FICHES.filter(ouverte)).toEqual([]);
  });
});

describe("fiche d'un hôte", () => {
  const COMPLET = { alias: "web-2", hostname: "10.0.0.2", user: "admin", port: 2222, identity_file: "~/.ssh/id", proxy_jump: "db-1", tags: ["a", "b"], folder: "labo" };
  async function ouvrirFiche(): Promise<void> {
    menuHote("web-2", "edit");
    await vi.waitFor(() => expect(ouverte("edit-modal")).toBe(true));
  }

  it("montre ce qui est écrit, et le renvoie tel quel", async () => {
    reponses.host_get = COMPLET;
    reponses.host_update = { id: null, avis: null };
    await ouvrirFiche();
    expect(appels("host_get")).toEqual([{ alias: "web-2" }]);
    expect(["e-old", "e-alias", "e-addr", "e-port", "e-user", "e-key", "e-jump", "e-tags"].map((i) => champ(i).value))
      .toEqual(["web-2", "web-2", "10.0.0.2", "2222", "admin", "~/.ssh/id", "db-1", "a, b"]);
    envoyer("edit-form");
    await vi.waitFor(() => expect(appels("host_update")).toEqual([{
      oldAlias: "web-2", alias: "web-2", addr: "10.0.0.2", port: 2222, user: "admin", keyPath: "~/.ssh/id",
      proxyJump: "db-1", tags: "a, b", folder: "labo", anglais: false,
    }]));
    await vi.waitFor(() => expect(ouverte("edit-modal")).toBe(false));
  });

  it("un champ vidé part vide, pas à zéro ni en texte vide", async () => {
    reponses.host_get = { ...COMPLET, user: null, port: null, identity_file: null, proxy_jump: null, tags: [] };
    reponses.host_update = { id: null, avis: null };
    await ouvrirFiche();
    envoyer("edit-form");
    await vi.waitFor(() => expect(appels("host_update")).toEqual([expect.objectContaining({ port: null, user: null, keyPath: null, proxyJump: null, tags: null })]));
  });

  it("un refus reste dans la fiche, qui se renvoie", async () => {
    reponses.host_get = COMPLET;
    invoke.mockImplementation((nom: string) => (nom === "host_update" ? Promise.reject(new Error("alias déjà pris")) : Promise.resolve(reponses[nom] ?? [])));
    await ouvrirFiche();
    envoyer("edit-form");
    await vi.waitFor(() => expect($id("e-error").textContent).toContain("alias déjà pris"));
    expect([$id("e-error").hidden, ouverte("edit-modal"), ($id("e-submit") as HTMLButtonElement).disabled]).toEqual([false, true, false]);
  });

  it("un hôte neuf part avec tout ce qui est saisi", async () => {
    menuDossier("labo", "host");
    for (const [id, v] of [["e-alias", " neuf "], ["e-addr", " 10.0.0.9 "], ["e-port", "2200"], ["e-user", " root "], ["e-key", "~/k"], ["e-jump", "db-1"], ["e-tags", "x"]]) champ(id).value = v;
    envoyer("edit-form");
    await vi.waitFor(() => expect(appels("host_save")).toEqual([{
      alias: "neuf", addr: "10.0.0.9", port: 2200, user: "root", keyPath: "~/k", proxyJump: "db-1", tags: "x", folder: "labo",
    }]));
    expect(appels("host_update")).toEqual([]);
  });

  it("un hôte illisible se dit, sans ouvrir de fiche", async () => {
    invoke.mockImplementation((nom: string) => (nom === "host_get" ? Promise.reject(new Error("introuvable")) : Promise.resolve(reponses[nom] ?? [])));
    menuHote("web-2", "edit");
    await vi.waitFor(() => expect(avis()).toContain("introuvable"));
    expect(ouverte("edit-modal")).toBe(false);
  });
});

describe("Échap", () => {
  it.each(["edit-modal", "rdp-edit-modal", "move-modal", "folder-settings-modal", "tunnels-modal", "snippets-modal"])("ferme %s, et elle seule", (id) => {
    const autre = id === "edit-modal" ? "tunnels-modal" : "edit-modal";
    $id(id).classList.add("open");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
    expect(ouverte(id)).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect([ouverte(id), ouverte(autre)]).toEqual([false, false]);
  });

  it("laisse la fenêtre d'où vient une question", () => {
    $id("tunnels-modal").classList.add("open");
    $id("confirm-modal").classList.add("open");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(ouverte("tunnels-modal")).toBe(true);
  });
});

describe("barre de sélection", () => {
  it("« Supprimer » vise la sélection, « Vider » l'oublie", async () => {
    clic("ssh:db-1", { ctrlKey: true });
    clic("ssh:web-1", { ctrlKey: true });
    $id("selection-vider").click();
    expect($id("selection-barre").hidden).toBe(true);
    clic("ssh:db-1", { ctrlKey: true });
    clic("ssh:web-2", { ctrlKey: true });
    $id("selection-supprimer").click();
    await confirmer();
    await vi.waitFor(() => expect(appels("hotes_supprimer")).toEqual([{ alias: ["db-1", "web-2"], bureaux: [] }]));
  });

  it("au-delà de huit, la question donne le compte des autres", async () => {
    state.hosts = Array.from({ length: 10 }, (_, i) => hote(`h${i}`, ""));
    const { supprimerHotes } = await import("./gestion-hotes");
    void supprimerHotes(state.hosts.map((h) => `ssh:${h.alias}`));
    await vi.waitFor(() => expect(ouverte("confirm-modal")).toBe(true));
    const texte = $id("confirm-box").textContent;
    expect([texte.includes("h7"), texte.includes("h8"), texte.includes("2")]).toEqual([true, false, true]);
  });
});

const annuler = () => document.querySelector<HTMLButtonElement>("#toasts .avis-action");
/** Referme le bandeau « Annuler » : la suppression devient définitive. */
async function laisserPasser(): Promise<void> {
  await vi.waitFor(() => expect(annuler()).not.toBeNull());
  annuler()!.closest<HTMLElement>(".toast")!.click();
}

describe("ce que la page range pour un hôte ou un dossier supprimé", () => {
  it("un bureau supprimé pour de bon perd son épingle et sa date, un autre non", async () => {
    const { estEpingle, basculerEpingle } = await import("./epingles");
    const { usages, noterUsage } = await import("./usages");
    state.rdpHosts = [state.rdpHosts[0], { ...state.rdpHosts[0], id: "r2", name: "autre" }];
    for (const cle of ["rdp:r1", "rdp:r2"]) { if (!estEpingle(cle)) basculerEpingle(cle); noterUsage(cle); }
    const { supprimerHotes } = await import("./gestion-hotes");
    reponses.rdp_hosts = [state.rdpHosts[1]];
    void supprimerHotes(["rdp:r1"]);
    await confirmer();
    await vi.waitFor(() => expect(annuler()).not.toBeNull());
    expect([estEpingle("rdp:r1"), usages.has("rdp:r1")]).toEqual([true, true]);
    await laisserPasser();
    expect([estEpingle("rdp:r1"), usages.has("rdp:r1")]).toEqual([false, false]);
    expect([estEpingle("rdp:r2"), usages.has("rdp:r2")]).toEqual([true, true]);
  });

  it("un hôte recréé avant la fin du délai garde les siens", async () => {
    const { estEpingle, basculerEpingle } = await import("./epingles");
    if (!estEpingle("ssh:web-2")) basculerEpingle("ssh:web-2");
    menuHote("web-2", "delete");
    await confirmer();
    await laisserPasser();
    expect(estEpingle("ssh:web-2")).toBe(true);
    basculerEpingle("ssh:web-2");
  });

  it.each([["delete", true], ["delete-all", false]])("un dossier supprimé par « %s » : l'épingle de ses hôtes reste ? %s", async (act, reste) => {
    const { estEpingle, basculerEpingle } = await import("./epingles");
    const p = await import("./protection");
    if (!p.dossierProtege("labo")) p.basculerProtection("labo");
    if (!estEpingle("ssh:web-2")) basculerEpingle("ssh:web-2");
    // Rendu à la racine, l'hôte existe toujours ; parti avec lui, non.
    reponses.list_hosts = state.hosts.filter((h) => h.alias !== "web-2").concat(reste ? [hote("web-2", "")] : []);
    reponses.folders_list = ["prod", "prod/base"];
    menuDossier("labo", act);
    await confirmer();
    await vi.waitFor(() => expect(annuler()).not.toBeNull());
    expect(p.dossierProtege("labo")).toBe(true);
    await laisserPasser();
    expect([estEpingle("ssh:web-2"), p.dossierProtege("labo")]).toEqual([reste, false]);
    if (reste) basculerEpingle("ssh:web-2");
  });
});

describe("une suppression refusée", () => {
  const refuser = (commande: string) => invoke.mockImplementation((nom: string) =>
    (nom === commande ? Promise.reject(new Error("fichier tenu")) : Promise.resolve(reponses[nom] ?? [])));

  it("d'un hôte se dit, sans proposer d'annuler, et garde la sélection", async () => {
    refuser("hotes_supprimer");
    clic("ssh:db-1", { ctrlKey: true });
    $id("selection-supprimer").click();
    await confirmer();
    await vi.waitFor(() => expect(avis()).toContain("fichier tenu"));
    expect([annuler(), $id("selection-barre").hidden]).toEqual([null, false]);
  });

  it("d'un dossier se dit aussi, et sa protection reste", async () => {
    const p = await import("./protection");
    if (!p.dossierProtege("labo")) p.basculerProtection("labo");
    refuser("dossier_supprimer");
    menuDossier("labo", "delete");
    await confirmer();
    await vi.waitFor(() => expect(avis()).toContain("fichier tenu"));
    expect([annuler(), p.dossierProtege("labo")]).toEqual([null, true]);
    p.basculerProtection("labo");
  });

  it("réussie, elle vide la sélection et rend l'avis du natif", async () => {
    reponses.hotes_supprimer = { id: 7, avis: "Mot de passe non effacé" };
    clic("ssh:db-1", { ctrlKey: true });
    $id("selection-supprimer").click();
    await confirmer();
    await vi.waitFor(() => expect($id("selection-barre").hidden).toBe(true));
    expect(document.querySelector("#toasts .attention")?.textContent).toContain("Mot de passe non effacé");
  });

  it("annulée en vain, elle le dit et relit la liste", async () => {
    menuHote("web-2", "delete");
    await confirmer();
    await vi.waitFor(() => expect(annuler()).not.toBeNull());
    invoke.mockClear();
    refuser("operation_annuler");
    annuler()!.click();
    await vi.waitFor(() => expect(document.querySelector("#toasts .erreur")?.textContent).toContain("fichier tenu"));
    await vi.waitFor(() => expect(appels("list_hosts").length).toBeGreaterThan(0));
  });
});

describe("menu au clavier", () => {
  const entrees = () => [...$id("host-context").querySelectorAll<HTMLElement>("[data-act]")].filter((i) => !i.hidden);
  const touche = (key: string) => {
    const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
    document.activeElement!.dispatchEvent(e);
    return e.defaultPrevented;
  };
  async function ouvrir(): Promise<HTMLElement> {
    const { openHostMenu, focaliserMenuOuvert } = await import("./menu-hote");
    const origine = ligne("ssh:web-2");
    openHostMenu(state.hosts[2], new MouseEvent("contextmenu", { clientX: 5, clientY: 5 }));
    focaliserMenuOuvert(origine);
    return origine;
  }

  it("les flèches font le tour ; Échap et Tab referment et rendent le clavier", async () => {
    const origine = await ouvrir();
    const e = entrees();
    expect(document.activeElement).toBe(e[0]);
    expect(touche("ArrowUp")).toBe(true);
    expect(document.activeElement).toBe(e.at(-1));
    touche("ArrowDown");
    touche("ArrowDown");
    expect(document.activeElement).toBe(e[1]);
    expect(touche("x")).toBe(false);
    expect(ouverte("host-context")).toBe(true);
    expect(touche("Escape")).toBe(true);
    expect([ouverte("host-context"), document.activeElement]).toEqual([false, origine]);
    await ouvrir();
    touche("Tab");
    expect(ouverte("host-context")).toBe(false);
  });

  it.each(["Enter", " "])("la touche « %s » joue l'entrée choisie, une seule fois", async (key) => {
    await ouvrir();
    await ouvrir();
    entrees().find((i) => i.dataset.act === "move")!.focus();
    expect(touche(key)).toBe(true);
    expect([ouverte("host-context"), ouverte("move-modal")]).toEqual([false, true]);
    expect(document.querySelectorAll('#move-list [aria-current="true"]')).toHaveLength(1);
  });

  it("Échap referme un menu ouvert à la souris, sans toucher la fenêtre dessous", async () => {
    const { openHostMenu } = await import("./menu-hote");
    $id("tunnels-modal").classList.add("open");
    openHostMenu(state.hosts[2], new MouseEvent("contextmenu"));
    (document.activeElement as HTMLElement | null)?.blur();
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect([ouverte("host-context"), ouverte("tunnels-modal")]).toEqual([false, true]);
  });
});

describe("entrées qui dépendent du cœur", () => {
  it("« Se connecter » ouvre un onglet sur cet hôte", async () => {
    menuHote("web-2", "connect");
    await vi.waitFor(() => expect(appels("pty_open")).toEqual([expect.objectContaining({ alias: "web-2" })]));
  });

  it("l'entrée d'enregistrement dit et fait l'inverse de l'état de cet hôte", async () => {
    const { openHostMenu } = await import("./menu-hote");
    const { t } = await import("./i18n");
    reponses.journal_reglages = { hotes_non_enregistres: ["web-2"] };
    openHostMenu(state.hosts[2], new MouseEvent("contextmenu"));
    await vi.waitFor(() => expect($id("host-context-jsess").textContent).toBe(t("hote-jsess-on")));
    menuHote("web-2", "jsess");
    await vi.waitFor(() => expect(appels("journal_enregistrement_hote")).toEqual([{ alias: "web-2", actif: true, anglais: false }]));
  });
});
