// @vitest-environment jsdom
// Une action porte sur ce qu'on voit : l'hôte choisi, la session du geste, la
// fiche d'aujourd'hui.
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";
import type { Host } from "./filters";

const invoke = vi.hoisted(() => vi.fn());
const depot = vi.hoisted(() => ({ ecouteurs: [] as ((e: { payload: { type: string; paths: string[]; position?: { x: number; y: number } } }) => void)[] }));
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
  getCurrentWebview: () => ({
    onDragDropEvent: (f: (typeof depot.ecouteurs)[number]) => { depot.ecouteurs.push(f); return Promise.resolve(() => {}); },
  }),
}));

const $id = (id: string) => document.getElementById(id)!;
const attendre = async () => { for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0)); };
const appels = (cmd: string) => invoke.mock.calls.filter(([c]) => c === cmd).map(([, a]) => a as Record<string, unknown>);
const hote = (alias: string, folder: string, tags: string[] = []): Host =>
  ({ alias, hostname: `${alias}.example.org`, user: "ada", port: 22, identity_file: null, proxy_jump: null, tags, folder });

let reponses: Record<string, unknown> = {};
let state: typeof import("./etat").state;
let main: typeof import("./main");
let ecran: typeof import("./ecran-hotes");
let protection: typeof import("./protection");
let selection: typeof import("./selection");

beforeAll(async () => {
  window.matchMedia = (() => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {}, addListener: () => {}, removeListener: () => {} })) as unknown as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]), ready: Promise.resolve(), add: () => {} } });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
  invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
  main = await import("./main");
  (await import("./i18n")).setLangue("fr");
  ({ state } = await import("./etat"));
  ecran = await import("./ecran-hotes");
  protection = await import("./protection");
  selection = await import("./selection");
});

beforeEach(async () => {
  for (const m of document.querySelectorAll(".modal-backdrop.open, .ctx-menu.open")) m.classList.remove("open");
  for (const d of ["Production", "Production-test", "Agence", "Labo", "Essai"]) protection.oublierProtection(d);
  selection.viderSelection();
  state.sessions.clear();
  state.active = null;
  state.tagFilter = null;
  reponses = {
    list_hosts: [hote("web-1", "Production"), hote("web-2", "Production"), hote("web-3", "Production-test"), hote("zed", "Labo")],
    rdp_hosts: [{ id: "r1", name: "bureau", host: "10.0.0.9", port: 3389, user: "ada", width: 0, height: 0, folder: "Production" }],
    folders_list: ["Labo", "Production", "Production-test"],
    journal_reglages: { hotes_non_enregistres: [] },
  };
  $id("hotes-btn").click();
  await main.loadHosts();
  invoke.mockClear();
});

const ligne = (cle: string) => document.querySelector<HTMLElement>(`#hotes-corps tr[data-cle="${cle}"]`)!;
const touche = (el: Element, key: string, o: KeyboardEventInit = {}) =>
  el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...o }));

/** Un onglet SSH réduit à ce que SFTP et les menus lisent. */
function onglet(id: number, alias: string) {
  const term = { element: document.createElement("div"), focus: vi.fn(), paste: vi.fn() };
  state.sessions.set(id, { id, alias, term, tab: document.createElement("div"), fit: { fit: vi.fn() }, etat: "live", closed: false, sftpPath: `/srv/${alias}` } as never);
}

/** Le menu d'un dossier, et la réponse donnée à la boîte de saisie. */
async function renommer(dossier: string, nom: string) {
  (await import("./dossiers")).openFolderMenu(dossier, new MouseEvent("contextmenu"));
  $id("folder-context").querySelector<HTMLElement>('[data-act="rename"]')!.click();
  await attendre();
  ($id("ask-input") as HTMLInputElement).value = nom;
  $id("ask-form").dispatchEvent(new Event("submit", { cancelable: true }));
  await attendre();
}

