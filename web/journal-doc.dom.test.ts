// @vitest-environment jsdom
// « Générer un document » : la fenêtre sur
// la période du jour, les sessions cochées avec leur hôte, leur heure et leur
// état ; l'écran de relecture du compte rendu, qui ne montre que l'aperçu
// déjà masqué par le cœur et rend les indices retirés avec l'empreinte ;
// l'audit sous phrase d'archive ; le bandeau du document, facultatif et
// libre ; le repère de Ctrl+Maj+M ; et tout cela en français comme en
// anglais.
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

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(),
  ecouteurs: new Map<string, (ev: { payload: unknown }) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (nom: string, f: (ev: { payload: unknown }) => void) => {
    tauri.ecouteurs.set(nom, f);
    return Promise.resolve(() => {});
  },
}));
const dialogues = vi.hoisted(() => ({
  reponses: [] as (string | null)[],
  askPassword: vi.fn(),
  askConfirm: vi.fn(),
  askText: vi.fn(),
}));
vi.mock("./dialogues", () => ({
  askPassword: dialogues.askPassword,
  askConfirm: dialogues.askConfirm,
  askText: dialogues.askText,
}));
vi.mock("./secret-presse-papiers", () => ({ copierSecretPuisEffacer: vi.fn() }));
const avis = vi.hoisted(() => ({ notify: vi.fn(), notifyErreur: vi.fn() }));
vi.mock("./notifications", () => avis);

let jd: typeof import("./journal-doc");
let js: typeof import("./journal-session");
let i18n: typeof import("./i18n");
let etat: typeof import("./etat");

const $ = (id: string) => document.getElementById(id) as HTMLElement;
const caseA = (id: string) => $(id) as HTMLInputElement;

/** Une phrase d'archive de test, assez longue (constante : voir les détecteurs de secrets). */
const PHRASE_ARCHIVE = "une phrase d'archive de test";

const SESSIONS = {
  sessions: [
    {
      id: "a1",
      ouverture_ms: new Date(2030, 2, 14, 14, 5).getTime(),
      fin_ms: null,
      protocole: "ssh",
      hote: "srv-web.example.org",
      utilisateur: "ada",
      alias: "srv-web",
      etat: "intacte",
      motif: null,
    },
    {
      id: "b2",
      ouverture_ms: new Date(2030, 2, 14, 15, 30).getTime(),
      fin_ms: null,
      protocole: "ssh",
      hote: "db01",
      utilisateur: "bob",
      alias: "",
      etat: "alteree",
      motif: "sceau",
    },
  ],
  auteur: "ada",
};

const APERCU = {
  empreinte: "e".repeat(64),
  elements: [
    { index: 0, genre: "repere", machine: "srv-web", heure: "14:06", commande: null, cwd: null, code: null, sortie: [], omises: null, repere: "Mise à jour" },
    { index: 1, genre: "etape", machine: "srv-web", heure: "14:07", commande: "printenv | grep TOKEN", cwd: "/srv/www", code: 0, sortie: ["GITHUB_TOKEN=•••"], omises: null, repere: null },
    { index: 2, genre: "etape", machine: "srv-web", heure: "14:08", commande: "echo '<img src=x onerror=piege()>'", cwd: null, code: 0, sortie: ["<b>gras</b>"], omises: 3, repere: null },
    { index: 3, genre: "probleme", machine: "db01", heure: "15:31", commande: "pg_isready", cwd: null, code: 2, sortie: ["no response"], omises: null, repere: null },
  ],
};

function refus(message: string): Promise<never> {
  // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- forme réelle d'un refus de commande Tauri
  return Promise.reject(message);
}

/** `invoke` répond selon la commande ; le reste rend `undefined`. */
function repondre(reponses: Record<string, unknown>): void {
  tauri.invoke.mockImplementation((cmd: string) => {
    const r = reponses[cmd];
    if (r instanceof Error) return refus(r.message);
    return Promise.resolve(typeof r === "function" ? (r as () => unknown)() : r);
  });
}

