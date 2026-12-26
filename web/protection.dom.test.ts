// @vitest-environment jsdom
// Les dossiers protégés : qui l'est, ce qu'on en garde, et le cadre qui le dit.
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
/** Le gestionnaire que la barre de titre pose sur la fermeture de la fenêtre. */
const fenetre = vi.hoisted(() => ({ fermer: null as null | ((e: { preventDefault: () => void }) => Promise<void>) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false),
    minimize: vi.fn(),
    toggleMaximize: () => Promise.resolve(),
    close: vi.fn(),
    onResized: () => Promise.resolve(() => {}),
    onCloseRequested: (f: typeof fenetre.fermer) => { fenetre.fermer = f; return Promise.resolve(() => {}); }, onFocusChanged: () => Promise.resolve(() => {}),
    startResizeDragging: vi.fn(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
}));

const $id = (id: string) => document.getElementById(id)!;
const attendre = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0)); };
const LISTES: Record<string, unknown> = {
  list_hosts: [
    { alias: "app", hostname: "app.example.org", user: "ada", port: 22, folder: "Production/Web", tags: [] },
    { alias: "nas", hostname: "nas.example.org", user: "ada", port: 22, folder: "Labo", tags: [] },
    { alias: "seul", hostname: "seul.example.org", user: "ada", port: 22, folder: "", tags: [] },
  ],
  rdp_hosts: [{ id: "r1", name: "bureau", host: "10.0.0.9", port: 3389, user: "ada", folder: "Production" }],
  folders_list: ["Labo", "Production", "Production/Web"],
  snippet_send: 2,
};

let p: typeof import("./protection");
let etat: typeof import("./etat");
let titre: typeof import("./titre");
let main: typeof import("./main");

beforeAll(async () => {
  window.matchMedia = (() => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { load: () => Promise.resolve([]), ready: Promise.resolve(), add: () => {} },
  });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
  invoke.mockImplementation((cmd: string) => Promise.resolve(LISTES[cmd] ?? []));
  main = await import("./main");
  (await import("./i18n")).setLangue("fr");
  p = await import("./protection");
  etat = await import("./etat");
  titre = await import("./titre");
  await main.loadHosts();
});

/** Un onglet SSH réduit à ce que le cadre et les envois lisent. */
function ouvrir(id: number, alias: string, volet = $id("terminal")): { paste: ReturnType<typeof vi.fn> } {
  const conteneur = document.createElement("div");
  const element = document.createElement("div");
  conteneur.append(element);
  volet.append(conteneur);
  const term = { element, paste: vi.fn(), focus: vi.fn() };
  etat.state.sessions.set(id, { id, alias, term, tab: document.createElement("div"), fit: { fit: vi.fn() }, etat: "live", closed: false } as never);
  return term;
}

beforeEach(() => {
  for (const d of ["Production", "Labo", "Agence", "eu", "prod"]) p.oublierProtection(d);
  etat.state.sessions.clear();
  etat.state.active = null;
  $id("terminal").className = "";
  $id("terminal").replaceChildren();
});

