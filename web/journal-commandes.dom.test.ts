// @vitest-environment jsdom
// Fenêtre du journal des commandes : ce qu'elle montre, ce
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
  { t: 1_899_352_860, s: 2, session: "prod-db", cible: "ada@10.0.0.6:22", commande: "psql -c 'select 1'", code: 1 },
  { t: 1_899_352_800, s: 1, session: "prod-web", cible: "ada@10.0.0.5:22", commande: "echo <img src=x onerror=window.piege=1>" },
];

let mod: typeof import("./journal-commandes");
let prefs: typeof import("./prefs");

beforeAll(async () => {
  // Le corps de la page tel quel : un script inséré par innerHTML ne s'exécute
  // jamais, inutile de le filtrer.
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
    await vi.waitFor(() => expect(lignes()).toHaveLength(1));
    filtre.value = "introuvable";
    filtre.dispatchEvent(new Event("input"));
    await vi.waitFor(() => expect(lignes()).toHaveLength(0));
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
    // Rouvrir la fenêtre pendant une lecture longue n'empile pas les lectures :
    // le cœur arrête l'ancienne (`annulee`), et la page ignore sa réponse.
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

  it("raccourcir la durée se confirme, puis purge selon la durée choisie", async () => {
    await mod.journalOpen();
    const duree = document.getElementById("journal-duree") as HTMLSelectElement;
    expect(duree.value).toBe("90");
    duree.value = "30";
    duree.dispatchEvent(new Event("change"));
    const modale = document.getElementById("confirm-modal")!;
    await vi.waitFor(() => expect(modale.classList.contains("open")).toBe(true));
    expect(document.getElementById("confirm-title")!.textContent).toContain("30");
    // La même question que dans les Paramètres (`changerDureeJournal`).
    const i18n = await import("./i18n");
    expect(document.getElementById("confirm-title")!.textContent).toBe(
      i18n.tTexte("journal-duree-raccourcir-question", { apres: i18n.t("journal-duree-30j") }),
    );
    expect(invoke).not.toHaveBeenCalledWith("journal_purger", expect.anything());
    document.getElementById("confirm-ok")!.click();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("journal_purger", { jours: 30 }));
    expect(prefs.dureeJournal()).toBe(30);
  });

  it("raccourcir la durée puis refuser ne purge rien et remet la liste", async () => {
    await mod.journalOpen();
    const duree = document.getElementById("journal-duree") as HTMLSelectElement;
    duree.value = "30";
    duree.dispatchEvent(new Event("change"));
    const modale = document.getElementById("confirm-modal")!;
    await vi.waitFor(() => expect(modale.classList.contains("open")).toBe(true));
    document.getElementById("confirm-cancel")!.click();
    await vi.waitFor(() => expect(duree.value).toBe("90"));
    expect(prefs.dureeJournal()).toBe(90);
    expect(invoke).not.toHaveBeenCalledWith("journal_purger", expect.anything());
  });

  it("allonger la durée ne demande rien", async () => {
    await mod.journalOpen();
    const duree = document.getElementById("journal-duree") as HTMLSelectElement;
    duree.value = "180";
    duree.dispatchEvent(new Event("change"));
    // Allonger n'efface rien : la durée est retenue, sans question ni purge.
    await vi.waitFor(() => expect(prefs.dureeJournal()).toBe(180));
    expect(document.getElementById("confirm-modal")!.classList.contains("open")).toBe(false);
    expect(invoke).not.toHaveBeenCalledWith("journal_purger", expect.anything());
  });

  it("le filtre ne reformate aucune date à la frappe", async () => {
    const beaucoup = Array.from({ length: 2_000 }, (_, i) => ({ ...ENTREES[0], t: ENTREES[0].t + i, commande: `cmd ${i}` }));
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "journal_lister" ? { entrees: beaucoup, sessions_indisponibles: false } : null));
    // Un formateur qui compte ses dates ; la langue change pour que la
    // fenêtre en construise un neuf.
    const Origine = Intl.DateTimeFormat;
    let formats = 0;
    class Compteur extends Origine {
      override format(d?: Date | number): string {
        formats++;
        return super.format(d);
      }
    }
    Intl.DateTimeFormat = Compteur as typeof Intl.DateTimeFormat;
    const i18n = await import("./i18n");
    const avant = i18n.langue();
    i18n.setLangue(avant === "en" ? "fr" : "en");
    try {
      await mod.journalOpen();
      expect(formats).toBeGreaterThan(0);
      formats = 0;
      const filtre = document.getElementById("journal-filtre") as HTMLInputElement;
      for (const mot of ["c", "cm", "cmd", "cmd 19"]) {
        filtre.value = mot;
        filtre.dispatchEvent(new Event("input"));
      }
      await vi.waitFor(() => expect(lignes().length).toBeLessThan(500));
      expect(formats).toBe(0);
    } finally {
      Intl.DateTimeFormat = Origine;
      i18n.setLangue(avant);
    }
  });

  it("dit « 1 autre commande » au singulier, dans les deux langues", async () => {
    const beaucoup = Array.from({ length: 501 }, (_, i) => ({ ...ENTREES[0], t: ENTREES[0].t + i, commande: `cmd ${i}` }));
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "journal_lister" ? { entrees: beaucoup, sessions_indisponibles: false } : null));
    await mod.journalOpen();
    const texte = document.querySelector("#journal-liste .empty")!.textContent!;
    expect(texte).toMatch(/^1 (autre commande |more command:)/);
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

