// @vitest-environment jsdom
// Onglets de terminal, montés avec un xterm factice : leur création, leur
// clavier, leur flux et leur fermeture.
import { describe, it, expect, beforeAll, beforeEach, afterEach, vi } from "vitest";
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
  const webgls: FauxWebgl[] = [];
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
    static echoue = false;
    perte: (() => void) | null = null;
    constructor() { webgls.push(this); }
    activate() { if (FauxWebgl.echoue) throw new Error("WebGL indisponible"); }
    onContextLoss(f: () => void) { this.perte = f; return { dispose() {} }; }
    dispose() {}
  }
  class FauxAddon { activate() {} dispose() {} }
  class FauxLiens { constructor(public gestionnaire: unknown) {} activate() {} dispose() {} }
  return { terminaux, webgls, FauxTerminal, FauxFit, FauxWebgl, FauxAddon, FauxLiens };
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

let mouvementReduit = false;
const hote = (alias: string): Host => ({ alias, hostname: "10.0.0.1", user: "root", port: 22, identity_file: null, proxy_jump: null, tags: [], folder: "" });
// Saisie factice, en constante : une valeur écrite à côté de « password »
// passe pour un secret aux yeux des détecteurs de secrets.
const SAISIE_RELANCE = "saisie-de-relance";
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));
const appels = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd);
/** Ce que le cœur rendrait sans rien à dire : aucun mot de passe requis,
 *  des listes vides pour tout ce qui énumère. */
// `local_accord` : l'accord au terminal local, comme donné dans la boîte native.
const reponsesParDefaut = (cmd: string): unknown =>
  ["list_hosts", "rdp_hosts", "folders_list", "onglets_memorises"].includes(cmd) ? [] : cmd === "local_accord" ? true : undefined;

type Main = typeof import("./main");
let main: Main;
let etat: typeof import("./etat");
let setFontSize: (px: number) => void;
let setConfirmerFermetureOnglet: (b: boolean) => void;
/** Purges du journal des commandes lancées au chargement de la page. */
let purgesAuDemarrage = -1;

/** La session la plus récente et son terminal factice. */
function derniere() {
  const s = [...etat.state.sessions.values()].at(-1)!;
  return { s, term: s.term as unknown as InstanceType<typeof xt.FauxTerminal> };
}

beforeAll(async () => {
  window.__AVASH_LANGUE = "fr";
  window.matchMedia = ((q: string): MediaQueryList =>
    ({ matches: q.includes("reduced-motion") ? mouvementReduit : false, media: q, addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]), ready: Promise.resolve() } });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
  document.body.innerHTML = corpsIndex();
  invoke.mockImplementation((cmd: string) => Promise.resolve(reponsesParDefaut(cmd)));
  main = await import("./main");
  purgesAuDemarrage = appels("journal_purger").length;
  etat = await import("./etat");
  ({ setFontSize } = await import("./terminal-outils"));
  ({ setConfirmerFermetureOnglet } = await import("./prefs"));
});

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((cmd: string) => Promise.resolve(reponsesParDefaut(cmd)));
  for (const f of Object.values(dialogues)) f.mockClear();
  dialogues.askConfirm.mockResolvedValue(true);
  mouvementReduit = false;
  setConfirmerFermetureOnglet(true);
});

afterEach(() => {
  for (const id of [...etat.state.sessions.keys()]) main.closeSession(id);
});

describe("démarrage", () => {
  it("sans_duree_relue_le_demarrage_ne_purge_pas_le_journal_des_commandes", () => {
    // Le stockage de la page est vide ici : la durée par défaut ne doit pas
    // s'appliquer à la place de celle que l'utilisateur avait choisie.
    expect(purgesAuDemarrage).toBe(0);
  });
});

