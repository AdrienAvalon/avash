// @vitest-environment jsdom
// Fenêtre du journal des commandes (24 novembre 2026) : ce qu'elle montre, ce
// qu'elle demande au cœur, et le repère d'onglet qui dit que le journal tourne.
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";
import { state, type Session } from "./etat";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

// Même stockage que prefs.test.ts : le `localStorage` global de Node est inerte.
class StockageMemoire implements Storage {
  private m = new Map<string, string>();
  get length() { return this.m.size; }
  clear() { this.m.clear(); }
  getItem(k: string) { return this.m.get(k) ?? null; }
  key(i: number) { return [...this.m.keys()][i] ?? null; }
  removeItem(k: string) { this.m.delete(k); }
  setItem(k: string, v: string) { this.m.set(k, String(v)); }
}
const stockage = new StockageMemoire();
Object.defineProperty(globalThis, "localStorage", { value: stockage, configurable: true, writable: true });

const ENTREES = [
  { t: 1_795_500_060, s: 2, session: "prod-db", cible: "ada@10.0.0.6:22", commande: "psql -c 'select 1'", code: 1 },
  { t: 1_795_500_000, s: 1, session: "prod-web", cible: "ada@10.0.0.5:22", commande: "echo <img src=x onerror=window.piege=1>" },
];

let mod: typeof import("./journal-commandes");
let prefs: typeof import("./prefs");

beforeAll(async () => {
  // Le corps de la page tel quel : un script inséré par innerHTML ne s'exécute
  // jamais, inutile de le filtrer (le filtre faisait lever deux alertes CodeQL
  // sur la PR #113, sans objet ici).
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  mod = await import("./journal-commandes");
  prefs = await import("./prefs");
});

beforeEach(() => {
  stockage.clear();
  invoke.mockReset();
  invoke.mockImplementation((cmd: string) =>
    Promise.resolve(cmd === "journal_lister"
      ? { entrees: ENTREES, sessions_indisponibles: false }
      : cmd === "journal_anciens_fichiers"
        ? true
        : null),
  );
  document.getElementById("journal-modal")!.classList.remove("open");
  (document.getElementById("journal-filtre") as HTMLInputElement).value = "";
  state.sessions.clear();
});

const lignes = () => [...document.querySelectorAll("#journal-liste .journal-row")];

