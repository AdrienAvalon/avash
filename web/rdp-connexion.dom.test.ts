// @vitest-environment jsdom
// Onglets de bureau distant (RDP, VNC) : leur connexion, leurs messages et
// leur état. Monté avec une
// WebSocket factice, comme rdp-diagnostic-ordre.dom.test.ts.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
const presse = vi.hoisted(() => ({ readText: vi.fn(() => Promise.resolve("")), writeText: vi.fn(() => Promise.resolve()) }));
const dialogue = vi.hoisted(() => ({ open: vi.fn() }));
const dialogues = vi.hoisted(() => ({ askPassword: vi.fn(), askConfirm: vi.fn(() => Promise.resolve(false)) }));
const avis = vi.hoisted(() => ({ notify: vi.fn(), notifyErreur: vi.fn() }));
const principal = vi.hoisted(() => ({
  loadHosts: vi.fn(), renderHosts: vi.fn(), rafraichirLignes: vi.fn(), moveHostTo: vi.fn(), setupFolderDrop: vi.fn(),
  closeSession: vi.fn(), focusSession: vi.fn(), openSession: vi.fn(),
}));

// Les tunnels se relisent toutes les cinq secondes : sur une machine chargée, la
// minuterie tombe au milieu d'un essai, et le cœur rend toujours des listes.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => (cmd.startsWith("tunnel_") ? Promise.resolve([]) : invoke(cmd, args)),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }) }));
// La fenêtre : `isMinimized` et ses deux événements sont pilotés par les tests
// de la pause.
const fenetre = vi.hoisted(() => ({
  reduite: false,
  ecouteurs: [] as (() => void)[],
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    setFullscreen: () => Promise.resolve(),
    isMinimized: () => Promise.resolve(fenetre.reduite),
    onResized: (f: () => void) => { fenetre.ecouteurs.push(f); return Promise.resolve(() => {}); },
    onCloseRequested: () => Promise.resolve(() => {}), onFocusChanged: (f: () => void) => { fenetre.ecouteurs.push(f); return Promise.resolve(() => {}); },
  }),
}));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => presse);
vi.mock("./main", () => principal);
vi.mock("./dialogues", () => dialogues);
vi.mock("./notifications", () => avis);
vi.mock("./verrous", () => ({ currentLocks: () => Promise.resolve(null) }));
vi.mock("./raccourcis", () => ({ orderedTabs: () => [], focusTab: vi.fn(), fermerOnglet: vi.fn(), devant: () => ({ remettre: vi.fn() }) }));
vi.mock("./onglets-restauration", () => ({ majMemoireOnglets: vi.fn() }));
vi.mock("./dossiers", () => ({ openMoveModal: vi.fn() }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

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
  /** Un message du processus de bureau distant. */
  recoit(...octets: number[]): void { this.onmessage!({ data: new Uint8Array(octets).buffer }); }
  recoitJson(code: number, v: unknown): void {
    const corps = new TextEncoder().encode(JSON.stringify(v));
    const m = new Uint8Array(1 + corps.length);
    m[0] = code;
    m.set(corps, 1);
    this.onmessage!({ data: m.buffer });
  }
}

const contexte = { putImageData: vi.fn(), drawImage: vi.fn() };
const u16 = (n: number) => [n & 0xff, (n >> 8) & 0xff];
const pause = (ms = 0) => new Promise((r) => setTimeout(r, ms));
const de = (ws: FauxWebSocket, code: number) => ws.envoyes.filter((m) => m[0] === code);
const appels = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd);

type Rdp = typeof import("./rdp");
let rdp: Rdp;
let state: typeof import("./etat").state;

/** Ouvre un bureau et rend sa WebSocket, une fois `rdp_open` répondu. */
async function ouvrir(hostId = "b1", nom = "bureau-1"): Promise<{ id: number; ws: FauxWebSocket }> {
  await rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId, name: nom });
  const id = [...rdp.rdpSessions.keys()].at(-1)!;
  return { id, ws: FauxWebSocket.toutes.at(-1)! };
}

beforeAll(async () => {
  window.__AVASH_LANGUE = "fr"; // jsdom annonce en-US : les textes attendus sont français
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FauxWebSocket;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = class { observe() {} disconnect() {} };
  (globalThis as unknown as { ImageData: unknown }).ImageData = class { constructor(public data: Uint8ClampedArray, public width: number, public height: number) {} };
  HTMLCanvasElement.prototype.getContext = (() => contexte) as unknown as typeof HTMLCanvasElement.prototype.getContext;
  window.matchMedia = ((): MediaQueryList =>
    ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  document.body.innerHTML = corpsIndex();
  rdp = await import("./rdp");
  state = (await import("./etat")).state;
});

beforeEach(() => {
  for (const id of [...rdp.rdpSessions.keys()]) rdp.closeRdp(id);
  FauxWebSocket.toutes = [];
  invoke.mockReset();
  invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_open" ? { port: 4000, token: "jeton" } : undefined));
  for (const f of [...Object.values(presse), ...Object.values(dialogues), ...Object.values(avis), principal.rafraichirLignes, dialogue.open, contexte.putImageData]) f.mockClear();
});

describe("état d'un bureau", () => {
  it("la_pastille_rdp_s_eteint_quand_la_websocket_se_ferme", async () => {
    // La pastille suit l'état, pas la seule présence de la session : une
    // coupure serveur ne la laisse pas verte.
    const { id, ws } = await ouvrir("b1");
    expect(rdp.etatBureau("b1")).toBe("connecting");
    ws.recoit(1, ...u16(1280), ...u16(800));
    expect(rdp.etatBureau("b1")).toBe("live");
    expect(principal.rafraichirLignes).toHaveBeenLastCalledWith(["rdp:b1"]);
    principal.rafraichirLignes.mockClear();
    ws.onclose!();
    expect(rdp.etatBureau("b1")).toBe("");
    expect(rdp.rdpSessions.get(id)!.etat).toBe("closed");
    expect(principal.rafraichirLignes).toHaveBeenCalledWith(["rdp:b1"]);
    expect(rdp.rdpSessions.get(id)!.tab.querySelector(".state")!.className).toBe("state closed");
  });

  // La pastille d'un bureau a une infobulle, comme celle d'un terminal.
  it("la_pastille_d_un_bureau_dit_son_etat_en_infobulle", async () => {
    const { id, ws } = await ouvrir("b3");
    const pastille = () => rdp.rdpSessions.get(id)!.tab.querySelector<HTMLElement>(".state")!;
    ws.recoit(1, ...u16(1280), ...u16(800));
    expect(pastille().title).toBe("Connectée");
    ws.onclose!();
    expect(pastille().title).toBe("Session terminée");
  });

  it("une_reprise_repasse_l_onglet_en_connexion", async () => {
    // Pendant une redirection ou une reprise du canal graphique, le processus
    // refait toute la connexion après un premier [1] : l'onglet le dit au lieu
    // de rester « connecté » sur un canvas noir.
    const { id, ws } = await ouvrir("b2");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const onglet = rdp.rdpSessions.get(id)!;
    ws.recoit(23);
    expect(onglet.etat).toBe("connecting");
    expect(onglet.tab.querySelector(".state")!.className).toBe("state connecting");
    const incrustation = onglet.canvas.parentElement!.querySelector(".rdp-connexion");
    expect(incrustation?.textContent).toContain("Reprise de la connexion");
    ws.recoit(1, ...u16(1280), ...u16(800));
    expect(onglet.etat).toBe("live");
    expect(onglet.canvas.parentElement!.querySelector(".rdp-connexion")).toBeNull();
  });

  it("une_incrustation_dit_que_la_connexion_est_en_cours", async () => {
    // Un bureau en connexion (TLS, NLA, repli TLS hérité : des secondes)
    // montre une incrustation, pas un rectangle noir.
    let repondre: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise((r) => { repondre = r; }) : Promise.resolve(undefined));
    const ouverture = rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "b3", name: "lent" });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const zone = rdp.rdpSessions.get(id)!.canvas.parentElement!;
    const incrustation = zone.querySelector(".rdp-connexion")!;
    expect(incrustation.textContent).toContain("Connexion à");
    expect(incrustation.textContent).toContain("lent");
    repondre({ port: 4000, token: "jeton" });
    await ouverture;
    expect(zone.querySelector(".rdp-connexion")).not.toBeNull(); // pas avant [1]
    FauxWebSocket.toutes.at(-1)!.recoit(1, ...u16(1280), ...u16(800));
    expect(zone.querySelector(".rdp-connexion")).toBeNull();
  });

  it("une_coupure_annule_les_minuteurs_de_redimensionnement", async () => {
    // Le rejeu de 120 ms posé par [1] est annulé à la coupure : `sendResize`
    // relirait sinon la taille d'un onglet mort.
    const { ws } = await ouvrir("b5");
    vi.useFakeTimers();
    try {
      ws.recoit(1, ...u16(1280), ...u16(800));
      const mesure = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
      ws.onclose!();
      vi.advanceTimersByTime(5000);
      expect(mesure).not.toHaveBeenCalled();
      mesure.mockRestore();
    } finally {
      vi.useRealTimers();
    }
  });

  it("annuler_depuis_l_incrustation_ferme_l_onglet", () => {
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise(() => {}) : Promise.resolve(undefined));
    void rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "b4", name: "lent" });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const zone = rdp.rdpSessions.get(id)!.canvas.parentElement!;
    zone.querySelector<HTMLButtonElement>('.rdp-connexion [data-act="annuler"]')!.click();
    expect(rdp.rdpSessions.has(id)).toBe(false);
    expect(appels("rdp_close")).toEqual([["rdp_close", { id }]]);
  });
});

