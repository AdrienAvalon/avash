// @vitest-environment jsdom
// L'interface entière, modules réels, sur un xterm factice : qui a le clavier
// quand une fenêtre s'ouvre, se ferme ou échoue, et ce que les gestes de l'écran
// des hôtes ouvrent vraiment.
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";
import type { RdpHostT } from "./etat";
import type { Host } from "./filters";

// Node déclare un `localStorage` inerte que jsdom ne remplace pas.
const memoire = vi.hoisted(() => {
  const m = new Map<string, string>();
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => m.set(k, v), removeItem: (k: string) => m.delete(k) },
  });
  return m;
});
const invoke = vi.hoisted(() => vi.fn());
const ecouteurs = vi.hoisted(() => new Map<string, (ev: { payload: unknown }) => void>());
const xt = vi.hoisted(() => {
  class Terminal {
    options = {};
    cols = 80;
    rows = 24;
    element: HTMLElement | null = null;
    parser = { registerOscHandler: () => ({ dispose() {} }) };
    buffer = { active: { type: "normal", cursorX: 0, cursorY: 0, baseY: 0, getLine: () => undefined } };
    open(el: HTMLElement) {
      this.element = document.createElement("div");
      this.element.className = "xterm";
      this.element.innerHTML = "<textarea></textarea>";
      el.appendChild(this.element);
    }
    focus() { this.element?.querySelector("textarea")?.focus(); }
    dispose() { this.element?.remove(); this.element = null; }
    loadAddon() {}
    attachCustomKeyEventHandler() {}
    onData() { return { dispose() {} }; }
    onResize() { return { dispose() {} }; }
    onWriteParsed() { return { dispose() {} }; }
    registerMarker() { return { line: 0, isDisposed: false, dispose() {} }; }
    write() {}
    hasSelection() { return false; }
    getSelection() { return ""; }
  }
  class Addon { fit() {} onContextLoss() {} dispose() {} }
  return { Terminal, Addon };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (nom: string, f: (ev: { payload: unknown }) => void) => { ecouteurs.set(nom, f); return Promise.resolve(() => {}); },
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false), minimize: vi.fn(), toggleMaximize: () => Promise.resolve(), close: vi.fn(),
    onResized: () => Promise.resolve(() => {}), onCloseRequested: () => Promise.resolve(() => {}),
    onFocusChanged: () => Promise.resolve(() => {}), startResizeDragging: vi.fn(), setFullscreen: () => Promise.resolve(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }) }));
vi.mock("./xterm-charge", () => ({
  chargerXterm: () => Promise.resolve({
    Terminal: xt.Terminal, FitAddon: xt.Addon, WebglAddon: xt.Addon, SearchAddon: xt.Addon, SerializeAddon: xt.Addon, WebLinksAddon: xt.Addon,
  }),
}));

const hote = (alias: string, h: Partial<Host> = {}): Host =>
  ({ alias, hostname: `${alias}.lan`, user: "ops", port: 22, identity_file: null, proxy_jump: null, tags: [], folder: "", ...h });
const HOTES = [hote("web-10", { hostname: "10.0.0.10" }), hote("web-1", { hostname: "10.0.0.1", tags: ["prod", "web"] }), hote("bastion", { tags: ["prod"] })];
const BUREAU: RdpHostT = { id: "b1", name: "compta", host: "10.0.9.1", port: 3389, user: "adm", width: 0, height: 0, folder: "", protocole: "rdp" };

let reponses: Record<string, (args: Record<string, unknown>) => unknown>;
let main: typeof import("./main");
let etat: typeof import("./etat");
let rdp: typeof import("./rdp");
let i18n: typeof import("./i18n");
let usages: typeof import("./usages");
let rendre: () => void;

