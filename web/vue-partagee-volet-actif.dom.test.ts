// @vitest-environment jsdom
// Vue partagée : le volet qui reçoit le clavier (focus) ou un appui devient
// l'onglet actif, pour que le menu, le collage, Ctrl+W et la barre de sécurité
// visent la session que l'utilisateur regarde. Le rendre actif ne déplace
// aucun nœud sous le pointeur.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const appel = vi.hoisted(() => ({ focusTab: vi.fn() }));
vi.mock("./rdp", () => ({ rdpSessions: new Map(), marquerVisibilite: vi.fn() }));
vi.mock("./raccourcis", () => ({
  orderedTabs: () => [
    { kind: "ssh", id: 1 },
    { kind: "ssh", id: 2 },
  ],
  focusTab: appel.focusTab,
}));

import { state, type Session } from "./etat";
import { appliquerVue, basculerPartage, surFermeture, surFocus, vuePartagee } from "./vue-partagee";

function monterSession(id: number): HTMLElement {
  const conteneur = document.createElement("div");
  conteneur.className = "xterm-container";
  const element = document.createElement("div");
  const saisie = document.createElement("textarea");
  element.appendChild(saisie);
  conteneur.appendChild(element);
  document.getElementById("terminal")!.appendChild(conteneur);
  state.sessions.set(id, { alias: `srv-${id}`, term: { element }, fit: { fit: () => {} } } as unknown as Session);
  return saisie;
}

let saisies: HTMLElement[] = [];

beforeEach(() => {
  document.body.innerHTML = `<div id="terminal"></div><div id="terminal-empty"></div><span id="tb-name">Avash</span><div id="chemin"></div><div id="touches"></div>`;
  state.sessions.clear();
  state.active = 1;
  saisies = [monterSession(1), monterSession(2)];
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    cb(0);
    return 0;
  });
  // Ce que fait `focusSession` : l'actif change, la vue se réapplique.
  appel.focusTab.mockReset();
  appel.focusTab.mockImplementation((o: { kind: "ssh"; id: number }) => {
    const precedent = state.active === null ? null : { kind: "ssh" as const, id: state.active };
    state.active = o.id;
    surFocus(o, precedent);
    appliquerVue();
  });
});

afterEach(() => {
  if (vuePartagee()) surFermeture({ kind: "ssh", id: state.active ?? 1 });
  vi.unstubAllGlobals();
});

const volet = (nom: string) => document.querySelector<HTMLElement>(`#terminal > .volet.${nom}`)!;

describe("Vue partagée : le volet qui a le clavier est l'actif", () => {
  it("le_focus_dans_le_volet_inactif_le_rend_actif", () => {
    basculerPartage(); // 1 (actif, gauche) | 2 (droit)
    saisies[1].dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    expect(appel.focusTab).toHaveBeenCalledWith({ kind: "ssh", id: 2 });
    expect(state.active).toBe(2);
  });

  it("un_appui_dans_le_volet_inactif_le_rend_actif_avant_le_menu", () => {
    basculerPartage();
    let actifAuMenu: number | null = null;
    saisies[1].addEventListener("contextmenu", () => (actifAuMenu = state.active));
    saisies[1].dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 2 }));
    saisies[1].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    expect(actifAuMenu).toBe(2);
  });

  it("le_volet_actif_ne_redemande_rien", () => {
    basculerPartage();
    saisies[0].dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    expect(appel.focusTab).not.toHaveBeenCalled();
  });

  it("rendre_un_volet_actif_ne_deplace_aucun_conteneur", () => {
    basculerPartage();
    const gauche = volet("gauche");
    const droit = volet("droit");
    const conteneurDroit = droit.firstElementChild;
    saisies[1].dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    appliquerVue(); // tout changement d'onglet la rappelle
    expect(volet("gauche")).toBe(gauche);
    expect(volet("droit")).toBe(droit);
    expect(droit.firstElementChild).toBe(conteneurDroit);
  });

  it("le_volet_actif_est_marque", () => {
    basculerPartage();
    expect(volet("gauche").classList.contains("actif")).toBe(true);
    expect(volet("droit").classList.contains("actif")).toBe(false);
    saisies[1].dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    expect(volet("gauche").classList.contains("actif")).toBe(false);
    expect(volet("droit").classList.contains("actif")).toBe(true);
  });
});