describe("messages du bureau", () => {
  it("le_presse_papiers_d_un_bureau_en_arriere_plan_attend_son_focus", async () => {
    // Un bureau hostile en arrière-plan ne doit pas écraser le presse-papiers.
    const a = await ouvrir("pa");
    const b = await ouvrir("pb");
    expect(state.active).toBe(b.id);
    a.ws.recoit(8, ...new TextEncoder().encode("rm -rf ~"));
    await pause();
    expect(presse.writeText).not.toHaveBeenCalled();
    b.ws.recoit(8, ...new TextEncoder().encode("ls"));
    await pause();
    expect(presse.writeText).toHaveBeenLastCalledWith("ls");
    rdp.focusRdp(a.id);
    await pause();
    expect(presse.writeText).toHaveBeenLastCalledWith("rm -rf ~");
    expect(presse.writeText).toHaveBeenCalledTimes(2);
  });

  it("un_json_de_forme_inattendue_n_empeche_pas_la_trame_suivante", async () => {
    // `[15]` + `null` ne doit pas lever dans `onmessage`.
    const { ws } = await ouvrir("j1");
    ws.recoit(15, ...new TextEncoder().encode("null"));
    ws.recoit(15, ...new TextEncoder().encode('{"fichiers":"a.txt"}'));
    ws.recoit(2, ...u16(0), ...u16(0), ...u16(1), ...u16(1), 1, 2, 3, 255);
    expect(contexte.putImageData).toHaveBeenCalledTimes(1);
    // L'accusé de rendu compte les images depuis l'ouverture ; une trame
    // incomplète compte aussi, le processus l'attend.
    expect(ws.envoyes.at(-1)).toEqual(new Uint8Array([6, 1, 0, 0, 0]));
    ws.recoit(2, ...u16(0), ...u16(0), ...u16(1), ...u16(1), 1);
    expect(ws.envoyes.at(-1)).toEqual(new Uint8Array([6, 2, 0, 0, 0]));
  });

  it("une_liste_de_fichiers_copies_trop_longue_reste_bornee_dans_la_pastille", async () => {
    const { id, ws } = await ouvrir("j2");
    ws.recoitJson(17, { fichier: "x".repeat(5000), fait: 1, total: 2, termines: 0, nombre: 1 });
    const pastille = rdp.rdpSessions.get(id)!.badge!;
    expect(pastille.hidden).toBe(false);
    expect(pastille.textContent!.length).toBeLessThan(400);
  });
});

describe("connexion d'un bureau enregistré", () => {
  it("un_echec_de_memorisation_du_mot_de_passe_rdp_est_notifie", async () => {
    // « Mémoriser » coché, trousseau en panne : l'échec se dit, sans quoi le
    // mot de passe serait redemandé sans raison apparente.
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_known") return Promise.resolve(false);
      if (cmd === "rdp_password_save") return Promise.reject(new Error("Secret Service absent"));
      return Promise.resolve(cmd === "rdp_open" ? { port: 4000, token: "jeton" } : undefined);
    });
    dialogues.askPassword.mockResolvedValue({ password: "secret", remember: true });
    await rdp.connectRdpSaved({ id: "m1", name: "bureau", host: "10.0.0.9", port: 3389, user: "moi", width: 0, height: 0, folder: "" });
    // La mémorisation attend que le bureau accepte la session.
    expect(appels("rdp_password_save")).toHaveLength(0);
    FauxWebSocket.toutes.at(-1)!.recoit(1, ...u16(1280), ...u16(800));
    await vi.waitFor(() => expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("Secret Service absent")));
    // Non mémorisé : le mot de passe saisi reste celui de la connexion.
    expect((appels("rdp_open")[0] as unknown[])[1]).toMatchObject({ password: "secret" });
    expect(rdp.rdpSessions.get([...rdp.rdpSessions.keys()].at(-1)!)!.target!.password).toBe("secret");
  });

  it("un_mot_de_passe_rdp_refuse_n_est_pas_memorise", async () => {
    // Saisie erronée avec « mémoriser » : le bureau refuse, rien ne rejoint
    // le trousseau (il serait renvoyé d'office à chaque connexion).
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_known") return Promise.resolve(false);
      if (cmd === "rdp_open") return Promise.reject(new Error("InvalidToken: STATUS_LOGON_FAILURE"));
      return Promise.resolve(undefined);
    });
    dialogues.askPassword.mockResolvedValue({ password: "faux", remember: true });
    await rdp.connectRdpSaved({ id: "m2", name: "bureau", host: "10.0.0.9", port: 3389, user: "moi", width: 0, height: 0, folder: "" });
    await pause(10);
    expect(appels("rdp_password_save")).toHaveLength(0);
  });

  it("un_mot_de_passe_rdp_accepte_est_memorise_puis_quitte_l_onglet", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_known") return Promise.resolve(false);
      return Promise.resolve(cmd === "rdp_open" ? { port: 4000, token: "jeton" } : undefined);
    });
    dialogues.askPassword.mockResolvedValue({ password: "bon", remember: true });
    await rdp.connectRdpSaved({ id: "m3", name: "bureau", host: "10.0.0.9", port: 3389, user: "moi", width: 0, height: 0, folder: "" });
    FauxWebSocket.toutes.at(-1)!.recoit(1, ...u16(1280), ...u16(800));
    await vi.waitFor(() => expect(appels("rdp_password_save")).toEqual([["rdp_password_save", { host: "10.0.0.9", port: 3389, user: "moi", password: "bon", protocole: "rdp" }]]));
    await vi.waitFor(() => expect(rdp.rdpSessions.get([...rdp.rdpSessions.keys()].at(-1)!)!.target!.password).toBe(""));
    // Un second [1] (reprise) ne réécrit rien.
    FauxWebSocket.toutes.at(-1)!.recoit(1, ...u16(1280), ...u16(800));
    await pause(0);
    expect(appels("rdp_password_save")).toHaveLength(1);
  });

  it("la_boite_de_mot_de_passe_d_un_bureau_dit_toujours_le_port_meme_par_defaut", async () => {
    // L'utilisateur relit dans cette boîte à
    // qui part son mot de passe ; le port n'y est jamais tu, défaut compris.
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_password_known" ? false : undefined));
    dialogues.askPassword.mockResolvedValue(null);
    await rdp.connectRdpSaved({ id: "m1", name: "bureau", host: "10.0.0.9", port: 3389, user: "moi", width: 0, height: 0, folder: "" });
    await rdp.connectRdpSaved({ id: "v1", name: "vm", host: "10.0.0.8", port: 5900, user: "", width: 0, height: 0, folder: "", protocole: "vnc" });
    expect(dialogues.askPassword.mock.calls.map((c) => c[0])).toEqual(["moi@10.0.0.9:3389", "10.0.0.8:5900"]);
  });

  it("l_onglet_d_un_bureau_direct_tait_le_port_par_defaut_et_garde_les_autres", async () => {
    // L'onglet d'une connexion directe montre un port non standard : deux
    // bureaux sur la même adresse se distinguent.
    invoke.mockImplementation((cmd: string) => (cmd === "rdp_open" ? new Promise(() => {}) : Promise.resolve(undefined)));
    void rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "x" });
    void rdp.openRdp({ host: "10.0.0.9", port: 3390, user: "moi", password: "x" });
    await pause();
    const libelles = [...document.querySelectorAll("#tabs .tab .label")].map((e) => e.textContent).slice(-2);
    expect(libelles).toEqual(["moi@10.0.0.9", "moi@10.0.0.9:3390"]);
  });

  it("la_raison_d_un_repli_sans_nla_est_nettoyee_avant_la_confirmation", async () => {
    // La raison vient du serveur : ses retours à la ligne ne doivent pas
    // repousser les boutons hors de l'écran.
    invoke.mockImplementation((cmd: string) =>
      cmd === "rdp_open" ? Promise.reject(new Error("[AVASH_RDP_SANS_NLA] pas de NLA\n\n\n\n\x1b[2Jici")) : Promise.resolve(undefined));
    await rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", name: "vieux" });
    const texte = String((dialogues.askConfirm.mock.calls[0] as unknown[])[0]);
    const titre = texte.split("\n\n")[0];
    expect(titre).toBe("vieux — pas de NLA [2Jici");
  });

  it("la_raison_connue_d_un_repli_sans_nla_suit_la_langue_de_l_interface", async () => {
    // Le processus RDP écrit en français ; la boîte, elle, suit l'interface.
    const i18n = await import("./i18n");
    i18n.setLangue("en");
    try {
      invoke.mockImplementation((cmd: string) =>
        cmd === "rdp_open"
          ? Promise.reject(new Error("[AVASH_RDP_SANS_NLA] Ce serveur n'accepte pas l'authentification réseau (NLA) et exige un simple canal TLS."))
          : Promise.resolve(undefined));
      await rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", name: "bureau" });
      const texte = String((dialogues.askConfirm.mock.calls[0] as unknown[])[0]);
      expect(texte.split("\n\n")[0]).toBe("bureau — This server does not accept network level authentication (NLA) and requires a plain TLS channel.");
    } finally {
      i18n.setLangue("fr");
    }
  });
});

