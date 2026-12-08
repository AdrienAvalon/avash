// @vitest-environment jsdom
// Le rafraîchissement plein écran ([9]) coûte une image entière hors cadencement
// (8,3 Mo en 1080p, 33 Mo en 4K) : `doitRafraichir(etaitAffiche, aEteReparente,
// wsOuverte)` ne le demande pas pour un onglet déjà affiché et non reparenté.
// Deux causes de perte de contenu rafraîchissent : le passage de caché à
// visible, et le reparentage du conteneur (WebKitGTK peut vider le
// backing-store d'un canvas brièvement hors document, à chaque `appliquerVue`
// en vue partagée, sans que `display` vaille « none »).
import { describe, it, expect, beforeAll, vi } from "vitest";
import indexHtml from "./index.html?raw";

// rdp.ts câble des écouteurs et importe le cœur du front à l'évaluation ; on
// remplace ./main (effets de bord lourds) et on monte index.html pour que les
// autres modules trouvent leurs éléments, afin de n'exercer que `doitRafraichir`.
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }) }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setFullscreen: () => Promise.resolve() }) }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: vi.fn(), writeText: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("./main", () => ({
  loadHosts: vi.fn(), renderHosts: vi.fn(), rafraichirLignes: vi.fn(), moveHostTo: vi.fn(), setupFolderDrop: vi.fn(),
  closeSession: vi.fn(), focusSession: vi.fn(), openSession: vi.fn(),
}));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

let doitRafraichir: (etaitAffiche: boolean, aEteReparente: boolean, wsOuverte: boolean, canvasVide?: boolean) => boolean;
let canvasVide: (canvas: HTMLCanvasElement) => boolean;

beforeAll(async () => {
  document.body.innerHTML = corpsIndex();
  ({ doitRafraichir, canvasVide } = await import("./rdp"));
});

describe("doitRafraichir : faut-il redemander l'image entière ([9]) au focus d'un bureau", () => {
  it("déjà affiché et non reparenté : rien à faire (clic sur l'onglet déjà actif)", () => {
    // Le canvas est déjà à l'écran et son conteneur n'a pas bougé : il n'a
    // rien perdu, et redemander l'image coûterait 33 Mo en 4K.
    expect(doitRafraichir(true, false, true)).toBe(false);
  });

  it("passe de caché à visible : rafraîchir (backing-store d'un canvas display:none)", () => {
    expect(doitRafraichir(false, false, true)).toBe(true);
  });

  it("reparenté en vue partagée : rafraîchir même si le canvas était déjà affiché", () => {
    // `appliquerVue` détruit et recrée les `.volet` : le canvas passe brièvement
    // hors document, où WebKitGTK peut vider son backing-store. Se fier au seul
    // `display` (resté « flex ») supprimerait ce rafraîchissement à tort.
    expect(doitRafraichir(true, true, true)).toBe(true);
  });

  it("caché ET reparenté : rafraîchir", () => {
    expect(doitRafraichir(false, true, true)).toBe(true);
  });

  it("WebSocket pas encore ouverte : rien à envoyer (garde de readyState)", () => {
    // À la fin d'`openRdp`, `focusRdp` s'exécute dans la même tâche que la
    // création de la socket : elle est CONNECTING, donc aucun [9] ne part : le
    // serveur envoie déjà son image initiale.
    expect(doitRafraichir(false, false, false)).toBe(false);
    expect(doitRafraichir(false, true, false)).toBe(false);
    expect(doitRafraichir(true, true, false)).toBe(false);
  });
});

describe("un canvas revenu de display:none qui a gardé son image", () => {
  // Redemander l'écran entier à chaque retour sur un bureau coûterait 8,3 Mo
  // en 1080p, même immobile : la perte de l'image ne se suppose pas.
  it("un_canvas_qui_a_garde_son_image_ne_redemande_pas_l_ecran_entier", () => {
    expect(doitRafraichir(false, false, true, false)).toBe(false);
  });

  it("un_canvas_vide_au_retour_redemande_l_ecran_entier", () => {
    expect(doitRafraichir(false, false, true, true)).toBe(true);
  });

  it("le_reparentage_redemande_l_ecran_meme_si_le_canvas_parait_intact", () => {
    expect(doitRafraichir(true, true, true, false)).toBe(true);
    expect(doitRafraichir(false, true, true, false)).toBe(true);
  });

  it("la_sonde_lit_l_alpha_du_premier_pixel", () => {
    const canvas = document.createElement("canvas");
    let alpha = 255;
    canvas.getContext = (() => ({ getImageData: () => ({ data: [0, 0, 0, alpha] }) })) as unknown as typeof canvas.getContext;
    expect(canvasVide(canvas)).toBe(false);
    alpha = 0;
    expect(canvasVide(canvas)).toBe(true);
    // Illisible (contexte absent ou lecture refusée) : considéré comme vide.
    canvas.getContext = (() => { throw new Error("refusé"); }) as unknown as typeof canvas.getContext;
    expect(canvasVide(canvas)).toBe(true);
  });
});