function appels(cmd: string): unknown[] {
  return tauri.invoke.mock.calls.filter((c) => c[0] === cmd).map((c) => c[1]);
}

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  i18n = await import("./i18n");
  i18n.setLangue("fr");
  etat = await import("./etat");
  js = await import("./journal-session");
  js.brancherJournalSession();
  jd = await import("./journal-doc");
  jd.brancherGenerationDoc();
  jd.installerRaccourciRepere(window);
});

beforeEach(() => {
  vi.clearAllMocks();
  dialogues.reponses = [];
  dialogues.askPassword.mockImplementation(() => {
    const r = dialogues.reponses.shift();
    return Promise.resolve(r === undefined || r === null ? null : { password: r, remember: false });
  });
  i18n.setLangue("fr");
  $("jdoc-modal").classList.remove("open");
  $("jdoc-relecture-modal").classList.remove("open");
  for (const id of ["jdoc-procedure", "jdoc-compte-rendu", "jdoc-audit", "jdoc-reutilisable", "jdoc-relire-procedure"]) caseA(id).checked = id === "jdoc-procedure";
  // Les cases des options, à leur état de la page : un scénario qui les
  // change ne déteint pas sur le suivant.
  for (const id of ["jdoc-procedure-nettoyer", "jdoc-procedure-completes", "jdoc-procedure-couleurs", "jdoc-procedure-mdp", "jdoc-compte-rendu-nettoyer", "jdoc-compte-rendu-completes", "jdoc-compte-rendu-couleurs"]) {
    caseA(id).checked = caseA(id).defaultChecked;
  }
  caseA("jdoc-bandeau").value = "";
  caseA("jdoc-auteur").value = "";
});

async function ouvrir(): Promise<void> {
  repondre({ journal_doc_sessions: SESSIONS });
  await jd.ouvrirGenerationDoc();
}