describe("replis sans NLA et TLS hérité", () => {
  // Deux replis que la page propose elle-même par `askConfirm` : le refus ne
  // relance rien, l'accord relance avec l'option et ne s'inscrit dans la fiche
  // que pour un bureau enregistré. Un hôte par test : l'accord vaut pour le
  // lancement.
  const replis = [
    { nom: "tls_herite", marqueur: "[AVASH_RDP_TLS_HERITE] suites anciennes", option: "tlsHerite", commande: "rdp_host_set_tls_herite" },
    { nom: "sans_nla", marqueur: "[AVASH_RDP_SANS_NLA] pas de NLA", option: "sansNla", commande: "rdp_host_set_sans_nla" },
  ] as const;
  let hote = 20;
  /** `rdp_open` refuse tant que l'option du repli n'est pas passée. */
  const serveur = (marqueur: string, option: string) =>
    invoke.mockImplementation((cmd: string, args?: { options?: Record<string, unknown> }) => {
      if (cmd !== "rdp_open") return Promise.resolve(undefined);
      return args?.options?.[option] ? Promise.resolve({ port: 4000, token: "jeton" }) : Promise.reject(new Error(marqueur));
    });
  const optionsDe = (appel: unknown[]) => (appel[1] as { options: Record<string, unknown> }).options;

  for (const r of replis) {
    it(`le_refus_du_repli_${r.nom}_laisse_l_onglet_ferme_et_ne_relance_pas`, async () => {
      serveur(r.marqueur, r.option);
      dialogues.askConfirm.mockResolvedValueOnce(false);
      await rdp.openRdp({ host: `10.0.1.${hote++}`, port: 3389, user: "moi", password: "", hostId: "f1", name: "ancien" });
      expect(dialogues.askConfirm).toHaveBeenCalledTimes(1);
      expect(appels("rdp_open")).toHaveLength(1);
      expect(appels(r.commande)).toHaveLength(0);
      expect(document.querySelector(".rdp-closed")).not.toBeNull();
    });

    it(`l_accord_du_repli_${r.nom}_relance_avec_l_option_et_s_inscrit_dans_la_fiche`, async () => {
      serveur(r.marqueur, r.option);
      dialogues.askConfirm.mockResolvedValueOnce(true);
      await rdp.openRdp({ host: `10.0.1.${hote++}`, port: 3389, user: "moi", password: "", hostId: "f2", name: "ancien" });
      const ouvertures = appels("rdp_open");
      expect(ouvertures).toHaveLength(2);
      expect(optionsDe(ouvertures[0])[r.option]).toBe(false);
      expect(optionsDe(ouvertures[1])[r.option]).toBe(true);
      expect(appels(r.commande)).toEqual([[r.commande, { id: "f2", valeur: true }]]);
    });

    it(`l_accord_du_repli_${r.nom}_ne_se_memorise_pas_pour_une_connexion_directe`, async () => {
      serveur(r.marqueur, r.option);
      dialogues.askConfirm.mockResolvedValueOnce(true);
      await rdp.openRdp({ host: `10.0.1.${hote++}`, port: 3389, user: "moi", password: "", name: "direct" });
      expect(appels("rdp_open")).toHaveLength(2);
      expect(appels(r.commande)).toHaveLength(0);
    });

    it(`le_repli_${r.nom}_n_est_pas_accorde_a_un_onglet_ferme_pendant_la_question`, async () => {
      serveur(r.marqueur, r.option);
      let repondre: (v: boolean) => void = () => {};
      dialogues.askConfirm.mockImplementationOnce(() => new Promise<boolean>((res) => (repondre = res)));
      const ouverture = rdp.openRdp({ host: `10.0.1.${hote++}`, port: 3389, user: "moi", password: "", hostId: "f3", name: "ferme" });
      await vi.waitFor(() => expect(dialogues.askConfirm).toHaveBeenCalledTimes(1));
      const options = (dialogues.askConfirm.mock.calls[0] as unknown[])[1] as { encoreVoulu: () => boolean };
      expect(options.encoreVoulu()).toBe(true);
      rdp.closeRdp([...rdp.rdpSessions.keys()].at(-1)!);
      expect(options.encoreVoulu()).toBe(false);
      repondre(true);
      await ouverture;
      expect(appels("rdp_open")).toHaveLength(1);
      expect(appels(r.commande)).toHaveLength(0);
    });
  }
});

describe("marqueurs du processus RDP", () => {
  // Un marqueur ne vaut qu'en tête du message d'erreur, où le processus RDP
  // l'écrit : repris au milieu d'un texte venu du serveur, il ne propose aucun
  // repli et ne demande aucune boîte native.
  const marqueurs = [
    "[AVASH_RDP_TLS_HERITE]",
    "[AVASH_RDP_SANS_NLA]",
    "[AVASH_RDP_TLS_APRES_STANDARD]",
    "[AVASH_RDP_SECURITE_STANDARD]",
    "[AVASH_VNC_CLAIR]",
  ];
  let hote = 40;
  for (const m of marqueurs) {
    it(`un_marqueur_${m}_au_milieu_du_message_ne_vaut_rien`, async () => {
      invoke.mockImplementation((cmd: string) =>
        cmd === "rdp_open"
          ? Promise.reject(new Error(`Le serveur a refusé la connexion. Il dit : « ${m} x »`))
          : Promise.resolve(false));
      await rdp.openRdp({ host: `10.0.2.${hote++}`, port: 3389, user: "moi", password: "", name: "bureau" });
      expect(dialogues.askConfirm).not.toHaveBeenCalled();
      expect(appels("rdp_open")).toHaveLength(1);
      expect(appels("rdp_accord_securite_standard")).toHaveLength(0);
      expect(appels("rdp_accord_vnc_clair")).toHaveLength(0);
      expect(document.querySelector(".rdp-closed")?.textContent).toContain("Le serveur a refusé la connexion");
      // Pas l'explication propre à `[AVASH_RDP_TLS_APRES_STANDARD]`.
      expect(document.querySelector(".rdp-closed")?.textContent).not.toContain("était joint jusqu'ici");
    });
  }
});

describe("sécurité RDP standard", () => {
  // Un serveur (xrdp) qui ne propose que l'ancienne sécurité RDP (RC4, serveur
  // non authentifié) : la question se pose dans une boîte NATIVE et l'accord
  // reste côté natif. La page ne fait que demander la boîte, puis rouvrir.
  const REFUS = "[AVASH_RDP_SECURITE_STANDARD] Ce serveur n'accepte que l'ancienne sécurité RDP.";
  const bureau = (extra: object = {}) => ({ id: "s1", name: "bureau-standard", host: "10.0.0.7", port: 3389, user: "moi", width: 0, height: 0, folder: "", ...extra });
  /** Le natif refuse l'ouverture tant que sa boîte n'a pas dit oui. */
  const natif = (reponse: boolean | Error) => {
    let accorde = false;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_known") return Promise.resolve(true);
      if (cmd === "rdp_accord_securite_standard") {
        if (reponse instanceof Error) return Promise.reject(reponse);
        accorde = reponse;
        return Promise.resolve(reponse);
      }
      if (cmd !== "rdp_open") return Promise.resolve(undefined);
      return accorde ? Promise.resolve({ port: 4000, token: "jeton" }) : Promise.reject(new Error(REFUS));
    });
  };
  const argsDe = (appel: unknown[]) => appel[1] as { id: number; options: Record<string, unknown> };

  it("la_question_est_posee_par_la_boite_native_et_le_refus_laisse_l_onglet_ferme", async () => {
    natif(false);
    state.rdpHosts = [bureau()];
    await rdp.connectRdpSaved(state.rdpHosts[0]);
    // La page demande la boîte pour l'onglet de l'ouverture refusée, sans
    // rien lui dicter : ni hôte, ni texte, ni réponse.
    const demandes = appels("rdp_accord_securite_standard");
    expect(demandes).toHaveLength(1);
    expect((demandes[0] as unknown[])[1]).toEqual({ id: argsDe(appels("rdp_open")[0]).id, anglais: false });
    // Aucune boîte HTML : ni la confirmation maison, ni la question « sans NLA ».
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(document.getElementById("confirm-modal")!.classList.contains("open")).toBe(false);
    // Refusé : une seule tentative, et l'échec se dit dans le bandeau.
    expect(appels("rdp_open")).toHaveLength(1);
    expect(document.querySelector(".rdp-closed")).not.toBeNull();
  });

  it("apres_l_accord_natif_la_page_rouvre_sans_rien_passer_elle_meme", async () => {
    natif(true);
    state.rdpHosts = [bureau({ securite_standard: true })];
    await rdp.connectRdpSaved(state.rdpHosts[0]);
    expect(appels("rdp_open")).toHaveLength(2);
    // Ni à la première ouverture ni à la seconde, et pas même pour un bureau
    // dont la fiche porte l'accord : c'est le natif qui le lit.
    for (const appel of appels("rdp_open")) {
      const cles = Object.keys(argsDe(appel).options).join(" ").toLowerCase();
      expect(cles).not.toContain("standard");
    }
    // Et la page n'a aucun moyen d'inscrire l'accord : elle n'appelle rien
    // d'autre que la boîte.
    const commandes = invoke.mock.calls.map((c) => String(c[0]));
    expect(commandes.filter((c) => c.includes("standard"))).toEqual(["rdp_accord_securite_standard"]);
  });

  it("une_boite_native_indisponible_vaut_refus", async () => {
    // Une boîte déjà ouverte, un répit après refus, une question périmée : le
    // natif rejette, et la page n'insiste pas.
    natif(new Error("Une confirmation est déjà ouverte pour ce bureau."));
    await rdp.openRdp({ host: "10.0.0.7", port: 3389, user: "moi", password: "" });
    expect(appels("rdp_open")).toHaveLength(1);
    expect(document.querySelector(".rdp-closed")).not.toBeNull();
  });

  it("l_onglet_porte_la_marque_tant_que_la_session_vit_et_seulement_si_le_processus_le_dit", async () => {
    // La fiche qui porte l'accord ne suffit pas : un serveur revenu à TLS est
    // rejoint en TLS, et ne porte alors aucune marque.
    state.rdpHosts = [bureau({ securite_standard: true })];
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "rdp_password_known" ? true : cmd === "rdp_open" ? { port: 4000, token: "jeton" } : undefined));
    await rdp.connectRdpSaved(state.rdpHosts[0]);
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const ws = FauxWebSocket.toutes.at(-1)!;
    const tab = rdp.rdpSessions.get(id)!.tab;
    ws.recoit(1, ...u16(1024), ...u16(768));
    expect(tab.querySelector(".rdp-securite-faible")).toBeNull();
    // Message [24] : la session est en RC4.
    ws.recoit(24);
    const marque = tab.querySelector<HTMLElement>(".rdp-securite-faible")!;
    expect(marque.textContent).toBe("RC4");
    expect(marque.getAttribute("role")).toBe("img");
    expect(marque.getAttribute("aria-label")).toBe("Sécurité RDP standard : chiffrement faible (RC4), serveur non authentifié");
    expect(marque.title).toBe(marque.getAttribute("aria-label"));
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("serveur non authentifié"), "attention");
    // La liste des bureaux est relue : un accord « toujours » vient peut-être
    // d'être inscrit par le natif, maintenant que la session est ouverte.
    expect(principal.loadHosts).toHaveBeenCalled();
    // Répété, le message ne double pas la marque.
    ws.recoit(24);
    expect(tab.querySelectorAll(".rdp-securite-faible")).toHaveLength(1);
    // Une reprise [23] peut aboutir autrement : la marque tombe, et ne
    // revient que si le processus la redit.
    ws.recoit(23);
    expect(tab.querySelector(".rdp-securite-faible")).toBeNull();
    ws.recoit(1, ...u16(1024), ...u16(768));
    expect(tab.querySelector(".rdp-securite-faible")).toBeNull();
    ws.recoit(24);
    expect(tab.querySelector(".rdp-securite-faible")).not.toBeNull();
    // Session fermée : plus de marque sur l'onglet resté ouvert.
    ws.onclose!();
    await pause();
    expect(tab.querySelector(".rdp-securite-faible")).toBeNull();
  });
});

