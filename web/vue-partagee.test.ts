// @vitest-environment jsdom
// `closeRdp` et `closeSession` ne rappellent `appliquerVue` que pour l'onglet
// actif : `surFermeture` réapplique donc la vue elle-même, pour que fermer le
// volet INACTIF mette fin au partage dans le DOM.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// On coupe la vue de son import lourd `./rdp` (Tauri, audio, WebSocket) : cette
// vue ne connaît pas le protocole et un scénario SSH suffit à voir le défaut.
// `rdpSessions` reste vide, `marquerVisibilite` n'est donc jamais appelé.
vi.mock("./rdp", () => ({ rdpSessions: new Map(), marquerVisibilite: vi.fn() }));
// `orderedTabs` sert à `basculerPartage` pour choisir l'onglet du volet droit.
vi.mock("./raccourcis", () => ({
  orderedTabs: () => [
    { kind: "ssh", id: 1 },
    { kind: "ssh", id: 2 },
  ],
}));

import { state, type Session } from "./etat";
import { appliquerVue, basculerPartage, surFermeture, vuePartagee } from "./vue-partagee";

/** Monte une fausse session SSH : un `.xterm-container` dans `#terminal`, dont
 *  l'élément intérieur joue le rôle de `term.element` (ce que la vue déplace). */
function monterSession(id: number): void {
  const conteneur = document.createElement("div");
  conteneur.className = "xterm-container";
  const element = document.createElement("div");
  conteneur.appendChild(element);
  document.getElementById("terminal")!.appendChild(conteneur);
  // `alias` : la barre de titre le nettoie, et une session en a toujours un.
  state.sessions.set(id, { alias: `srv-${id}`, term: { element }, fit: { fit: () => {} } } as unknown as Session);
}

beforeEach(() => {
  // `appliquerVue` repeint aussi la barre de titre intégrée : le nœud doit
  // exister, sinon `setTitlebar` lève sur un DOM partiel.
  document.body.innerHTML = `<div id="terminal"></div><div id="terminal-empty"></div><span id="tb-name">Avash</span><div id="chemin"></div><div id="touches"></div>`;
  state.sessions.clear();
  state.active = 1;
  monterSession(1);
  monterSession(2);
  // jsdom n'exécute pas de frame : la boucle de réajustement de `appliquerVue`
  // n'a pas besoin d'attendre, on la déroule tout de suite.
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    cb(0);
    return 0;
  });
});

afterEach(() => {
  // La vue garde `volets` en variable de module : on la remet à null d'un
  // dernier `surFermeture` pour ne pas fuir l'état d'un test à l'autre.
  if (vuePartagee()) surFermeture({ kind: "ssh", id: state.active ?? 1 });
  vi.unstubAllGlobals();
});

describe("Taille des terminaux", () => {
  it("la_zone_qui_change_de_taille_ajuste_une_fois_chaque_terminal_affiche", async () => {
    // Ni `resize` ni fin d'animation n'accompagnent un panneau qui s'ouvre quand
    // le système réduit les animations.
    vi.resetModules();
    const zones: Element[] = [];
    let changer = (): void => {};
    vi.stubGlobal("ResizeObserver", class {
      constructor(f: () => void) { changer = f; }
      observe(z: Element) { zones.push(z); }
    });
    const vue = await import("./vue-partagee");
    const { state: neuf } = await import("./etat");
    neuf.active = 1;
    const compte = [0, 0, 0];
    for (const id of [1, 2, 3]) {
      monterSession(id);
      neuf.sessions.set(id, { ...state.sessions.get(id)!, fit: { fit: () => { compte[id - 1]++; } } } as unknown as Session);
    }
    vue.appliquerVue();
    vue.basculerPartage();
    expect(zones).toEqual([document.getElementById("terminal")]);
    compte.fill(0);
    vi.useFakeTimers();
    try {
      // Une animation : une image toutes les 16 ms, un seul ajustement après.
      for (let i = 0; i < 10; i++) { changer(); vi.advanceTimersByTime(16); }
      expect(compte).toEqual([0, 0, 0]);
      vi.advanceTimersByTime(50);
      expect(compte).toEqual([1, 1, 0]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("Vue partagée : fin du partage", () => {
  it("fermer_le_volet_inactif_met_fin_au_partage", () => {
    basculerPartage(); // 1 (actif, gauche) | 2 (droit)
    expect(vuePartagee()).toBe(true);
    const terminal = document.getElementById("terminal")!;
    expect(terminal.classList.contains("partage")).toBe(true);
    expect(terminal.querySelectorAll(".volet").length).toBe(2);

    // On ferme l'onglet du volet DROIT, qui n'est pas l'actif : c'est le trou.
    surFermeture({ kind: "ssh", id: 2 });

    expect(vuePartagee()).toBe(false);
    expect(terminal.classList.contains("partage")).toBe(false);
    expect(terminal.querySelectorAll(".volet").length).toBe(0);
    // Le conteneur de l'actif est revenu à la racine de #terminal, visible.
    const actif = state.sessions.get(1)!.term.element!.parentElement as HTMLElement;
    expect(actif.parentElement).toBe(terminal);
    expect(actif.style.display).toBe("block");
  });

  it("fermer_le_volet_actif_met_fin_au_partage", () => {
    // Cas déjà couvert par les appelants (via focusTab), mais on vérifie que
    // `surFermeture` seul nettoie aussi quand l'actif tient un volet.
    basculerPartage(); // 1 (actif, gauche) | 2 (droit)
    surFermeture({ kind: "ssh", id: 1 });

    expect(vuePartagee()).toBe(false);
    const terminal = document.getElementById("terminal")!;
    expect(terminal.classList.contains("partage")).toBe(false);
    expect(terminal.querySelectorAll(".volet").length).toBe(0);
  });

  it("surFermeture_sans_partage_ne_touche_pas_le_DOM", () => {
    // Hors partage, fermer un onglet ne doit rien réappliquer : les appelants
    // s'en chargent selon l'onglet actif.
    const terminal = document.getElementById("terminal")!;
    terminal.classList.add("temoin");
    // Aucun partage en cours : le garde interdit tout effet.
    surFermeture({ kind: "ssh", id: 2 });
    expect(terminal.classList.contains("temoin")).toBe(true);
    // appliquerVue reste appelable directement, sans lever.
    expect(() => appliquerVue()).not.toThrow();
  });
});