describe("création d'un terminal", () => {
  it("le_moteur_de_rendu_est_note_au_premier_terminal_et_a_la_perte_du_contexte", async () => {
    // Sous WebKitGTK sans compositing, le diagnostic dit si le terminal rend
    // en WebGL ou en DOM. Le moteur n'est noté qu'au premier terminal : on
    // repart de « rien de noté », quel que soit l'ordre des tests.
    etat.state.rendu = null;
    await main.openSession(hote("srv-1"));
    expect(appels("diagnostic_noter_rendu")).toEqual([["diagnostic_noter_rendu", { rendu: "webgl" }]]);
    await main.openSession(hote("srv-2"));
    expect(appels("diagnostic_noter_rendu")).toHaveLength(1);
    xt.webgls.at(-1)!.perte!();
    expect(appels("diagnostic_noter_rendu").at(-1)).toEqual(["diagnostic_noter_rendu", { rendu: "dom" }]);
    expect(etat.state.rendu).toBe("dom");
  });

  it("sans_compositing_le_terminal_ne_charge_pas_webgl", async () => {
    // Sous Linux, compositing de WebKitGTK coupé : chaque image d'un canevas
    // WebGL est relue du GPU, et la frappe peut mettre plusieurs secondes à
    // s'afficher.
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "terminal_webgl_permis" ? false : reponsesParDefaut(cmd)));
    etat.state.rendu = null;
    const avant = xt.webgls.length;
    await main.openSession(hote("srv-dom"));
    expect(xt.webgls).toHaveLength(avant);
    expect(appels("diagnostic_noter_rendu").at(-1)).toEqual(["diagnostic_noter_rendu", { rendu: "dom" }]);
  });

  it("l_historique_du_nouveau_terminal_suit_le_reglage", async () => {
    // `scrollback` suit le réglage, il n'est pas figé.
    localStorage.setItem("avash.terminal.historique", "1000");
    try {
      await main.openSession(hote("srv-hist"));
      expect(derniere().term.options.scrollback).toBe(1000);
    } finally {
      localStorage.removeItem("avash.terminal.historique");
    }
  });

  it("un_lien_osc8_passe_par_open_external", async () => {
    // Sans `linkHandler`, xterm active un lien OSC 8 par un confirm() natif
    // puis window.open, hors de la liste blanche de Rust.
    const ouvrir = vi.spyOn(window, "open").mockImplementation(() => null);
    await main.openSession(hote("srv-1"));
    const { term } = derniere();
    const lien = term.options.linkHandler as { activate: (e: MouseEvent, uri: string) => void; allowNonHttpProtocols?: boolean };
    // Texte affiché inconnu : la destination se confirme d'abord.
    lien.activate(new MouseEvent("click"), "https://example.org/doc");
    await vi.waitFor(() => expect(appels("open_external")).toEqual([["open_external", { url: "https://example.org/doc" }]]));
    const [, options] = dialogues.askConfirm.mock.calls[0] as unknown as [string, { apercu: string }];
    expect(options.apercu).toBe("https://example.org/doc");
    expect(lien.allowNonHttpProtocols).toBe(false);
    expect(ouvrir).not.toHaveBeenCalled();
    ouvrir.mockRestore();
  });

  it("un_lien_osc8_refuse_n_est_pas_ouvert", async () => {
    dialogues.askConfirm.mockResolvedValue(false);
    await main.openSession(hote("srv-lien"));
    const lien = derniere().term.options.linkHandler as { activate: (e: MouseEvent, uri: string) => void };
    lien.activate(new MouseEvent("click"), "https://connexion.exemple.invalid/");
    await vi.waitFor(() => expect(dialogues.askConfirm).toHaveBeenCalledTimes(1));
    await pause(0);
    expect(appels("open_external")).toHaveLength(0);
  });

  it("le_survol_d_un_lien_montre_sa_destination", async () => {
    await main.openSession(hote("srv-survol"));
    const { term } = derniere();
    const lien = term.options.linkHandler as { hover: (e: MouseEvent, uri: string) => void; leave: () => void };
    lien.hover(new MouseEvent("mouseover"), "https://exemple.invalid/\u202Efdp");
    expect(term.element!.parentElement!.title).toBe("https://exemple.invalid/fdp");
    lien.leave();
    expect(term.element!.parentElement!.hasAttribute("title")).toBe(false);
  });

  it("le_curseur_ne_clignote_pas_sous_prefers_reduced_motion", async () => {
    // `cursorBlink` suit la préférence de mouvement réduit, comme la CSS.
    mouvementReduit = true;
    await main.openSession(hote("srv-1"));
    expect(derniere().term.options.cursorBlink).toBe(false);
    mouvementReduit = false;
    await main.openSession(hote("srv-2"));
    expect(derniere().term.options.cursorBlink).toBe(true);
  });

  it("le_collage_natif_passe_par_la_confirmation", async () => {
    // Maj+Inser, clic du milieu et l'événement `paste` passent par la même
    // confirmation que Ctrl+Maj+V.
    await main.openSession(hote("srv-1"));
    const { term } = derniere();
    expect(dialogues.intercepterCollageNatif).toHaveBeenCalledTimes(1);
    const [conteneur, t] = dialogues.intercepterCollageNatif.mock.calls[0] as unknown as [HTMLElement, unknown];
    expect(conteneur.classList.contains("xterm-container")).toBe(true);
    expect(t).toBe(term);
  });

  it("les_libelles_d_onglet_perdent_leurs_controles_bidi", async () => {
    // Un alias portant U+202E ne doit pas réordonner le libellé ni le titre.
    await main.openSession(hote("prod‮bd"));
    const { s } = derniere();
    expect(s.tab.querySelector(".label")!.textContent).toBe("prodbd");
    expect(document.getElementById("tb-name")!.textContent).toBe("prodbd — Avash");
  });
});

describe("menu du terminal", () => {
  it("le_menu_vise_le_terminal_clique_et_non_l_onglet_actif", async () => {
    // Vue partagée : le terminal sous le pointeur reçoit « Coller », même si
    // l'onglet actif est l'autre.
    await main.openSession(hote("srv-a"));
    const a = derniere();
    await main.openSession(hote("srv-b"));
    main.focusSession(a.s.id);
    const b = [...etat.state.sessions.values()].at(-1)!;
    b.term.element!.querySelector("textarea")!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    document.querySelector<HTMLElement>('#term-context [data-act="paste"]')!.click();
    expect(dialogues.collerPressePapiers).toHaveBeenCalledWith(b.term);
  });
});