describe("serveur épinglé en sécurité standard qui propose maintenant TLS", () => {
  // Le refus reste, mais il se dit dans la
  // langue de l'interface, sans parler d'interception : le serveur a
  // changé de configuration, et l'ancienne épingle se retire à la main.
  const REFUS = "[AVASH_RDP_TLS_APRES_STANDARD] 10.0.0.7:3389 propose maintenant TLS (message du processus, en français).";
  const refuser = () => invoke.mockImplementation((cmd: string) =>
    cmd === "rdp_open" ? Promise.reject(new Error(REFUS)) : Promise.resolve(undefined));

  it("le_refus_dit_que_le_serveur_propose_tls_et_comment_retirer_l_epingle", async () => {
    refuser();
    await rdp.openRdp({ host: "10.0.0.7", port: 3389, user: "moi", password: "" });
    // Dit dans le bandeau, à la place de la cause, et nulle part ailleurs.
    const dit = document.querySelector(".rdp-closed-cause")!.textContent!;
    expect(avis.notify).not.toHaveBeenCalled();
    expect(dit).toContain("10.0.0.7:3389");
    expect(dit).toContain("propose maintenant TLS");
    expect(dit).toContain("rdp_known_hosts");
    expect(dit).not.toContain("[AVASH_RDP_TLS_APRES_STANDARD]");
    expect(dit).not.toContain("message du processus");
    // Aucune question : ni boîte native, ni confirmation de la page.
    expect(appels("rdp_accord_securite_standard")).toHaveLength(0);
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(appels("rdp_open")).toHaveLength(1);
  });

  it("et_il_le_dit_en_anglais_dans_l_interface_anglaise", async () => {
    const i18n = await import("./i18n");
    refuser();
    i18n.setLangue("en");
    try {
      await rdp.openRdp({ host: "10.0.0.7", port: 3389, user: "moi", password: "" });
    } finally {
      i18n.setLangue("fr");
    }
    const dit = document.querySelector(".rdp-closed-cause")!.textContent!;
    expect(dit).toContain("now offers TLS");
    expect(dit).toContain("rdp_known_hosts");
    expect(dit).not.toContain("en français");
  });
});

