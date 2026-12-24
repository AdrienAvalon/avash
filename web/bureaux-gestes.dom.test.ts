// @vitest-environment jsdom
// Les gestes d'un bureau distant (RDP, VNC) : déposer un fichier, copier,
// coller, redimensionner. Même montage que rdp-connexion.dom.test.ts, avec un
// presse-papiers du poste qui retient ce qu'on y écrit.
import { describe, it, expect, beforeAll, beforeEach, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
const presse = vi.hoisted(() => {
  const p = { texte: "", readText: vi.fn(() => Promise.resolve(p.texte)), writeText: vi.fn((t: string) => { p.texte = t; return Promise.resolve(); }) };
  return p;
});
const avis = vi.hoisted(() => ({ notify: vi.fn(), notifyErreur: vi.fn() }));
const dialogues = vi.hoisted(() => ({ askPassword: vi.fn(), askText: vi.fn(), askConfirm: vi.fn(() => Promise.resolve(false)) }));
type Depot = { payload: { type: string; paths: string[]; position?: { x: number; y: number } } };
const depots = vi.hoisted(() => [] as ((e: Depot) => void)[]);
const onglets = vi.hoisted(() => ({ liste: [] as { kind: "ssh" | "rdp"; id: number }[], activer: (() => {}) as (o: { kind: string; id: number }) => void }));

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: (f: (e: Depot) => void) => { depots.push(f); return Promise.resolve(() => {}); } }) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    setFullscreen: () => Promise.resolve(), isMinimized: () => Promise.resolve(false), onResized: () => Promise.resolve(() => {}),
    onCloseRequested: () => Promise.resolve(() => {}), onFocusChanged: () => Promise.resolve(() => {}),
  }),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => presse);
vi.mock("./main", () => ({ loadHosts: vi.fn(), renderHosts: vi.fn(), rafraichirLignes: vi.fn(), moveHostTo: vi.fn(), setupFolderDrop: vi.fn(), closeSession: vi.fn(), focusSession: vi.fn(), openSession: vi.fn() }));
vi.mock("./dialogues", () => dialogues);
vi.mock("./notifications", () => avis);
vi.mock("./verrous", () => ({ currentLocks: () => Promise.resolve(null) }));
vi.mock("./raccourcis", () => ({
  orderedTabs: () => onglets.liste, focusTab: (o: { kind: string; id: number }) => { onglets.activer(o); }, fermerOnglet: vi.fn(), devant: () => ({ remettre: vi.fn() }),
}));
vi.mock("./onglets-restauration", () => ({ majMemoireOnglets: vi.fn() }));
vi.mock("./dossiers", () => ({ openMoveModal: vi.fn() }));
vi.mock("./tunnels", () => ({ tunnelsOpen: vi.fn() }));

class FauxWebSocket {
  static OPEN = 1;
  static toutes: FauxWebSocket[] = [];
  readyState = 1;
  binaryType = "";
  envoyes: Uint8Array[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: ArrayBuffer }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(public url: string) { FauxWebSocket.toutes.push(this); }
  send(m: Uint8Array): void { this.envoyes.push(m); }
  close(): void { this.readyState = 3; }
  recoit(...octets: number[]): void { this.onmessage!({ data: new Uint8Array(octets).buffer }); }
  recoitTexte(code: number, t: string): void { this.recoit(code, ...new TextEncoder().encode(t)); }
  recoitJson(code: number, v: unknown): void { this.recoitTexte(code, JSON.stringify(v)); }
}

const u16 = (n: number) => [n & 0xff, (n >> 8) & 0xff];
const pause = (ms = 0) => new Promise((r) => setTimeout(r, ms));
const de = (ws: FauxWebSocket, code: number) => ws.envoyes.filter((m) => m[0] === code);
const texteDe = (m: Uint8Array) => new TextDecoder().decode(m.slice(1));
const touche = (c: HTMLElement, type: "keydown" | "keyup", key: string, code: string, o: KeyboardEventInit = {}) =>
  c.dispatchEvent(new KeyboardEvent(type, { key, code, bubbles: true, cancelable: true, ...o }));
const clic = (c: HTMLElement, o: MouseEventInit = {}) => c.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0, ...o }));

let rdp: typeof import("./rdp");
let vue: typeof import("./vue-partagee");
let state: typeof import("./etat").state;
let i18n: typeof import("./i18n");

type Bureau = { id: number; ws: FauxWebSocket; canvas: HTMLCanvasElement };