describe("qui est protégé", () => {
  it.each(["prod", "Production", "PROD", "prod-eu", "prod_2", "Production/Web", "Agence/production"])("%s l'est d'office", (d) => {
    expect(p.dossierProtege(d)).toBe(true);
  });
  it.each(["", "Produits", "productif", "préproduction", "preprod", "Labo", "reprod"])("« %s » ne l'est pas", (d) => {
    expect(p.dossierProtege(d)).toBe(false);
  });

  it("un choix prime sur le nom, et le sous-dossier peut en décider autrement", () => {
    p.basculerProtection("Production");
    expect(p.dossierProtege("Production/Web")).toBe(false);
    p.basculerProtection("Production/Web");
    expect(p.dossierProtege("Production/Web")).toBe(true);
    expect(p.dossierProtege("Production")).toBe(false);
  });

  it("revenir au réglage d'office ne garde rien", () => {
    p.basculerProtection("Labo");
    expect(JSON.parse(localStorage.getItem("avash.protection")!)).toEqual([["Labo", true]]);
    p.basculerProtection("Labo");
    expect(JSON.parse(localStorage.getItem("avash.protection")!)).toEqual([]);
  });

  it("renommer ne retire jamais la protection, et suit les sous-dossiers", () => {
    p.deplacerProtection("Production", "Agence");
    expect(p.dossierProtege("Agence/Web")).toBe(true);
    p.basculerProtection("Agence/Web");
    p.deplacerProtection("Agence", "eu/Agence");
    expect(p.dossierProtege("eu/Agence")).toBe(true);
    expect(p.dossierProtege("eu/Agence/Web")).toBe(false);
    // Sorti d'un dossier protégé, il le reste ; entré dans un, il le devient.
    p.deplacerProtection("prod/base", "base");
    expect(p.dossierProtege("base")).toBe(true);
    p.oublierProtection("base");
    p.deplacerProtection("Labo", "prod/Labo");
    expect(p.dossierProtege("prod/Labo")).toBe(true);
  });

  it("une session garde le dossier de son ouverture quand l'hôte est renommé", () => {
    expect(p.sessionProtegee({ alias: "disparu", dossier: "Production" })).toBe(true);
    expect(p.sessionProtegee({ alias: "nas", dossier: "Production" })).toBe(false);
  });

  it("une console série ou un terminal local n'est jamais protégé, même sous le nom d'un hôte qui l'est", () => {
    // « app » est un hôte du dossier protégé : l'onglet qui n'en est pas la
    // session ne fait confirmer aucun collage ni aucun envoi à sa place.
    expect(p.sessionProtegee({ alias: "app", dossier: "" })).toBe(true);
    expect(p.sessionProtegee({ alias: "app", dossier: "", serie: true })).toBe(false);
    expect(p.sessionProtegee({ alias: "app", dossier: "", local: true })).toBe(false);
    expect(p.sessionProtegee({ alias: "ailleurs", dossier: "Production", local: true })).toBe(false);
  });
});

describe("le cadre", () => {
  it("n'entoure ni un port série ni un terminal local, même sous le nom d'un hôte protégé", () => {
    for (const genre of ["serie", "local"] as const) {
      ouvrir(1, "app");
      etat.state.active = 1;
      titre.setTitlebar();
      expect($id("terminal").classList.contains("protege")).toBe(true);
      etat.state.sessions.get(1)![genre] = true;
      titre.setTitlebar();
      expect($id("terminal").classList.contains("protege"), genre).toBe(false);
      expect($id("chemin").querySelector(".protege"), genre).toBeNull();
    }
  });

  it("entoure la zone d'une session protégée, et l'en-tête le dit", () => {
    ouvrir(1, "app");
    ouvrir(2, "nas");
    etat.state.active = 1;
    titre.setTitlebar();
    expect($id("terminal").classList.contains("protege")).toBe(true);
    expect($id("chemin").querySelector(".protege")?.textContent).toBe("protégé");
    etat.state.active = 2;
    titre.setTitlebar();
    expect($id("terminal").classList.contains("protege")).toBe(false);
    expect($id("chemin").querySelector(".protege")).toBeNull();
  });

  it("ne marque que le volet concerné en vue partagée", () => {
    const [gauche, droit] = ["gauche", "droit"].map((nom) => {
      const v = document.createElement("div");
      v.className = `volet ${nom}`;
      $id("terminal").append(v);
      return v;
    });
    $id("terminal").classList.add("partage");
    ouvrir(1, "app", gauche);
    ouvrir(2, "nas", droit);
    etat.state.active = 1;
    titre.setTitlebar();
    expect(gauche.classList.contains("protege")).toBe(true);
    expect(droit.classList.contains("protege")).toBe(false);
    expect($id("terminal").classList.contains("protege")).toBe(false);
  });

  it("vaut aussi pour un bureau distant", async () => {
    const { rdpSessions } = await import("./rdp");
    const canvas = document.createElement("canvas");
    $id("terminal").appendChild(document.createElement("div")).append(canvas);
    rdpSessions.set(9, { canvas, tab: document.createElement("div"), ws: null, etat: "live", hostId: "r1" });
    etat.state.active = 9;
    titre.setTitlebar();
    expect($id("terminal").classList.contains("protege")).toBe(true);
    expect($id("chemin").textContent).toBe("Productionprotégé");
    rdpSessions.delete(9);
  });

  it("le menu du dossier le pose et le retire, cadenas compris", async () => {
    ouvrir(2, "nas");
    etat.state.active = 2;
    const cadenas = () => document.querySelector<HTMLElement>('#host-list [data-cle="dossier:Labo"] .fprot')!;
    const entree = $id("folder-context").querySelector<HTMLElement>('[data-act="protect"]')!;
    const { openFolderMenu } = await import("./dossiers");
    main.renderHosts();
    expect(cadenas().hidden).toBe(true);
    openFolderMenu("Labo", new MouseEvent("contextmenu"));
    expect(entree.textContent).toBe("Protéger");
    entree.click();
    expect(cadenas().hidden).toBe(false);
    expect(cadenas().getAttribute("aria-label")).toBe("protégé");
    expect($id("terminal").classList.contains("protege")).toBe(true);
    openFolderMenu("Labo", new MouseEvent("contextmenu"));
    expect(entree.textContent).toBe("Ne plus protéger");
    entree.click();
    expect(cadenas().hidden).toBe(true);
    expect($id("terminal").classList.contains("protege")).toBe(false);
  });
});

