// @vitest-environment jsdom
// Durée de conservation du journal des commandes : aucune purge sans durée
// relue telle que choisie, et raccourcir la durée se confirme avant d'effacer.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";

class StockageMemoire implements Storage {
  m = new Map<string, string>();
  casse = false;
  get length() { return this.m.size; }
  clear() { this.m.clear(); }
  getItem(k: string) { if (this.casse) throw new Error("stockage refusé"); return this.m.get(k) ?? null; }
  key(i: number) { return [...this.m.keys()][i] ?? null; }
  removeItem(k: string) { this.m.delete(k); }
  setItem(k: string, v: string) { if (this.casse) throw new Error("stockage refusé"); this.m.set(k, String(v)); }
}
const stockage = new StockageMemoire();
Object.defineProperty(globalThis, "localStorage", { value: stockage, configurable: true });

const invoke = vi.hoisted(() => vi.fn(() => Promise.resolve()));
const askConfirm = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("./dialogues", () => ({ askConfirm }));

const CLE = "avash.journal.commandes.jours";
let mod: typeof import("./conservation-journal");
const purges = () => invoke.mock.calls.filter((c) => (c as unknown[])[0] === "journal_purger").map((c) => (c as unknown[])[1]);

function liste(valeur: string): HTMLSelectElement {
  document.body.innerHTML = "";
  const l = document.createElement("select");
  for (const v of ["30", "90", "180", "365", "730"]) l.add(new Option(v, v));
  l.value = valeur;
  document.body.appendChild(l);
  return l;
}

beforeAll(async () => {
  window.__AVASH_LANGUE = "fr";
  mod = await import("./conservation-journal");
});

beforeEach(() => {
  stockage.clear();
  stockage.casse = false;
  invoke.mockClear();
  askConfirm.mockReset();
});

describe("purge au démarrage", () => {
  it("un_stockage_vide_ne_purge_rien", () => {
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([]);
  });

  it("un_stockage_illisible_ne_purge_rien", () => {
    stockage.casse = true;
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([]);
  });

  it("un_journal_allume_sans_duree_choisie_suit_celle_qu_affichent_les_reglages", () => {
    stockage.setItem("avash.journal.commandes", "1");
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([{ jours: 90 }]);
    expect(stockage.getItem(CLE)).toBe("90");
  });

  it("un_journal_eteint_depuis_garde_sa_duree_affichee", () => {
    // Éteint, il ne note plus rien, mais ses fichiers en clair restent.
    stockage.setItem("avash.journal.commandes", "0");
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([{ jours: 90 }]);
  });

  it("une_exception_allumee_suffit", () => {
    stockage.setItem("avash.journal.commandes.hotes", JSON.stringify({ web: true }));
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([{ jours: 90 }]);
  });

  it("une_duree_abimee_ne_purge_rien", () => {
    stockage.setItem("avash.journal.commandes", "1");
    stockage.setItem(CLE, "abc");
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([]);
  });

  it("la_duree_choisie_relue_purge_selon_elle", () => {
    stockage.setItem(CLE, "730");
    mod.purgerJournalAuDemarrage();
    expect(purges()).toEqual([{ jours: 730 }]);
  });
});

describe("changer la durée", () => {
  it("raccourcir_demande_confirmation_et_le_refus_n_efface_rien", async () => {
    stockage.setItem(CLE, "730");
    askConfirm.mockResolvedValue(false);
    const l = liste("30");
    await mod.changerDureeJournal(l);
    expect(askConfirm).toHaveBeenCalledTimes(1);
    const [texte, options] = askConfirm.mock.calls[0] as [string, { ok: string; danger?: boolean }];
    expect(texte).toContain("30 jours");
    expect(texte).toContain("2 ans");
    expect(options.danger).not.toBe(false);
    expect(purges()).toEqual([]);
    expect(stockage.getItem(CLE)).toBe("730");
    expect(l.value).toBe("730");
  });

  it("raccourcir_confirme_retient_la_duree_et_purge_selon_elle", async () => {
    stockage.setItem(CLE, "730");
    askConfirm.mockResolvedValue(true);
    await mod.changerDureeJournal(liste("30"));
    expect(stockage.getItem(CLE)).toBe("30");
    expect(purges()).toEqual([{ jours: 30 }]);
  });

  it("allonger_ne_demande_rien_et_n_efface_rien", async () => {
    stockage.setItem(CLE, "90");
    await mod.changerDureeJournal(liste("365"));
    expect(askConfirm).not.toHaveBeenCalled();
    expect(purges()).toEqual([]);
    expect(stockage.getItem(CLE)).toBe("365");
  });

  it("le_refus_d_une_duree_hors_liste_la_remet_dans_la_liste", async () => {
    stockage.setItem(CLE, "45");
    askConfirm.mockResolvedValue(false);
    const l = liste("30");
    await mod.changerDureeJournal(l);
    expect(l.value).toBe("45");
    expect(l.selectedOptions[0].textContent).toBe("45 jours");
  });
});