describe("interrupteur du journal des commandes en clair", () => {
  const ligne = () => document.getElementById("journal-etat-ligne") as HTMLElement;

  it("la logique : visible tant qu'il y a des fichiers en clair ou qu'il est allumé", () => {
    expect(mod.interrupteurEnClairVisible(true, false)).toBe(true);
    expect(mod.interrupteurEnClairVisible(false, true)).toBe(true);
    expect(mod.interrupteurEnClairVisible(true, true)).toBe(true);
    expect(mod.interrupteurEnClairVisible(false, false)).toBe(false);
  });

  it("visible avec des fichiers en clair, étiqueté comme le journal en clair (FR)", async () => {
    const i18n = await import("./i18n");
    i18n.setLangue("fr");
    await mod.journalOpen();
    expect(ligne().hidden).toBe(false);
    expect(document.getElementById("journal-etat")!.textContent).toMatch(/journal des commandes en clair/i);
    expect(document.getElementById("journal-bascule")!.textContent).toBe("Activer le journal en clair");
  });

  it("caché sans fichier en clair quand il est coupé, montré s'il est allumé", async () => {
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "journal_lister" ? { entrees: ENTREES, sessions_indisponibles: false } : false));
    await mod.journalOpen();
    expect(ligne().hidden).toBe(true);
    document.getElementById("journal-close")!.click();
    prefs.setJournalGlobal(true);
    await mod.journalOpen();
    expect(ligne().hidden).toBe(false);
  });

  it("dit le journal en clair en anglais aussi", async () => {
    const i18n = await import("./i18n");
    const avant = i18n.langue();
    i18n.setLangue(avant === "en" ? "fr" : "en");
    try {
      await mod.journalOpen();
      expect(document.getElementById("journal-etat")!.textContent).toMatch(/plain-text command log/i);
      expect(document.getElementById("journal-bascule")!.textContent).toBe("Turn the plain-text log on");
    } finally {
      i18n.setLangue("fr");
    }
  });
});