describe("le tableau des hôtes", () => {
  it("les touches du bas visent la sélection, même après un tri", async () => {
    for (const c of ["ssh:web-1", "ssh:web-3"]) ligne(c).dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }));
    $id("hotes-th-nom").querySelector("button")!.focus();
    $id("hotes-th-nom").querySelector("button")!.click();
    ecran.agirSurCourante("F8");
    await attendre();
    expect($id("confirm-modal").textContent).toMatch(/web-1[\s\S]*web-3/);
    $id("confirm-cancel").click();
  });

  it.each(["F8", "Delete"])("%s au clavier vise la sélection, comme le bouton du bas", async (t) => {
    ligne("ssh:web-1").dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }));
    ligne("ssh:web-2").focus();
    touche(ligne("ssh:web-2"), t);
    await attendre();
    expect($id("confirm-modal").textContent).toContain("web-1");
    expect($id("confirm-modal").textContent).not.toContain("web-2");
    $id("confirm-cancel").click();
  });

  it("la ligne visée le reste après un tri", async () => {
    ligne("ssh:zed").focus();
    $id("hotes-th-nom").querySelector("button")!.focus();
    $id("hotes-th-nom").querySelector("button")!.click();
    selection.viderSelection();
    ecran.agirSurCourante("F8");
    await attendre();
    expect($id("confirm-modal").textContent).toContain("zed");
    $id("confirm-cancel").click();
  });

  it("Maj+F10 donne le clavier au menu, Échap le rend à la ligne", () => {
    ligne("ssh:web-2").focus();
    touche(ligne("ssh:web-2"), "F10", { shiftKey: true });
    expect($id("host-context").classList.contains("open")).toBe(true);
    expect($id("host-context").contains(document.activeElement)).toBe(true);
    touche(document.activeElement!, "Escape");
    expect(document.activeElement).toBe(ligne("ssh:web-2"));
  });

  it("Maj+F10 vaut aussi sur un hôte épinglé", async () => {
    (await import("./epingles")).basculerEpingle("ssh:web-2");
    const epingle = $id("epingles").querySelector<HTMLElement>("[data-epingle]")!;
    epingle.focus();
    touche(epingle, "F10", { shiftKey: true });
    expect($id("host-context").contains(document.activeElement)).toBe(true);
    touche(document.activeElement!, "Escape");
    expect(document.activeElement).toBe(epingle);
    (await import("./epingles")).basculerEpingle("ssh:web-2");
  });

  it("un hôte supprimé laisse le clavier à la ligne voisine", async () => {
    const avant = [...document.querySelectorAll<HTMLElement>("#hotes-corps tr")].map((r) => r.dataset.cle);
    const rang = avant.indexOf("ssh:web-2");
    ligne("ssh:web-2").focus();
    reponses.list_hosts = (reponses.list_hosts as Host[]).filter((h) => h.alias !== "web-2");
    await main.loadHosts();
    expect((document.activeElement as HTMLElement).dataset.cle).toBe(avant[rang + 1]);
  });

  it("suit le dossier affiché quand on le renomme", async () => {
    ecran.rendreEcranHotes("Labo");
    reponses.list_hosts = [hote("zed", "Essai")];
    reponses.folders_list = ["Essai"];
    await renommer("Labo", "Essai");
    expect($id("hotes-titre").textContent).toBe("Essai");
  });

  it("la langue changée par la palette garde le titre du dossier", async () => {
    ecran.rendreEcranHotes("Labo");
    $id("palette-btn")?.click();
    if (!document.querySelector("#palette.open")) touche(document.body, "k", { ctrlKey: true });
    await attendre();
    const entree = [...document.querySelectorAll<HTMLElement>("#palette [role=option]")].find((e) => e.textContent?.includes("English"));
    expect(entree).toBeDefined();
    entree!.click();
    expect($id("hotes-titre").textContent).toBe("Labo");
    expect($id("hotes-compte").textContent).toBe("1 host");
    (await import("./i18n")).setLangue("fr");
  });

  it("une étiquette disparue ne vide plus la colonne de gauche", async () => {
    reponses.list_hosts = [hote("web-1", "", ["neuf"])];
    await main.loadHosts();
    state.tagFilter = "neuf";
    reponses.list_hosts = [hote("web-1", "")];
    await main.loadHosts();
    expect(state.tagFilter).toBeNull();
    expect($id("host-list").textContent).toContain("web-1");
  });
});

