// @vitest-environment jsdom
// La fenêtre des paramètres, ouverte par un bouton plutôt que par Ctrl+K seul.
// Elle montre l'état de chaque réglage à l'ouverture, et chaque contrôle fait
// ce que fait sa bascule de palette.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const stockage = new Map<string, string>();
Object.defineProperty(globalThis, "localStorage", {
  value: {
    getItem: (k: string) => stockage.get(k) ?? null,
    setItem: (k: string, v: string) => void stockage.set(k, String(v)),
    removeItem: (k: string) => void stockage.delete(k),
    clear: () => stockage.clear(),
  },
  configurable: true,
  writable: true,
});

const ws = { readyState: 1 };
const rdp = vi.hoisted(() => ({ annoncerPartageClip: vi.fn(), rdpSessions: new Map() }));
const journal = vi.hoisted(() => {
  let actif = false;
  return {
    basculerJournal: vi.fn(() => {
      actif = !actif;
      localStorage.setItem("avash.journal.commandes", actif ? "1" : "0");
    }),
    journalOpen: vi.fn(),
    majReperesJournal: vi.fn(),
    purgerJournal: vi.fn(),
  };
});
const outils = vi.hoisted(() => ({ setFontSize: vi.fn() }));
const coeur = vi.hoisted(() => ({ invoke: vi.fn(() => Promise.resolve()) }));
vi.mock("@tauri-apps/api/core", () => coeur);
vi.mock("./rdp", () => rdp);
vi.mock("./journal-commandes", () => journal);
vi.mock("./terminal-outils", () => outils);
// theme.ts lit renderHosts dans le module d'entrée, qui chargerait toute
// l'application.
vi.mock("./main", () => ({ renderHosts: vi.fn() }));

let parametres: typeof import("./parametres");
let prefs: typeof import("./prefs");
const apresLangue = vi.fn();