describe("fenêtre « Générer un document »", () => {
  it("s'ouvre sur la journée, liste les sessions cochées avec hôte, heure et état", async () => {
    await ouvrir();
    expect($("jdoc-modal").classList.contains("open")).toBe(true);
    const de = caseA("jdoc-de").value;
    expect(de).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(caseA("jdoc-a").value).toBe(de);
    const [b] = appels("journal_doc_sessions") as { deMs: number; aMs: number }[];
    expect(b.aMs - b.deMs).toBe(24 * 3600 * 1000 - 1);
    expect(new Date(b.deMs).getHours()).toBe(0);
    const lignes = [...$("jdoc-sessions").querySelectorAll("li")];
    expect(lignes).toHaveLength(2);
    expect(lignes[0].textContent).toContain("srv-web (ada@srv-web.example.org)");
    expect(lignes[0].textContent).toContain("intacte");
    expect(lignes[1].textContent).toContain("bob@db01");
    const alteree = lignes[1].querySelector(".jdoc-session-etat")!;
    expect(alteree.textContent).toBe("altérée");
    expect((alteree as HTMLElement).title).toContain("scellé");
    expect([...$("jdoc-sessions").querySelectorAll<HTMLInputElement>("input")].every((c) => c.checked)).toBe(true);
    expect(caseA("jdoc-auteur").value).toBe("ada");
    // Le champ du bandeau est vide au départ.
    expect(caseA("jdoc-bandeau").value).toBe("");
  });

  it("une période sans session le dit, et générer sans session cochée ne demande rien au cœur", async () => {
    repondre({ journal_doc_sessions: { sessions: [], auteur: "" } });
    await jd.ouvrirGenerationDoc();
    expect($("jdoc-sessions").textContent).toBe("Aucune session dans cette période.");
    await jd.generer();
    expect($("jdoc-etat").textContent).toBe("Cochez au moins une session.");
    expect(appels("journal_doc_generer")).toEqual([]);
  });

  it("une réponse lente d'une période abandonnée n'écrase pas la plus récente", async () => {
    await ouvrir();
    let lente: (v: unknown) => void = () => {};
    tauri.invoke.mockImplementationOnce(() => new Promise((r) => (lente = r)));
    tauri.invoke.mockImplementationOnce(() => Promise.resolve({ sessions: [SESSIONS.sessions[1]], auteur: "ada" }));
    const premiere = jd.chargerSessions();
    await jd.chargerSessions();
    lente(SESSIONS);
    await premiere;
    expect($("jdoc-sessions").querySelectorAll("li")).toHaveLength(1);
  });

  it("changer la période relit la liste", async () => {
    await ouvrir();
    caseA("jdoc-de").value = "2030-02-15";
    caseA("jdoc-de").dispatchEvent(new Event("change"));
    await vi.waitFor(() => expect(appels("journal_doc_sessions")).toHaveLength(2));
    const b = appels("journal_doc_sessions")[1] as { deMs: number };
    expect(b.deMs).toBe(new Date(2030, 1, 15).getTime());
  });

  it("la procédure part avec les sessions cochées, bandeau vide, et l'état dit « Génération… »", async () => {
    await ouvrir();
    let liberer: (v: string) => void = () => {};
    repondre({ journal_doc_generer: () => new Promise((r) => (liberer = r)) });
    $("jdoc-sessions").querySelectorAll<HTMLInputElement>("input")[1].checked = false;
    const fini = jd.generer();
    await vi.waitFor(() => expect($("jdoc-etat").textContent).toBe("Génération…"));
    expect(($("jdoc-generer") as HTMLButtonElement).disabled).toBe(true);
    liberer("/home/ada/Documents/Avash/2030-03-14-sessions-srv-web-procedure");
    await fini;
    expect(($("jdoc-generer") as HTMLButtonElement).disabled).toBe(false);
    const [args] = appels("journal_doc_generer") as Record<string, unknown>[];
    expect(args.ids).toEqual(["a1"]);
    expect(args.exclusions).toEqual([]);
    expect(args.empreinte).toBeNull();
    expect(args.phrase).toBeNull();
    expect(args.options).toMatchObject({ profil: "procedure", bandeau: "", auteur: "ada" });
    // Le cœur refuse tout champ inconnu : la page n'envoie que ceux qu'il lit.
    expect(Object.keys(args.options as object).sort()).toEqual(
      ["auteur", "bandeau", "couleurs", "langue", "mots_de_passe", "nettoyer", "profil", "reutilisable", "sorties_completes", "titre"],
    );
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("Procédure écrit dans /home/ada/Documents/Avash"), "succes");
  });

  it("une boîte fermée sans choix ne notifie rien", async () => {
    await ouvrir();
    repondre({ journal_doc_generer: null });
    await jd.generer();
    expect(avis.notify).not.toHaveBeenCalled();
    expect(avis.notifyErreur).not.toHaveBeenCalled();
  });

  it("le compte rendu passe par la relecture : les éléments retirés partent avec l'empreinte", async () => {
    await ouvrir();
    caseA("jdoc-procedure").checked = false;
    caseA("jdoc-compte-rendu").checked = true;
    repondre({ journal_doc_apercu: APERCU, journal_doc_generer: "/tmp/compte-rendu" });
    const fini = jd.generer();
    await vi.waitFor(() => expect($("jdoc-relecture-modal").classList.contains("open")).toBe(true));
    const [apercu] = appels("journal_doc_apercu") as Record<string, unknown>[];
    expect(apercu.options).toMatchObject({ profil: "compte-rendu", bandeau: "" });
    const items = [...$("jdoc-relecture-liste").querySelectorAll("li")];
    expect(items).toHaveLength(4);
    expect(items[0].textContent).toContain("Repère");
    expect(items[0].textContent).toContain("Mise à jour");
    expect(items[1].textContent).toContain("GITHUB_TOKEN=•••");
    // Le répertoire annoncé par le serveur sort dans le document : il se relit.
    expect(items[1].querySelector(".jdoc-element-cwd")?.textContent).toBe("Répertoire : /srv/www");
    expect(items[0].querySelector(".jdoc-element-cwd")).toBeNull();
    expect(items[3].textContent).toContain("Problème");
    expect(items[3].textContent).toContain("code 2");
    expect(items[2].textContent).toContain("… 3 lignes omises");
    // Le HTML d'une sortie reste du texte.
    expect($("jdoc-relecture-liste").querySelector("img, b")).toBeNull();
    expect(items[2].textContent).toContain("<img src=x onerror=piege()>");
    expect($("jdoc-relecture-compte").textContent).toBe("0 retiré sur 4");
    const retirer = items[2].querySelector<HTMLInputElement>("input")!;
    retirer.click();
    expect(items[2].classList.contains("retire")).toBe(true);
    expect($("jdoc-relecture-compte").textContent).toBe("1 retiré sur 4");
    items[3].querySelector<HTMLInputElement>("input")!.click();
    $("jdoc-relecture-ok").click();
    await fini;
    expect($("jdoc-relecture-modal").classList.contains("open")).toBe(false);
    expect($("jdoc-relecture-liste").children).toHaveLength(0);
    const [args] = appels("journal_doc_generer") as Record<string, unknown>[];
    expect(args.exclusions).toEqual([2, 3]);
    expect(args.empreinte).toBe(APERCU.empreinte);
    expect(avis.notify).toHaveBeenCalledWith("Compte rendu écrit dans /tmp/compte-rendu", "succes");
  });

  it("renoncer à la relecture n'écrit pas le compte rendu, mais les autres documents si", async () => {
    await ouvrir();
    caseA("jdoc-compte-rendu").checked = true;
    repondre({ journal_doc_apercu: APERCU, journal_doc_generer: "/tmp/procedure" });
    const fini = jd.generer();
    await vi.waitFor(() => expect($("jdoc-relecture-modal").classList.contains("open")).toBe(true));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await fini;
    // Échap a fermé la relecture, pas la fenêtre.
    expect($("jdoc-modal").classList.contains("open")).toBe(true);
    const profils = (appels("journal_doc_generer") as { options: { profil: string } }[]).map((a) => a.options.profil);
    expect(profils).toEqual(["procedure"]);
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("Compte rendu abandonné"), "info");
  });

  it("l'audit demande sa phrase d'archive de 16 caractères au moment de l'écrire, et elle ne part qu'avec lui", async () => {
    await ouvrir();
    caseA("jdoc-audit").checked = true;
    const ordre: string[] = [];
    tauri.invoke.mockImplementation((cmd: string) => {
      ordre.push(cmd);
      return Promise.resolve(cmd === "journal_doc_generer" ? "/tmp/x" : undefined);
    });
    dialogues.askPassword.mockImplementation(() => {
      ordre.push("phrase");
      const r = dialogues.reponses.shift();
      return Promise.resolve(r ? { password: r, remember: false } : null);
    });
    dialogues.reponses = [PHRASE_ARCHIVE, PHRASE_ARCHIVE];
    await jd.generer();
    // La procédure d'abord, puis la phrase, juste avant l'audit.
    expect(ordre).toEqual(["journal_doc_generer", "phrase", "phrase", "journal_doc_generer"]);
    expect(dialogues.askPassword.mock.calls[0][0]).toContain("16 caractères");
    const args = appels("journal_doc_generer") as { options: { profil: string; bandeau: string }; phrase: string | null }[];
    expect(args.map((a) => [a.options.profil, a.phrase])).toEqual([
      ["procedure", null],
      ["audit", PHRASE_ARCHIVE],
    ]);
    // Bandeau vide, l'audit compris.
    expect(args[1].options.bandeau).toBe("");
  });

  it("renoncer à la phrase de l'audit n'écrit pas l'audit, et le dit", async () => {
    await ouvrir();
    caseA("jdoc-audit").checked = true;
    repondre({ journal_doc_generer: "/tmp/x" });
    dialogues.reponses = [null];
    await jd.generer();
    const profils = (appels("journal_doc_generer") as { options: { profil: string } }[]).map((a) => a.options.profil);
    expect(profils).toEqual(["procedure"]);
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("Audit abandonné"), "info");
  });

  it("après une relecture périmée, seuls les documents restants se refont, et l'état le dit", async () => {
    await ouvrir();
    caseA("jdoc-compte-rendu").checked = true;
    let generations = 0;
    repondre({
      journal_doc_apercu: APERCU,
      journal_doc_generer: () => {
        generations++;
        return generations === 2 ? refus("les sessions ont changé depuis la relecture : relisez-les de nouveau") : "/tmp/doc";
      },
    });
    const premier = jd.generer();
    await vi.waitFor(() => expect($("jdoc-relecture-modal").classList.contains("open")).toBe(true));
    $("jdoc-relecture-ok").click();
    await premier;
    expect(caseA("jdoc-procedure").checked).toBe(false);
    expect(caseA("jdoc-compte-rendu").checked).toBe(true);
    expect($("jdoc-etat").textContent).toContain("ce document n'est pas écrit");
    expect($("jdoc-etat").textContent).toContain("Déjà écrit : Procédure");
    expect($("jdoc-etat").textContent).toContain("(Compte rendu)");
    tauri.invoke.mockClear();
    const second = jd.generer();
    await vi.waitFor(() => expect($("jdoc-relecture-modal").classList.contains("open")).toBe(true));
    $("jdoc-relecture-ok").click();
    await second;
    const profils = (appels("journal_doc_generer") as { options: { profil: string } }[]).map((a) => a.options.profil);
    expect(profils).toEqual(["compte-rendu"]);
  });

  it("une fenêtre rouverte après une génération complète repropose la procédure", async () => {
    await ouvrir();
    repondre({ journal_doc_generer: "/tmp/doc" });
    await jd.generer();
    expect(caseA("jdoc-procedure").checked).toBe(false);
    await ouvrir();
    expect(caseA("jdoc-procedure").checked).toBe(true);
  });

  it("le texte du bandeau part avec chaque document, et un champ vide n'en demande pas", async () => {
    await ouvrir();
    caseA("jdoc-bandeau").value = "Projet exemple";
    // Le même bandeau part avec chacun des trois documents.
    for (const profil of ["procedure", "compte-rendu", "audit"] as const) {
      expect(jd.optionsPour(profil), profil).toMatchObject({ bandeau: "Projet exemple" });
    }
    caseA("jdoc-bandeau").value = "";
    expect(jd.optionsPour("procedure")).toMatchObject({ bandeau: "" });
  });

  it("un refus du cœur est traduit dans l'état et la notification", async () => {
    await ouvrir();
    i18n.setLangue("en");
    repondre({ journal_doc_generer: new Error("le texte du bandeau dépasse 60 caractères") });
    await jd.generer();
    expect(avis.notifyErreur).toHaveBeenCalledWith(expect.stringContaining("The banner text exceeds 60 characters"));
    expect($("jdoc-etat").textContent).toContain("The banner text exceeds 60 characters");
  });

  it("chaque refus nouveau du cœur a sa traduction, en français et en anglais", () => {
    const cas = [
      "aucune session sélectionnée : rien n'est écrit",
      "le compte rendu se relit avant d'être généré",
      "les sessions ont changé depuis la relecture : relisez-les de nouveau",
      "la période se termine avant de commencer",
      "l'audit n'a pas d'aperçu : il ne sort que dans son archive chiffrée",
      "phrase d'archive exigée : l'audit ne sort que dans une archive chiffrée",
      "le titre du repère est vide",
      "session inconnue du journal : abc",
      "le texte du bandeau dépasse 60 caractères",
      "le texte du bandeau contient un caractère de contrôle",
      "/tmp/a.zip existe déjà : rien n'est écrasé",
      "file du journal pleine (écriture en panne) : repère non noté",
      "l'audit garde tout : aucune étape ne s'en retire",
      "sélection trop lourde pour un seul document : choisissez moins de sessions (80 Mio de journal, 64 Mio au plus)",
      "écriture du journal refusée : la fin de la session n'est pas sur le disque, document refusé",
      "le champ « titre » dépasse 200 caractères",
      "le champ « auteur » contient un caractère de contrôle",
      "les mots de passe en clair ne vont que dans la procédure",
      "une procédure aux mots de passe en clair ne se relit pas dans la fenêtre",
    ];
    for (const langue of ["fr", "en"] as const) {
      i18n.setLangue(langue);
      for (const brut of cas) expect(js.expliquer(brut), brut).not.toBe(brut);
    }
  });

  it("chaque liste demandée porte son numéro, que le cœur suit pour arrêter la précédente", async () => {
    // Changer de période arrête la lecture précédente avant d'en relancer une.
    await ouvrir();
    await jd.chargerSessions();
    const demandes = appels("journal_doc_sessions") as { page: number; demande: number }[];
    expect(demandes).toHaveLength(2);
    expect(demandes[1].demande).toBeGreaterThan(demandes[0].demande);
    // Un compteur propre à la page, pas l'horloge, et la même page.
    expect(demandes[1].demande).toBeLessThan(1_000_000);
    expect(demandes[1].page).toBe(demandes[0].page);
  });

  it("une session ouverte dans un onglet se dit « en cours », pas tronquée", async () => {
    // Sans `end`, elle ne se dit pas « tronquée ».
    const enCours = { ...SESSIONS, sessions: [{ ...SESSIONS.sessions[0], etat: "en_cours" }] };
    repondre({ journal_doc_sessions: enCours });
    await jd.ouvrirGenerationDoc();
    const etiquette = $("jdoc-sessions").querySelector(".jdoc-session-etat")!;
    expect(etiquette.textContent).toBe("en cours");
    expect(etiquette.getAttribute("title")).toContain("encore ouverte");
    i18n.setLangue("en");
    await jd.chargerSessions();
    expect($("jdoc-sessions").querySelector(".jdoc-session-etat")!.textContent).toBe("in progress");
  });

  it("« Relire la procédure » la fait passer par le même écran, et son empreinte part avec elle", async () => {
    // Relecture facultative de la procédure, même mécanisme que le compte
    // rendu.
    await ouvrir();
    // Une procédure aux mots de passe en clair ne se relit pas : sans eux.
    caseA("jdoc-procedure-mdp").checked = false;
    caseA("jdoc-relire-procedure").checked = true;
    repondre({ journal_doc_apercu: APERCU, journal_doc_generer: "/tmp/procedure" });
    const fini = jd.generer();
    await vi.waitFor(() => expect($("jdoc-relecture-modal").classList.contains("open")).toBe(true));
    expect($("jdoc-relecture-titre").textContent).toBe("Relire la procédure");
    expect($("jdoc-relecture-ok").textContent).toBe("Générer la procédure");
    const [apercu] = appels("journal_doc_apercu") as { options: { profil: string } }[];
    expect(apercu.options.profil).toBe("procedure");
    $("jdoc-relecture-liste").querySelectorAll<HTMLInputElement>("input")[1].click();
    $("jdoc-relecture-ok").click();
    await fini;
    const [args] = appels("journal_doc_generer") as Record<string, unknown>[];
    expect(args.exclusions).toEqual([1]);
    expect(args.empreinte).toBe(APERCU.empreinte);
  });

  it("sans « Relire la procédure », la procédure part sans relecture ; la case suit la procédure", async () => {
    await ouvrir();
    repondre({ journal_doc_generer: "/tmp/procedure" });
    await jd.generer();
    expect(appels("journal_doc_apercu")).toHaveLength(0);
    const [args] = appels("journal_doc_generer") as Record<string, unknown>[];
    expect(args.empreinte).toBeNull();
    caseA("jdoc-procedure").checked = false;
    caseA("jdoc-procedure").dispatchEvent(new Event("change"));
    expect(caseA("jdoc-relire-procedure").disabled).toBe(true);
  });

  it("renoncer à relire la procédure ne l'écrit pas, et le dit", async () => {
    await ouvrir();
    // Une procédure aux mots de passe en clair ne se relit pas : sans eux.
    caseA("jdoc-procedure-mdp").checked = false;
    caseA("jdoc-relire-procedure").checked = true;
    repondre({ journal_doc_apercu: APERCU, journal_doc_generer: "/tmp/procedure" });
    const fini = jd.generer();
    await vi.waitFor(() => expect($("jdoc-relecture-modal").classList.contains("open")).toBe(true));
    $("jdoc-relecture-annuler").click();
    await fini;
    expect(appels("journal_doc_generer")).toHaveLength(0);
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("Procédure abandonnée"), "info");
  });

  it("par défaut, la procédure garde tout sauf les mots de passe, le compte rendu est nettoyé et tronqué, sans bandeau", async () => {
    // Valeurs par défaut.
    await ouvrir();
    expect(jd.optionsPour("procedure")).toMatchObject({ bandeau: "", nettoyer: false, sorties_completes: true, couleurs: true, mots_de_passe: false });
    expect(jd.optionsPour("compte-rendu")).toMatchObject({ bandeau: "", nettoyer: true, sorties_completes: false, couleurs: false, mots_de_passe: false });
    // L'audit garde tout : ni nettoyage ni troncature à demander, jamais de
    // mots de passe « en clair » (il les a, chiffré).
    const audit = jd.optionsPour("audit");
    expect(audit.mots_de_passe).toBe(false);
    expect(audit).not.toHaveProperty("nettoyer");
    expect(audit).not.toHaveProperty("sorties_completes");
    expect(audit).not.toHaveProperty("couleurs");
    expect(caseA("jdoc-bandeau").value).toBe("");
  });

  it("chaque case d'option part avec son document, et le compte rendu n'emporte jamais les mots de passe", async () => {
    await ouvrir();
    caseA("jdoc-procedure-nettoyer").checked = true;
    caseA("jdoc-procedure-completes").checked = false;
    caseA("jdoc-procedure-mdp").checked = false;
    caseA("jdoc-compte-rendu-nettoyer").checked = false;
    caseA("jdoc-compte-rendu-completes").checked = true;
    caseA("jdoc-procedure-couleurs").checked = false;
    caseA("jdoc-compte-rendu-couleurs").checked = true;
    expect(jd.optionsPour("procedure")).toMatchObject({ nettoyer: true, sorties_completes: false, couleurs: false, mots_de_passe: false });
    expect(jd.optionsPour("compte-rendu")).toMatchObject({ nettoyer: false, sorties_completes: true, couleurs: true, mots_de_passe: false });
    caseA("jdoc-procedure-mdp").checked = true;
    expect(jd.optionsPour("compte-rendu").mots_de_passe).toBe(false);
  });

  it("les mots de passe en clair empêchent de relire la procédure, en le disant ; les options suivent leur document", async () => {
    await ouvrir();
    const relire = caseA("jdoc-relire-procedure");
    caseA("jdoc-procedure-mdp").checked = true;
    relire.checked = true;
    caseA("jdoc-procedure-mdp").dispatchEvent(new Event("change"));
    expect(relire.disabled).toBe(true);
    expect(relire.checked).toBe(false);
    expect(relire.title).toContain("mots de passe");
    caseA("jdoc-procedure-mdp").checked = false;
    caseA("jdoc-procedure-mdp").dispatchEvent(new Event("change"));
    expect(relire.disabled).toBe(false);
    caseA("jdoc-procedure").checked = false;
    caseA("jdoc-procedure").dispatchEvent(new Event("change"));
    for (const id of ["jdoc-procedure-nettoyer", "jdoc-procedure-completes", "jdoc-procedure-couleurs", "jdoc-procedure-mdp"]) expect(caseA(id).disabled, id).toBe(true);
    caseA("jdoc-compte-rendu").checked = true;
    caseA("jdoc-compte-rendu").dispatchEvent(new Event("change"));
    for (const id of ["jdoc-compte-rendu-nettoyer", "jdoc-compte-rendu-completes", "jdoc-compte-rendu-couleurs"]) expect(caseA(id).disabled, id).toBe(false);
  });

  it("la génération attend que les commandes en route soient arrivées au journal", async () => {
    // La dernière commande d'une session ouverte, lue par le capteur puis
    // envoyée par une commande Tauri, doit arriver au cœur avant le vidage de
    // l'onglet.
    const enVol = await import("./journal-en-vol");
    await ouvrir();
    const vider = vi.fn();
    etat.state.sessions.set(99, { id: 99, capteur: { vider } } as unknown as import("./etat").Session);
    let arrivee: (v?: unknown) => void = () => {};
    enVol.suivre(new Promise((r) => (arrivee = r)));
    repondre({ journal_doc_generer: "/tmp/procedure" });
    const fini = jd.generer();
    await new Promise((r) => setTimeout(r, 20));
    expect(vider).toHaveBeenCalled();
    expect(appels("journal_doc_generer")).toHaveLength(0);
    arrivee();
    await fini;
    expect(appels("journal_doc_generer")).toHaveLength(1);
    etat.state.sessions.delete(99);
  });

  it("Échap ferme la fenêtre", async () => {
    await ouvrir();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect($("jdoc-modal").classList.contains("open")).toBe(false);
  });

  it("tout se lit en anglais", async () => {
    i18n.setLangue("en");
    await ouvrir();
    expect($("jdoc-modal-titre").textContent).toBe("Generate a document");
    expect($("jdoc-generer").textContent).toBe("Generate");
    expect($("jdoc-sessions").textContent).toContain("altered");
    expect($("jdoc-relecture-titre").textContent).toBe("Review the report");
    expect($("param-jsess-doc").textContent).toBe("Generate a document…");
    for (const cle of Object.keys(i18n.FR).filter((k) => k.startsWith("jdoc-"))) expect(i18n.EN[cle], cle).toBeTruthy();
  });
});