describe("retrait de l'accord de sécurité RDP standard dans la fiche du bureau", () => {
  // L'accord « toujours pour cet hôte » se voit dans la fiche, et une case
  // le retire.
  const fiche = (accord: boolean) => ({ id: "s1", name: "bureau-standard", host: "10.0.0.7", port: 3389, user: "moi", width: 0, height: 0, folder: "", ...(accord ? { securite_standard: true } : {}) });
  const ouvrirFiche = (h: ReturnType<typeof fiche>) => {
    state.rdpHosts = [h];
    rdp.openRdpMenu(h, new MouseEvent("contextmenu"));
    document.querySelector<HTMLElement>('#rdp-context [data-act="edit"]')!.click();
  };
  const ligne = () => document.getElementById("re-securite-standard-row");
  const coche = () => document.getElementById("re-securite-standard") as HTMLInputElement;
  const enregistrer = async () => {
    document.getElementById("rdp-edit-form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(appels("rdp_host_save")).toHaveLength(1));
    await pause();
  };

  it("la_fiche_montre_l_accord_et_la_case_decochee_le_retire", async () => {
    ouvrirFiche(fiche(true));
    expect(ligne()).not.toBeNull();
    expect(ligne()!.hidden).toBe(false);
    expect(coche().checked).toBe(true);
    // La case porte son nom accessible et dit ce que l'accord coûte.
    expect(ligne()!.textContent).toContain("RC4");
    coche().checked = false;
    await enregistrer();
    expect((appels("rdp_host_retirer_securite_standard")[0] as unknown[])[1]).toEqual({ id: "s1" });
    // Le retrait suit l'enregistrement de la fiche, il ne le précède pas.
    const ordre = invoke.mock.calls.map((c) => String(c[0]));
    expect(ordre.indexOf("rdp_host_retirer_securite_standard")).toBeGreaterThan(ordre.indexOf("rdp_host_save"));
  });

  it("une_case_laissee_cochee_ne_retire_rien", async () => {
    ouvrirFiche(fiche(true));
    await enregistrer();
    expect(appels("rdp_host_retirer_securite_standard")).toHaveLength(0);
  });

  it("un_bureau_sans_accord_ne_montre_pas_la_case_et_rien_ne_permet_de_le_donner", async () => {
    ouvrirFiche(fiche(false));
    expect(ligne()!.hidden).toBe(true);
    // Même cochée de force par un script, la case ne donne rien : la fiche
    // n'a aucune commande pour inscrire l'accord.
    coche().checked = true;
    await enregistrer();
    expect(invoke.mock.calls.map((c) => String(c[0])).filter((c) => c.includes("standard"))).toEqual([]);
  });
});

describe("session VNC non chiffrée", () => {
  // Un serveur VNC sans VeNCrypt X.509, hors boucle locale : le processus de
  // bureau distant refuse, la question se pose dans une boîte NATIVE et
  // l'accord reste côté natif, comme pour la sécurité RDP standard.
  const REFUS = "[AVASH_VNC_CLAIR] Ce serveur VNC n'offre pas de chiffrement.";
  const bureau = (extra: object = {}) => ({ id: "v1", name: "ecran-atelier", host: "10.0.0.8", port: 5900, user: "", width: 0, height: 0, folder: "", protocole: "vnc" as const, ...extra });
  const natif = (reponse: boolean | Error) => {
    let accorde = false;
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_known") return Promise.resolve(true);
      if (cmd === "rdp_accord_vnc_clair") {
        if (reponse instanceof Error) return Promise.reject(reponse);
        accorde = reponse;
        return Promise.resolve(reponse);
      }
      if (cmd !== "rdp_open") return Promise.resolve(undefined);
      return accorde ? Promise.resolve({ port: 4000, token: "jeton" }) : Promise.reject(new Error(REFUS));
    });
  };
  const argsDe = (appel: unknown[]) => appel[1] as { id: number; options: Record<string, unknown> };
  const barre = () => document.getElementById("barre-securite")!;

  it("la_question_est_posee_par_la_boite_native_et_le_refus_laisse_l_onglet_ferme", async () => {
    natif(false);
    state.rdpHosts = [bureau()];
    await rdp.connectRdpSaved(state.rdpHosts[0]);
    const demandes = appels("rdp_accord_vnc_clair");
    expect(demandes).toHaveLength(1);
    expect((demandes[0] as unknown[])[1]).toEqual({ id: argsDe(appels("rdp_open")[0]).id, anglais: false });
    // Aucune boîte HTML, et aucune autre question.
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
    expect(appels("rdp_accord_securite_standard")).toHaveLength(0);
    // Refusé : une seule tentative, rien ne repart.
    expect(appels("rdp_open")).toHaveLength(1);
    expect(document.querySelector(".rdp-closed")).not.toBeNull();
  });

  it("apres_l_accord_natif_la_page_rouvre_sans_rien_passer_elle_meme", async () => {
    natif(true);
    state.rdpHosts = [bureau({ vnc_clair: true })];
    await rdp.connectRdpSaved(state.rdpHosts[0]);
    expect(appels("rdp_open")).toHaveLength(2);
    // Pas même pour un bureau dont la fiche porte l'accord : le natif le lit.
    for (const appel of appels("rdp_open")) {
      expect(argsDe(appel).options.vnc).toBe(true);
      expect(Object.keys(argsDe(appel).options).join(" ").toLowerCase()).not.toContain("clair");
    }
    const commandes = invoke.mock.calls.map((c) => String(c[0]));
    expect(commandes.filter((c) => c.includes("clair"))).toEqual(["rdp_accord_vnc_clair"]);
  });

  it("une_boite_native_indisponible_vaut_refus", async () => {
    natif(new Error("Une confirmation est déjà ouverte pour ce bureau."));
    await rdp.openRdp({ host: "10.0.0.8", port: 5900, user: "", password: "x", vnc: true });
    expect(appels("rdp_open")).toHaveLength(1);
    expect(document.querySelector(".rdp-closed")).not.toBeNull();
  });

  it("l_onglet_et_la_barre_portent_la_marque_tant_que_la_session_vit_et_seulement_si_le_processus_le_dit", async () => {
    // La fiche qui porte l'accord ne suffit pas : un serveur joint sous
    // VeNCrypt, ou par la boucle locale, n'envoie pas le message [26].
    state.rdpHosts = [bureau({ vnc_clair: true })];
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "rdp_password_known" ? true : cmd === "rdp_open" ? { port: 4000, token: "jeton" } : undefined));
    await rdp.connectRdpSaved(state.rdpHosts[0]);
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const ws = FauxWebSocket.toutes.at(-1)!;
    const tab = rdp.rdpSessions.get(id)!.tab;
    ws.recoit(1, ...u16(1024), ...u16(768));
    expect(tab.querySelector(".rdp-securite-faible")).toBeNull();
    expect(barre().hidden).toBe(true);
    ws.recoit(26);
    const marque = tab.querySelector<HTMLElement>(".rdp-securite-faible.vnc-clair")!;
    expect(marque.textContent).toBe("CLAIR");
    expect(marque.getAttribute("role")).toBe("img");
    expect(marque.getAttribute("aria-label")).toBe("Session VNC non chiffrée : image, frappes et presse-papiers en clair, mot de passe sous DES faible");
    expect(marque.title).toBe(marque.getAttribute("aria-label"));
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("non chiffrée"), "attention");
    expect(principal.loadHosts).toHaveBeenCalled();
    // La barre de sécurité le redit, pour cet onglet.
    expect(barre().hidden).toBe(false);
    expect(barre().classList.contains("non-chiffre")).toBe(true);
    expect(barre().textContent).toContain("Session VNC non chiffrée");
    // Un changement de taille du bureau ([1] en cours de session) ne
    // l'efface pas, et le message répété ne double pas la marque.
    ws.recoit(1, ...u16(800), ...u16(600));
    ws.recoit(26);
    expect(tab.querySelectorAll(".rdp-securite-faible")).toHaveLength(1);
    expect(barre().hidden).toBe(false);
    // Session fermée : plus de marque sur l'onglet resté ouvert, ni de barre.
    ws.onclose!();
    await pause();
    expect(tab.querySelector(".rdp-securite-faible")).toBeNull();
    expect(barre().hidden).toBe(true);
  });

  it("la_barre_ne_parle_que_de_l_onglet_actif_et_se_tait_a_sa_fermeture", async () => {
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_open" ? { port: 4000, token: "jeton" } : undefined));
    await rdp.openRdp({ host: "10.0.0.8", port: 5900, user: "", password: "x", vnc: true });
    const clair = [...rdp.rdpSessions.keys()].at(-1)!;
    const wsClair = FauxWebSocket.toutes.at(-1)!;
    wsClair.recoit(1, ...u16(1024), ...u16(768));
    wsClair.recoit(26);
    expect(barre().hidden).toBe(false);
    // Un second bureau, chiffré, prend le premier plan : la barre se tait.
    await rdp.openRdp({ host: "10.0.0.9", port: 5900, user: "", password: "x", vnc: true });
    FauxWebSocket.toutes.at(-1)!.recoit(1, ...u16(1024), ...u16(768));
    expect(barre().hidden).toBe(true);
    // De retour sur le bureau en clair, elle le redit.
    rdp.focusRdp(clair);
    expect(barre().hidden).toBe(false);
    rdp.closeRdp(clair);
    expect(barre().hidden).toBe(true);
  });
});

describe("retrait de l'accord au VNC en clair dans la fiche du bureau", () => {
  const fiche = (accord: boolean) => ({ id: "v1", name: "ecran-atelier", host: "10.0.0.8", port: 5900, user: "", width: 0, height: 0, folder: "", protocole: "vnc" as const, ...(accord ? { vnc_clair: true } : {}) });
  const ouvrirFiche = (h: ReturnType<typeof fiche>) => {
    state.rdpHosts = [h];
    rdp.openRdpMenu(h, new MouseEvent("contextmenu"));
    document.querySelector<HTMLElement>('#rdp-context [data-act="edit"]')!.click();
  };
  const ligne = () => document.getElementById("re-vnc-clair-row");
  const coche = () => document.getElementById("re-vnc-clair") as HTMLInputElement;
  const enregistrer = async () => {
    document.getElementById("rdp-edit-form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(appels("rdp_host_save")).toHaveLength(1));
    await pause();
  };

  it("la_fiche_montre_l_accord_et_la_case_decochee_le_retire", async () => {
    ouvrirFiche(fiche(true));
    expect(ligne()!.hidden).toBe(false);
    expect(coche().checked).toBe(true);
    // La case dit ce que l'accord expose ; celle du RDP reste cachée.
    expect(ligne()!.textContent).toContain("presse-papiers en clair");
    expect(document.getElementById("re-securite-standard-row")!.hidden).toBe(true);
    coche().checked = false;
    await enregistrer();
    expect((appels("rdp_host_retirer_vnc_clair")[0] as unknown[])[1]).toEqual({ id: "v1" });
    const ordre = invoke.mock.calls.map((c) => String(c[0]));
    expect(ordre.indexOf("rdp_host_retirer_vnc_clair")).toBeGreaterThan(ordre.indexOf("rdp_host_save"));
  });

  it("une_case_laissee_cochee_ne_retire_rien", async () => {
    ouvrirFiche(fiche(true));
    await enregistrer();
    expect(appels("rdp_host_retirer_vnc_clair")).toHaveLength(0);
  });

  it("un_bureau_sans_accord_ne_montre_pas_la_case_et_rien_ne_permet_de_le_donner", async () => {
    ouvrirFiche(fiche(false));
    expect(ligne()!.hidden).toBe(true);
    coche().checked = true;
    await enregistrer();
    expect(invoke.mock.calls.map((c) => String(c[0])).filter((c) => c.includes("clair"))).toEqual([]);
  });
});

describe("dossier partagé d'un bureau enregistré", () => {
  it("le_dossier_partage_se_choisit_par_la_boite_native_et_se_retire", async () => {
    // La page ne choisit pas quel dossier du poste servir au distant : le
    // chemin vient de la boîte native, côté Rust.
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "choisir_fichiers_locaux" ? ["/home/moi/Partage"] : undefined));
    const champ = document.getElementById("re-partage") as HTMLInputElement;
    expect(champ.readOnly).toBe(true);
    document.getElementById("re-partage-choisir")!.click();
    await vi.waitFor(() => expect(champ.value).toBe("/home/moi/Partage"));
    expect((appels("choisir_fichiers_locaux")[0] as unknown[])[1]).toMatchObject({ dossiers: true });
    expect(dialogue.open).not.toHaveBeenCalled();
    document.getElementById("re-partage-retirer")!.click();
    expect(champ.value).toBe("");
  });

  it("une_boite_annulee_ne_touche_pas_au_champ", async () => {
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "choisir_fichiers_locaux" ? [] : undefined));
    const champ = document.getElementById("re-partage") as HTMLInputElement;
    champ.value = "/srv/partage";
    document.getElementById("re-partage-choisir")!.click();
    await vi.waitFor(() => expect(appels("choisir_fichiers_locaux")).toHaveLength(1));
    await pause();
    expect(champ.value).toBe("/srv/partage");
  });
});

describe("presse-papiers du poste et vue partagée", () => {
  it("un_clic_dans_un_bureau_annonce_le_presse_papiers_a_ce_bureau_seulement", async () => {
    // Deux bureaux côte à côte : le clic dans celui qui n'est pas l'actif
    // n'annonce rien à l'autre, où aucun geste n'a eu lieu.
    const a = await ouvrir("p1", "bureau-a");
    a.ws.recoit(1, ...u16(1280), ...u16(800));
    const b = await ouvrir("p2", "bureau-b");
    b.ws.recoit(1, ...u16(1280), ...u16(800));
    state.active = b.id;
    presse.readText.mockResolvedValue("texte du poste");
    a.ws.envoyes = [];
    b.ws.envoyes = [];
    rdp.rdpSessions.get(a.id)!.canvas.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 }));
    await vi.waitFor(() => expect(a.ws.envoyes.some((m) => m[0] === 8)).toBe(true), { timeout: 1000 });
    expect(b.ws.envoyes.some((m) => m[0] === 8)).toBe(false);
  });
});