/** Un bureau connecté, en 1280×800. */
async function ouvrir(nom: string, vnc = false): Promise<Bureau> {
  await rdp.openRdp({ host: "10.0.0.9", port: vnc ? 5900 : 3389, user: "", password: "", name: nom, vnc });
  const id = [...rdp.rdpSessions.keys()].at(-1)!;
  const ws = FauxWebSocket.toutes.at(-1)!;
  ws.recoit(1, ...u16(1280), ...u16(800));
  await pause();
  ws.envoyes = [];
  return { id, ws, canvas: rdp.rdpSessions.get(id)!.canvas };
}

beforeAll(async () => {
  window.__AVASH_LANGUE = "fr";
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FauxWebSocket;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class { observe() {} disconnect() {} };
  HTMLCanvasElement.prototype.getContext = (() => ({ putImageData: vi.fn(), drawImage: vi.fn() })) as unknown as typeof HTMLCanvasElement.prototype.getContext;
  window.matchMedia = (() => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
  rdp = await import("./rdp");
  vue = await import("./vue-partagee");
  ({ state } = await import("./etat"));
  i18n = await import("./i18n");
});

beforeEach(() => {
  for (const id of [...rdp.rdpSessions.keys()]) rdp.closeRdp(id);
  FauxWebSocket.toutes = [];
  onglets.liste = [];
  onglets.activer = (o) => { if (o.kind === "rdp") rdp.focusRdp(o.id); else { state.active = o.id; vue.appliquerVue(); } };
  presse.texte = "";
  invoke.mockReset();
  invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_open" ? { port: 4000, token: "jeton" } : []));
  for (const f of [presse.readText, presse.writeText, avis.notify, avis.notifyErreur, dialogues.askConfirm]) f.mockClear();
});

describe("déposer des fichiers", () => {
  /** La zone centrale fait 1600×900, coupée au milieu ; le panneau SFTP, 300 à droite. */
  const enPlace = () => vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const [x, l] = this.classList.contains("gauche") ? [0, 800] : this.classList.contains("droit") ? [800, 800] : this.id === "sftp-panel" ? [1600, 300] : [0, 0];
    return { x, y: 40, left: x, top: 40, right: x + l, bottom: 940, width: l, height: 900 } as DOMRect;
  });
  const deposer = async (x: number, y: number) => {
    for (const f of depots) f({ payload: { type: "drop", paths: ["/home/moi/contrat.pdf"], position: { x, y } } });
    await pause();
  };
  const envois = () => invoke.mock.calls.filter((c) => c[0] === "sftp_upload").map((c) => (c[1] as { id: number }).id);

  /** Un terminal SSH, réduit à ce que la vue et SFTP lisent. */
  function terminal(id: number): void {
    const element = document.createElement("div");
    document.getElementById("terminal")!.appendChild(document.createElement("div")).append(element);
    state.sessions.set(id, { id, alias: "srv", term: { element, focus: vi.fn() }, tab: document.createElement("div"), fit: { fit: vi.fn() }, etat: "live", sftpPath: "/srv" } as never);
  }

  let rect: { mockRestore: () => void } | undefined;
  afterEach(() => {
    if (vue.vuePartagee()) vue.basculerPartage();
    rect?.mockRestore();
    state.sessions.clear();
    vi.unstubAllGlobals();
    delete (navigator as unknown as { userAgentData?: unknown }).userAgentData;
  });

  it("en_vue_partagee_ils_vont_au_volet_sous_le_pointeur", async () => {
    const b = await ouvrir("droite");
    const a = await ouvrir("gauche");
    onglets.liste = [{ kind: "rdp", id: a.id }, { kind: "rdp", id: b.id }];
    vue.basculerPartage();
    rect = enPlace();
    await deposer(1400, 400);
    expect(de(a.ws, 19)).toHaveLength(0);
    expect(de(b.ws, 19).map(texteDe)).toEqual(['["/home/moi/contrat.pdf"]']);
    expect(state.active).toBe(b.id);
    await deposer(10, 400);
    expect(de(a.ws, 19)).toHaveLength(1);
    // Entre les onglets et les volets : personne n'est visé, rien ne part.
    await deposer(1400, 10);
    expect(de(a.ws, 19)).toHaveLength(1);
    expect(de(b.ws, 19)).toHaveLength(1);
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("volets"));
  });

  it("la_position_n_est_en_pixels_physiques_que_sous_windows", async () => {
    const b = await ouvrir("droite");
    const a = await ouvrir("gauche");
    onglets.liste = [{ kind: "rdp", id: a.id }, { kind: "rdp", id: b.id }];
    vue.basculerPartage();
    rect = enPlace();
    vi.stubGlobal("devicePixelRatio", 2);
    // GTK et macOS : déjà les coordonnées de la page, à toute échelle.
    expect(vue.ongletDuDepot({ x: 1000, y: 400 })?.id).toBe(b.id);
    Object.defineProperty(navigator, "userAgentData", { value: { platform: "Windows" }, configurable: true });
    expect(vue.ongletDuDepot({ x: 1000, y: 400 })?.id).toBe(a.id);
    expect(vue.ongletDuDepot({ x: 2000, y: 400 })?.id).toBe(b.id);
    expect(vue.ongletDuDepot(undefined)).toBeNull();
  });

  it("un_terminal_et_un_bureau_cote_a_cote_ne_se_les_prennent_pas", async () => {
    const b = await ouvrir("droite");
    terminal(900);
    state.active = 900;
    document.getElementById("terminal-empty")!.style.display = "none";
    onglets.liste = [{ kind: "ssh", id: 900 }, { kind: "rdp", id: b.id }];
    vue.basculerPartage();
    rect = enPlace();
    // Le survol n'ouvre pas le panneau : il déplacerait les volets.
    for (const f of depots) f({ payload: { type: "over", paths: [], position: { x: 1400, y: 400 } } });
    expect(document.getElementById("sftp-panel")!.classList.contains("open")).toBe(false);
    await deposer(1400, 400);
    expect(de(b.ws, 19)).toHaveLength(1);
    expect(envois()).toEqual([]);
    await deposer(10, 400);
    await vi.waitFor(() => expect(envois()).toEqual([900]));
    expect(de(b.ws, 19)).toHaveLength(1);
    // Sur le panneau, à côté des volets : la session active, dont il montre les fichiers.
    await deposer(1700, 400);
    await vi.waitFor(() => expect(envois()).toEqual([900, 900]));
  });

  it("sans_vue_partagee_ils_vont_a_l_onglet_actif_ou_qu_on_les_lache", async () => {
    const a = await ouvrir("seul");
    await deposer(3, 3);
    expect(de(a.ws, 19)).toHaveLength(1);
    expect(avis.notifyErreur).not.toHaveBeenCalled();
  });

  it("un_bureau_vnc_n_en_prend_pas_et_le_dit", async () => {
    const v = await ouvrir("v", true);
    expect(rdp.bureauPrendDesFichiers()).toBe(false);
    await deposer(3, 3);
    expect(de(v.ws, 19)).toHaveLength(0);
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("VNC"));
    await ouvrir("r");
    expect(rdp.bureauPrendDesFichiers()).toBe(true);
  });
});