describe("fenêtre du journal des commandes", () => {
  it("montre les commandes en texte, jamais en HTML", async () => {
    await mod.journalOpen();
    expect(lignes()).toHaveLength(2);
    expect(document.querySelector("#journal-liste img")).toBeNull();
    expect(lignes()[1].querySelector(".commande")!.textContent).toBe("echo <img src=x onerror=window.piege=1>");
    expect(lignes()[0].querySelector(".code")!.textContent).toContain("1");
    expect(lignes()[0].querySelector(".ou")!.textContent).toBe("prod-db · ada@10.0.0.6:22");
  });

  it("filtre sur chaque mot, connexion et commande confondues", async () => {
    await mod.journalOpen();
    const filtre = document.getElementById("journal-filtre") as HTMLInputElement;
    filtre.value = "PROD-DB select";
    filtre.dispatchEvent(new Event("input"));
    expect(lignes()).toHaveLength(1);
    filtre.value = "introuvable";
    filtre.dispatchEvent(new Event("input"));
    expect(lignes()).toHaveLength(0);
    expect(document.querySelector("#journal-liste .empty")).not.toBeNull();
  });

  it("dit que le journal est coupé, et l'allume", async () => {
    await mod.journalOpen();
    const bascule = document.getElementById("journal-bascule")!;
    expect(prefs.journalGlobal()).toBe(false);
    const avant = bascule.textContent;
    bascule.click();
    expect(prefs.journalGlobal()).toBe(true);
    expect(bascule.textContent).not.toBe(avant);
  });

  it("borne la lecture à la durée de conservation", async () => {
    prefs.setDureeJournal(30);
    await mod.journalOpen();
    expect(invoke).toHaveBeenCalledWith("journal_lister", { jours: 30, page: expect.any(Number), demande: expect.any(Number) });
  });

  it("une lecture remplacée par une plus récente n'écrase pas la fenêtre", async () => {
    // Revue finale de la phase 2 : rouvrir la fenêtre pendant une lecture
    // longue empilait les lectures ; le cœur arrête l'ancienne (`annulee`),
    // et la page ignore sa réponse.
    let liberer: (v: unknown) => void = () => {};
    invoke.mockImplementation((cmd: string) =>
      cmd === "journal_lister"
        ? new Promise((r) => { liberer = r; })
        : Promise.resolve(false),
    );
    const premiere = mod.journalOpen();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("journal_lister", expect.anything()));
    const lente = liberer;
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "journal_lister" ? { entrees: ENTREES, sessions_indisponibles: false } : false),
    );
    await mod.journalOpen();
    expect(lignes()).toHaveLength(2);
    lente({ entrees: [], sessions_indisponibles: false, annulee: true });
    await premiere;
    expect(lignes()).toHaveLength(2);
    const numeros = invoke.mock.calls.filter((c) => c[0] === "journal_lister").map((c) => (c[1] as { demande: number }).demande);
    expect(numeros[1]).toBeGreaterThan(numeros[0]);
  });

  it("dit quand les journaux de session n'ont pas pu être lus, sans vider la fenêtre", async () => {
    const avert = document.getElementById("journal-avertissement") as HTMLElement;
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "journal_lister" ? { entrees: ENTREES, sessions_indisponibles: true } : false),
    );
    await mod.journalOpen();
    expect(avert.hidden).toBe(false);
    expect(avert.textContent).not.toBe("");
    expect(lignes()).toHaveLength(2);
    document.getElementById("journal-close")!.click();
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "journal_lister" ? { entrees: ENTREES, sessions_indisponibles: false } : false),
    );
    await mod.journalOpen();
    expect(avert.hidden).toBe(true);
  });

  it("montre le répertoire courant d'une commande de session, en texte", async () => {
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(
        cmd === "journal_lister"
          ? {
              entrees: [{ t: 1, s: 1, session: "p", cible: "a@h", commande: "ls", cwd: "/srv/<b>x</b>" }],
              sessions_indisponibles: false,
            }
          : false,
      ),
    );
    await mod.journalOpen();
    expect(lignes()[0].querySelector(".cwd")!.textContent).toBe("/srv/<b>x</b>");
    expect(document.querySelector("#journal-liste b")).toBeNull();
  });

  it("purge selon la durée choisie", async () => {
    await mod.journalOpen();
    const duree = document.getElementById("journal-duree") as HTMLSelectElement;
    expect(duree.value).toBe("90");
    duree.value = "30";
    duree.dispatchEvent(new Event("change"));
    expect(prefs.dureeJournal()).toBe(30);
    expect(invoke).toHaveBeenCalledWith("journal_purger", { jours: 30 });
  });

  it("exporte avec le décalage horaire du poste, sans chemin venu de la page", async () => {
    await mod.journalOpen();
    document.getElementById("journal-exporter")!.click();
    expect(invoke).toHaveBeenCalledWith("journal_exporter", {
      decalageMinutes: -new Date().getTimezoneOffset(),
      jours: prefs.dureeJournal(),
    });
  });
});

describe("interrupteur de l'ancien journal", () => {
  const ligne = () => document.getElementById("journal-etat-ligne") as HTMLElement;

  it("la logique : visible tant qu'il y a d'anciens fichiers ou qu'il est allumé", () => {
    expect(mod.interrupteurAncienVisible(true, false)).toBe(true);
    expect(mod.interrupteurAncienVisible(false, true)).toBe(true);
    expect(mod.interrupteurAncienVisible(true, true)).toBe(true);
    expect(mod.interrupteurAncienVisible(false, false)).toBe(false);
  });

  it("visible avec d'anciens fichiers, étiqueté comme l'ancien journal (FR)", async () => {
    const i18n = await import("./i18n");
    i18n.setLangue("fr");
    await mod.journalOpen();
    expect(ligne().hidden).toBe(false);
    expect(document.getElementById("journal-etat")!.textContent).toMatch(/ancien journal/i);
    expect(document.getElementById("journal-bascule")!.textContent).toBe("Activer l'ancien journal");
  });

  it("caché sans ancien fichier quand il est coupé, montré s'il est allumé", async () => {
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "journal_lister" ? { entrees: ENTREES, sessions_indisponibles: false } : false));
    await mod.journalOpen();
    expect(ligne().hidden).toBe(true);
    document.getElementById("journal-close")!.click();
    prefs.setJournalGlobal(true);
    await mod.journalOpen();
    expect(ligne().hidden).toBe(false);
  });

  it("dit l'ancien journal en anglais aussi", async () => {
    const i18n = await import("./i18n");
    i18n.setLangue("en");
    try {
      await mod.journalOpen();
      expect(document.getElementById("journal-etat")!.textContent).toMatch(/old plain-text log/i);
      expect(document.getElementById("journal-bascule")!.textContent).toBe("Turn the old log on");
    } finally {
      i18n.setLangue("fr");
    }
  });
});

