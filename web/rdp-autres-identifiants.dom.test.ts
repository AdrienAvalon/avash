// @vitest-environment jsdom
// Après un mot de passe refusé (saisi de travers, ou périmé au trousseau),
// « Reconnecter » renverrait le même : l'écran de connexion fermée propose de
// saisir d'autres identifiants.
import { tTexte } from "./i18n";
import { describe, it, expect, beforeEach, afterEach, onTestFinished as onTermine, vi } from "vitest";
import indexHtml from "./index.html?raw";

// On enregistre l'ordre des commandes IPC : c'est lui, et non le contenu, qui
// révèle le défaut (diagnostic lu avant, fermeture après).
const commandes: string[] = [];
const DIAGNOSTIC = "connecté : 10.0.0.1:3389\nError: le serveur a fermé la connexion";
/** La réponse de `rdp_diagnostic` ; un test la retarde pour voir l'ordre. */
let diagnostic: () => Promise<string> = () => Promise.resolve(DIAGNOSTIC);
const invoke = vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>((cmd) => {
  commandes.push(cmd);
  if (cmd === "rdp_open") return Promise.resolve({ port: 1234, token: "jeton" });
  if (cmd === "rdp_diagnostic") return diagnostic();
  return Promise.resolve(undefined);
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: (cmd: string, args?: unknown) => invoke(cmd, args) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setFullscreen: () => Promise.resolve() }) }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: vi.fn().mockResolvedValue(""), writeText: vi.fn() }));
// Collaborateurs d'`openRdp` sans intérêt ici : on les neutralise pour n'exercer
// que le chemin de fermeture (ordre des appels et incrustation).
vi.mock("./main", () => ({ loadHosts: vi.fn(), renderHosts: vi.fn(), rafraichirLignes: vi.fn(), moveHostTo: vi.fn(), setupFolderDrop: vi.fn(), closeSession: vi.fn(), focusSession: vi.fn(), openSession: vi.fn() }));
const retenirVolet = vi.hoisted(() => vi.fn());
vi.mock("./vue-partagee", () => ({ appliquerVue: vi.fn(), estAffiche: () => false, surFermeture: vi.fn(), surFocus: vi.fn(), retenirVolet, reprendreVolet: vi.fn(), oublierVolet: vi.fn() }));
vi.mock("./verrous", () => ({ currentLocks: () => Promise.resolve(null) }));
vi.mock("./raccourcis", () => ({ orderedTabs: () => [], focusTab: vi.fn(), fermerOnglet: vi.fn(), devant: () => ({ remettre: vi.fn() }) }));
vi.mock("./onglets-restauration", () => ({ majMemoireOnglets: vi.fn() }));
vi.mock("./notifications", () => ({ notify: vi.fn(), notifyErreur: vi.fn() }));
vi.mock("./dossiers", () => ({ openMoveModal: vi.fn() }));
const askPassword = vi.fn();
vi.mock("./dialogues", () => ({ askPassword: (...a: unknown[]) => askPassword(...a) as unknown, askConfirm: vi.fn() }));

/** Le corps de index.html ; jsdom n'exécute pas les scripts insérés par innerHTML. */
function corpsIndex(): string {
  return indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
}