describe("textes trop longs pour le presse-papiers", () => {
  const MIO = 1 << 20;

  it("le_texte_du_poste_s_arrete_a_la_borne_et_se_dit_une_fois_par_texte", async () => {
    const a = await ouvrir("a");
    presse.texte = "x".repeat(16 * MIO + 1);
    clic(a.canvas);
    await pause(20);
    clic(a.canvas);
    await pause(20);
    expect(de(a.ws, 8)).toHaveLength(0);
    expect(avis.notifyErreur).toHaveBeenCalledTimes(1);
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("16"));
    // Un collage demandé, lui, le redit ; la touche part quand même.
    touche(a.canvas, "keydown", "v", "KeyV", { ctrlKey: true });
    await vi.waitFor(() => expect(de(a.ws, 4)).toHaveLength(1));
    expect(de(a.ws, 8)).toHaveLength(0);
    expect(avis.notifyErreur).toHaveBeenCalledTimes(2);
    // À la borne même, il part.
    presse.texte = "x".repeat(16 * MIO);
    clic(a.canvas);
    await vi.waitFor(() => expect(de(a.ws, 8).map((m) => m.length)).toEqual([16 * MIO + 1]));
  });

  it("en_vnc_rien_ne_part_au_focus_et_le_collage_le_dit", async () => {
    presse.texte = "é".repeat(8 * MIO + 1);
    const v = await ouvrir("v", true);
    v.ws.onopen!();
    rdp.focusRdp(v.id);
    await pause(650);
    expect(de(v.ws, 8)).toHaveLength(0);
    expect(avis.notifyErreur).not.toHaveBeenCalled();
    touche(v.canvas, "keydown", "v", "KeyV", { ctrlKey: true });
    expect(de(v.ws, 22)).toHaveLength(0);
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("Collage écarté"));
  });

  it("une_copie_distante_ecartee_par_le_processus_se_dit_dans_les_deux_langues", async () => {
    const a = await ouvrir("a");
    a.ws.recoit(27);
    expect(avis.notifyErreur).toHaveBeenLastCalledWith(expect.stringContaining("trop volumineux"));
    i18n.setLangue("en");
    a.ws.recoit(27);
    i18n.setLangue("fr");
    expect(avis.notifyErreur).toHaveBeenLastCalledWith(expect.stringContaining("too large"));
    localStorage.setItem("avash.rdp.clipboard", "0");
    a.ws.recoit(27);
    localStorage.removeItem("avash.rdp.clipboard");
    expect(avis.notifyErreur).toHaveBeenCalledTimes(2);
  });
});