describe("clavier dans un terminal", () => {
  const touche = (key: string, mods: KeyboardEventInit = {}) => new KeyboardEvent("keydown", { key, cancelable: true, bubbles: true, ...mods });

  it("le_terminal_laisse_ctrl_b_au_shell_et_retient_ctrl_tab", async () => {
    // `false` = xterm n'envoie rien au shell et la
    // touche remonte aux raccourcis de la fenêtre.
    await main.openSession(hote("srv-1"));
    const { term } = derniere();
    const tab = touche("Tab", { ctrlKey: true });
    expect(term.touches!(tab)).toBe(false);
    expect(tab.defaultPrevented).toBe(true); // le focus ne quitte pas le terminal
    expect(term.touches!(touche("w", { ctrlKey: true }))).toBe(false);
    expect(term.touches!(touche("3", { ctrlKey: true }))).toBe(false);
    expect(term.touches!(touche("b", { ctrlKey: true }))).toBe(true);
    expect(term.touches!(touche("k", { ctrlKey: true }))).toBe(true);
    expect(term.touches!(touche("B", { ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(term.touches!(touche("K", { ctrlKey: true, shiftKey: true }))).toBe(false);
  });

  it("ctrl_k_dans_un_terminal_va_au_shell_ctrl_maj_k_ouvre_la_palette", async () => {
    await main.openSession(hote("srv-1"));
    const ta = derniere().term.element!.querySelector("textarea")!;
    ta.focus();
    const palette = document.getElementById("palette")!;
    ta.dispatchEvent(touche("k", { ctrlKey: true }));
    expect(palette.classList.contains("open")).toBe(false);
    ta.dispatchEvent(touche("K", { ctrlKey: true, shiftKey: true }));
    expect(palette.classList.contains("open")).toBe(true);
    document.getElementById("palette-input")!.dispatchEvent(touche("Escape"));
  });
});

describe("flux du PTY", () => {
  it("la_sortie_pty_est_accusee_une_fois_apres_ecriture", async () => {
    // Sans accusé, rien ne retiendrait Rust : la file d'évaluation de la
    // webview et celle de xterm grossiraient sans borne.
    await main.openSession(hote("srv-1"));
    await main.openSession(hote("srv-2"));
    const premiere = [...etat.state.sessions.values()].at(-2)!; // inactive
    const term = premiere.term as unknown as InstanceType<typeof xt.FauxTerminal>;
    ecouteurs.get("pty-output")!({ payload: { id: premiere.id, data: "abc", seq: 7 } });
    const ecrit = term.ecrits.at(-1)!;
    expect(ecrit.data).toBe("abc");
    expect(appels("pty_ack")).toHaveLength(0); // pas avant que xterm l'ait traité
    ecrit.fin!();
    expect(appels("pty_ack")).toEqual([["pty_ack", { id: premiere.id, seq: 7 }]]);
  });

  it("le_zoom_n_envoie_qu_un_redimensionnement_par_session", async () => {
    // `setFontSize` passe par `fit()` (donc `onResize`, donc `pty_resize`
    // différé) : pas de second `pty_resize`.
    await main.openSession(hote("srv-1"));
    await main.openSession(hote("srv-2"));
    await pause(150);
    invoke.mockClear();
    setFontSize(etat.state.terminalFontSize + 1);
    await pause(150);
    expect(appels("pty_resize")).toHaveLength(etat.state.sessions.size);
  });
});

describe("connexion", () => {
  it("une_cle_d_hote_changee_ne_consomme_pas_d_essai_et_chaque_mot_de_passe_saisi_est_essaye", async () => {
    // La clé d'hôte oubliée puis réapprise ne consomme pas un des trois essais
    // de mot de passe.
    const refus = ["[AVASH_HOST_KEY_CHANGED] la clé a changé", "[AVASH_PASSWORD_REQUIRED]", "[AVASH_PASSWORD_REQUIRED] refusé", "[AVASH_PASSWORD_REQUIRED] refusé", "[AVASH_PASSWORD_REQUIRED] refusé"];
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") { const r = refus.shift(); return r ? Promise.reject(new Error(r)) : Promise.resolve(); }
      if (cmd === "ssh_accord_cle_changee") return Promise.resolve(true);
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    dialogues.askPassword.mockResolvedValue({ password: "secret", remember: false });
    await main.openSession(hote("srv-1"));
    expect(appels("ssh_accord_cle_changee")).toHaveLength(1);
    expect(appels("pty_open")).toHaveLength(5);
    expect(dialogues.askPassword).toHaveBeenCalledTimes(3);
    const { s } = derniere();
    expect(s.closed).toBe(true);
    expect(s.tab.title).toMatch(/trois/i);
  });

  it("une_cle_d_hote_changee_se_tranche_dans_la_boite_native_pour_cet_onglet", async () => {
    // La page demande la boîte native pour SON onglet ; elle ne nomme ni
    // l'hôte ni le port, et ne pose aucune question elle-même.
    const refus = ["[AVASH_HOST_KEY_CHANGED] LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.7:22."];
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") { const r = refus.shift(); return r ? Promise.reject(new Error(r)) : Promise.resolve(); }
      if (cmd === "ssh_accord_cle_changee") return Promise.resolve(true);
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    await main.openSession(hote("srv-1"));
    const { s } = derniere();
    expect(appels("ssh_accord_cle_changee")).toEqual([["ssh_accord_cle_changee", { id: s.id, anglais: false }]]);
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(appels("known_hosts_forget")).toHaveLength(0);
    expect(appels("pty_open")).toHaveLength(2);
    expect(s.closed).toBe(false);
  });

  it("une_connexion_aboutie_apres_la_fermeture_de_l_onglet_se_referme", async () => {
    // La fermeture a pu arriver au cœur avant l'ouverture : il n'en a rien su.
    let aboutir: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "pty_open"
      ? new Promise((ok) => { aboutir = ok; })
      : Promise.resolve(reponsesParDefaut(cmd)));
    const ouverture = main.openSession(hote("srv-1"));
    await pause(20);
    const { s } = derniere();
    main.closeSession(s.id);
    invoke.mockClear();
    aboutir("srv-1");
    await ouverture;
    expect(appels("pty_close")).toEqual([["pty_close", { id: s.id }]]);
  });

  it("refuser_une_cle_d_hote_changee_ferme_l_onglet_sans_nouvel_essai", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") return Promise.reject(new Error("[AVASH_HOST_KEY_CHANGED] la clé a changé"));
      if (cmd === "ssh_accord_cle_changee") return Promise.resolve(false);
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    await main.openSession(hote("srv-1"));
    const { s } = derniere();
    expect(appels("pty_open")).toHaveLength(1);
    expect(s.closed).toBe(true);
    expect(s.tab.title).toBe("Connexion annulée : clé d'hôte changée.");
  });

  it("une_cle_encore_changee_apres_l_accord_ne_repose_pas_la_question", async () => {
    // Un serveur dont la clé change encore après l'oubli s'arrête là : une
    // seule question par ouverture.
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") return Promise.reject(new Error("[AVASH_HOST_KEY_CHANGED] la clé a changé encore"));
      if (cmd === "ssh_accord_cle_changee") return Promise.resolve(true);
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    await main.openSession(hote("srv-1"));
    const { s } = derniere();
    expect(appels("ssh_accord_cle_changee")).toHaveLength(1);
    expect(appels("pty_open")).toHaveLength(2);
    expect(s.closed).toBe(true);
  });

  it("le_message_de_cle_changee_arrive_nettoye", async () => {
    // Marqueurs internes et caractères de contrôle retirés avant d'atteindre
    // le terminal et le titre de l'onglet.
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") return Promise.reject(new Error("[AVASH_HOST_KEY_CHANGED] clé\x1b[2J changée [AVASH_PASSWORD_REQUIRED]"));
      if (cmd === "ssh_accord_cle_changee") return Promise.resolve(true);
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    await main.openSession(hote("srv-1"));
    const { s, term } = derniere();
    const ecrit = term.ecrits.map((e) => e.data).join("");
    expect(ecrit).not.toContain("[AVASH_");
    expect(ecrit).not.toContain("\x1b[2J");
    expect(s.tab.title).not.toContain("[AVASH_");
  });

  it("une_cle_changee_n_est_pas_reessayee_pour_un_onglet_ferme_pendant_la_question", async () => {
    // L'onglet est fermé pendant que la boîte native attend : la réponse
    // arrive, mais rien ne se réessaie pour un onglet qui n'existe plus.
    let repondre: (v: boolean) => void = () => {};
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") return Promise.reject(new Error("[AVASH_HOST_KEY_CHANGED] la clé a changé"));
      if (cmd === "ssh_accord_cle_changee") return new Promise<boolean>((r) => (repondre = r));
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    const ouverture = main.openSession(hote("srv-ferme"));
    await vi.waitFor(() => expect(appels("ssh_accord_cle_changee")).toHaveLength(1));
    main.closeSession(derniere().s.id);
    repondre(true);
    await ouverture;
    expect(appels("pty_open")).toHaveLength(1);
  });

  it("un_mot_de_passe_refuse_est_redemande_en_disant_le_refus_trois_fois_au_plus", async () => {
    // Le cœur marque d'un refus le mot de passe rejeté par un serveur qui en
    // prend encore un : l'onglet redemande au lieu de se fermer.
    const REFUS = "[AVASH_PASSWORD_REFUSED] Authentification échouée pour root. Le serveur propose encore : password.";
    const reponses = ["[AVASH_PASSWORD_REQUIRED] requis", REFUS, REFUS, REFUS];
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") { const r = reponses.shift(); return r ? Promise.reject(new Error(r)) : Promise.resolve(); }
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    dialogues.askPassword.mockResolvedValue({ password: SAISIE_RELANCE, remember: true });
    await main.openSession(hote("srv-mdp"));
    expect(appels("pty_open")).toHaveLength(4);
    expect(dialogues.askPassword).toHaveBeenCalledTimes(3);
    expect(dialogues.askPassword.mock.calls[0][1]).toBeUndefined();
    expect(dialogues.askPassword.mock.calls[1][1]).toBe("Mot de passe refusé, nouvelle tentative.");
    expect(dialogues.askPassword.mock.calls[2][1]).toBe("Mot de passe refusé, nouvelle tentative.");
    const { s } = derniere();
    expect(s.closed).toBe(true);
    expect(s.tab.title).toMatch(/trois/i);
    // Rien n'est mémorisé : aucune saisie n'a abouti.
    expect(appels("password_save")).toHaveLength(0);
  });

  it("un_mot_de_passe_memorise_refuse_laisse_place_a_la_saisie_qui_le_remplace", async () => {
    // Premier essai sans saisie : le cœur a pris le mot de passe du trousseau,
    // que le serveur refuse. La saisie est proposée, case « mémoriser »
    // cochée, et la nouvelle valeur remplace l'ancienne une fois acceptée.
    const reponses = ["[AVASH_PASSWORD_REFUSED] Authentification échouée pour root. Le serveur propose encore : password."];
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") { const r = reponses.shift(); return r ? Promise.reject(new Error(r)) : Promise.resolve(); }
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    dialogues.askPassword.mockResolvedValue({ password: SAISIE_RELANCE, remember: true });
    await main.openSession(hote("srv-memorise"));
    expect(dialogues.askPassword).toHaveBeenCalledTimes(1);
    const [, message, , options] = dialogues.askPassword.mock.calls[0];
    expect(message).toBe("Le mot de passe mémorisé a été refusé : saisissez-le de nouveau.");
    expect(options).toEqual({ memoriser: true });
    expect(appels("pty_open").map((c) => (c[1] as { password: string | null }).password)).toEqual([null, SAISIE_RELANCE]);
    expect(appels("password_save")).toEqual([["password_save", { alias: "srv-memorise", addr: "10.0.0.1", port: 22, user: "root", password: SAISIE_RELANCE }]]);
    expect(derniere().s.closed).toBe(false);
  });

  it("la_fin_d_une_session_s_annonce_hors_du_terminal", async () => {
    // Un lecteur d'écran ne lit pas le canevas du terminal : la raison de
    // l'échec passe aussi par une zone vivante.
    invoke.mockImplementation((cmd: string) =>
      cmd === "pty_open"
        // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
        ? Promise.reject("Authentification échouée pour root. Le serveur propose encore : publickey.")
        : Promise.resolve(reponsesParDefaut(cmd)));
    await main.openSession(hote("srv-annonce"));
    const zone = document.getElementById("annonces")!;
    expect(zone.getAttribute("aria-live")).toBe("polite");
    await vi.waitFor(() => expect(zone.textContent).toContain("srv-annonce"));
    expect(zone.textContent!.length).toBeGreaterThan("srv-annonce — ".length);
  });

  it("le_mode_lecteur_d_ecran_suit_le_reglage", async () => {
    localStorage.setItem("avash.terminal.lecteur-ecran", "1");
    try {
      await main.openSession(hote("srv-lecteur"));
      expect(derniere().term.options.screenReaderMode).toBe(true);
    } finally {
      localStorage.removeItem("avash.terminal.lecteur-ecran");
    }
    await main.openSession(hote("srv-sans-lecteur"));
    expect(derniere().term.options.screenReaderMode).toBe(false);
  });

  it("un_refus_sans_marqueur_ferme_l_onglet_sans_redemander", async () => {
    // Le serveur ne prend plus de mot de passe : redemander serait vain.
    invoke.mockImplementation((cmd: string) =>
      cmd === "pty_open"
        ? Promise.reject(new Error("Authentification échouée pour root. Le serveur propose encore : publickey."))
        : Promise.resolve(reponsesParDefaut(cmd)));
    await main.openSession(hote("srv-cle"));
    expect(dialogues.askPassword).not.toHaveBeenCalled();
    expect(derniere().s.closed).toBe(true);
  });

  it("annuler_le_mot_de_passe_reclame_laisse_l_onglet_relancable", async () => {
    // L'onglet est créé avant la demande, qui suit la réclamation du serveur :
    // l'annuler ne le laisse pas figé sur « connexion en cours », et Entrée
    // relance la connexion au lieu de partir à `pty_write`.
    // Le serveur réclame le mot de passe aux deux premiers essais sans saisie.
    let reclamations = 2;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open" && reclamations > 0) { reclamations--; return Promise.reject(new Error("[AVASH_PASSWORD_REQUIRED] mot de passe requis")); }
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    dialogues.askPassword.mockResolvedValueOnce(null);
    await main.openSession(hote("srv-sans-cle"));
    const { s, term } = derniere();
    expect(s.closed).toBe(true);
    expect(s.etat).toBe("closed");
    expect(appels("pty_open")).toHaveLength(1);
    dialogues.askPassword.mockResolvedValueOnce({ password: SAISIE_RELANCE, remember: false });
    term.surDonnees!("\r");
    await vi.waitFor(() => expect(appels("pty_open")).toHaveLength(3));
    expect(dialogues.askPassword).toHaveBeenCalledTimes(2);
    expect(appels("pty_write")).toHaveLength(0);
  });

  it("les_frappes_pendant_la_connexion_ne_partent_pas_et_n_ecrivent_rien", async () => {
    // Avant l'inscription de la session côté cœur, `pty_write` serait refusé
    // (« Session inconnue ») et l'erreur s'écrirait dans le terminal.
    let ouvrir: () => void = () => {};
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") return new Promise<void>((r) => (ouvrir = r));
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
      if (cmd === "pty_write") return Promise.reject("Session 4 inconnue");
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    const ouverture = main.openSession(hote("srv-lent"));
    await vi.waitFor(() => expect(appels("pty_open")).toHaveLength(1));
    const { term } = derniere();
    const ecritsAvant = term.ecrits.length;
    term.surDonnees!("ls\r");
    await pause(0);
    expect(appels("pty_write")).toHaveLength(0);
    expect(term.ecrits.slice(ecritsAvant).map((e) => e.data).join("")).not.toContain("inconnue");
    ouvrir();
    await ouverture;
  });

  it("une_ecriture_refusee_se_dit_dans_la_langue_de_l_interface", async () => {
    invoke.mockImplementation((cmd: string) =>
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
      cmd === "pty_write" ? Promise.reject("Session 4 inconnue") : Promise.resolve(reponsesParDefaut(cmd)));
    await main.openSession(hote("srv-ecrit"));
    const { term } = derniere();
    term.surDonnees!("x");
    await vi.waitFor(() => expect(term.ecrits.map((e) => e.data).join("")).toContain("inconnue"));
    const texte = term.ecrits.map((e) => e.data).join("");
    expect(texte).not.toContain("write:");
    expect(texte).toContain("Écriture impossible");
  });

  it("la_taille_prise_pendant_la_connexion_part_au_serveur_une_fois_connecte", async () => {
    // `pty_open` part avec la taille par défaut, et un `pty_resize` arrivé
    // pendant la poignée de main est refusé (« Session inconnue ») : la taille
    // ajustée doit partir avec l'ouverture, sinon le shell reste en 80×24 et
    // ConPTY redessine ses lignes ailleurs que là où xterm les montre.
    let ouvrir: () => void = () => {};
    let ouvert = false;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "pty_open") return new Promise<void>((r) => (ouvrir = () => { ouvert = true; r(); }));
      if (cmd === "pty_resize" && !ouvert) return Promise.reject(new Error("Session 1 inconnue"));
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    const connexion = main.openSession(hote("srv-lent"));
    await vi.waitFor(() => expect(appels("pty_open")).toHaveLength(1));
    const { term } = derniere();
    const ouverture = appels("pty_open")[0][1] as { cols: number; rows: number };
    // L'ajustement passe pendant la poignée de main.
    await pause(150);
    expect({ cols: term.cols, rows: term.rows }).not.toEqual({ cols: ouverture.cols, rows: ouverture.rows });
    const avant = appels("pty_resize").length;
    ouvrir();
    await connexion;
    await pause(150);
    // Un redimensionnement accepté par le cœur, à la taille du terminal.
    expect(appels("pty_resize").slice(avant).map((c) => c[1])).toContainEqual(expect.objectContaining({ cols: term.cols, rows: term.rows }));
  });

  it("un_serveur_injoignable_ne_fait_jamais_demander_de_mot_de_passe", async () => {
    // Le mot de passe ne se demande qu'à la réclamation du serveur, jamais
    // avant la connexion (port fermé, empreinte pas encore montrée).
    // `host_needs_password` répond vrai pour un hôte sans clé : il ne doit
    // pas revenir dans ce flux.
    invoke.mockImplementation((cmd: string) => (cmd === "pty_open"
      ? Promise.reject(new Error("Connexion SSH à 127.0.0.1:1 : Connection refused (os error 111)"))
      : Promise.resolve(cmd === "host_needs_password" ? true : reponsesParDefaut(cmd))));
    dialogues.askPassword.mockResolvedValue({ password: "x", remember: false });
    await main.openSession(hote("srv-sans-cle"));
    const { s } = derniere();
    expect(dialogues.askPassword).not.toHaveBeenCalled();
    expect(appels("pty_open")).toHaveLength(1);
    expect(appels("pty_open")[0][1]).toMatchObject({ password: null });
    expect(s.closed).toBe(true);
  });

  it("la_ligne_connexion_a_d_une_connexion_directe_dit_le_port", async () => {
    // La cible écrite dans le terminal d'une connexion directe dit son port,
    // comme celle d'un hôte déclaré.
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "pty_open_manual" ? "deploy@203.0.113.9" : reponsesParDefaut(cmd)));
    await main.openManualSession({ addr: "203.0.113.9", port: null, user: "deploy", password: "x", key_path: null });
    const { term } = derniere();
    expect(term.ecrits.map((e) => e.data).join("")).toContain("Connexion à deploy@203.0.113.9:22");
  });

  it("une_connexion_directe_n_est_retenue_qu_une_fois_etablie", async () => {
    // La cible n'entre dans onglets.json qu'après l'authentification : une
    // connexion qui échoue (adresse fautive, mot de passe refusé) ne laisse
    // rien.
    let ouvrir!: (v: string) => void;
    invoke.mockImplementation((cmd: string) =>
      cmd === "pty_open_manual" ? new Promise((r) => (ouvrir = r)) : Promise.resolve(reponsesParDefaut(cmd)));
    const directes = () => appels("onglets_memoriser").flatMap((c) => (c[1] as { onglets: { kind: string }[] }).onglets).filter((o) => o.kind === "directe");
    const ouverture = main.openManualSession({ addr: "203.0.113.9", port: 2222, user: "deploy", password: "x", key_path: null });
    await vi.waitFor(() => expect(appels("pty_open_manual")).toHaveLength(1));
    await pause(20);
    expect(directes()).toEqual([]);
    ouvrir("deploy@203.0.113.9");
    await ouverture;
    await vi.waitFor(() => expect(directes()).toEqual([{ kind: "directe", protocole: "ssh", host: "203.0.113.9", port: 2222, user: "deploy" }]));
  });

  it("la_reconnexion_serie_ne_rejette_pas", async () => {
    // Entrée sur un onglet série mort relance une connexion dont l'échec est
    // géré, pas laissé en promesse rejetée.
    invoke.mockImplementation((cmd: string) => cmd === "serie_open" ? Promise.reject(new Error("port occupé")) : Promise.resolve(reponsesParDefaut(cmd)));
    await expect(main.openSerie({ chemin: "/dev/ttyUSB9", vitesse: 9600 })).rejects.toThrow("port occupé");
    const { s } = derniere();
    await expect(s.reconnect!()).resolves.toBeUndefined();
    expect(s.closed).toBe(true);
  });

  it("un_changement_de_type_de_session_propose_de_redemarrer", () => {
    // Avash repris par RDP garde la composition du lancement : un message
    // invite à le redémarrer.
    ecouteurs.get("session-distante-changee")!({ payload: { distante: true } });
    expect(document.getElementById("toasts")!.textContent).toContain("Redémarrez-le");
  });

  it("un_trousseau_indisponible_est_signale", () => {
    // Un trousseau en panne ne passe pas pour « pas de mot de passe ».
    const message = "Le trousseau du système ne répond pas (org.freedesktop.secrets introuvable). Les mots de passe mémorisés ne peuvent pas être relus : saisissez-les.";
    ecouteurs.get("trousseau-indisponible")!({ payload: { message } });
    expect(document.getElementById("toasts")!.textContent).toContain(message);
  });
});