const $ = (id: string) => document.getElementById(id) as HTMLInputElement;
function changer(id: string, valeur?: string): void {
  const el = $(id);
  if (valeur === undefined) el.checked = !el.checked;
  else el.value = valeur;
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

beforeAll(async () => {
  // jsdom n'a pas matchMedia, que theme.ts interroge au chargement.
  window.matchMedia = ((): MediaQueryList =>
    ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  (await import("./i18n")).setLangue("fr");
  prefs = await import("./prefs");
  parametres = await import("./parametres");
  parametres.brancherParametres({ langue: apresLangue });
  rdp.rdpSessions.set(1, { ws });
});

beforeEach(() => {
  stockage.clear();
  vi.clearAllMocks();
  $("parametres-modal").classList.remove("open");
});

describe("fenêtre des paramètres", () => {
  it("la roue crantée l'ouvre, Échap et « Fermer » la ferment", () => {
    $("parametres-btn").click();
    expect($("parametres-modal").classList.contains("open")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect($("parametres-modal").classList.contains("open")).toBe(false);
    parametres.parametresOpen();
    $("parametres-close").click();
    expect($("parametres-modal").classList.contains("open")).toBe(false);
  });

  it("à l'ouverture, chaque contrôle montre le réglage en vigueur", () => {
    prefs.setPartageClipboard(false);
    prefs.setSonBureau(false);
    prefs.setSondeAuDemarrage(true);
    prefs.setDureeJournal(365);
    parametres.parametresOpen();
    expect($("param-clip").checked).toBe(false);
    expect($("param-son").checked).toBe(false);
    expect($("param-sante").checked).toBe(true);
    expect($("param-journal-duree").value).toBe("365");
    expect($("param-langue").value).toBe("fr");
  });

  it("une case change le réglage, sans attendre de fermeture", () => {
    parametres.parametresOpen();
    changer("param-son");
    expect(prefs.sonBureau()).toBe(false);
    changer("param-fermeture");
    expect(prefs.confirmerFermetureOnglet()).toBe($("param-fermeture").checked);
    changer("param-ctrl");
    expect(prefs.ctrlCopierColler(false)).toBe($("param-ctrl").checked);
  });

  it("le partage du presse-papiers prévient les bureaux ouverts, comme la palette", () => {
    parametres.parametresOpen();
    changer("param-clip");
    expect(prefs.partageClipboard()).toBe(false);
    expect(rdp.annoncerPartageClip).toHaveBeenCalledWith(ws);
  });

  it("le journal passe par sa bascule, et la durée purge les jours dépassés après confirmation", async () => {
    parametres.parametresOpen();
    changer("param-journal");
    expect(journal.basculerJournal).toHaveBeenCalledTimes(1);
    const purges = () => coeur.invoke.mock.calls.filter((c) => (c as unknown[])[0] === "journal_purger");
    coeur.invoke.mockClear();
    // Raccourcir (90 → 30) efface des fichiers : rien ne part avant l'accord.
    changer("param-journal-duree", "30");
    const boite = document.getElementById("confirm-modal")!;
    await vi.waitFor(() => expect(boite.classList.contains("open")).toBe(true));
    expect(prefs.dureeJournal()).toBe(90);
    expect(purges()).toHaveLength(0);
    document.getElementById("confirm-ok")!.click();
    await vi.waitFor(() => expect(purges()).toEqual([["journal_purger", { jours: 30 }]]));
    expect(prefs.dureeJournal()).toBe(30);
  });

  it("refuser de raccourcir la durée ne purge rien et remet la liste", async () => {
    localStorage.setItem("avash.journal.commandes.jours", "730");
    parametres.parametresOpen();
    coeur.invoke.mockClear();
    changer("param-journal-duree", "30");
    const boite = document.getElementById("confirm-modal")!;
    await vi.waitFor(() => expect(boite.classList.contains("open")).toBe(true));
    document.getElementById("confirm-cancel")!.click();
    await vi.waitFor(() => expect($("param-journal-duree").value).toBe("730"));
    expect(prefs.dureeJournal()).toBe(730);
    expect(coeur.invoke.mock.calls.some((c) => (c as unknown[])[0] === "journal_purger")).toBe(false);
  });

  it("le mode lecteur d'écran se règle ici et vaut pour les terminaux ouverts", async () => {
    const { state } = await import("./etat");
    const term = { options: { screenReaderMode: false } };
    state.sessions.set(92, { term } as never);
    try {
      parametres.parametresOpen();
      expect($("param-lecteur-ecran").checked).toBe(false);
      changer("param-lecteur-ecran");
      expect(prefs.lecteurEcran()).toBe(true);
      expect(term.options.screenReaderMode).toBe(true);
    } finally {
      state.sessions.delete(92);
    }
  });

  it("la taille du texte passe par setFontSize, qui la borne et la retient", () => {
    parametres.parametresOpen();
    changer("param-taille", "18");
    expect(outils.setFontSize).toHaveBeenCalledWith(18);
  });

  // L'historique se règle ici (1 000 à 50 000 lignes) et vaut aussi pour les
  // terminaux déjà ouverts.
  it("l'historique du terminal vaut 10 000 lignes par défaut et suit le réglage, terminaux ouverts compris", async () => {
    const { state } = await import("./etat");
    const term = { options: { scrollback: 10000 } };
    state.sessions.set(91, { term } as never);
    try {
      parametres.parametresOpen();
      expect($("param-historique").value).toBe("10000");
      changer("param-historique", "5000");
      expect(prefs.historiqueTerminal()).toBe(5000);
      expect(term.options.scrollback).toBe(5000);
      changer("param-historique", "50000");
      expect(term.options.scrollback).toBe(50000);
      parametres.parametresOpen();
      expect($("param-historique").value).toBe("50000");
    } finally {
      state.sessions.delete(91);
    }
  });

  it("changer de langue retraduit la page et la barre latérale", () => {
    parametres.parametresOpen();
    changer("param-langue", "en");
    expect(document.getElementById("parametres-modal-title")!.textContent).toBe("Settings");
    expect(apresLangue).toHaveBeenCalled();
    expect(journal.majReperesJournal).toHaveBeenCalled();
    changer("param-langue", "fr");
  });
});