describe("renommer un dossier", () => {
  it("refuse un nom déjà pris, et la production reste protégée", async () => {
    protection.basculerProtection("Production-test");
    expect(protection.dossierProtege("Production-test")).toBe(false);
    await renommer("Production-test", "Production");
    expect(appels("folder_rename")).toEqual([]);
    expect(protection.dossierProtege("Production")).toBe(true);
  });

  it("range la protection sous le nom que garde le natif", async () => {
    protection.basculerProtection("Labo");
    await renommer("Labo", " Agence / ");
    expect(appels("folder_rename")).toEqual([{ from: "Labo", to: "Agence" }]);
    expect(protection.dossierProtege("Agence")).toBe(true);
  });
});

describe("envoyer des fichiers", () => {
  it("vont à la session d'où part le geste, pas à celle affichée ensuite", async () => {
    onglet(1, "web-1");
    onglet(2, "zed");
    state.active = 1;
    $id("terminal-empty").style.display = "none";
    let choisir: (v: string[]) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "choisir_fichiers_locaux"
      ? new Promise((r) => { choisir = r; }) : Promise.resolve(reponses[cmd] ?? []));
    $id("sftp-up-btn").click();
    state.active = 2;
    choisir(["/tmp/a.txt"]);
    await attendre();
    expect(appels("sftp_upload").map((a) => [a.id, a.remoteDir])).toEqual([[1, "/srv/web-1"]]);
    invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
  });

  it("un envoi fini relit le dossier sans toucher au chemin qu'on tape", async () => {
    onglet(1, "web-1");
    state.active = 1;
    $id("terminal-empty").style.display = "none";
    reponses.choisir_fichiers_locaux = ["/tmp/a.txt"];
    const aucun = { n: 0, premiers: [] };
    reponses.sftp_upload = { chemin: "/srv/web-1/a.txt", octets: null, transcrits: aucun, ecartes: aucun, differents: aucun, liens: aucun, refuses: aucun, non_utf8: aucun, restes: aucun };
    reponses.sftp_list = [{ name: "a.txt", is_dir: false, size: 1, modified: 0, mode: 0o644 }];
    const chemin = $id("sftp-path") as HTMLInputElement;
    chemin.value = "/var/l";
    chemin.focus();
    $id("sftp-up-btn").click();
    await vi.waitFor(() => expect($id("sftp-list").textContent).toContain("a.txt"));
    expect(chemin.value).toBe("/var/l");
    // La ligne visée le reste aussi.
    const ligneFichier = () => $id("sftp-list").querySelector<HTMLElement>('[aria-label="a.txt"]')!;
    const avant = ligneFichier();
    avant.focus();
    $id("sftp-up-btn").click();
    await vi.waitFor(() => expect(ligneFichier()).not.toBe(avant));
    expect(document.activeElement).toBe(ligneFichier());
  });

  describe("déposés en vue partagée sur un terminal qui n'est pas l'actif", () => {
    /** web-1 à gauche, actif, dans /srv/web-1 ; zed à droite, panneau jamais ouvert. */
    async function partager(ouvert: boolean) {
      const vue = await import("./vue-partagee");
      const { sftp } = await import("./sftp");
      onglet(1, "web-1");
      onglet(2, "zed");
      for (const s of state.sessions.values()) {
        const boite = document.createElement("div");
        boite.append((s.term as unknown as { element: HTMLElement }).element);
        $id("terminal").append(boite);
        s.tab.className = "tab";
        $id("tabs").append(s.tab); // l'ordre des onglets se lit là
      }
      state.sessions.get(2)!.sftpPath = "";
      state.active = 1;
      $id("terminal-empty").style.display = "none";
      sftp.open = ouvert;
      vue.basculerPartage();
      expect([1, 2].every((id) => vue.estAffiche({ kind: "ssh", id }))).toBe(true);
      const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
        const [x, l] = this.classList.contains("gauche") ? [0, 800] : this.classList.contains("droit") ? [800, 800] : [0, 0];
        return { left: x, right: x + l, top: 0, bottom: 900, width: l, height: 900 } as DOMRect;
      });
      return () => { for (const s of state.sessions.values()) s.tab.remove(); rect.mockRestore(); if (vue.vuePartagee()) vue.basculerPartage(); sftp.open = false; };
    }
    const lacher = (x: number, chemin = "/tmp/a.txt") => { for (const f of depot.ecouteurs) f({ payload: { type: "drop", paths: [chemin], position: { x, y: 400 } } }); };
    const envois = () => appels("sftp_upload").map((a) => [a.id, a.remoteDir]);

    it.each([["fermé", false], ["ouvert", true]])("vont dans son dossier de départ, serveur lent et panneau %s", async (_nom, ouvert) => {
      const defaire = await partager(ouvert);
      const attentes: ((v: string) => void)[] = [];
      invoke.mockImplementation((cmd: string, a?: { id: number }) => cmd === "sftp_realpath" && a?.id === 2
        ? new Promise((r) => { attentes.push(r); }) : Promise.resolve(reponses[cmd] ?? []));
      try {
        lacher(1200);
        await attendre();
        expect(state.active).toBe(2);
        // Dossier pas encore connu : rien ne part, surtout pas dans celui de web-1.
        expect(envois()).toEqual([]);
        // On revient sur web-1 avant que le serveur ne réponde.
        main.focusSession(1);
        for (const r of attentes) r("/home/zed");
        await attendre();
        expect(envois()).toEqual([[2, "/home/zed"]]);
      } finally {
        defaire();
        invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
      }
    });

    it("vont dans le dossier où il en était, et reviennent à « . » si le serveur ne le dit pas", async () => {
      const defaire = await partager(false);
      invoke.mockImplementation((cmd: string) => cmd === "sftp_realpath" ? Promise.reject(new Error("refusé")) : Promise.resolve(reponses[cmd] ?? []));
      try {
        lacher(1200);
        await attendre();
        expect(envois()).toEqual([[2, "."]]);
        state.sessions.get(2)!.sftpPath = "/var/zed";
        main.focusSession(1);
        lacher(1200);
        await attendre();
        expect(envois()).toEqual([[2, "."], [2, "/var/zed"]]);
      } finally {
        defaire();
        invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
      }
    });

    it("la liste d'un autre serveur ne reste pas sous la main pendant l'attente", async () => {
      const sftp = await import("./sftp");
      onglet(1, "web-1");
      onglet(2, "zed");
      state.active = 2;
      $id("sftp-list").innerHTML = `<div class="sftp-entry" data-i="0">secret-de-web-1</div>`;
      ($id("sftp-path") as HTMLInputElement).value = "/srv/web-1";
      invoke.mockImplementation((cmd: string) => cmd === "sftp_realpath" ? new Promise(() => {}) : Promise.resolve(reponses[cmd] ?? []));
      void sftp.sftpOpenAt(state.sessions.get(2)!, ".");
      expect($id("sftp-list").querySelector(".sftp-entry")).toBeNull();
      expect(($id("sftp-path") as HTMLInputElement).value).toBe("");
      invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
    });

    it("un dossier déjà là demande à fusionner, même panneau jamais ouvert", async () => {
      const defaire = await partager(false);
      // Un serveur qui refuse de lister « . », comme il en existe.
      invoke.mockImplementation((cmd: string, a?: { path?: string }) => cmd === "sftp_list" && a?.path === "."
        ? Promise.reject(new Error("refusé")) : Promise.resolve(reponses[cmd] ?? []));
      reponses.sftp_realpath = "/home/zed";
      reponses.dossiers_designes = ["/tmp/site"];
      reponses.sftp_list = [{ name: "site", is_dir: true, size: 0, modified: 0, mode: 0o40755 }];
      try {
        lacher(1200, "/tmp/site");
        await attendre();
        expect($id("confirm-modal").classList.contains("open")).toBe(true);
        expect(envois()).toEqual([]);
        $id("confirm-cancel").click();
        await attendre();
        expect(envois()).toEqual([]);
      } finally {
        defaire();
        invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
      }
    });
  });

  it("un dossier d'arrivée illisible pose la question de la fusion, un absent non", async () => {
    onglet(1, "web-1");
    state.active = 1;
    $id("terminal-empty").style.display = "none";
    const envois = () => appels("sftp_upload").length;
    reponses.dossiers_designes = ["/tmp/site"];
    reponses.choisir_fichiers_locaux = ["/tmp/site"];
    let refus = "Lecture répertoire distant /srv/web-1: Permission denied: refusé";
    // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
    invoke.mockImplementation((cmd: string) => cmd === "sftp_list" ? Promise.reject(refus) : Promise.resolve(reponses[cmd] ?? []));
    try {
      $id("sftp-up-btn").click();
      await attendre();
      expect($id("confirm-modal").classList.contains("open")).toBe(true);
      expect($id("confirm-modal").textContent).toContain("site");
      $id("confirm-cancel").click();
      await attendre();
      expect(envois()).toBe(0);
      refus = "Lecture répertoire distant /srv/web-1: No such file: absent";
      $id("sftp-up-btn").click();
      await attendre();
      expect($id("confirm-modal").classList.contains("open")).toBe(false);
      expect(envois()).toBe(1);
    } finally {
      delete reponses.dossiers_designes;
      invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
    }
  });

  it("déposés sur l'écran des hôtes ou une boîte, ne partent nulle part", async () => {
    onglet(1, "web-1");
    state.active = 1;
    const deposer = async () => {
      for (const f of depot.ecouteurs) f({ payload: { type: "drop", paths: ["/tmp/a.txt"] } });
      await attendre();
    };
    $id("terminal-empty").style.display = "flex";
    await deposer();
    $id("terminal-empty").style.display = "none";
    $id("import-modal").classList.add("open");
    await deposer();
    expect(appels("sftp_upload")).toEqual([]);
    $id("import-modal").classList.remove("open");
    await deposer();
    expect(appels("sftp_upload")).toHaveLength(1);
  });
});