describe("clavier d'un bureau VNC", () => {
  // Le relâchement vise la touche physique (`code`) : le caractère de
  // l'événement peut avoir changé entre l'appui et le relâchement.
  const touche = (canvas: HTMLCanvasElement, type: "keydown" | "keyup", key: string, code: string, init: KeyboardEventInit = {}) =>
    canvas.dispatchEvent(new KeyboardEvent(type, { key, code, bubbles: true, cancelable: true, ...init }));
  const keysyms = (ws: FauxWebSocket) => ws.envoyes.filter((m) => m[0] === 14).map((m) => [m[1] | (m[2] << 8), m[5]]);

  it("une_majuscule_tapee_en_roule_relache_le_keysym_presse", async () => {
    await rdp.openRdp({ host: "10.0.0.8", port: 5900, user: "", password: "", vnc: true });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const ws = FauxWebSocket.toutes.at(-1)!;
    ws.recoit(1, ...u16(1280), ...u16(800));
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    ws.envoyes = [];
    // Maj ↓, a ↓ (« A »), Maj ↑, a ↑ (« a »).
    touche(canvas, "keydown", "Shift", "ShiftLeft", { shiftKey: true });
    touche(canvas, "keydown", "A", "KeyQ", { shiftKey: true });
    touche(canvas, "keyup", "Shift", "ShiftLeft");
    touche(canvas, "keyup", "a", "KeyQ");
    expect(keysyms(ws)).toEqual([[0xffe1, 1], [0x41, 1], [0xffe1, 0], [0x41, 0]]);
  });

  it("un_relachement_sans_appui_dans_ce_bureau_n_envoie_rien", async () => {
    await rdp.openRdp({ host: "10.0.0.8", port: 5900, user: "", password: "", vnc: true });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const ws = FauxWebSocket.toutes.at(-1)!;
    ws.recoit(1, ...u16(1280), ...u16(800));
    ws.envoyes = [];
    touche(rdp.rdpSessions.get(id)!.canvas, "keyup", "Control", "ControlLeft");
    expect(keysyms(ws)).toEqual([]);
  });
});

describe("collage au clavier dans un bureau RDP", () => {
  // Copier dans une autre application, revenir dans Avash sans cliquer dans
  // le bureau, Ctrl+V : le serveur doit coller le nouveau contenu, pas
  // l'ancien.
  const texte = (m: Uint8Array) => new TextDecoder().decode(m.slice(1));
  const touche = (canvas: HTMLCanvasElement, type: "keydown" | "keyup", code: string, init: KeyboardEventInit = {}) =>
    canvas.dispatchEvent(new KeyboardEvent(type, { code, bubbles: true, cancelable: true, ...init }));
  const estV = (m: Uint8Array, enfonce: number) => m[0] === 4 && m[1] === 0x2f && m[3] === enfonce;

  it("ctrl_v_annonce_le_texte_du_poste_avant_la_touche", async () => {
    const { id, ws } = await ouvrir("c1");
    ws.recoit(1, ...u16(1280), ...u16(800));
    presse.readText.mockResolvedValue("copié ailleurs");
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    touche(canvas, "keydown", "ControlLeft", { ctrlKey: true });
    touche(canvas, "keydown", "KeyV", { ctrlKey: true });
    // Relâchée pendant l'annonce : elle doit partir APRÈS l'enfoncement.
    touche(canvas, "keyup", "KeyV", { ctrlKey: true });
    await vi.waitFor(() => expect(ws.envoyes.some((m) => estV(m, 0))).toBe(true), { timeout: 1000 });
    const iAnnonce = ws.envoyes.findIndex((m) => m[0] === 8);
    const iEnfonce = ws.envoyes.findIndex((m) => estV(m, 1));
    const iRelache = ws.envoyes.findIndex((m) => estV(m, 0));
    expect(iAnnonce).toBeGreaterThanOrEqual(0);
    expect(texte(ws.envoyes[iAnnonce])).toBe("copié ailleurs");
    expect(iAnnonce).toBeLessThan(iEnfonce);
    expect(iEnfonce).toBeLessThan(iRelache);
  });

  it("un_collage_vnc_demesure_est_ecarte_et_l_utilisateur_le_sait", async () => {
    // Au-delà de 16 Mio, le ClientCutText ferait tomber la session VNC. L'interface ne demande pas le collage
    // et dit pourquoi ; un collage ordinaire part toujours.
    await rdp.openRdp({ host: "10.0.0.8", port: 5900, user: "", password: "", vnc: true });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const ws = FauxWebSocket.toutes.at(-1)!;
    ws.recoit(1, ...u16(1280), ...u16(800));
    const s = rdp.rdpSessions.get(id)!;
    s.texteAnnonce = "é".repeat(8 * 1024 * 1024 + 1); // 16 Mio + 2 octets en UTF-8
    s.aColler = true;
    touche(s.canvas, "keydown", "KeyV", { ctrlKey: true });
    expect(ws.envoyes.some((m) => m.length === 1 && m[0] === 22)).toBe(false);
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("16"));
    s.texteAnnonce = "court";
    touche(s.canvas, "keydown", "KeyV", { ctrlKey: true });
    expect(ws.envoyes.some((m) => m.length === 1 && m[0] === 22)).toBe(true);
  });

  it("un_collage_vnc_n_ecrase_pas_ce_qu_on_vient_de_copier_la_bas", async () => {
    presse.readText.mockResolvedValue("A du poste");
    try {
      await rdp.openRdp({ host: "10.0.0.8", port: 5900, user: "", password: "", vnc: true });
      const id = [...rdp.rdpSessions.keys()].at(-1)!;
      const ws = FauxWebSocket.toutes.at(-1)!;
      ws.recoit(1, ...u16(1280), ...u16(800));
      const canvas = rdp.rdpSessions.get(id)!.canvas;
      rdp.focusRdp(id);
      await pause(5);
      const colle = () => { touche(canvas, "keydown", "KeyV", { ctrlKey: true }); return de(ws, 22).length; };
      expect(colle()).toBe(1);
      // Déjà là-bas : une image copiée entre-temps dans le bureau resterait.
      expect(colle()).toBe(1);
      ws.recoit(8, ...new TextEncoder().encode("B du bureau"));
      expect(colle()).toBe(1);
      // Un texte neuf du poste, lui, part.
      presse.readText.mockResolvedValue("C du poste");
      rdp.focusRdp(id);
      await pause(5);
      expect(colle()).toBe(2);
    } finally {
      presse.readText.mockResolvedValue("");
    }
  });

  it("un_bureau_prend_le_clavier_des_son_ouverture_a_la_session_qu_il_couvre", async () => {
    // Sinon la frappe d'attente part au shell caché dessous.
    const shell = document.createElement("textarea");
    document.getElementById("terminal")!.append(shell);
    shell.focus();
    let repondre: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise((r) => { repondre = r; }) : Promise.resolve(undefined));
    const lent = rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "f9", name: "lent" });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    expect(document.activeElement).toBe(rdp.rdpSessions.get(id)!.canvas);
    repondre({ port: 4000, token: "jeton" });
    await lent;
    shell.remove();
  });

  it("un_raccourci_d_avash_n_agit_pas_aussi_dans_le_bureau", async () => {
    const { id, ws } = await ouvrir("r9");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    ws.envoyes.length = 0;
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "w", code: "KeyW", ctrlKey: true, bubbles: true }));
    await pause(5);
    expect(de(ws, 4)).toHaveLength(0);
    // Pas de quatrième onglet, ni de second : ces touches-là vont au bureau.
    // Ctrl+1 vise l'onglet déjà affiché : pour le bureau aussi.
    const onglets = document.querySelectorAll("#tabs .tab").length;
    expect(onglets).toBeLessThan(4);
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "'", code: "Digit4", ctrlKey: true, bubbles: true }));
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", code: "Tab", ctrlKey: true, bubbles: true }));
    await vi.waitFor(() => expect(de(ws, 4)).toHaveLength(2));
    ws.envoyes.length = 0;
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "k", code: "KeyK", ctrlKey: true, bubbles: true }));
    await vi.waitFor(() => expect(de(ws, 4)).toHaveLength(1));
  });

  it("f11_sort_du_plein_ecran_depuis_n_importe_quel_onglet", async () => {
    const { id } = await ouvrir("p9");
    await rdp.toggleRdpFullscreen();
    expect(document.body.classList.contains("rdp-full")).toBe(true);
    state.active = null;
    await rdp.toggleRdpFullscreen();
    expect(document.body.classList.contains("rdp-full")).toBe(false);
    // Et l'on n'y entre pas depuis l'écran des hôtes, bureau caché dessous.
    state.active = id;
    document.getElementById("terminal-empty")!.style.display = "flex";
    await rdp.toggleRdpFullscreen();
    expect(document.body.classList.contains("rdp-full")).toBe(false);
    document.getElementById("terminal-empty")!.style.display = "none";
  });

  it("un_texte_deja_sur_le_bureau_n_est_pas_reannonce", async () => {
    // Le bureau vient de copier ce texte : il en est le propriétaire, le lui
    // réannoncer ne servirait à rien et la touche partirait 150 ms plus tard.
    const { id, ws } = await ouvrir("c2");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const corps = new TextEncoder().encode("copié sur le bureau");
    ws.recoit(8, ...corps);
    presse.readText.mockResolvedValue("copié sur le bureau");
    touche(rdp.rdpSessions.get(id)!.canvas, "keydown", "KeyV", { ctrlKey: true });
    await vi.waitFor(() => expect(ws.envoyes.some((m) => estV(m, 1))).toBe(true), { timeout: 100 });
    expect(ws.envoyes.some((m) => m[0] === 8)).toBe(false);
  });

  it("le_partage_coupe_n_annonce_rien_au_collage", async () => {
    localStorage.setItem("avash.rdp.clipboard", "0");
    try {
      const { id, ws } = await ouvrir("c3");
      ws.recoit(1, ...u16(1280), ...u16(800));
      presse.readText.mockResolvedValue("secret");
      touche(rdp.rdpSessions.get(id)!.canvas, "keydown", "Insert", { shiftKey: true });
      await vi.waitFor(() => expect(ws.envoyes.some((m) => m[0] === 4)).toBe(true), { timeout: 1000 });
      expect(ws.envoyes.some((m) => m[0] === 8)).toBe(false);
      expect(presse.readText).not.toHaveBeenCalled();
    } finally {
      localStorage.removeItem("avash.rdp.clipboard");
    }
  });

  it("une_frappe_ordinaire_part_sans_attendre", async () => {
    const { id, ws } = await ouvrir("c4");
    ws.recoit(1, ...u16(1280), ...u16(800));
    touche(rdp.rdpSessions.get(id)!.canvas, "keydown", "KeyA");
    expect(ws.envoyes.some((m) => m[0] === 4 && m[1] === 0x1e)).toBe(true);
    expect(presse.readText).not.toHaveBeenCalled();
  });
});