describe("copier dans un bureau puis changer d'onglet", () => {
  it("la_copie_suit_un_geste_recent_meme_onglet_quitte", async () => {
    const a = await ouvrir("a");
    presse.texte = "vieux texte";
    touche(a.canvas, "keydown", "c", "KeyC", { ctrlKey: true });
    const v = await ouvrir("b", true);
    await pause(10);
    a.ws.recoitTexte(8, "X");
    await vi.waitFor(() => expect(presse.texte).toBe("X"));
    // Le bureau VNC passé devant avait mémorisé l'ancien texte.
    await vi.waitFor(() => expect(de(v.ws, 8).map(texteDe).at(-1)).toBe("X"));
  });

  it("une_copie_retenue_n_ecrase_pas_un_texte_plus_recent_du_poste", async () => {
    const a = await ouvrir("a");
    await ouvrir("b");
    presse.texte = "vieux texte";
    a.ws.recoitTexte(8, "X");
    await pause();
    expect(presse.texte).toBe("vieux texte");
    presse.texte = "Y";
    rdp.focusRdp(a.id);
    await pause();
    expect(presse.texte).toBe("Y");
    // Et c'est lui que Ctrl+V colle là-bas.
    touche(a.canvas, "keydown", "v", "KeyV", { ctrlKey: true });
    await vi.waitFor(() => expect(de(a.ws, 4)).toHaveLength(1));
    expect(de(a.ws, 8).map(texteDe)).toEqual(["Y"]);
  });

  it("une_copie_retenue_s_applique_si_le_poste_n_a_rien_copie_depuis", async () => {
    const a = await ouvrir("a", true);
    await ouvrir("b");
    presse.texte = "vieux texte";
    a.ws.recoitTexte(8, "X");
    await pause();
    rdp.focusRdp(a.id);
    await pause(10);
    expect(presse.texte).toBe("X");
    // Déjà là-bas : le coller ne renvoie rien, surtout pas l'ancien.
    touche(a.canvas, "keydown", "v", "KeyV", { ctrlKey: true });
    expect(de(a.ws, 22)).toHaveLength(0);
    expect(de(a.ws, 8).map(texteDe)).not.toContain("vieux texte");
  });
});