const $id = (id: string) => document.getElementById(id)!;
const champ = (id: string) => $id(id) as HTMLInputElement;
/** Le refus d'une commande, tel que Tauri le rend : la chaîne du `Err` Rust. */
const refus = (message: string) => (): never => {
  // eslint-disable-next-line @typescript-eslint/only-throw-error -- forme réelle d'un refus de commande Tauri
  throw message;
};
const pause = (ms = 0) => new Promise((r) => setTimeout(r, ms));
const appels = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd).map((c) => c[1] as Record<string, unknown>);
const ligne = (cle: string) => document.querySelector<HTMLElement>(`#hotes-corps [data-cle="${cle}"]`)!;
const ouverte = (id: string) => $id(id).classList.contains("open");
const touche = (el: EventTarget, key: string, init: KeyboardEventInit = {}) => {
  const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(e);
  return e;
};
const choisir = (id: string, valeur: string) => {
  champ(id).value = valeur;
  $id(id).dispatchEvent(new Event("change", { bubbles: true }));
};
const chercher = async (texte: string) => {
  champ("hotes-q").value = texte;
  $id("hotes-q").dispatchEvent(new Event("input"));
  await pause(60);
};
const marquees = () => [...document.querySelectorAll<HTMLElement>('#hotes-corps [aria-current="true"]')].map((r) => r.dataset.cle);
const ouvrir = async (alias: string) => {
  await main.openSession(etat.state.hosts.find((h) => h.alias === alias)!);
  await pause();
  return [...etat.state.sessions.values()].at(-1)!;
};
const terminalDe = (s: { term: unknown }) => (s.term as InstanceType<typeof xt.Terminal>).element!.querySelector("textarea");

beforeAll(async () => {
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]), ready: Promise.resolve() } });
  window.requestIdleCallback = ((f: () => void) => setTimeout(f, 0)) as typeof window.requestIdleCallback;
  Element.prototype.scrollIntoView = vi.fn();
  Object.assign(globalThis, { ResizeObserver: class { observe() {} disconnect() {} } });
  HTMLCanvasElement.prototype.getContext = (() => ({ getImageData: () => ({ data: [] }) })) as never;
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
  memoire.set("avash.epingles", JSON.stringify(["ssh:bastion"]));
  reponses = { list_hosts: () => [], rdp_hosts: () => [], folders_list: () => [], onglets_memorises: () => [], tunnel_defs: () => [], tunnel_status: () => [] };
  invoke.mockImplementation((cmd: string, args: Record<string, unknown>) => {
    try {
      return Promise.resolve(reponses[cmd]?.(args));
    } catch (e) {
      return Promise.reject(e as Error);
    }
  });
  main = await import("./main");
  etat = await import("./etat");
  rdp = await import("./rdp");
  i18n = await import("./i18n");
  usages = await import("./usages");
  rendre = (await import("./ecran-hotes")).rendreEcranHotes;
});

beforeEach(async () => {
  reponses = {
    list_hosts: () => HOTES, rdp_hosts: () => [BUREAU], folders_list: () => [], onglets_memorises: () => [],
    tunnel_defs: () => [], tunnel_status: () => [], snippet_list: () => [], open_sessions: () => [], keys_list: () => [],
    serie_ports: () => [], local_shells: () => [], enregistrements_lister: () => [], import_scan: () => ({ candidats: [], bureaux: [], ignorees: 0, consultes: [] }),
    rdp_password_known: () => true, sftp_realpath: () => "/home/ops", sftp_list: () => [],
    session_securite: () => ({ cle_hote: "connue", algorithme_cle_hote: "", empreinte_cle_hote: "", echange_de_cles: "", chiffrement: "", integrite: null, authentification: "cle" }),
  };
  i18n.setLangue("fr");
  usages.usages.clear();
  $id("toasts").replaceChildren();
  etat.state.tagFilter = null;
  await main.loadHosts();
  $id("hotes-btn").click();
  await chercher("");
  invoke.mockClear();
});