describe("texte copié sur le bureau distant", () => {
  const OCCUPE = "The native clipboard is not accessible due to being held by another party.";

  it("un_presse_papiers_occupe_est_reessaye_puis_ecrit", async () => {
    const { ws } = await ouvrir("d1");
    ws.recoit(1, ...u16(1280), ...u16(800));
    presse.writeText.mockRejectedValueOnce(OCCUPE).mockRejectedValueOnce(OCCUPE).mockResolvedValue(undefined);
    ws.recoit(8, ...new TextEncoder().encode("copié sur le serveur"));
    await vi.waitFor(() => expect(presse.writeText).toHaveBeenCalledTimes(3), { timeout: 1000 });
    expect(presse.writeText).toHaveBeenLastCalledWith("copié sur le serveur");
    expect(avis.notifyErreur).not.toHaveBeenCalled();
  });

  it("un_echec_d_ecriture_se_dit_au_lieu_de_disparaitre", async () => {
    const { ws } = await ouvrir("d2");
    ws.recoit(1, ...u16(1280), ...u16(800));
    presse.writeText.mockRejectedValue(OCCUPE);
    ws.recoit(8, ...new TextEncoder().encode("copié sur le serveur"));
    await vi.waitFor(() => expect(avis.notifyErreur).toHaveBeenCalledTimes(1), { timeout: 2000 });
    expect(String(avis.notifyErreur.mock.calls[0][0])).toContain("presse-papiers de cet ordinateur");
    presse.writeText.mockReset();
    presse.writeText.mockImplementation(() => Promise.resolve());
  });
});

describe("pause d'un bureau que personne ne regarde", () => {
  const pauses = (ws: FauxWebSocket) => ws.envoyes.filter((m) => m[0] === 11).map((m) => m[1]);

  it("un_bureau_masque_avant_l_ouverture_de_sa_websocket_est_en_pause_des_qu_elle_s_ouvre", async () => {
    // `marquerVisibilite` ne peut rien envoyer avant l'ouverture : `onopen`
    // redit la visibilité, sinon un bureau masqué pendant la poignée de main
    // resterait en flux plein.
    const { id, ws } = await ouvrir("v1");
    const s = rdp.rdpSessions.get(id)!;
    ws.envoyes = [];
    ws.readyState = 0; // CONNECTING
    rdp.marquerVisibilite(s, false);
    expect(pauses(ws)).toEqual([]);
    ws.readyState = 1;
    ws.envoyes = [];
    ws.onopen!();
    expect(ws.envoyes.map((m) => m[0])).toEqual([...new TextEncoder().encode("jeton").slice(0, 1), 12, 11]);
    expect(pauses(ws)).toEqual([1]);
  });

  it("apres_une_reprise_le_bureau_reannonce_sa_pause_et_le_reglage_du_presse_papiers", async () => {
    // Une reprise (redirection RDS, GNOME Remote Desktop, canal graphique)
    // refait la session distante : le [1] qui la termine fait redire partage
    // et pause.
    localStorage.setItem("avash.rdp.clipboard", "0");
    try {
      const { id, ws } = await ouvrir("v2");
      ws.recoit(1, ...u16(1280), ...u16(800));
      rdp.marquerVisibilite(rdp.rdpSessions.get(id)!, false);
      ws.recoit(23); // reprise
      ws.envoyes = [];
      ws.recoit(1, ...u16(1280), ...u16(800));
      expect(ws.envoyes.find((m) => m[0] === 12)).toEqual(new Uint8Array([12, 0]));
      expect(pauses(ws)).toEqual([1]);
    } finally {
      localStorage.removeItem("avash.rdp.clipboard");
    }
  });

  it("reduire_la_fenetre_met_en_pause_le_bureau_affiche_et_la_restaurer_le_relance", async () => {
    // La pause suit aussi la fenêtre : Avash réduit ne décode ni ne peint le
    // bureau au premier plan.
    const { ws } = await ouvrir("v3");
    ws.recoit(1, ...u16(1280), ...u16(800));
    ws.envoyes = [];
    vi.useFakeTimers();
    try {
      fenetre.reduite = true;
      for (const f of fenetre.ecouteurs) f();
      await vi.advanceTimersByTimeAsync(200);
      expect(pauses(ws)).toEqual([1]);
      fenetre.reduite = false;
      for (const f of fenetre.ecouteurs) f();
      await vi.advanceTimersByTimeAsync(200);
      expect(pauses(ws)).toEqual([1, 0]);
      // Un événement de plus sans changement d'état n'envoie rien.
      for (const f of fenetre.ecouteurs) f();
      await vi.advanceTimersByTimeAsync(200);
      expect(pauses(ws)).toEqual([1, 0]);
    } finally {
      vi.useRealTimers();
      fenetre.reduite = false;
    }
  });

  it("une_page_masquee_met_aussi_les_bureaux_en_pause", async () => {
    const { ws } = await ouvrir("v4");
    ws.envoyes = [];
    rdp.surEtatFenetre({ cachee: true });
    expect(pauses(ws)).toEqual([1]);
    // Un onglet affiché dans une fenêtre cachée reste en pause.
    rdp.marquerVisibilite(rdp.rdpSessions.get([...rdp.rdpSessions.keys()].at(-1)!)!, true);
    expect(pauses(ws)).toEqual([1, 1]);
    rdp.surEtatFenetre({ cachee: false });
    expect(pauses(ws)).toEqual([1, 1, 0]);
  });

  it("le_partage_coupe_part_avec_le_lancement_du_processus", async () => {
    // Le processus apprend l'état du partage à l'ouverture de la WebSocket
    // ([12]) et après chaque reprise.
    await ouvrir("v7");
    expect((appels("rdp_open").at(-1) as unknown[])[1]).toMatchObject({ options: { sansPressePapiers: false } });
    localStorage.setItem("avash.rdp.clipboard", "0");
    try {
      await ouvrir("v8");
      expect((appels("rdp_open").at(-1) as unknown[])[1]).toMatchObject({ options: { sansPressePapiers: true } });
    } finally {
      localStorage.removeItem("avash.rdp.clipboard");
    }
  });

  it("partage_coupe_la_liste_des_fichiers_copies_sur_le_distant_ne_s_affiche_pas", async () => {
    // Le bras « fichiers copiés » respecte le réglage : ni pastille ni
    // réception quand le partage est coupé.
    const liste = { fichiers: [{ chemin: "a.txt", taille: 3, dossier: false }], octets: 3 };
    // Contrôle : partage actif, la pastille apparaît.
    const actif = await ouvrir("v5");
    actif.ws.recoitJson(15, liste);
    expect(rdp.rdpSessions.get(actif.id)!.badge!.hidden).toBe(false);
    localStorage.setItem("avash.rdp.clipboard", "0");
    try {
      const { id, ws } = await ouvrir("v6");
      ws.recoitJson(15, liste);
      const s = rdp.rdpSessions.get(id)!;
      expect(s.badge!.hidden).toBe(true);
      expect(s.fichiers ?? null).toBeNull();
      await rdp.recevoirFichiers(id);
      expect(ws.envoyes.some((m) => m[0] === 16)).toBe(false);
    } finally {
      localStorage.removeItem("avash.rdp.clipboard");
    }
  });
});