// Un shell du poste dans un onglet : le cœur ne reçoit que l'identifiant d'un
// shell de sa propre liste, et l'onglet se comporte en terminal, sans rien de
// ce qui suppose un hôte distant.
describe("terminal local", () => {
  const ZSH = { id: "/usr/bin/zsh", nom: "zsh", defaut: true };
  const texte = (term: { ecrits: { data: string }[] }) => term.ecrits.map((e) => e.data).join("");
  const touche = (key: string) => new KeyboardEvent("keydown", { key, cancelable: true, bubbles: true });
  /** Un refus du cœur, tel que Tauri le rend : le `Err(String)` de la
   *  commande, pas un `Error`. */
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
  const refus = (message: string) => Promise.reject(message);
  const repondre = (reponses: Record<string, () => unknown>) =>
    invoke.mockImplementation((cmd: string) => (cmd in reponses ? Promise.resolve().then(reponses[cmd]) : Promise.resolve(reponsesParDefaut(cmd))));

  it("un_terminal_local_s_ouvre_par_l_identifiant_du_shell_a_la_taille_de_l_onglet", async () => {
    repondre({ local_open: () => "zsh (local)" });
    await main.openLocal(ZSH);
    const { s, term } = derniere();
    expect(appels("local_open").map((c) => c[1])).toEqual([{ id: s.id, shell: "/usr/bin/zsh", ...s.tailleCoeur }]);
    expect(s.tailleCoeur).toEqual({ cols: expect.any(Number) as number, rows: expect.any(Number) as number });
    expect(s.local).toBe(true);
    expect(s.serie).toBeUndefined();
    expect(s.alias).toBe("zsh (local)");
    expect(s.etat).toBe("live");
    expect(s.tab.querySelector(".label")!.textContent).toBe("zsh (local)");
    // Ni annonce de connexion, ni poignée de main à relever, ni SFTP.
    expect(texte(term)).toBe("");
    expect(appels("session_securite")).toHaveLength(0);
    expect((document.getElementById("sftp-toggle") as HTMLButtonElement).disabled).toBe(true);
    expect(etat.sansHoteDistant(s)).toBe(true);
  });

  it("sans_accord_dans_la_boite_native_aucun_onglet_ne_s_ouvre", async () => {
    const avant = etat.state.sessions.size;
    repondre({ local_accord: () => false, local_open: () => "zsh (local)" });
    await expect(main.openLocal(ZSH)).resolves.toBeUndefined();
    expect(appels("local_accord").map((c) => c[1])).toEqual([{ anglais: false }]);
    expect(appels("local_open")).toHaveLength(0);
    expect(etat.state.sessions.size).toBe(avant);
    // Une boîte déjà ouverte ou un refus trop récent : dit, sans onglet non plus.
    invoke.mockImplementation((cmd: string) => cmd === "local_accord" ? refus("Refusé à l'instant : attendez quelques secondes.") : Promise.resolve(reponsesParDefaut(cmd)));
    await expect(main.openLocal(ZSH)).resolves.toBeUndefined();
    expect(appels("local_open")).toHaveLength(0);
    expect(etat.state.sessions.size).toBe(avant);
    expect(document.body.textContent).toContain("Refusé à l'instant");
  });

  it("l_accord_se_demande_avant_l_onglet_et_avant_toute_ouverture", async () => {
    repondre({ local_open: () => "zsh (local)" });
    await main.openLocal(ZSH);
    const ordre = invoke.mock.calls.map((c) => c[0] as string).filter((c) => c === "local_accord" || c === "local_open");
    expect(ordre).toEqual(["local_accord", "local_open"]);
  });

  it("un_terminal_local_n_est_jamais_pris_pour_un_hote_du_meme_nom", async () => {
    // Un hôte nommé comme le shell : l'onglet local ne le fait pas passer
    // pour connecté, ni pendant l'ouverture ni après.
    etat.state.hosts = [hote("zsh")];
    let ouvrir: (label: string) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "local_open" ? new Promise((r) => (ouvrir = r)) : Promise.resolve(reponsesParDefaut(cmd)));
    const ouverture = main.openLocal(ZSH);
    await vi.waitFor(() => expect(appels("local_open")).toHaveLength(1));
    expect(derniere().s.alias).toBe("zsh (local)");
    ouvrir("zsh (local)");
    await ouverture;
    expect(derniere().s.alias).not.toBe("zsh");
    etat.state.hosts = [];
  });

  it("un_hote_ecrit_a_la_main_sous_le_libelle_d_un_shell_ne_recoit_rien_de_l_onglet_local", async () => {
    // `Host "zsh (local)"` se lit dans un fichier de configuration : l'onglet
    // local n'en devient pas la session, ni pour l'usage ni pour la mémoire
    // des onglets à rouvrir.
    const { usages } = await import("./usages");
    etat.state.hosts = [hote("zsh (local)")];
    repondre({ local_open: () => "zsh (local)" });
    await main.openLocal(ZSH);
    expect(derniere().s.alias).toBe("zsh (local)");
    expect(usages.has("ssh:zsh (local)")).toBe(false);
    await vi.waitFor(() => expect(appels("onglets_memoriser").length).toBeGreaterThan(0));
    const memorises = appels("onglets_memoriser").flatMap((c) => (c[1] as { onglets: { alias?: string }[] }).onglets);
    expect(memorises.filter((o) => o.alias === "zsh (local)")).toEqual([]);
    etat.state.hosts = [];
  });

  it("la_taille_prise_pendant_l_ouverture_part_au_shell_une_fois_ouvert", async () => {
    let ouvrir: () => void = () => {};
    let ouvert = false;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "local_open") return new Promise<string>((r) => (ouvrir = () => { ouvert = true; r("zsh (local)"); }));
      if (cmd === "pty_resize" && !ouvert) return Promise.reject(new Error("Session 1 inconnue"));
      return Promise.resolve(reponsesParDefaut(cmd));
    });
    const ouverture = main.openLocal(ZSH);
    await vi.waitFor(() => expect(appels("local_open")).toHaveLength(1));
    const { s, term } = derniere();
    // La fenêtre change de taille avant que le shell n'existe.
    term.cols = 132;
    term.rows = 43;
    const avant = appels("pty_resize").length;
    ouvrir();
    await ouverture;
    await vi.waitFor(() => expect(appels("pty_resize").slice(avant).map((c) => c[1])).toContainEqual({ id: s.id, cols: 132, rows: 43 }));
    await vi.waitFor(() => expect(s.tailleCoeur).toEqual({ cols: 132, rows: 43 }));
  });

  it("l_echec_d_un_terminal_local_s_ecrit_dans_l_onglet_et_entree_relance", async () => {
    invoke.mockImplementation((cmd: string) => cmd === "local_open" ? refus("Le shell zsh n'a pas démarré: introuvable") : Promise.resolve(reponsesParDefaut(cmd)));
    await expect(main.openLocal(ZSH)).rejects.toBe("Le shell zsh n'a pas démarré: introuvable");
    const { s, term } = derniere();
    expect(texte(term)).toContain("Ouverture impossible : Le shell zsh n'a pas démarré: introuvable");
    expect(s.closed).toBe(true);
    expect(s.etat).toBe("closed");
    await expect(s.reconnect!()).resolves.toBeUndefined();
    expect(appels("local_open")).toHaveLength(2);
  });

  it("quitter_le_shell_est_une_fin_normale_et_entree_le_relance", async () => {
    repondre({ local_open: () => "zsh (local)" });
    await main.openLocal(ZSH);
    const { s } = derniere();
    ecouteurs.get("pty-closed")!({ payload: { id: s.id } });
    expect(s.etat).toBe("closed");
    expect(s.coupee).toBeFalsy();
    expect(s.tab.querySelector(".mot")!.textContent).toBe("terminée");
    expect(s.tab.title).toBe("Session terminée");
    await s.reconnect!();
    expect(appels("local_open")).toHaveLength(2);
    expect(s.etat).toBe("live");
  });

  it("la_palette_ouvre_le_shell_par_defaut_sans_demander_la_liste", async () => {
    // La liste interroge WSL sous Windows, qui peut tarder : la palette
    // n'attend pas après elle.
    repondre({ local_open: () => "zsh (local)" });
    document.getElementById("palette-btn")!.click();
    const champ = document.getElementById("palette-input") as HTMLInputElement;
    champ.value = "Terminal local";
    champ.dispatchEvent(new Event("input"));
    expect([...document.querySelectorAll("#palette-results .name")].map((n) => n.textContent)).toContain("Terminal local");
    champ.dispatchEvent(touche("Enter"));
    await vi.waitFor(() => expect(appels("local_open")).toHaveLength(1));
    const { s, term } = derniere();
    // La taille est celle de l'onglet à l'instant de l'appel ; il peut s'ajuster ensuite.
    expect(appels("local_open")[0][1]).toEqual({ id: s.id, shell: null, cols: expect.any(Number) as number, rows: expect.any(Number) as number });
    expect(term.cols).toBeGreaterThan(0);
    expect(appels("local_shells")).toHaveLength(0);
    await vi.waitFor(() => expect(s.alias).toBe("zsh (local)"));
    expect(s.local).toBe(true);
  });

  it("sans_shell_choisi_l_onglet_porte_un_nom_qu_aucun_hote_ne_porte_et_l_echec_s_y_ecrit", async () => {
    let refuser: (raison: string) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "local_open" ? new Promise((_, r) => (refuser = r)) : Promise.resolve(reponsesParDefaut(cmd)));
    const ouverture = main.openLocal();
    await vi.waitFor(() => expect(appels("local_open")).toHaveLength(1));
    const { s, term } = derniere();
    expect(s.alias).toBe("Terminal local");
    refuser("Aucun shell de ce poste n'est accessible à cette installation.");
    await expect(ouverture).rejects.toBe("Aucun shell de ce poste n'est accessible à cette installation.");
    expect(texte(term)).toContain("Ouverture impossible : Aucun shell de ce poste n'est accessible à cette installation.");
    expect(s.etat).toBe("closed");
  });
});