describe("repère d'onglet du journal", () => {
  function onglet(alias: string, serie = false, local = false): Session {
    const tab = document.createElement("div");
    tab.innerHTML = `<span class="state"></span><span class="label"></span>`;
    const s = { id: state.sessions.size + 1, alias, tab, closed: false, etat: "live", serie, local } as unknown as Session;
    state.sessions.set(s.id, s);
    return s;
  }

  it("suit le réglage et les exceptions, jamais sur une console série ni un terminal local", () => {
    const web = onglet("prod-web");
    const db = onglet("prod-db");
    const serie = onglet("/dev/ttyUSB0", true);
    const local = onglet("zsh (local)", false, true);
    mod.majReperesJournal();
    expect(web.tab.classList.contains("journal")).toBe(false);
    prefs.setJournalGlobal(true);
    prefs.basculerJournalPour("prod-db");
    mod.majReperesJournal();
    expect(web.tab.classList.contains("journal")).toBe(true);
    expect(web.tab.querySelector<HTMLElement>(".journal-repere")!.hidden).toBe(false);
    expect(db.tab.classList.contains("journal")).toBe(false);
    expect(serie.tab.classList.contains("journal")).toBe(false);
    expect(local.tab.classList.contains("journal")).toBe(false);
    // Le capteur ne relève rien non plus : un terminal local n'a pas de
    // journal de session à nourrir.
    expect(mod.capteurActifPourOnglet(web)).toBe(true);
    expect(mod.capteurActifPourOnglet(serie)).toBe(false);
    expect(mod.capteurActifPourOnglet(local)).toBe(false);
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

describe("capteur : journal de session toujours, journal en clair selon le réglage", () => {
  const afficher = (term: import("@xterm/xterm").Terminal, texte: string) =>
    new Promise<void>((r) => term.write(texte, r));

  async function passerCommande(actifEnClair: boolean) {
    const { Terminal } = await import("@xterm/xterm");
    prefs.setJournalGlobal(actifEnClair);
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

  // Une commande qui échoue aussitôt (`ls /absent`) : le shell écrit `C`, la
  // sortie et `D` d'un seul bloc, la commande et son code sont notés dans la
  // même lecture. Le cœur traite deux commandes Tauri sans ordre garanti : le
  // code ne part qu'une fois la commande arrivée, sinon il peut la doubler et
  // n'être rattaché à rien.
  it("le code de retour ne part qu'après l'arrivée de sa commande", async () => {
    const { Terminal } = await import("@xterm/xterm");
    prefs.setJournalGlobal(true);
    const arrivees: Record<string, () => void> = {};
    invoke.mockImplementation((cmd: string) =>
      cmd === "journal_session_cmd" || cmd === "journal_noter"
        ? new Promise<null>((r) => { arrivees[cmd] = () => r(null); })
        : Promise.resolve(null));
    const term = new Terminal({ cols: 80, rows: 24, allowProposedApi: true });
    const s = { id: 5, alias: "web", serie: false, closed: false, etat: "live" } as unknown as Session;
    const capteur = mod.brancherJournal(s, term)!;
    await afficher(term, "\x1b]133;B\x07$ ");
    for (const c of "ls /absent") {
      capteur.frappe(c);
      await afficher(term, c);
    }
    capteur.frappe("\r");
    await afficher(term, "\r\n\x1b]133;C\x07ls: introuvable\r\n\x1b]133;D;2\x07");
    const partis = () => invoke.mock.calls.map((c) => c[0]);
    expect(partis()).toEqual(["journal_session_cmd", "journal_noter"]);
    arrivees.journal_session_cmd!();
    arrivees.journal_noter!();
    await vi.waitFor(() => expect(partis()).toEqual([
      "journal_session_cmd", "journal_noter", "journal_session_exit", "journal_noter_code",
    ]));
    expect(invoke).toHaveBeenCalledWith("journal_session_exit", { id: 5, code: 2 });
    capteur.dispose();
    term.dispose();
  });

  it("journal des commandes allumé : le journal en clair reçoit aussi les siens", async () => {
    const appels = await passerCommande(true);
    expect(invoke).toHaveBeenCalledWith("journal_session_cmd", { id: 5, ligne: "ls", cwd: "/srv/app" });
    expect(appels).toContain("journal_noter");
    expect(appels).toContain("journal_noter_code");
  });
});


describe("capteur : un code ne va au journal en clair qu'avec sa commande", () => {
  // Journal coupé quand `make` part, allumé pendant qu'il tourne : son code
  // seul, écrit dans le journal en clair, se rattacherait à la dernière
  // commande sans code du même numéro d'onglet, celle d'un autre lancement.
  it("un code dont la commande n'a pas été notée en clair n'y est pas écrit", async () => {
    const { Terminal } = await import("@xterm/xterm");
    const afficher = (term: import("@xterm/xterm").Terminal, texte: string) =>
      new Promise<void>((r) => term.write(texte, r));
    prefs.setJournalGlobal(false);
    const term = new Terminal({ cols: 80, rows: 24, allowProposedApi: true });
    const s = { id: 5, alias: "web", serie: false, closed: false, etat: "live" } as unknown as Session;
    const capteur = mod.brancherJournal(s, term)!;
    await afficher(term, "\x1b]133;B\x07$ ");
    for (const c of "make") {
      capteur.frappe(c);
      await afficher(term, c);
    }
    capteur.frappe("\r");
    await afficher(term, "\r\n\x1b]133;C\x07");
    prefs.setJournalGlobal(true);
    await afficher(term, "erreur\r\n\x1b]133;D;2\x07");
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("journal_session_exit", { id: 5, code: 2 }));
    expect(invoke.mock.calls.map((c) => c[0])).not.toContain("journal_noter_code");
    capteur.dispose();
    term.dispose();
  });
});