// WebSocket contrôlable : `openRdp` en instancie un, le test récupère la
// dernière instance pour déclencher `onclose` lui-même.
class FauxWebSocket {
  static OPEN = 1;
  static derniere: FauxWebSocket | null = null;
  readyState = 1;
  binaryType = "";
  onopen: (() => void) | null = null;
  onmessage: ((e: unknown) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(public url: string) { FauxWebSocket.derniere = this; }
  send(): void {}
  close(): void { this.readyState = 3; }
}

class FauxResizeObserver {
  observe(): void {}
  disconnect(): void {}
}

let openRdp: (cible: { host: string; port: number | null; user: string; password: string; vnc?: boolean }) => Promise<void>;

beforeEach(async () => {
  commandes.length = 0;
  invoke.mockClear();
  askPassword.mockReset();
  document.body.innerHTML = corpsIndex();
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FauxWebSocket;
  (globalThis as unknown as { ResizeObserver: unknown }).ResizeObserver = FauxResizeObserver;
  // jsdom n'a pas matchMedia, que `openRdp` appelle pour le watcher HiDPI.
  window.matchMedia = ((): MediaQueryList =>
    ({
      matches: false,
      media: "",
      addEventListener: () => {},
      removeEventListener: () => {},
    }) as unknown as MediaQueryList) as typeof window.matchMedia;
  ({ openRdp } = await import("./rdp"));
});

afterEach(() => {
  FauxWebSocket.derniere = null;
  diagnostic = () => Promise.resolve(DIAGNOSTIC);
});

// Valeur de test, hors littéral (faux positif des détecteurs de secrets).
const MDP = ["mdp", "de", "test"].join("-");
const ouvertures = () => invoke.mock.calls.filter((c) => c[0] === "rdp_open").map((c) => c[1] as { user: string; password: string });

async function bureauFerme(cible: Parameters<typeof openRdp>[0]): Promise<HTMLElement> {
  await openRdp(cible);
  const ws = FauxWebSocket.derniere!;
  ws.readyState = 3;
  ws.onclose!();
  return document.querySelector('.rdp-closed [data-act="identifiants"]') as HTMLElement;
}

describe("bureau fermé : saisir d'autres identifiants", () => {
  it("RDP : demande utilisateur et mot de passe sans rien préremplir, puis rouvre avec", async () => {
    askPassword.mockResolvedValue({ user: "DOMAINE\\admin", password: MDP, remember: false });
    const bouton = await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    bouton.click();
    await vi.waitFor(() => expect(ouvertures()).toHaveLength(2));
    // La cible affichée ne porte pas l'ancien utilisateur : il se ressaisit.
    expect(askPassword.mock.calls[0][0]).toBe("10.0.0.1:3389");
    expect(askPassword.mock.calls[0][3]).toEqual({ utilisateur: "avec" });
    expect(ouvertures()[1]).toMatchObject({ user: "DOMAINE\\admin", password: MDP });
    // En vue partagée, le bureau rouvert reprend son volet.
    expect(retenirVolet).toHaveBeenCalledTimes(1);
    expect(commandes).not.toContain("rdp_password_save");
  });

  it("« mémoriser » remplace le secret au trousseau une fois la session ouverte, et ne le garde pas dans l'onglet", async () => {
    // [1] « connecté » redimensionne le canevas : jsdom n'a pas de contexte 2D.
    const getContext = vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ drawImage() {}, putImageData() {} } as never);
    onTermine(() => getContext.mockRestore());
    askPassword.mockResolvedValue({ user: "alice", password: MDP, remember: true });
    const bouton = await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "" });
    bouton.click();
    await vi.waitFor(() => expect(ouvertures()).toHaveLength(2));
    // Pas avant que le bureau ait accepté : un mot de passe refusé ne doit
    // pas rejoindre le trousseau.
    expect(invoke).not.toHaveBeenCalledWith("rdp_password_save", expect.anything());
    expect(ouvertures()[1]).toMatchObject({ user: "alice", password: MDP });
    const ws = FauxWebSocket.derniere!;
    ws.onmessage!({ data: new Uint8Array([1, 0, 5, 32, 3]).buffer });
    await vi.waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("rdp_password_save", { host: "10.0.0.1", port: 3389, user: "alice", password: MDP, protocole: "rdp" }));
    const { rdpSessions } = await import("./rdp");
    await vi.waitFor(() => expect([...rdpSessions.values()].at(-1)!.target!.password).toBe(""));
  });

  it("« mémoriser » ne garde pas un mot de passe que le bureau refuse", async () => {
    askPassword.mockResolvedValue({ user: "alice", password: MDP, remember: true });
    const bouton = await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "" });
    bouton.click();
    await vi.waitFor(() => expect(ouvertures()).toHaveLength(2));
    const ws = FauxWebSocket.derniere!;
    ws.readyState = 3;
    ws.onclose!();
    await new Promise((r) => setTimeout(r, 20));
    expect(invoke).not.toHaveBeenCalledWith("rdp_password_save", expect.anything());
  });

  it("annuler garde l'onglet fermé en place, sans nouvelle connexion", async () => {
    askPassword.mockResolvedValue(null);
    const bouton = await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    bouton.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(ouvertures()).toHaveLength(1);
    expect(document.querySelector(".rdp-closed")).not.toBeNull();
  });

  it("VNC : le mot de passe seul, l'utilisateur n'existe pas", async () => {
    askPassword.mockResolvedValue({ password: MDP, remember: false });
    const bouton = await bureauFerme({ host: "10.0.0.2", port: 5900, user: "", password: "x", vnc: true });
    bouton.click();
    await vi.waitFor(() => expect(ouvertures()).toHaveLength(2));
    expect(askPassword.mock.calls[0][3]).toEqual({});
    expect(ouvertures()[1]).toMatchObject({ user: "", password: MDP });
  });

  // Le message de CredSSP ne dit rien à qui ne connaît pas les
  // statuts Windows. On le garde en détail, et on dit d'abord quoi faire.
  it("un mot de passe refusé se dit en clair, au-dessus du détail technique", async () => {
    const brut = "InvalidToken: CredSSP server returned an error status; status is STATUS_LOGON_FAILURE";
    diagnostic = () => Promise.resolve(brut);
    await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const cause = document.querySelector(".rdp-closed-cause") as HTMLElement;
    await vi.waitFor(() => expect(cause.hidden).toBe(false));
    expect(cause.querySelector("strong")!.textContent).toBe(tTexte("bureau-echec-identifiants"));
    expect(cause.textContent).toContain(tTexte("bureau-echec-identifiants-action"));
    expect(document.querySelector(".rdp-closed-diag")!.textContent).toBe(brut);
  });

  // Un bandeau en bas plutôt qu'une boîte qui masque le bureau ; le titre
  // nomme le protocole de la session ; l'action qui ne conclut pas à gauche,
  // le bouton principal en dernier.
  it("le bandeau nomme le protocole et range ses boutons, le principal en dernier", async () => {
    await bureauFerme({ host: "10.0.0.2", port: 5900, user: "", password: "x", vnc: true });
    expect(document.querySelector(".rdp-closed-titre")!.textContent).toBe(tTexte("vnc-connexion-fermee"));
    expect(document.querySelector(".rdp-closed")!.getAttribute("role")).toBe("alert");
    const boutons = [...document.querySelectorAll<HTMLElement>(".rdp-closed-actions button")];
    expect(boutons.map((b) => b.dataset.act)).toEqual(["identifiants", "close", "reconnect"]);
    expect(boutons.at(-1)!.classList.contains("btn-primary")).toBe(true);
    expect(document.querySelectorAll(".rdp-closed .btn-primary")).toHaveLength(1);
  });

  it("le titre d'un bureau RDP dit RDP, sans point final", async () => {
    await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const titre = document.querySelector(".rdp-closed-titre")!.textContent!;
    expect(titre).toBe(tTexte("rdp-connexion-fermee"));
    expect(titre).not.toMatch(/\.$/);
  });

  it("le détail technique se replie quand la cause est dite, reste ouvert sinon", async () => {
    diagnostic = () => Promise.resolve("InvalidToken: CredSSP server returned an error status; status is STATUS_LOGON_FAILURE");
    await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const replie = document.querySelector<HTMLDetailsElement>(".rdp-closed-detail")!;
    await vi.waitFor(() => expect(replie.hidden).toBe(false));
    expect(replie.open).toBe(false);
    document.querySelector(".rdp-closed")!.remove();
    diagnostic = () => Promise.resolve("panique inattendue du processus");
    await bureauFerme({ host: "10.0.0.3", port: 3389, user: "alice", password: "x" });
    const ouvert = document.querySelector<HTMLDetailsElement>(".rdp-closed-detail")!;
    await vi.waitFor(() => expect(ouvert.hidden).toBe(false));
    expect(ouvert.open).toBe(true);
  });

  it("un diagnostic sans cause sûre ne reçoit aucune phrase ajoutée", async () => {
    await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const zone = document.querySelector(".rdp-closed-diag") as HTMLElement;
    await vi.waitFor(() => expect(zone.hidden).toBe(false));
    expect((document.querySelector(".rdp-closed-cause") as HTMLElement).hidden).toBe(true);
  });
});

