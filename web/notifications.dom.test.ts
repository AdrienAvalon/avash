// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { AVIS_MAX, notify, notifyErreur } from "./notifications";
import { t } from "./i18n";

describe("avis non bloquants", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="toasts"></div>';
  });

  // Une session ouverte sous sécurité dégradée a réussi : l'avis insiste
  // comme une erreur, sans s'intituler « Échec ».
  it("une_mise_en_garde_insiste_sans_se_dire_un_echec", () => {
    notify("Session VNC non chiffrée", "attention");
    const avis = document.querySelector(".toast");
    expect(avis?.querySelector(".titre")?.textContent).toBe(t("notif-attention"));
    expect(t("notif-attention")).not.toBe(t("notif-echec"));
    expect(avis?.getAttribute("role")).toBe("alert");
    expect(avis?.classList.contains("erreur")).toBe(true);
    expect(document.getElementById("toasts")?.getAttribute("aria-live")).toBe("assertive");
  });

  it("une_erreur_garde_son_titre", () => {
    notify("refus", "erreur");
    expect(document.querySelector(".toast .titre")?.textContent).toBe(t("notif-echec"));
  });
});

describe("avis qu'on a le temps de lire", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="toasts"></div>';
    vi.useFakeTimers();
  });
  afterEach(() => vi.useRealTimers());
  const bandeaux = () => document.querySelectorAll("#toasts .toast");

  it("un_avis_survole_reste_puis_part_apres_le_survol", () => {
    notifyErreur("tunnel refusé");
    const avis = bandeaux()[0] as HTMLElement;
    avis.dispatchEvent(new MouseEvent("mouseenter"));
    vi.advanceTimersByTime(20_000);
    expect(avis.isConnected).toBe(true);
    avis.dispatchEvent(new MouseEvent("mouseleave"));
    vi.advanceTimersByTime(9_000);
    expect(avis.isConnected).toBe(false);
  });

  it("un_avis_focalise_reste_et_se_ferme_au_clavier", () => {
    notifyErreur("export écrit dans /tmp/x");
    const avis = bandeaux()[0] as HTMLElement;
    expect(avis.tabIndex).toBe(0);
    avis.focus();
    vi.advanceTimersByTime(20_000);
    expect(avis.isConnected).toBe(true);
    avis.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(avis.isConnected).toBe(false);
  });

  it("une_rafale_d_avis_reste_bornee", () => {
    for (let i = 0; i < 20; i++) notifyErreur(`avertissement ${i}`);
    expect(bandeaux().length).toBeLessThanOrEqual(AVIS_MAX);
    // Les plus récents restent.
    expect(bandeaux()[bandeaux().length - 1].textContent).toContain("avertissement 19");
  });
});

describe("avis rogné sous une fenêtre ouverte", () => {
  type Vue = { intersectionRatio: number };
  const observateurs: { voir: (r: number) => void; cible: Element | null; racine: unknown; arrete: boolean }[] = [];
  beforeEach(() => {
    document.body.innerHTML = '<div id="toasts"></div>';
    observateurs.length = 0;
    vi.useFakeTimers();
    vi.stubGlobal("IntersectionObserver", class {
      private readonly o: (typeof observateurs)[number];
      constructor(suite: (v: Vue[]) => void, options: { root: unknown }) {
        this.o = { voir: (r) => suite([{ intersectionRatio: r }]), cible: null, racine: options.root, arrete: false };
        observateurs.push(this.o);
      }
      observe(e: Element) { this.o.cible = e; }
      disconnect() { this.o.arrete = true; }
    });
  });
  afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

  it("un_avis_invisible_attend_d_etre_vu_pour_partir", () => {
    notifyErreur("tunnel refusé");
    const avis = document.querySelector(".toast")!;
    const [o] = observateurs;
    expect(o?.cible).toBe(avis);
    expect(o?.racine).toBe(document.getElementById("toasts"));
    vi.advanceTimersByTime(5_000);
    o?.voir(0.1);
    vi.advanceTimersByTime(60_000);
    expect(avis.isConnected).toBe(true);
    // Visible, il a tout son temps, et une mesure de plus ne le rallonge pas.
    o?.voir(1);
    vi.advanceTimersByTime(5_000);
    o?.voir(0.9);
    vi.advanceTimersByTime(3_999);
    expect(avis.isConnected).toBe(true);
    vi.advanceTimersByTime(1);
    expect(avis.isConnected).toBe(false);
    expect(o?.arrete).toBe(true);
  });
});

describe("un bandeau chassé par les suivants", () => {
  it("joue ce qu'il devait faire en partant", () => {
    const parti = vi.fn();
    notify("à défaire", "succes", { action: { libelle: "Annuler", agir: () => {} }, sansAction: parti });
    for (let i = 0; i < AVIS_MAX; i++) notify(`n${i}`);
    expect(parti).toHaveBeenCalledTimes(1);
  });
});