describe("repère d'onglet du journal", () => {
  function onglet(alias: string, serie = false): Session {
    const tab = document.createElement("div");
    tab.innerHTML = `<span class="state"></span><span class="label"></span>`;
    const s = { id: state.sessions.size + 1, alias, tab, closed: false, etat: "live", serie } as unknown as Session;
    state.sessions.set(s.id, s);
    return s;
  }

  it("suit le réglage et les exceptions, jamais sur une console série", () => {
    const web = onglet("prod-web");
    const db = onglet("prod-db");
    const serie = onglet("/dev/ttyUSB0", true);
    mod.majReperesJournal();
    expect(web.tab.classList.contains("journal")).toBe(false);
    prefs.setJournalGlobal(true);
    prefs.basculerJournalPour("prod-db");
    mod.majReperesJournal();
    expect(web.tab.classList.contains("journal")).toBe(true);
    expect(web.tab.querySelector<HTMLElement>(".journal-repere")!.hidden).toBe(false);
    expect(db.tab.classList.contains("journal")).toBe(false);
    expect(serie.tab.classList.contains("journal")).toBe(false);
    prefs.setJournalGlobal(false);
    mod.majReperesJournal();
    expect(web.tab.querySelector<HTMLElement>(".journal-repere")!.hidden).toBe(true);
  });

  it("le capteur d'un onglet note par le cœur, avec l'identifiant de l'onglet", async () => {
    const { Terminal } = await import("@xterm/xterm");
    const term = new Terminal({ cols: 80, rows: 24 });
    const s = onglet("prod-web");
    prefs.setJournalGlobal(true);
    const capteur = mod.brancherJournal(s, term)!;
    expect(capteur).toBeDefined();
    const afficher = (x: string) => new Promise<void>((r) => term.write(x, r));
    await afficher("$ ");
    for (const c of "uptime") { capteur.frappe(c); await afficher(c); }
    capteur.frappe("\r");
    await afficher("\r\n$ ");
    expect(invoke).toHaveBeenCalledWith("journal_noter", { id: s.id, commande: "uptime" });
    capteur.dispose();
    term.dispose();
  });
});

describe("capteur : journal de session toujours, ancien journal selon le réglage", () => {
  const afficher = (term: import("@xterm/xterm").Terminal, texte: string) =>
    new Promise<void>((r) => term.write(texte, r));

  async function passerCommande(actifAncien: boolean) {
    const { Terminal } = await import("@xterm/xterm");
    prefs.setJournalGlobal(actifAncien);
    const term = new Terminal({ cols: 80, rows: 24, allowProposedApi: true });
    const s = { id: 5, alias: "web", serie: false, closed: false, etat: "live" } as unknown as Session;
    const capteur = mod.brancherJournal(s, term)!;
    await afficher(term, "\x1b]7;file://web/srv/app\x07\x1b]133;B\x07$ ");
    for (const c of "ls") {
      capteur.frappe(c);
      await afficher(term, c);
    }
    capteur.frappe("\r");
    await afficher(term, "\r\n\x1b]133;C\x07");
    await afficher(term, "\x1b]133;D;3\x07");
    capteur.dispose();
    term.dispose();
    return invoke.mock.calls.map((c) => c[0]);
  }

  it("journal des commandes coupé : le journal de session reçoit quand même la commande et le code", async () => {
    const appels = await passerCommande(false);
    expect(invoke).toHaveBeenCalledWith("journal_session_cmd", { id: 5, ligne: "ls", cwd: "/srv/app" });
    expect(invoke).toHaveBeenCalledWith("journal_session_exit", { id: 5, code: 3 });
    expect(appels).not.toContain("journal_noter");
    expect(appels).not.toContain("journal_noter_code");
  });

  it("journal des commandes allumé : l'ancien reçoit aussi les siens", async () => {
    const appels = await passerCommande(true);
    expect(invoke).toHaveBeenCalledWith("journal_session_cmd", { id: 5, ligne: "ls", cwd: "/srv/app" });
    expect(appels).toContain("journal_noter");
    expect(appels).toContain("journal_noter_code");
  });
});