describe("bureau quitté par l'utilisateur", () => {
  /** Ouvre un bureau, puis le processus annonce une fin voulue ([25]) et ferme. */
  async function finVolontaire(cible: Parameters<typeof openRdp>[0]): Promise<void> {
    await openRdp(cible);
    const ws = FauxWebSocket.derniere!;
    ws.onmessage!({ data: new Uint8Array([25]).buffer });
    ws.readyState = 3;
    ws.onclose!();
  }

  it("rien ne surgit : l'onglet passe « terminé » et une ligne rappelle les gestes", async () => {
    await finVolontaire({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    expect(document.querySelector(".rdp-closed")).toBeNull();
    expect(document.querySelector(".tab .state")!.classList.contains("closed")).toBe(true);
    const ligne = document.querySelector(".rdp-fin")!;
    expect(ligne.getAttribute("role")).toBe("status");
    expect(ligne.textContent).toContain(`${tTexte("touche-entree")} : ${tTexte("se-reconnecter")} · Ctrl+W : ${tTexte("fermer-l-onglet")}`);
    // Le processus est relâché comme après toute fin.
    await vi.waitFor(() => expect(commandes).toContain("rdp_close"));
    expect(commandes).not.toContain("rdp_diagnostic");
  });

  it("Entrée sur le bureau fermé reconnecte vers la même cible", async () => {
    await finVolontaire({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const canvas = document.querySelector<HTMLCanvasElement>(".rdp-container canvas")!;
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true }));
    await vi.waitFor(() => expect(ouvertures()).toHaveLength(2));
    expect(ouvertures()[1]).toMatchObject({ user: "alice" });
    expect(document.querySelectorAll(".tab")).toHaveLength(1);
  });

  it("une reprise après l'annonce rend la fin suivante à nouveau imprévue", async () => {
    await openRdp({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const ws = FauxWebSocket.derniere!;
    ws.onmessage!({ data: new Uint8Array([25]).buffer });
    ws.onmessage!({ data: new Uint8Array([23]).buffer });
    ws.readyState = 3;
    ws.onclose!();
    expect(document.querySelector(".rdp-closed")).not.toBeNull();
    expect(document.querySelector(".rdp-fin")).toBeNull();
  });

  it("une fin imprévue garde Entrée pour reconnecter, bandeau affiché", async () => {
    await bureauFerme({ host: "10.0.0.1", port: 3389, user: "alice", password: "x" });
    const canvas = document.querySelector<HTMLCanvasElement>(".rdp-container canvas")!;
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true }));
    await vi.waitFor(() => expect(ouvertures()).toHaveLength(2));
  });
});