afterEach(async () => {
  // Une question laissée sans réponse ferait attendre celle du test suivant.
  if (ouverte("confirm-modal")) $id("confirm-cancel").click();
  for (const m of document.querySelectorAll(".modal-backdrop.open, .palette-backdrop.open, .ctx-menu.open")) m.classList.remove("open");
  for (const id of [...etat.state.sessions.keys()]) main.closeSession(id);
  for (const id of [...rdp.rdpSessions.keys()]) rdp.closeRdp(id);
  await pause(40);
});

describe("ce qu'on ouvre depuis l'écran des hôtes", () => {
  it.each(["web-1", "10.0.0.1", "ops@10.0.0.1"])("« %s » écrit en entier ouvre web-1, pas web-10 qui vient de servir", async (texte) => {
    usages.noterUsage("ssh:web-10");
    await chercher(texte);
    expect(marquees()).toEqual(["ssh:web-1"]);
    expect($id("hotes-marquee").textContent).toBe("Entrée ouvre web-1.");
    touche($id("hotes-q"), "Enter");
    await vi.waitFor(() => expect(appels("pty_open").map((a) => a.alias)).toEqual(["web-1"]));
  });

  it("une frappe pas encore appliquée compte pour Entrée comme pour F8", async () => {
    champ("hotes-q").value = "bast";
    touche($id("hotes-q"), "F8");
    await vi.waitFor(() => expect($id("confirm-title").textContent).toContain("bastion"));
  });

  it("sur une autre colonne, l'ordre choisi reste et la meilleure ligne se marque", async () => {
    $id("hotes-th-nom").querySelector("button")!.click();
    $id("hotes-th-nom").querySelector("button")!.click();
    await chercher("web-1");
    expect([...document.querySelectorAll("#hotes-corps th")].map((n) => n.textContent)).toEqual(["web-10", "web-1"]);
    expect(marquees()).toEqual(["ssh:web-1"]);
    touche($id("hotes-q"), "Enter");
    await vi.waitFor(() => expect(appels("pty_open").map((a) => a.alias)).toEqual(["web-1"]));
    $id("hotes-th-vu").querySelector("button")!.click();
  });

  it("la palette met aussi l'hôte exact devant, même devant une commande", async () => {
    usages.noterUsage("ssh:web-10");
    const noms = () => [...document.querySelectorAll("#palette-results .name")].map((n) => n.textContent);
    const taper = (v: string) => { champ("palette-input").value = v; $id("palette-input").dispatchEvent(new Event("input")); };
    $id("palette-btn").click();
    taper("web-1");
    expect(noms()).toEqual(["web-1", "web-10"]);
    taper("web");
    expect(noms()).toEqual(["web-10", "web-1"]);
    etat.state.hosts = [...HOTES, hote("journal")];
    taper("journal");
    expect(noms()[0]).toBe("journal");
    expect(noms().length).toBeGreaterThan(1);
    touche($id("palette-input"), "Enter");
    await vi.waitFor(() => expect(appels("pty_open").map((a) => a.alias)).toEqual(["journal"]));
  });

  it("une autre recherche quitte la ligne cliquée : F8 et la barre du bas visent la première", async () => {
    ligne("ssh:web-10").click();
    expect(marquees()).toEqual(["ssh:web-10"]);
    await chercher("bastion");
    await chercher("web-1");
    touche($id("hotes-q"), "F8");
    await vi.waitFor(() => expect($id("confirm-title").textContent).toContain("web-1 »"));
    $id("confirm-cancel").click();
    $id("touches").querySelector("button")!.click();
    await vi.waitFor(() => expect(appels("pty_open").map((a) => a.alias)).toEqual(["web-1"]));
  });

  it("« ··· » ouvre le menu de l'hôte, et il reste ouvert", () => {
    ligne("ssh:web-1").querySelector(".plus")!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    expect(ouverte("host-context")).toBe(true);
    expect($id("host-context").dataset.alias).toBe("web-1");
    ligne("rdp:b1").querySelector(".plus")!.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    expect([ouverte("host-context"), ouverte("rdp-context")]).toEqual([false, true]);
    document.body.click();
    expect(ouverte("rdp-context")).toBe(false);
  });

  it("un double-clic sur une épingle n'ouvre qu'une session", async () => {
    const epingle = document.querySelector("#epingles button")!;
    for (const detail of [1, 2]) epingle.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
    await pause(20);
    expect(appels("pty_open")).toHaveLength(1);
  });

  it("deux Entrée sur un bureau pendant que le trousseau répond n'en ouvrent qu'un", async () => {
    let repondre: (v: boolean) => void = () => {};
    reponses.rdp_password_known = () => new Promise((r) => { repondre = r; });
    touche(ligne("rdp:b1"), "Enter");
    touche(ligne("rdp:b1"), "Enter");
    expect(appels("rdp_password_known")).toHaveLength(1);
    repondre(true);
    reponses.rdp_password_known = () => true;
    await vi.waitFor(() => expect(rdp.rdpSessions.size).toBe(1));
    // Son onglet existe : en vouloir un second reste possible.
    touche(ligne("rdp:b1"), "Enter");
    await vi.waitFor(() => expect(rdp.rdpSessions.size).toBe(2));
  });

  it("un bureau fermé en pleine connexion se redemande aussitôt", async () => {
    reponses.rdp_open = () => new Promise(() => {});
    touche(ligne("rdp:b1"), "Enter");
    await vi.waitFor(() => expect(rdp.rdpSessions.size).toBe(1));
    rdp.closeRdp([...rdp.rdpSessions.keys()][0]);
    touche(ligne("rdp:b1"), "Enter");
    await vi.waitFor(() => expect(rdp.rdpSessions.size).toBe(1));
    expect(appels("rdp_open")).toHaveLength(2);
  });

  it("triée par nom, la flèche du bas va à la ligne marquée", async () => {
    $id("hotes-th-nom").querySelector("button")!.click();
    $id("hotes-th-nom").querySelector("button")!.click();
    await chercher("web-1");
    expect(marquees()).toEqual(["ssh:web-1"]);
    touche($id("hotes-q"), "ArrowDown");
    expect((document.activeElement as HTMLElement).dataset.cle).toBe("ssh:web-1");
    $id("hotes-th-vu").querySelector("button")!.click();
  });

  it("une sonde ne bouge pas la vue ; une autre recherche repart du haut", async () => {
    const defile = $id("hotes-defile");
    // jsdom ne met rien en page : vider le tableau y laisserait le défilement.
    const vider = vi.spyOn($id("hotes-corps"), "replaceChildren").mockImplementation(function (this: HTMLElement, ...n) {
      defile.scrollTop = 0;
      Element.prototype.replaceChildren.apply(this, n);
    });
    defile.scrollTop = 500;
    const focus = vi.spyOn(HTMLElement.prototype, "focus");
    ligne("ssh:web-1").focus();
    rendre();
    expect(defile.scrollTop).toBe(500);
    expect(focus).toHaveBeenLastCalledWith({ preventScroll: true });
    await chercher("web");
    expect(defile.scrollTop).toBe(0);
    vider.mockRestore();
    focus.mockRestore();
  });
});