// Fermer un onglet vivant se confirme.
describe("fermeture d'un onglet", () => {
  const croix = () => document.querySelector<HTMLElement>("#tabs .tab.active .close")!;

  it("fermer_un_onglet_vivant_demande_confirmation", async () => {
    await main.openSession(hote("srv-1"));
    const { s } = derniere();
    expect(s.etat).toBe("live");
    dialogues.askConfirm.mockResolvedValue(false);
    croix().click();
    await pause(0);
    expect(dialogues.askConfirm).toHaveBeenCalledTimes(1);
    expect(String(dialogues.askConfirm.mock.calls[0][0])).toContain("srv-1");
    expect(appels("pty_close")).toHaveLength(0);
    expect(etat.state.sessions.has(s.id)).toBe(true);
    dialogues.askConfirm.mockResolvedValue(true);
    croix().click();
    await pause(0);
    expect(appels("pty_close")).toEqual([["pty_close", { id: s.id }]]);
    expect(etat.state.sessions.has(s.id)).toBe(false);
  });

  it("ctrl_w_sur_un_onglet_vivant_demande_confirmation", async () => {
    await main.openSession(hote("srv-1"));
    dialogues.askConfirm.mockResolvedValue(false);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "w", ctrlKey: true }));
    await pause(0);
    expect(dialogues.askConfirm).toHaveBeenCalledTimes(1);
    expect(appels("pty_close")).toHaveLength(0);
  });

  it("une_coupure_se_lit_sur_l_onglet_et_ne_ressemble_pas_a_un_exit", async () => {
    for (const [coupure, mot, titre, etat] of [
      [undefined, "terminée", "Session terminée", "Session terminée"],
      [{ genre: "silence" }, "coupée", "Connexion coupée : le serveur ne répond plus.", "Connexion coupée"],
    ] as const) {
      await main.openSession(hote("srv-1"));
      const { s } = derniere();
      ecouteurs.get("pty-closed")!({ payload: { id: s.id, coupure } });
      expect(s.etat).toBe("closed");
      expect(s.tab.querySelector(".mot")!.textContent).toBe(mot);
      expect(s.tab.title).toBe(titre);
      expect(s.tab.querySelector<HTMLElement>(".state")!.title).toBe(etat);
    }
  });

  it("un_onglet_ferme_ou_en_connexion_se_ferme_sans_question", async () => {
    await main.openSession(hote("srv-1"));
    const { s } = derniere();
    ecouteurs.get("pty-closed")!({ payload: { id: s.id } });
    expect(s.etat).toBe("closed");
    croix().click();
    await pause(0);
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(etat.state.sessions.has(s.id)).toBe(false);

    // En connexion : `pty_open` n'a pas encore répondu.
    invoke.mockImplementation((cmd: string) => cmd === "pty_open" ? new Promise(() => {}) : Promise.resolve(reponsesParDefaut(cmd)));
    void main.openSession(hote("srv-2"));
    await vi.waitFor(() => expect(derniere().s.etat).toBe("connecting"));
    croix().click();
    await pause(0);
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(etat.state.sessions.size).toBe(0);
  });

  it("ne_plus_demander_ferme_sans_question", async () => {
    setConfirmerFermetureOnglet(false);
    await main.openSession(hote("srv-1"));
    croix().click();
    await pause(0);
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(etat.state.sessions.size).toBe(0);
  });
});