describe("recevoir des fichiers", () => {
  const lot = (chemin: string) => ({ octets: 5, fichiers: [{ chemin, taille: 5, dossier: false }] });
  const accepter = () => invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_recevoir_fichiers" ? true : undefined));

  it("une_liste_arrivee_avant_le_refus_de_la_precedente_reste_a_recevoir", async () => {
    const a = await ouvrir("a");
    const s = rdp.rdpSessions.get(a.id)!;
    accepter();
    a.ws.recoitJson(15, lot("film.mkv"));
    await rdp.recevoirFichiers(a.id);
    a.ws.recoitJson(15, lot("note.txt"));
    a.ws.recoitJson(18, { sens: "reception", fichiers: 0, octets: 0, erreurs: ["réception non accordée"] });
    await pause();
    expect(s.fichiers?.fichiers[0].chemin).toBe("note.txt");
    expect(s.badge!.hidden).toBe(false);
    // Rien reçu : aucune boîte ne propose d'ouvrir un dossier.
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    await rdp.recevoirFichiers(a.id);
    expect(de(a.ws, 16)).toHaveLength(2);
  });

  it("un_refus_quitte_en_cours", async () => {
    const a = await ouvrir("a");
    const s = rdp.rdpSessions.get(a.id)!;
    accepter();
    a.ws.recoitJson(15, lot("film.mkv"));
    await rdp.recevoirFichiers(a.id);
    expect(s.reception).toBe(true);
    a.ws.recoitJson(18, { sens: "reception", fichiers: 0, octets: 0, erreurs: ["le bureau distant a copié autre chose entre-temps"] });
    expect(s.reception).toBe(false);
    expect(s.badge!.hidden).toBe(true);
  });

  it("une_copie_changee_pendant_la_boite_ne_demande_rien", async () => {
    const a = await ouvrir("a");
    a.ws.recoitJson(15, lot("film.mkv"));
    let repondre: (v: boolean) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_recevoir_fichiers" ? new Promise((r) => { repondre = r; }) : Promise.resolve(undefined));
    const attente = rdp.recevoirFichiers(a.id);
    a.ws.recoitJson(15, lot("note.txt"));
    repondre(true);
    await attente;
    expect(de(a.ws, 16)).toHaveLength(0);
    expect(rdp.rdpSessions.get(a.id)!.fichiers?.fichiers[0].chemin).toBe("note.txt");
    expect(avis.notifyErreur).toHaveBeenCalledTimes(1);
  });
});

describe("clavier d'un bureau", () => {
  it.each([["azerty", "KeyV"], ["bépo", "KeyU"], ["dvorak", "Period"]])("ctrl_v_transmet_le_texte_du_poste_en_%s", async (_nom, code) => {
    presse.texte = "texte du poste";
    const r = await ouvrir("r");
    touche(r.canvas, "keydown", "v", code, { ctrlKey: true });
    await vi.waitFor(() => expect(r.ws.envoyes.map((m) => m[0]).filter((c) => c !== 5)).toEqual([8, 4]));
    const v = await ouvrir("v", true);
    rdp.focusRdp(v.id);
    await pause(10);
    v.ws.envoyes = [];
    touche(v.canvas, "keydown", "v", code, { ctrlKey: true });
    expect(v.ws.envoyes[0]).toEqual(new Uint8Array([22]));
  });

  it("en_vnc_la_place_du_v_ne_colle_pas_quand_elle_donne_une_autre_lettre", async () => {
    presse.texte = "texte du poste";
    const v = await ouvrir("v", true);
    rdp.focusRdp(v.id);
    await pause(10);
    touche(v.canvas, "keydown", "k", "KeyV", { ctrlKey: true }); // Dvorak
    expect(de(v.ws, 22)).toHaveLength(0);
    touche(v.canvas, "keydown", "м", "KeyV", { ctrlKey: true }); // russe
    expect(de(v.ws, 22)).toHaveLength(1);
  });

  it("ce_qu_on_tape_pendant_une_reprise_ne_se_rejoue_pas_dans_la_session_neuve", async () => {
    const a = await ouvrir("a");
    a.ws.recoit(23);
    a.ws.envoyes = [];
    touche(a.canvas, "keydown", "a", "KeyA");
    touche(a.canvas, "keyup", "a", "KeyA");
    clic(a.canvas);
    await pause(20);
    expect(a.ws.envoyes.filter((m) => m[0] === 2 || m[0] === 4)).toEqual([]);
    a.ws.recoit(1, ...u16(1280), ...u16(800));
    touche(a.canvas, "keydown", "b", "KeyB");
    expect(de(a.ws, 4)).toHaveLength(1);
  });

  it("ctrl_enfonce_avant_le_clic_l_accompagne_et_se_relache_avec_lui", async () => {
    const CTRL = 0x1d;
    const a = await ouvrir("a");
    clic(a.canvas, { ctrlKey: true });
    expect(a.ws.envoyes.map((m) => [m[0], m[1], m[0] === 4 ? m[3] : m[2]])).toEqual([[4, CTRL, 1], [2, 0, 1]]);
    // Un second clic ne le renfonce pas ; la touche de droite le relâche aussi.
    clic(a.canvas, { ctrlKey: true });
    expect(de(a.ws, 4)).toHaveLength(1);
    touche(a.canvas, "keyup", "Control", "ControlRight");
    expect(de(a.ws, 4).filter((m) => m[1] === CTRL && m[3] === 0).length).toBeGreaterThan(0);
    a.ws.envoyes = [];
    clic(a.canvas);
    expect(de(a.ws, 4)).toEqual([]);
    // Enfoncé dans le bureau, il n'est pas doublé ; AltGr n'est pas un Ctrl.
    touche(a.canvas, "keydown", "Control", "ControlLeft", { ctrlKey: true });
    clic(a.canvas, { ctrlKey: true });
    expect(de(a.ws, 4)).toHaveLength(1);
    const v = await ouvrir("v", true);
    clic(v.canvas, { ctrlKey: true, altKey: true });
    expect(de(v.ws, 14)).toEqual([]);
    clic(v.canvas, { ctrlKey: true });
    expect(de(v.ws, 14)).toHaveLength(1);
  });

  it("une_disposition_sans_equivalent_se_dit_une_fois", async () => {
    const a = await ouvrir("a");
    a.ws.recoitTexte(28, "us(workman)");
    const b = await ouvrir("b");
    b.ws.recoitTexte(28, "us(workman)");
    expect(avis.notify).toHaveBeenCalledTimes(1);
    expect(avis.notify).toHaveBeenCalledWith(expect.stringMatching(/us\(workman\).*AVASH_RDP_LAYOUT/), "attention");
  });
});