it("« Se reconnecter » suit la fiche corrigée depuis", async () => {
  const essai = vi.fn((cmd: string) => cmd === "pty_open"
    ? Promise.reject(new Error("[AVASH_PASSWORD_REQUIRED] mot de passe")) : Promise.resolve(reponses[cmd] ?? []));
  invoke.mockImplementation(essai);
  void main.openSession(state.hosts.find((h) => h.alias === "zed")!);
  await vi.waitFor(() => expect($id("pass-modal").classList.contains("open")).toBe(true));
  expect($id("pass-target").textContent).toContain("zed.example.org");
  $id("pass-cancel").click();
  await attendre();
  reponses.list_hosts = [{ ...hote("zed", "Labo"), hostname: "neuf.example.org" }];
  await main.loadHosts();
  void state.sessions.get([...state.sessions.keys()].at(-1)!)!.reconnect!();
  await vi.waitFor(() => expect($id("pass-modal").classList.contains("open")).toBe(true));
  expect($id("pass-target").textContent).toContain("neuf.example.org");
  $id("pass-cancel").click();
  await attendre();
  invoke.mockImplementation((cmd: string) => Promise.resolve(reponses[cmd] ?? []));
});

describe("la fiche d'un bureau", () => {
  it("en créer un n'oublie le mot de passe de personne", async () => {
    $id("e-alias").closest("form")!.dataset.folder = "";
    ($id("e-alias") as HTMLInputElement).value = "neuf";
    ($id("e-addr") as HTMLInputElement).value = "10.0.0.5";
    ($id("e-user") as HTMLInputElement).value = "admin";
    ($id("e-type") as HTMLSelectElement).value = "rdp";
    $id("e-type").dispatchEvent(new Event("change"));
    ($id("re-addr") as HTMLInputElement).value = "10.0.0.6";
    ($id("re-password") as HTMLInputElement).value = "x";
    $id("rdp-edit-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await attendre();
    expect(appels("rdp_password_save")).toHaveLength(1);
    expect(appels("rdp_password_forget")).toEqual([]);
  });

  it("supprimée, elle ne retire pas son cadre au bureau ouvert", async () => {
    const { rdpSessions } = await import("./rdp");
    const canvas = document.createElement("canvas");
    $id("terminal").appendChild(document.createElement("div")).append(canvas);
    rdpSessions.set(9, { canvas, tab: document.createElement("div"), ws: null, etat: "live", hostId: "r1", dossier: "Production" });
    state.active = 9;
    state.rdpHosts = [];
    (await import("./titre")).setTitlebar();
    expect($id("terminal").classList.contains("protege")).toBe(true);
    rdpSessions.delete(9);
  });
});

it("la production se reconnaît partout de la même façon", async () => {
  const { teinteDossier } = await import("./teinte-dossier");
  expect(teinteDossier("Produits")).not.toBe("teinte-1");
  expect(teinteDossier("Productif")).not.toBe("teinte-1");
  expect(teinteDossier("prod-eu/web")).toBe("teinte-1");
  expect(teinteDossier("Production")).toBe("teinte-1");
  expect(teinteDossier("preprod")).toBe("teinte-2");
});