describe("gestes dans un bureau", () => {
  /** Une boîte de dialogue ouverte, avec son champ focalisé. */
  function boiteOuverte(): HTMLInputElement {
    document.getElementById("pass-modal")!.classList.add("open");
    const champ = document.getElementById("pass-input") as HTMLInputElement;
    champ.focus();
    expect(document.activeElement).toBe(champ);
    return champ;
  }
  const fermerBoite = () => document.getElementById("pass-modal")!.classList.remove("open");

  it("un_bureau_qui_aboutit_ne_prend_pas_le_focus_d_une_boite", async () => {
    // La fin d'un mot de passe tapé partirait sinon sur ce bureau.
    let repondre: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise((r) => { repondre = r; }) : Promise.resolve(undefined));
    const ouverture = rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "f1", name: "lent" });
    const id = [...rdp.rdpSessions.keys()].at(-1)!;
    const champ = boiteOuverte();
    try {
      repondre({ port: 4000, token: "jeton" });
      await ouverture;
      await pause(40);
      expect(document.activeElement).toBe(champ);
      const ws = FauxWebSocket.toutes.at(-1)!;
      ws.recoit(1, ...u16(1280), ...u16(800));
      rdp.rdpSessions.get(id)!.canvas.dispatchEvent(new KeyboardEvent("keydown", { code: "KeyA", key: "a" }));
      await pause();
      expect(de(ws, 4)).toEqual([]);
    } finally {
      fermerBoite();
    }
  });

  it("un_bureau_abouti_sous_une_boite_prend_le_clavier_a_sa_fermeture", async () => {
    boiteOuverte();
    const { id } = await ouvrir("f4");
    fermerBoite();
    await pause(20);
    expect(document.activeElement).toBe(rdp.rdpSessions.get(id)!.canvas);
  });

  it("un_echec_tardif_ne_ramene_pas_sur_ce_bureau", async () => {
    let echouer: (e: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise((_, r) => { echouer = r; }) : Promise.resolve(undefined));
    const lent = rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "f5", name: "lent" });
    const echouerLent = echouer;
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_open" ? { port: 4001, token: "jeton" } : undefined));
    const { id } = await ouvrir("f6");
    echouerLent("[AVASH_RDP_TLS_APRES_STANDARD] le serveur propose TLS");
    await lent;
    expect(state.active).toBe(id);
  });

  it("l_ecran_des_hotes_garde_le_clavier_quand_un_bureau_aboutit", async () => {
    let repondre: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise((r) => { repondre = r; }) : Promise.resolve(undefined));
    const lent = rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "f7", name: "lent" });
    const accueil = document.getElementById("terminal-empty")!;
    accueil.style.display = "flex";
    const champ = document.getElementById("hotes-q") as HTMLInputElement;
    champ.focus();
    repondre({ port: 4000, token: "jeton" });
    await lent;
    await pause(20);
    expect(accueil.style.display).toBe("flex");
    expect(document.activeElement).toBe(champ);
    accueil.style.display = "none";
  });

  it("une_reprise_fait_reannoncer_le_texte_du_poste", async () => {
    // Le nouveau tour du processus n'a rien gardé de l'ancien.
    const { id, ws } = await ouvrir("c2");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    presse.readText.mockResolvedValue("bonjour");
    try {
      const clic = async () => { canvas.dispatchEvent(new MouseEvent("mousedown", { button: 0 })); await pause(5); };
      await clic();
      ws.recoit(23);
      ws.recoit(1, ...u16(1280), ...u16(800));
      await clic();
      expect(de(ws, 8)).toHaveLength(2);
    } finally {
      presse.readText.mockResolvedValue("");
    }
  });

  it("reconnecter_garde_le_compte_choisi_et_suit_la_fiche_corrigee", async () => {
    const fiche = { id: "r7", name: "srv", host: "10.0.0.7", port: 3389, user: "ada", width: 0, height: 0, folder: "" };
    state.rdpHosts = [fiche];
    const rouvrir = async (id: number) => {
      rdp.rdpSessions.get(id)!.etat = "closed";
      invoke.mockClear();
      rdp.rdpSessions.get(id)!.canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter" }));
      await vi.waitFor(() => expect(appels("rdp_open")).toHaveLength(1));
      return appels("rdp_open")[0][1] as { host: string; user: string };
    };
    // « Autres identifiants » : la fiche n'a pas bougé, le compte choisi reste.
    await rdp.openRdp({ host: "10.0.0.7", port: 3389, user: "admin", password: "", hostId: "r7", name: "srv" });
    expect((await rouvrir([...rdp.rdpSessions.keys()].at(-1)!)).user).toBe("admin");
    // La fiche corrigée depuis l'emporte.
    state.rdpHosts = [{ ...fiche, host: "10.0.0.8" }];
    invoke.mockImplementation((cmd: string) => Promise.resolve(
      cmd === "rdp_open" ? { port: 4000, token: "jeton" } : cmd === "rdp_password_known" ? true : undefined,
    ));
    expect((await rouvrir([...rdp.rdpSessions.keys()].at(-1)!)).host).toBe("10.0.0.8");
    state.rdpHosts = [];
  });

  it("un_bureau_qui_aboutit_en_arriere_plan_y_reste", async () => {
    let repondre: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) => cmd === "rdp_open" ? new Promise((r) => { repondre = r; }) : Promise.resolve(undefined));
    const lent = rdp.openRdp({ host: "10.0.0.9", port: 3389, user: "moi", password: "", hostId: "f2", name: "lent" });
    const repondreLent = repondre;
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "rdp_open" ? { port: 4001, token: "jeton" } : undefined));
    const { id } = await ouvrir("f3");
    repondreLent({ port: 4000, token: "jeton" });
    await lent;
    expect(state.active).toBe(id);
  });

  it("un_clic_n_annonce_qu_une_fois_le_meme_texte", async () => {
    // Réannoncé à chaque clic, il effacerait ce qu'on vient de copier là-bas.
    const { id, ws } = await ouvrir("c1");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    const clic = async () => { canvas.dispatchEvent(new MouseEvent("mousedown", { button: 0 })); await pause(5); };
    presse.readText.mockResolvedValue("bonjour");
    try {
      await clic();
      await clic();
      expect(de(ws, 8)).toHaveLength(1);
      // Un texte copié là-bas arrive au poste : le clic ne le renvoie pas.
      ws.recoit(8, ...new TextEncoder().encode("de là-bas"));
      presse.readText.mockResolvedValue("de là-bas");
      await clic();
      expect(de(ws, 8)).toHaveLength(1);
      // Un texte différent, copié sur le poste, part.
      presse.readText.mockResolvedValue("bonjour");
      await clic();
      expect(de(ws, 8)).toHaveLength(2);
    } finally {
      presse.readText.mockResolvedValue("");
    }
  });

  it("un_bouton_relache_hors_du_bureau_s_y_relache_aussi", async () => {
    const { id, ws } = await ouvrir("s1");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    canvas.dispatchEvent(new MouseEvent("mousedown", { button: 0, bubbles: true }));
    document.body.dispatchEvent(new MouseEvent("mouseup", { button: 0, bubbles: true }));
    expect(de(ws, 2).map((m) => [m[1], m[2]])).toEqual([[0, 1], [0, 0]]);
    // Sur le canevas, un seul relâchement part ; ailleurs sans appui, aucun.
    canvas.dispatchEvent(new MouseEvent("mousedown", { button: 0, bubbles: true }));
    canvas.dispatchEvent(new MouseEvent("mouseup", { button: 0, bubbles: true }));
    document.body.dispatchEvent(new MouseEvent("mouseup", { button: 0, bubbles: true }));
    expect(de(ws, 2)).toHaveLength(4);
  });

  it("la_molette_compte_des_crans_et_ignore_l_horizontale", async () => {
    const { id, ws } = await ouvrir("m1");
    ws.recoit(1, ...u16(1280), ...u16(800));
    const canvas = rdp.rdpSessions.get(id)!.canvas;
    const rouler = (o: WheelEventInit) => canvas.dispatchEvent(new WheelEvent("wheel", { cancelable: true, ...o }));
    const crans = () => de(ws, 3).map((m) => new DataView(m.buffer).getInt16(1, true));
    rouler({ deltaX: 50, deltaY: 0 });
    expect(crans()).toEqual([]);
    rouler({ deltaY: 100 });
    rouler({ deltaY: -100 });
    expect(crans()).toEqual([-120, 120]);
    // Un pavé tactile envoie des miettes : elles se cumulent jusqu'au cran.
    for (let i = 0; i < 4; i++) rouler({ deltaY: 10 });
    expect(crans()).toEqual([-120, 120, -120]);
    // Un cran lent, seul après une pause, compte même s'il est minuscule (macOS).
    await pause(170);
    rouler({ deltaY: 4 });
    expect(crans()).toEqual([-120, 120, -120, -120]);
    rouler({ deltaY: 4 });
    expect(crans()).toHaveLength(4);
    await pause(170);
    // Une molette comptée en lignes : trois lignes font un cran.
    rouler({ deltaY: 3, deltaMode: 1 });
    expect(crans()).toHaveLength(5);
  });

  it("des_fichiers_ecartes_d_une_offre_se_disent", async () => {
    const { ws } = await ouvrir("o1");
    ws.recoitJson(18, { sens: "offre", fichiers: 2, octets: 10, erreurs: [], ecartes: 3, liens: 1 });
    await pause();
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("2 éléments"), "succes");
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("3 éléments écartés"));
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("1 lien laissé"));
  });
});