describe("une fenêtre qui s'ouvre prend le clavier", () => {
  it.each([["tunnels-btn", "tunnels-modal"], ["snippets-btn", "snippets-modal"], ["keys-btn", "keys-modal"], ["import-btn", "import-modal"]])(
    "%s", async (bouton, fenetre) => {
      $id(bouton).focus();
      $id(bouton).click();
      await pause(40);
      expect(ouverte(fenetre)).toBe(true);
      const boite = $id(fenetre).querySelector('[role="dialog"]')!;
      expect(document.activeElement).toBe(boite);
      // De la boîte, Maj+Tab ne ressort pas : il va au dernier contrôle.
      // jsdom ne met rien en page : aucun élément n'y a d'offsetParent.
      const visible = vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockReturnValue(document.body);
      // WebKitGTK ne nomme pas la touche : `Unidentified`, code `Tab`.
      expect(touche(boite, "Unidentified", { shiftKey: true, code: "Tab" }).defaultPrevented).toBe(true);
      expect($id(fenetre).contains(document.activeElement)).toBe(true);
      visible.mockRestore();
      $id(fenetre).classList.remove("open");
      await pause();
      expect(document.activeElement).toBe($id(bouton));
    });

  it("le titre d'un bloc dépliable compte dans le tour : Maj+Tab n'en sort pas de la fenêtre", async () => {
    $id("tunnels-btn").click();
    await pause(40);
    const visible = vi.spyOn(HTMLElement.prototype, "offsetParent", "get").mockReturnValue(document.body);
    $id("tunnel-form-title").tabIndex = -1; // jsdom ne focalise pas un <summary>
    $id("tunnel-form-title").focus();
    expect(touche($id("tunnel-form-title"), "Tab", { shiftKey: true }).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe($id("t-close"));
    visible.mockRestore();
    $id("tunnel-form-title").removeAttribute("tabindex");
    $id("t-close").click();
  });

  it("Enregistrements aussi, et une ligne derrière n'entend plus rien", async () => {
    const { enregistrementsOpen } = await import("./enregistrements");
    ligne("ssh:web-1").focus();
    await enregistrementsOpen();
    expect($id("enregistrements-modal").contains(document.activeElement)).toBe(true);
    touche(ligne("ssh:web-1"), "Enter");
    touche(document.querySelector('#host-list [data-cle="ssh:web-1"]')!, "Enter");
    await pause(20);
    expect(appels("pty_open")).toEqual([]);
  });

  it("une question posée par-dessus rend le clavier à la fenêtre, pas à la page", async () => {
    reponses.snippet_list = () => [{ id: "s1", name: "a", command: "x", run: true }];
    $id("snippets-btn").focus();
    $id("snippets-btn").click();
    await pause(40);
    const supprimer = document.querySelector<HTMLElement>("#snippet-list [data-act=delete]")!;
    supprimer.focus();
    supprimer.click();
    await pause(40);
    $id("confirm-cancel").click();
    await pause();
    expect(document.activeElement).toBe(supprimer);
    // Supprimé pour de bon, le bouton part avec sa ligne.
    supprimer.click();
    await pause(40);
    reponses.snippet_list = () => [];
    $id("confirm-ok").click();
    await pause(20);
    expect($id("snippets-modal").contains(document.activeElement)).toBe(true);
  });
});

describe("ce qui échoue se voit", () => {
  it("chaque message d'erreur d'une fenêtre est annoncé", () => {
    const muets = [...document.querySelectorAll(".modal-error")].filter((e) => e.getAttribute("role") !== "alert").map((e) => e.id);
    expect(muets).toEqual([]);
  });

  it("l'erreur d'une fiche est amenée dans la partie visible de la boîte", async () => {
    reponses.host_save = refus("déjà déclaré");
    $id("hotes-nouveau").click();
    champ("e-alias").value = "web-1";
    champ("e-addr").value = "x";
    const vu = vi.spyOn($id("e-error"), "scrollIntoView");
    $id("edit-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await vi.waitFor(() => expect(vu).toHaveBeenCalledWith({ block: "nearest" }));
    expect($id("e-error").textContent).toBe("déjà déclaré");
  });

  it("envoyer un snippet sans session le dit en bandeau", async () => {
    reponses.snippet_list = () => [{ id: "s1", name: "a", command: "x", run: true }];
    $id("snippets-btn").click();
    await pause(20);
    document.querySelector<HTMLElement>("#snippet-list [data-act=send]")!.click();
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("Ouvrez d'abord une session"));
    expect(ouverte("send-modal")).toBe(false);
  });

  it("un snippet supprimé pendant qu'on le modifie ne renaît pas à l'enregistrement", async () => {
    reponses.snippet_list = () => [{ id: "s1", name: "a", command: "x", run: true }];
    $id("snippets-btn").click();
    await pause(20);
    document.querySelector<HTMLElement>("#snippet-list [data-act=edit]")!.click();
    expect(champ("sn-id").value).toBe("s1");
    document.querySelector<HTMLElement>("#snippet-list [data-act=delete]")!.click();
    await pause(40);
    $id("confirm-ok").click();
    await vi.waitFor(() => expect(champ("sn-id").value).toBe(""));
    expect($id("snippet-form-title").textContent).toBe("Nouveau snippet");
  });

  it("un tunnel non plus", async () => {
    reponses.tunnel_defs = () => [{ id: "t1", alias: "web-1", kind: "local", bind_port: 8080, target_host: "db", target_port: 5432, name: "Base" }];
    $id("tunnels-btn").click();
    await pause(20);
    document.querySelector<HTMLElement>("#tunnel-list [data-act=edit]")!.click();
    expect(champ("t-id").value).toBe("t1");
    document.querySelector<HTMLElement>("#tunnel-list [data-act=delete]")!.click();
    await pause(40);
    reponses.tunnel_defs = () => [];
    $id("confirm-ok").click();
    await vi.waitFor(() => expect(champ("t-id").value).toBe(""));
    await pause(20);
    expect($id("tunnels-modal").contains(document.activeElement)).toBe(true);
    $id("t-close").click();
  });

  it("une connexion directe refusée rend le clavier à la fiche", async () => {
    reponses.pty_open_manual = async () => { await pause(200); return refus("Connexion refusée")(); };
    $id("manual-btn").focus();
    $id("manual-btn").click();
    champ("m-addr").value = "srv.example";
    champ("m-user").value = "ada";
    // Le bouton pressé est grisé pendant la connexion : il perd le clavier.
    $id("m-submit").focus();
    $id("manual-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await vi.waitFor(() => expect(etat.state.sessions.size).toBe(1));
    // L'onglet qui s'ouvre derrière la boîte ne le prend pas.
    expect(document.activeElement?.closest("#terminal")).toBeNull();
    (document.activeElement as HTMLElement).blur();
    await vi.waitFor(() => expect($id("m-error").textContent).toBe("Connexion refusée"));
    await pause();
    expect(document.activeElement).toBe($id("m-addr"));
  });

  it("une connexion directe acceptée donne le clavier au terminal", async () => {
    reponses.pty_open_manual = () => "ada@srv.example";
    $id("manual-btn").focus();
    $id("manual-btn").click();
    champ("m-addr").value = "srv.example";
    champ("m-user").value = "ada";
    $id("manual-form").dispatchEvent(new Event("submit", { cancelable: true }));
    await vi.waitFor(() => expect(ouverte("manual-modal")).toBe(false));
    await pause(5);
    expect(document.activeElement).toBe(terminalDe([...etat.state.sessions.values()][0]));
  });
});

describe("clavier après un contrôle disparu", () => {
  it("une étiquette de filtre recréée garde le clavier ; « ✕ » le rend à celle qui filtrait", () => {
    const pastille = (nom: string) => [...document.querySelectorAll<HTMLElement>("#tag-bar .tag-pill")].find((p) => p.textContent === nom)!;
    pastille("web").focus();
    pastille("web").click();
    expect(document.activeElement).toBe(pastille("web"));
    pastille("✕").focus();
    pastille("✕").click();
    expect(document.activeElement).toBe(pastille("web"));
    expect(etat.state.tagFilter).toBeNull();
  });

  it("« Ignorer » passe le clavier à la recherche", async () => {
    reponses.onglets_memorises = () => [{ kind: "ssh", alias: "web-1" }];
    const { proposerRestauration } = await import("./onglets-restauration");
    await proposerRestauration(() => Promise.resolve());
    $id("restaurer-non").focus();
    $id("restaurer-non").click();
    expect(document.activeElement).toBe($id("hotes-q"));
  });
});

describe("l'écran des hôtes couvre les sessions", () => {
  it("Ctrl+Maj+E n'y fait pas surgir la vue partagée", async () => {
    const { vuePartagee, basculerPartage } = await import("./vue-partagee");
    await ouvrir("web-1");
    await ouvrir("web-10");
    $id("hotes-btn").click();
    expect(touche(window, "E", { ctrlKey: true, shiftKey: true, code: "KeyE" }).defaultPrevented).toBe(true);
    expect(vuePartagee()).toBe(false);
    expect($id("terminal-empty").style.display).toBe("flex");
    document.querySelector<HTMLElement>("#tabs .tab")!.click();
    touche(window, "E", { ctrlKey: true, shiftKey: true, code: "KeyE" });
    expect(vuePartagee()).toBe(true);
    basculerPartage();
  });
});

describe("vue partagée", () => {
  it("un bureau reconnecté reprend son volet, à côté du terminal", async () => {
    const { vuePartagee, basculerPartage } = await import("./vue-partagee");
    reponses.rdp_open = refus("Connection refused");
    reponses.rdp_diagnostic = () => "Error: Connection refused";
    const ssh = await ouvrir("web-1");
    await rdp.connectRdpSaved(BUREAU);
    const avant = [...rdp.rdpSessions.keys()][0];
    basculerPartage();
    expect(vuePartagee()).toBe(true);
    for (const geste of ["reconnect", "reconnect"]) {
      document.querySelector<HTMLElement>(`.rdp-closed [data-act=${geste}]`)!.click();
      await vi.waitFor(() => expect(document.querySelector(".rdp-closed")).not.toBeNull());
    }
    const apres = [...rdp.rdpSessions.entries()];
    expect(apres).toHaveLength(1);
    expect(apres[0][0]).not.toBe(avant);
    expect(vuePartagee()).toBe(true);
    // Le bureau était à gauche : il y revient, le terminal garde sa place.
    expect($id("terminal").querySelector(".volet.gauche canvas")).toBe(apres[0][1].canvas);
    expect($id("terminal").querySelector(".volet.droit textarea")).toBe(terminalDe(ssh));
  });

  it("une reconnexion abandonnée ne laisse pas de volet à prendre", async () => {
    const { vuePartagee, basculerPartage } = await import("./vue-partagee");
    reponses.rdp_open = refus("Connection refused");
    await ouvrir("web-1");
    await rdp.connectRdpSaved(BUREAU);
    basculerPartage();
    // La fiche corrigée redemande un mot de passe, auquel on renonce.
    etat.state.rdpHosts = [{ ...BUREAU, host: "10.0.9.2" }];
    reponses.rdp_password_known = () => false;
    document.querySelector<HTMLElement>(".rdp-closed [data-act=reconnect]")!.click();
    await vi.waitFor(() => expect(ouverte("pass-modal")).toBe(true));
    $id("pass-cancel").click();
    await pause(20);
    reponses.rdp_password_known = () => true;
    await rdp.connectRdpSaved(BUREAU);
    expect(vuePartagee()).toBe(false);
  });

  it("replier la colonne ajuste les deux terminaux", async () => {
    const { basculerPartage } = await import("./vue-partagee");
    const a = await ouvrir("web-1");
    const b = await ouvrir("web-10");
    basculerPartage();
    await pause(20);
    const ajustes = [a, b].map((s) => vi.spyOn(s.fit, "fit"));
    $id("side-toggle").click();
    await pause(5);
    for (const f of ajustes) expect(f).toHaveBeenCalled();
    $id("side-toggle").click();
    basculerPartage();
  });
});

describe("changer de langue", () => {
  it("retraduit les onglets, le chemin, la barre de sécurité, les épingles et le panneau SFTP", async () => {
    await ouvrir("web-10");
    ecouteurs.get("pty-closed")!({ payload: { id: [...etat.state.sessions.keys()][0] } });
    reponses.sftp_list = () => [{ name: "a", is_dir: true, size: 0, modified: null }];
    reponses.session_securite = () => ({ cle_hote: "premier-contact", algorithme_cle_hote: "", empreinte_cle_hote: "", echange_de_cles: "", chiffrement: "", integrite: null, authentification: "cle" });
    await ouvrir("web-1");
    $id("sftp-toggle").click();
    await vi.waitFor(() => expect($id("sftp-status").textContent).toBe("1 élément"));
    const mots = () => [...document.querySelectorAll("#tabs .mot")].map((m) => m.textContent);
    expect(mots()).toEqual(["terminée", "à vérifier"]);
    choisir("param-langue", "en");
    await vi.waitFor(() => expect($id("sftp-status").textContent).toBe("1 item"));
    expect(mots()).toEqual([i18n.t("session-mot-terminee"), i18n.t("session-mot-a-verifier")]);
    expect(mots()).not.toContain("terminée");
    expect(document.querySelector<HTMLElement>("#tabs .state")!.title).toBe(i18n.t("session-terminee"));
    // Les boutons gardent leur icône à côté du texte traduit.
    expect($id("keys-btn").textContent).toBe(i18n.t("dock-cles"));
    for (const id of ["keys-btn", "tunnels-btn", "sftp-up-btn"]) expect($id(id).querySelector("svg"), id).not.toBeNull();
    expect($id("chemin").textContent).toContain(i18n.t("chemin-poste"));
    expect($id("chemin").textContent).not.toContain("poste");
    expect($id("barre-securite").textContent).toContain(i18n.t("securite-details"));
    expect(document.querySelector<HTMLElement>("#epingles button")!.title).toBe("Connect to bastion");
    $id("sftp-toggle").click();
  });

  it("les étiquettes d'une fiche s'accordent", () => {
    expect($id("edit-form").textContent).toContain("(facultatif), séparées par des virgules");
  });

  it("le conseil du panneau SFTP dit le geste qui télécharge", () => {
    expect(i18n.t("sftp-deposer-ou-telecharger")).toContain("double-cliquez");
    i18n.setLangue("en");
    expect(i18n.t("sftp-deposer-ou-telecharger")).toContain("double-click");
  });
});

describe("fiche d'un nouveau bureau", () => {
  const port = () => champ("re-port").value;

  it("le port d'usage suit le protocole, un port saisi reste", () => {
    $id("hotes-nouveau").click();
    choisir("e-type", "rdp");
    expect(port()).toBe("3389");
    choisir("re-proto", "vnc");
    expect(port()).toBe("5900");
    champ("re-port").value = "5901";
    choisir("re-proto", "rdp");
    expect(port()).toBe("5901");
  });

  it("un port tapé avant de choisir le protocole suit, et l'on revient à SSH sans rien perdre", () => {
    $id("hotes-nouveau").click();
    champ("e-alias").value = "caisse";
    champ("e-key").value = "~/.ssh/caisse";
    champ("e-port").value = "2222";
    choisir("e-type", "rdp");
    expect(port()).toBe("2222");
    champ("re-addr").value = "10.0.0.7";
    choisir("re-proto", "ssh");
    expect([ouverte("rdp-edit-modal"), ouverte("edit-modal")]).toEqual([false, true]);
    expect(["e-alias", "e-addr", "e-port", "e-key", "e-type"].map((i) => champ(i).value)).toEqual(["caisse", "10.0.0.7", "2222", "~/.ssh/caisse", "ssh"]);
    $id("e-cancel").click();
    // La fiche d'un bureau enregistré ne propose pas SSH.
    rdp.openEditRdp(BUREAU);
    expect([...($id("re-proto") as HTMLSelectElement).options].map((o) => o.value)).toEqual(["rdp", "vnc"]);
  });
});