describe("taille d'un bureau que le serveur plafonne", () => {
  const zone = { width: 1600, height: 900, left: 0, top: 0 };
  /** Un bureau en 1280×720 dans une zone de 1600×900, horloge arrêtée. */
  async function plafonne(essai: (ws: FauxWebSocket) => void): Promise<void> {
    const { ws } = await ouvrir("t");
    const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(() => ({ ...zone }) as DOMRect);
    vi.useFakeTimers();
    try {
      ws.recoit(1, ...u16(1280), ...u16(720));
      essai(ws);
    } finally {
      vi.useRealTimers();
      rect.mockRestore();
      zone.width = 1600;
    }
  }
  const tailles = (ws: FauxWebSocket) => de(ws, 5).map((m) => m[1] | (m[2] << 8));

  it("il_repond_par_la_sienne_une_seule_relance_puis_rien", async () => {
    await plafonne((ws) => {
      for (let i = 0, vus = 0; i < 600; i++) {
        vi.advanceTimersByTime(100);
        if (tailles(ws).length > vus) { vus = tailles(ws).length; ws.recoit(1, ...u16(1280), ...u16(720)); }
      }
      expect(tailles(ws)).toEqual([1600, 1600]);
    });
  });

  it("il_ne_repond_pas_les_relances_s_espacent_et_s_arretent", async () => {
    await plafonne((ws) => {
      vi.advanceTimersByTime(4000);
      expect(tailles(ws)).toHaveLength(2); // canal pas encore prêt : 3 s, comme avant
      vi.advanceTimersByTime(600_000);
      expect(tailles(ws)).toHaveLength(6);
    });
  });

  it("une_fenetre_qui_bouge_redemande_sans_attendre_les_relances", async () => {
    await plafonne((ws) => {
      vi.advanceTimersByTime(25_000); // entre deux relances espacées
      zone.width = 1400;
      const s = [...rdp.rdpSessions.values()].at(-1)!;
      s.syncSize!();
      vi.advanceTimersByTime(3500);
      expect(tailles(ws).at(-1)).toBe(1400);
    });
  });

  it("la_reponse_a_une_demande_remplacee_ne_vaut_pas_refus_de_la_suivante", async () => {
    await plafonne((ws) => {
      vi.advanceTimersByTime(200);
      expect(tailles(ws)).toEqual([1600]);
      zone.width = 1400;
      vi.advanceTimersByTime(3000); // sans réponse : la nouvelle taille part
      expect(tailles(ws)).toEqual([1600, 1400]);
      ws.recoit(1, ...u16(1600), ...u16(900)); // réponse tardive à la première
      vi.advanceTimersByTime(3100);
      expect(tailles(ws)).toEqual([1600, 1400, 1400]);
    });
  });

  it("apres_une_reprise_la_taille_se_redemande", async () => {
    await plafonne((ws) => {
      vi.advanceTimersByTime(600_000);
      const avant = tailles(ws).length;
      ws.recoit(23);
      vi.advanceTimersByTime(10_000);
      expect(tailles(ws)).toHaveLength(avant); // rien pendant la reprise
      ws.recoit(1, ...u16(1280), ...u16(720));
      vi.advanceTimersByTime(200);
      expect(tailles(ws)).toHaveLength(avant + 1);
    });
  });
});