describe("repère (Ctrl+Maj+M)", () => {
  function sessionActive(id: number): void {
    etat.state.sessions.set(id, {} as never);
    etat.state.active = id;
    $("terminal-empty").style.display = "none";
    tauri.ecouteurs.get("journal-etat")!({ payload: { id, etat: "actif", detail: null } });
  }

  function ctrlMajM(init: KeyboardEventInit = { key: "M", code: "KeyM" }): KeyboardEvent {
    const e = new KeyboardEvent("keydown", { ctrlKey: true, shiftKey: true, cancelable: true, bubbles: true, ...init });
    document.body.dispatchEvent(e);
    return e;
  }

  it("demande le titre et le pose dans le journal de l'onglet actif, sans que le terminal voie la touche", async () => {
    sessionActive(4);
    repondre({ journal_repere: undefined });
    dialogues.askText.mockResolvedValueOnce("Mise à jour de nginx");
    const vue = vi.fn();
    document.body.addEventListener("keydown", vue);
    const e = ctrlMajM();
    expect(e.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("journal_repere", { idOnglet: 4, titre: "Mise à jour de nginx" }));
    expect(vue).not.toHaveBeenCalled();
    document.body.removeEventListener("keydown", vue);
    expect(dialogues.askText.mock.calls[0][0]).toBe("Poser un repère");
    await vi.waitFor(() => expect(avis.notify).toHaveBeenCalledWith("Repère posé : Mise à jour de nginx", "succes"));
  });

  it("la lettre M d'AZERTY compte, pas le « ? » qui occupe sa place QWERTY", () => {
    sessionActive(4);
    dialogues.askText.mockResolvedValue(null);
    expect(ctrlMajM({ key: "M", code: "Semicolon" }).defaultPrevented).toBe(true);
    expect(ctrlMajM({ key: "?", code: "KeyM" }).defaultPrevented).toBe(false);
    // Cyrillique : la position de QWERTY.
    expect(ctrlMajM({ key: "Ь", code: "KeyM" }).defaultPrevented).toBe(true);
    dialogues.askText.mockReset();
  });

  it("un titre vide ou annulé ne pose rien ; un onglet sans journal le dit", async () => {
    sessionActive(4);
    dialogues.askText.mockResolvedValueOnce(null);
    await jd.poserRepere(4);
    expect(appels("journal_repere")).toEqual([]);
    tauri.ecouteurs.get("journal-etat")!({ payload: { id: 9, etat: "inactif", detail: null } });
    await jd.poserRepere(9);
    expect(dialogues.askText).toHaveBeenCalledTimes(1);
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("pas enregistré"), "info");
  });

  it("un refus du cœur est traduit", async () => {
    sessionActive(4);
    i18n.setLangue("en");
    repondre({ journal_repere: new Error("le titre du repère est vide") });
    dialogues.askText.mockResolvedValueOnce("x");
    await jd.poserRepere(4);
    expect(avis.notifyErreur).toHaveBeenCalledWith("The marker title is empty.");
  });

  it("sur l'écran des hôtes, pas de repère pour la session qu'il cache", () => {
    sessionActive(4);
    dialogues.askText.mockClear();
    $("terminal-empty").style.display = "flex";
    expect(ctrlMajM().defaultPrevented).toBe(true);
    expect(dialogues.askText).not.toHaveBeenCalled();
  });

  it("sans onglet de terminal actif, la touche passe", () => {
    etat.state.active = null;
    expect(ctrlMajM().defaultPrevented).toBe(false);
  });
});