describe("les confirmations", () => {
  const ouverte = () => $id("confirm-modal").classList.contains("open");
  const envois = () => invoke.mock.calls.filter(([c]) => c === "snippet_send");

  it("un collage de plusieurs lignes nomme le serveur protégé, pas les autres", async () => {
    const { collerDansTerminal } = await import("./dialogues");
    const app = ouvrir(1, "app");
    const nas = ouvrir(2, "nas");
    const enCours = collerDansTerminal(app as never, "a\nb\n");
    expect($id("confirm-title").textContent).toBe("Coller 2 lignes sur app, serveur protégé ?");
    $id("confirm-cancel").click();
    await enCours;
    expect(app.paste).not.toHaveBeenCalled();
    const autre = collerDansTerminal(nas as never, "a\nb\n");
    expect($id("confirm-title").textContent).toBe("Coller 2 lignes dans le terminal ?");
    $id("confirm-ok").click();
    await autre;
    expect(nas.paste).toHaveBeenCalledOnce();
  });

  it("fermer la fenêtre demande tant qu'une session vit, une seule fois", async () => {
    await titre.setupWindowControls();
    await import("./raccourcis");
    const demander = () => { const e = { preventDefault: vi.fn() }; return { e, fini: fenetre.fermer!(e) }; };
    const libre = demander();
    await libre.fini;
    expect(libre.e.preventDefault).not.toHaveBeenCalled();
    ouvrir(1, "app");
    const refusee = demander();
    await attendre();
    expect(ouverte()).toBe(true);
    const seconde = demander();
    await seconde.fini;
    expect(seconde.e.preventDefault).toHaveBeenCalled();
    $id("confirm-cancel").click();
    await refusee.fini;
    expect(refusee.e.preventDefault).toHaveBeenCalled();
    const acceptee = demander();
    await attendre();
    $id("confirm-ok").click();
    await acceptee.fini;
    expect(acceptee.e.preventDefault).not.toHaveBeenCalled();
  });

  it("des lignes insérées sans exécuter se confirment si le serveur les exécuterait", async () => {
    ouvrir(2, "nas");
    await envoyer("a\nb", [2], false);
    expect(ouverte()).toBe(true);
    expect(envois()).toHaveLength(0);
    $id("confirm-ok").click();
    await attendre();
    expect(envois()).toEqual([["snippet_send", { sessionIds: [2], command: "a\nb", run: false, collageEntreCrochets: false }]]);
    // Un shell à collage encadré les reçoit sans rien exécuter ni demander.
    (etat.state.sessions.get(2)!.term as unknown as { modes: object }).modes = { bracketedPasteMode: true };
    await envoyer("a\nb", [2], false);
    expect(ouverte()).toBe(false);
    expect(envois()).toEqual([["snippet_send", { sessionIds: [2], command: "a\nb", run: false, collageEntreCrochets: true }]]);
  });

  /** Ouvre la fenêtre d'envoi de `commande`, coche `ids` et l'envoie. */
  async function envoyer(commande: string, ids: number[], executer = true) {
    LISTES.snippet_list = [{ id: "s1", name: "Relancer", command: commande, run: executer, category: "" }];
    LISTES.open_sessions = [...etat.state.sessions.values()].map((s) => ({ id: s.id, label: s.alias }));
    invoke.mockClear();
    $id("snippets-btn").click();
    await attendre();
    $id("snippet-list").querySelector<HTMLElement>('[data-act="send"]')!.click();
    await attendre();
    for (const c of $id("send-targets").querySelectorAll<HTMLInputElement>("input")) c.checked = ids.includes(Number(c.dataset.sid));
    $id("send-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await attendre();
  }

  it("la seule session vivante se nomme, et ne se coche que si on la regarde", async () => {
    LISTES.snippet_list = [{ id: "s1", name: "Relancer", command: "uptime", run: true, category: "" }];
    LISTES.open_sessions = [{ id: 1, label: "app" }];
    ouvrir(1, "app");
    const fenetreEnvoi = async (actif: number) => {
      etat.state.active = actif;
      $id("snippets-btn").click();
      await attendre();
      $id("snippet-list").querySelector<HTMLElement>('[data-act="send"]')!.click();
      await attendre();
      return $id("send-targets").querySelector<HTMLInputElement>("input")!;
    };
    invoke.mockClear();
    const coche = await fenetreEnvoi(99);
    expect($id("send-targets-wrap").hidden).toBe(false);
    expect($id("send-targets").textContent).toContain("app");
    expect($id("send-targets").querySelectorAll(".protege")).toHaveLength(1);
    expect(coche.checked).toBe(false);
    $id("send-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await attendre();
    expect(envois()).toEqual([]);
    expect($id("send-error").hidden).toBe(false);
    expect((await fenetreEnvoi(1)).checked).toBe(true);
  });

  it("un envoi à plusieurs serveurs dont un protégé attend l'accord", async () => {
    ouvrir(1, "app");
    ouvrir(2, "nas");
    await envoyer("systemctl restart web", [1, 2]);
    expect($id("send-targets").querySelectorAll(".protege")).toHaveLength(1);
    expect(ouverte()).toBe(true);
    expect($id("confirm-title").textContent).toBe("Envoyer cette commande à 2 sessions ?");
    expect($id("confirm-message").textContent).toBe("Serveur protégé parmi elles : app.");
    expect($id("confirm-apercu").textContent).toBe("systemctl restart web");
    $id("confirm-cancel").click();
    await attendre();
    expect(envois()).toEqual([]);
    // Refusé, l'envoi reste possible : la fenêtre n'est pas bloquée.
    $id("send-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await attendre();
    $id("confirm-ok").click();
    await attendre();
    expect(envois()).toEqual([["snippet_send", { sessionIds: [1, 2], command: "systemctl restart web", run: true, collageEntreCrochets: false }]]);
  });

  it("plusieurs lignes vers un seul serveur protégé se confirment aussi", async () => {
    ouvrir(1, "app");
    await envoyer("cd /srv\nmake", [1], false);
    expect($id("confirm-title").textContent).toBe("Envoyer cette commande à app, serveur protégé ?");
    $id("confirm-ok").click();
    await attendre();
    expect(envois()).toHaveLength(1);
  });

  it.each([
    ["une ligne vers un serveur protégé", "uptime", [1], true],
    ["plusieurs serveurs sans protection", "uptime", [2, 3], true],
    ["plusieurs serveurs, sans exécuter", "uptime", [1, 2], false],
  ] as const)("ne demande rien pour %s", async (_quoi, commande, ids, executer) => {
    ouvrir(1, "app");
    ouvrir(2, "nas");
    ouvrir(3, "seul");
    await envoyer(commande, [...ids], executer);
    expect(ouverte()).toBe(false);
    expect(envois()).toHaveLength(1);
  });
});
