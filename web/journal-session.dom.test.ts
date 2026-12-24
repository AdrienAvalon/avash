// @vitest-environment jsdom
// Journal des sessions : le voyant
// de l'onglet piloté par `journal-etat` (dont le premier part avant la
// réponse de `pty_open`), la section des Paramètres, et la phrase de passe
// du journal : demandée au lancement quand un fichier de clés l'attend,
// rappelée sans boîte à la première session éphémère sinon, saisie deux fois
// et de 12 caractères au moins quand elle est neuve.
import { humanSize } from "./filters";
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

const session = new Map<string, string>();
Object.defineProperty(globalThis, "sessionStorage", {
  value: {
    getItem: (k: string) => session.get(k) ?? null,
    setItem: (k: string, v: string) => void session.set(k, String(v)),
    removeItem: (k: string) => void session.delete(k),
    clear: () => session.clear(),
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
}));
vi.mock("./dialogues", () => ({
  askPassword: dialogues.askPassword,
  askConfirm: dialogues.askConfirm,
}));
const secret = vi.hoisted(() => ({ copierSecretPuisEffacer: vi.fn() }));
vi.mock("./secret-presse-papiers", () => secret);
/** Réponse de la boîte simulée qui demande une phrase tirée au hasard. */
const GENERER = "<générer>";
const avis = vi.hoisted(() => ({ notify: vi.fn(), notifyErreur: vi.fn() }));
vi.mock("./notifications", () => avis);

let js: typeof import("./journal-session");
let i18n: typeof import("./i18n");

const $ = (id: string) => document.getElementById(id) as HTMLElement;

type Reglages = {
  retention_jours: number;
  enregistrer: boolean;
  hotes_non_enregistres: string[];
  espace_octets: number;
  provenance: string;
  sessions: number;
  phrase: string | null;
  seconde_instance: boolean;
  alerte: string | null;
};
const REGLAGES: Reglages = {
  retention_jours: 365,
  enregistrer: true,
  hotes_non_enregistres: [],
  espace_octets: 1536,
  provenance: "trousseau",
  sessions: 2,
  phrase: null,
  seconde_instance: false,
  alerte: null,
};

/** Le refus d'une commande, tel que Tauri le rend : la chaîne du `Err` Rust,
 *  et non une `Error`. */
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

function annoncer(payload: { id: number; etat: string; detail: string | null }): void {
  tauri.ecouteurs.get("journal-etat")!({ payload });
}

function onglet(): HTMLElement {
  const tab = document.createElement("div");
  tab.className = "tab";
  tab.innerHTML = `<span class="state"></span><span class="label">hôte</span><span class="close">✕</span>`;
  document.body.append(tab);
  return tab;
}

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  i18n = await import("./i18n");
  i18n.setLangue("fr");
  js = await import("./journal-session");
  js.brancherJournalSession();
});

beforeEach(() => {
  vi.clearAllMocks();
  session.clear();
  dialogues.reponses = [];
  dialogues.askPassword.mockImplementation(() => {
    const r = dialogues.reponses.shift();
    if (r === GENERER) return Promise.resolve({ password: "", remember: false, generer: true });
    return Promise.resolve(r === undefined || r === null ? null : { password: r, remember: false });
  });
  i18n.setLangue("fr");
});

describe("voyant de l'onglet", () => {
  it("l'écoute est posée dès le chargement du module", () => {
    expect(tauri.ecouteurs.has("journal-etat")).toBe(true);
  });

  it("un état reçu avant la pose du voyant s'applique quand l'onglet le pose", () => {
    annoncer({ id: 41, etat: "actif", detail: null });
    const tab = onglet();
    js.poserVoyant(41, tab);
    const v = tab.querySelector<HTMLElement>(".jsess-voyant")!;
    expect(v.classList.contains("actif")).toBe(true);
    expect(v.hidden).toBe(false);
    expect(v.title).toBe("Session enregistrée dans le journal chiffré");
    // Placé avant la croix de fermeture.
    expect(v.nextElementSibling?.classList.contains("close")).toBe(true);
  });

  it("orange en alerte, avec le détail dans l'info-bulle ; gris en éphémère ; caché inactif", () => {
    const tab = onglet();
    js.poserVoyant(42, tab);
    const v = tab.querySelector<HTMLElement>(".jsess-voyant")!;
    expect(v.hidden).toBe(true);
    annoncer({ id: 42, etat: "alerte", detail: "écriture du journal refusée" });
    expect(v.className).toBe("jsess-voyant alerte");
    expect(v.title).toContain("Enregistrement de la session en défaut");
    expect(v.title).toContain("écriture du journal refusée");
    expect(v.getAttribute("aria-label")).toBe(v.title);
    annoncer({ id: 42, etat: "ephemere", detail: "trousseau indisponible" });
    expect(v.className).toBe("jsess-voyant ephemere");
    expect(v.title).toContain("clé éphémère");
    annoncer({ id: 42, etat: "inactif", detail: null });
    expect(v.hidden).toBe(true);
  });

  it("coupé : le voyant reste, en trait, et dit que la session n'est pas enregistrée", () => {
    const tab = onglet();
    js.poserVoyant(43, tab);
    const v = tab.querySelector<HTMLElement>(".jsess-voyant")!;
    annoncer({ id: 43, etat: "coupe", detail: null });
    expect(v.hidden).toBe(false);
    expect(v.className).toBe("jsess-voyant coupe");
    expect(v.title).toBe("Session non enregistrée : enregistrement coupé");
    expect(v.getAttribute("aria-label")).toBe(v.title);
    // Pas d'alerte : c'est le choix de l'utilisateur.
    expect(avis.notify).not.toHaveBeenCalled();
    expect(avis.notifyErreur).not.toHaveBeenCalled();
  });

  it("un état ne touche que son onglet, et l'onglet fermé est oublié", () => {
    const a = onglet();
    const b = onglet();
    js.poserVoyant(43, a);
    js.poserVoyant(44, b);
    annoncer({ id: 43, etat: "alerte", detail: null });
    expect(a.querySelector(".jsess-voyant")!.classList.contains("alerte")).toBe(true);
    expect(b.querySelector<HTMLElement>(".jsess-voyant")!.hidden).toBe(true);
    js.oublierVoyant(43);
    annoncer({ id: 43, etat: "actif", detail: null });
    expect(a.querySelector(".jsess-voyant")!.classList.contains("alerte")).toBe(true);
  });

  it("un état tardif d'un onglet fermé ne le fait pas revenir", () => {
    const tab = onglet();
    js.poserVoyant(46, tab);
    js.oublierVoyant(46);
    annoncer({ id: 46, etat: "alerte", detail: "journal arrêté" });
    // Un onglet neuf ne réutilise jamais un identifiant ; s'il le faisait, il
    // partirait sans état hérité.
    const autre = onglet();
    js.poserVoyant(46, autre);
    expect(autre.querySelector<HTMLElement>(".jsess-voyant")!.hidden).toBe(true);
  });

  // Le passage en alerte se notifie, une fois par cause et par onglet, avec
  // la cause traduite.
  it("le passage en alerte se notifie une fois par cause et par onglet", () => {
    annoncer({ id: 47, etat: "alerte", detail: "écriture du journal refusée, Avash réessaie : disque plein" });
    // Pas avant que l'onglet n'ait posé son voyant (il faut pouvoir le nommer).
    expect(avis.notify).not.toHaveBeenCalled();
    const tab = onglet();
    js.poserVoyant(47, tab);
    expect(avis.notify).toHaveBeenCalledTimes(1);
    const [texte, nature] = avis.notify.mock.calls[0];
    expect(nature).toBe("erreur");
    expect(texte).toContain("« hôte »");
    expect(texte).toContain("Le disque refuse l'écriture du journal");
    // La même cause, réannoncée après une reprise : pas de seconde notification.
    annoncer({ id: 47, etat: "actif", detail: null });
    annoncer({ id: 47, etat: "alerte", detail: "écriture du journal refusée, Avash réessaie : autre erreur" });
    expect(avis.notify).toHaveBeenCalledTimes(1);
    // Une autre cause, si.
    annoncer({ id: 47, etat: "alerte", detail: "index du journal indisponible, sessions enregistrées hors index : x" });
    expect(avis.notify).toHaveBeenCalledTimes(2);
    expect(avis.notify.mock.calls[1][0]).toContain("L'index du journal est indisponible");
    // Un autre onglet, même cause : sa propre notification.
    const autre = onglet();
    js.poserVoyant(48, autre);
    annoncer({ id: 48, etat: "alerte", detail: "écriture du journal refusée, Avash réessaie : disque plein" });
    expect(avis.notify).toHaveBeenCalledTimes(3);
    // Un retour à l'état actif ne notifie rien ; l'éphémère a son propre
    // rappel (« phrase de passe au lancement »).
    annoncer({ id: 48, etat: "actif", detail: null });
    expect(avis.notify).toHaveBeenCalledTimes(3);
  });

  // `journal_arreter` avant une mise à jour
  // passe tous les onglets en alerte d'un coup ; une notification par onglet
  // n'apprendrait rien. Le voyant, lui, le dit.
  it("l'arrêt du journal (mise à jour, fermeture) ne notifie pas, le voyant le dit", () => {
    const onglets = [50, 51, 52].map((id) => {
      const tab = onglet();
      js.poserVoyant(id, tab);
      return tab;
    });
    for (const id of [50, 51, 52]) {
      annoncer({
        id,
        etat: "alerte",
        detail: "journal arrêté (mise à jour ou fermeture d'Avash) : la suite de cette session n'est pas enregistrée",
      });
    }
    expect(avis.notify).not.toHaveBeenCalled();
    for (const tab of onglets) {
      const v = tab.querySelector<HTMLElement>(".jsess-voyant")!;
      expect(v.classList.contains("alerte")).toBe(true);
      expect(v.title).toContain("journal arrêté");
    }
  });

  it("la notification d'alerte parle la langue de l'interface", () => {
    i18n.setLangue("en");
    const tab = onglet();
    js.poserVoyant(49, tab);
    annoncer({ id: 49, etat: "alerte", detail: "journal tenu par une autre instance d'Avash" });
    expect(avis.notify).toHaveBeenCalledWith(
      "Tab “hôte”: session recording failing. Another Avash instance holds the log: sessions in this window are not recorded.",
      "erreur",
    );
  });

  it("l'info-bulle se retraduit au changement de langue", () => {
    const tab = onglet();
    js.poserVoyant(45, tab);
    annoncer({ id: 45, etat: "actif", detail: null });
    i18n.setLangue("en");
    js.majVoyants();
    expect(tab.querySelector<HTMLElement>(".jsess-voyant")!.title).toBe("Session recorded in the encrypted log");
  });
});

describe("section « Journal des sessions » des Paramètres", () => {
  it("montre la durée, l'espace occupé et la provenance de la clé", async () => {
    repondre({ journal_reglages: REGLAGES });
    await js.rendreJournalSession();
    expect(($("param-jsess-retention") as HTMLSelectElement).value).toBe("365");
    expect([...($("param-jsess-retention") as HTMLSelectElement).options].map((o) => o.value)).toEqual(["30", "90", "365", "1095", "3650"]);
    expect($("param-jsess-espace").textContent).toBe("1,5 Kio · 2 sessions");
    expect($("param-jsess-provenance").textContent).toBe("dans le trousseau du système");
    expect(($("param-jsess-exporter") as HTMLButtonElement).disabled).toBe(false);
    expect($("param-jsess-phrase").hidden).toBe(true);
  });

  it("sous clé éphémère, propose la phrase et retient export, renouvellement et vérification", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "creer" } });
    await js.rendreJournalSession();
    expect($("param-jsess-provenance").textContent).toContain("éphémère");
    expect($("param-jsess-provenance").classList.contains("alerte")).toBe(true);
    for (const id of ["param-jsess-exporter", "param-jsess-importer", "param-jsess-renouveler", "param-jsess-verifier"]) {
      expect(($(id) as HTMLButtonElement).disabled, id).toBe(true);
    }
    expect($("param-jsess-phrase").hidden).toBe(false);
    expect($("param-jsess-phrase").textContent).toBe("Définir une phrase de passe…");
  });

  it("raccourcir la durée se demande d'abord ; refusé, la liste revient et rien ne part", async () => {
    repondre({ journal_reglages: { ...REGLAGES, retention_jours: 3650 }, journal_retention: 30 });
    await js.rendreJournalSession();
    const liste = $("param-jsess-retention") as HTMLSelectElement;
    const raccourcir = () => { liste.value = "30"; liste.dispatchEvent(new Event("change")); };
    dialogues.askConfirm.mockResolvedValueOnce(false);
    raccourcir();
    await vi.waitFor(() => expect(liste.value).toBe("3650"));
    expect(tauri.invoke).not.toHaveBeenCalledWith("journal_retention", expect.anything());
    const question = dialogues.askConfirm.mock.calls[0][0] as string;
    expect(question).toContain("Ne conserver que 30 jours de journal ?");
    expect(question).toContain("La durée actuelle est de 10 ans.");
    dialogues.askConfirm.mockResolvedValueOnce(true);
    raccourcir();
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("journal_retention", { jours: 30 }));
    await vi.waitFor(() => expect(liste.value).toBe("30"));
  });

  it("la durée passe par la commande, qui rend la valeur retenue", async () => {
    repondre({ journal_reglages: REGLAGES, journal_retention: 3650 });
    await js.rendreJournalSession();
    const liste = $("param-jsess-retention") as HTMLSelectElement;
    liste.value = "3650";
    liste.dispatchEvent(new Event("change"));
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("journal_retention", { jours: 3650 }));
    await vi.waitFor(() => expect(liste.value).toBe("3650"));
    // Allonger n'efface rien : pas de question.
    expect(dialogues.askConfirm).not.toHaveBeenCalled();
  });

  it("la case suit le cœur : couper passe par la commande, et la case montre l'état retenu", async () => {
    let enregistrer = true;
    repondre({
      journal_reglages: () => ({ ...REGLAGES, enregistrer }),
      journal_enregistrement: () => {
        enregistrer = false;
        return false;
      },
    });
    await js.rendreJournalSession();
    const caseActif = $("param-jsess-actif") as HTMLInputElement;
    expect(caseActif.checked).toBe(true);
    caseActif.checked = false;
    caseActif.dispatchEvent(new Event("change"));
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("journal_enregistrement", { actif: false, anglais: false }));
    await vi.waitFor(() => expect(avis.notify).toHaveBeenCalledWith("Enregistrement coupé : les prochaines sessions ne seront pas enregistrées.", "succes"));
    expect(caseActif.checked).toBe(false);
  });

  it("reprendre refusé dans la boîte native : la case revient à « coupé » et le dit", async () => {
    repondre({ journal_reglages: { ...REGLAGES, enregistrer: false }, journal_enregistrement: false });
    await js.rendreJournalSession();
    const caseActif = $("param-jsess-actif") as HTMLInputElement;
    expect(caseActif.checked).toBe(false);
    caseActif.checked = true;
    caseActif.dispatchEvent(new Event("change"));
    await vi.waitFor(() => expect(avis.notify).toHaveBeenCalledWith("L'enregistrement reste coupé.", "info"));
    expect(caseActif.checked).toBe(false);
  });

  it("les hôtes non enregistrés sont nommés dans la section", async () => {
    repondre({ journal_reglages: { ...REGLAGES, hotes_non_enregistres: ["prod", "banque"] } });
    await js.rendreJournalSession();
    expect($("param-jsess-exclus").hidden).toBe(false);
    expect($("param-jsess-exclus").textContent).toBe("Hôtes non enregistrés : prod, banque");
    repondre({ journal_reglages: REGLAGES });
    await js.rendreJournalSession();
    expect($("param-jsess-exclus").hidden).toBe(true);
  });

  it("par hôte : l'entrée bascule selon le cœur, et un alias n'est jamais rallumé sans la commande", async () => {
    let exclus: string[] = [];
    repondre({
      journal_reglages: () => ({ ...REGLAGES, hotes_non_enregistres: exclus }),
      journal_enregistrement_hote: (() => {
        exclus = ["prod"];
        return false;
      }),
    });
    expect(await js.sessionsEnregistreesPour("prod")).toBe(true);
    await js.basculerEnregistrementHote("prod");
    expect(tauri.invoke).toHaveBeenCalledWith("journal_enregistrement_hote", { alias: "prod", actif: false, anglais: false });
    expect(avis.notify).toHaveBeenCalledWith("Les prochaines sessions de « prod » ne seront pas enregistrées.", "succes");
    expect(await js.sessionsEnregistreesPour("prod")).toBe(false);
    expect(await js.sessionsEnregistreesPour("prod2")).toBe(true);
  });

  it("une durée hors de la liste reste affichée et gardée", async () => {
    repondre({ journal_reglages: { ...REGLAGES, retention_jours: 730 } });
    await js.rendreJournalSession();
    const liste = $("param-jsess-retention") as HTMLSelectElement;
    expect(liste.value).toBe("730");
    expect(liste.selectedOptions[0].textContent).toBe("730 jours");
    expect(tauri.invoke).not.toHaveBeenCalledWith("journal_retention", expect.anything());
  });

  it("l'export demande la phrase deux fois et refuse une phrase de moins de 12 caractères", async () => {
    repondre({ journal_reglages: REGLAGES, journal_cle_exporter: "/home/moi/cle.avk" });
    await js.rendreJournalSession();
    dialogues.reponses = ["court", "une phrase bien longue", "une autre phrase", "une phrase bien longue", "une phrase bien longue"];
    $("param-jsess-exporter").click();
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("journal_cle_exporter", { phrase: "une phrase bien longue" }));
    const erreurs = dialogues.askPassword.mock.calls.map((c) => c[1]);
    expect(erreurs).toEqual([undefined, "12 caractères au moins.", undefined, "Les deux saisies diffèrent : recommencez.", undefined]);
    // La boîte du mot de passe d'hôte, sans la case « mémoriser ».
    expect(dialogues.askPassword.mock.calls[0][3]).toMatchObject({ sansMemoire: true, titre: "Phrase de passe du journal" });
    await vi.waitFor(() => expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("/home/moi/cle.avk"), "succes"));
  });

  it("le renouvellement se confirme d'abord", async () => {
    repondre({ journal_reglages: REGLAGES, journal_cle_renouveler: undefined });
    await js.rendreJournalSession();
    dialogues.askConfirm.mockResolvedValueOnce(false);
    $("param-jsess-renouveler").click();
    await vi.waitFor(() => expect(dialogues.askConfirm).toHaveBeenCalled());
    expect(tauri.invoke).not.toHaveBeenCalledWith("journal_cle_renouveler");
    dialogues.askConfirm.mockResolvedValueOnce(true);
    $("param-jsess-renouveler").click();
    await vi.waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("journal_cle_renouveler"));
  });

  it("la vérification explique chaque session altérée ou tronquée, en clair", async () => {
    const sessions = [
      { id: "a", fichier: "20300314-101010-a.avj", ouverture: "", etat: "intacte", motif: null, raison: null, octets: 10 },
      { id: "b", fichier: "20011128-101010-b.avj", ouverture: "", etat: "alteree", motif: "renommee", raison: "renamed", octets: 10 },
      { id: "c", fichier: "20300314-101011-c.avj", ouverture: "", etat: "tronquee", motif: null, raison: null, octets: 10 },
      { id: "d", fichier: "20300314-101012-d.avj", ouverture: "", etat: "alteree", motif: "cle_absente", raison: "unreadable", octets: 10 },
    ];
    repondre({ journal_reglages: REGLAGES, journal_verifier: sessions });
    await js.rendreJournalSession();
    $("param-jsess-verifier").click();
    await vi.waitFor(() => expect($("param-jsess-verif").querySelector("ul")).not.toBeNull());
    const zone = $("param-jsess-verif");
    expect(zone.querySelector("p")!.textContent).toBe("Intactes : 1 · tronquées : 1 · altérées : 2");
    const lignes = [...zone.querySelectorAll("li")];
    expect(lignes).toHaveLength(3);
    expect(lignes[0].textContent).toContain("renommé");
    expect(lignes[0].title).toBe("renamed");
    expect(lignes[1].textContent).toContain("tronquée");
    expect(lignes[2].textContent).toContain("Importez la clé");
  });

  it("un journal vide se dit, sans liste", () => {
    js.afficherVerification([]);
    expect($("param-jsess-verif").textContent).toBe("Aucune session enregistrée pour l'instant.");
  });

  it("tout se lit en anglais", async () => {
    i18n.setLangue("en");
    repondre({ journal_reglages: { ...REGLAGES, provenance: "phrase" } });
    await js.rendreJournalSession();
    expect($("param-jsess").querySelector("legend")!.textContent).toBe("Session log");
    expect($("param-jsess-espace").textContent).toBe("1.5 KiB · 2 sessions");
    expect($("param-jsess-provenance").textContent).toBe("protected by a passphrase (keys.avk)");
    expect($("param-jsess-verifier").textContent).toBe("Check integrity");
  });
});

describe("refus du cœur", () => {
  it("les refus connus sont traduits, les autres restent tels quels", () => {
    expect(js.expliquer("phrase de passe trop courte : 12 caractères au moins")).toBe("Phrase de passe trop courte : 12 caractères au moins.");
    expect(js.expliquer("ouverture : phrase de passe incorrecte, ou fichier de clés abîmé")).toBe("Phrase de passe incorrecte, ou fichier de clés abîmé.");
    expect(js.expliquer("journal en attente du trousseau")).toContain("attente du trousseau");
    expect(js.expliquer("disque plein")).toBe("disque plein");
    i18n.setLangue("en");
    expect(js.expliquer("le journal tourne sous une clé éphémère : définissez d'abord sa phrase de passe")).toBe("The log runs under an ephemeral key: set its passphrase first.");
    expect(js.expliquer("journal tenu par une autre instance d'Avash")).toBe("Another Avash instance holds the log: this window leaves the keys alone.");
    expect(js.expliquer("journal des sessions indisponible")).toBe("The session log is not running in this launch.");
  });

  it("chaque refus reconnu a sa traduction anglaise", () => {
    for (const k of Object.keys(i18n.FR).filter((k) => k.startsWith("jsess-err-"))) expect(i18n.EN[k], k).toBeTruthy();
  });

  it("la section dit « en attente du trousseau » quand les clés tardent, et l'erreur de phrase se montre traduite", async () => {
    repondre({ journal_reglages: new Error("journal en attente du trousseau") });
    await js.rendreJournalSession();
    expect($("param-jsess-provenance").textContent).toContain("Journal en attente du trousseau");
    let essais = 0;
    repondre({
      journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "ouvrir" },
      journal_phrase_definir: () => (++essais === 1 ? refus("ouverture : phrase de passe incorrecte, ou fichier de clés abîmé") : undefined),
    });
    dialogues.reponses = ["mauvaise", "bonne"];
    await js.proposerPhraseJournal();
    expect(dialogues.askPassword.mock.calls[1][1]).toBe("Phrase de passe incorrecte, ou fichier de clés abîmé.");
  });
});

describe("tailles et motifs", () => {
  it("les tailles s'écrivent en unités binaires, au même format que le SFTP", () => {
    expect(js.tailleLisible(0)).toBe("0 o");
    expect(js.tailleLisible(3 * 1024 * 1024)).toBe("3,0 Mio");
    expect(js.tailleLisible(3 * 1024 * 1024)).toBe(humanSize(3 * 1024 * 1024, "fr"));
  });

  it("chaque motif du cœur a son explication en français et en anglais", () => {
    const motifs = ["manquante", "renommee", "hors_index", "cle_absente", "sceau", "entete", "nom", "illisible", "index"];
    for (const m of motifs) {
      expect(i18n.FR[`jsess-motif-${m}`], m).toBeTruthy();
      expect(i18n.EN[`jsess-motif-${m}`], m).toBeTruthy();
    }
    for (const etat of ["actif", "alerte", "ephemere"]) {
      expect(i18n.FR[`jsess-voyant-${etat}`]).toBeTruthy();
      expect(i18n.EN[`jsess-voyant-${etat}`]).toBeTruthy();
    }
  });
});

describe("phrase de passe au lancement", () => {
  it("sans trousseau ni keys.avk : aucune boîte au lancement, l'accueil reste libre", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "creer" } });
    await js.proposerPhraseJournal();
    expect(dialogues.askPassword).not.toHaveBeenCalled();
    expect(avis.notify).not.toHaveBeenCalled();
    // Les Paramètres la proposent.
    await js.rendreJournalSession();
    expect($("param-jsess-phrase").hidden).toBe(false);
  });

  it("sans boîte au lancement, la première session éphémère le dit, une seule fois", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "creer" } });
    await js.proposerPhraseJournal();
    const a = onglet();
    js.poserVoyant(61, a);
    annoncer({ id: 61, etat: "ephemere", detail: null });
    expect(avis.notify).toHaveBeenCalledTimes(1);
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("clé éphémère"), "attention");
    expect(avis.notify.mock.calls[0][0]).toContain("Réglages › Journal des sessions");
    expect(dialogues.askPassword).not.toHaveBeenCalled();
    // Ni l'onglet suivant, ni une nouvelle annonce du même onglet.
    const b = onglet();
    annoncer({ id: 62, etat: "ephemere", detail: null });
    js.poserVoyant(62, b);
    annoncer({ id: 61, etat: "ephemere", detail: null });
    expect(avis.notify).toHaveBeenCalledTimes(1);
  });

  it("le rappel attend que l'onglet ait posé son voyant", () => {
    annoncer({ id: 63, etat: "ephemere", detail: null });
    expect(avis.notify).not.toHaveBeenCalled();
    js.poserVoyant(63, onglet());
    expect(avis.notify).toHaveBeenCalledTimes(1);
  });

  it("pas de rappel après une phrase déclinée au lancement, ni sous clé durable", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "ouvrir" } });
    dialogues.reponses = [null];
    await js.proposerPhraseJournal();
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("restent éphémères"), "info");
    js.poserVoyant(64, onglet());
    annoncer({ id: 64, etat: "ephemere", detail: null });
    expect(avis.notify).toHaveBeenCalledTimes(1);
    session.clear();
    vi.clearAllMocks();
    js.poserVoyant(65, onglet());
    annoncer({ id: 65, etat: "actif", detail: null });
    expect(avis.notify).not.toHaveBeenCalled();
  });

  it("sans stockage de session, le rappel ne revient pas à chaque onglet", () => {
    const lire = vi.spyOn(sessionStorage, "getItem").mockImplementation(() => {
      throw new Error("stockage refusé");
    });
    try {
      for (const id of [66, 67]) {
        js.poserVoyant(id, onglet());
        annoncer({ id, etat: "ephemere", detail: null });
      }
      expect(avis.notify).toHaveBeenCalledTimes(1);
    } finally {
      lire.mockRestore();
    }
  });

  it("le rappel existe en anglais", () => {
    expect(i18n.EN["jsess-ephemere-rappel"]).toContain("Settings › Session log");
  });

  it("par les Paramètres, sans trousseau ni keys.avk : saisie deux fois, puis posée", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "creer" }, journal_phrase_definir: undefined });
    dialogues.reponses = ["phrase de passe neuve", "phrase de passe neuve"];
    await js.rendreJournalSession();
    $("param-jsess-phrase").click();
    await vi.waitFor(() => expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("celles déjà ouvertes restent éphémères"), "succes"));
    expect(tauri.invoke).toHaveBeenCalledWith("journal_phrase_definir", { phrase: "phrase de passe neuve" });
    expect(dialogues.askPassword.mock.calls[0][0]).toContain("clé éphémère");
  });

  it("par les Paramètres, annulée : les sessions restent éphémères et l'utilisateur le sait", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "creer" } });
    dialogues.reponses = [null];
    await js.rendreJournalSession();
    $("param-jsess-phrase").click();
    await vi.waitFor(() => expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("restent éphémères"), "info"));
    expect(tauri.invoke).not.toHaveBeenCalledWith("journal_phrase_definir", expect.anything());
  });

  it("keys.avk présent : une seule saisie, et une phrase refusée rouvre la boîte avec l'erreur", async () => {
    let essais = 0;
    repondre({
      journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "ouvrir" },
      journal_phrase_definir: () => (++essais === 1 ? refus("phrase de passe incorrecte") : undefined),
    });
    dialogues.reponses = ["mauvaise", "la bonne phrase"];
    await js.proposerPhraseJournal();
    expect(essais).toBe(2);
    expect(dialogues.askPassword.mock.calls[1][1]).toBe("Phrase de passe incorrecte, ou fichier de clés abîmé.");
  });

  it("un keys.avk né pendant une panne du trousseau se fusionne par sa phrase", async () => {
    repondre({ journal_reglages: { ...REGLAGES, phrase: "fusionner" }, journal_fusionner: 1 });
    dialogues.reponses = ["la phrase de la panne"];
    await js.proposerPhraseJournal();
    expect(tauri.invoke).toHaveBeenCalledWith("journal_fusionner", { phrase: "la phrase de la panne" });
    expect(avis.notify).toHaveBeenCalledWith("Sessions récupérées : 1 clé ajoutée au trousseau.", "succes");
  });

  it("une seule fois par lancement : un rechargement de la page ne la repropose pas", async () => {
    repondre({ journal_reglages: { ...REGLAGES, provenance: "ephemere", phrase: "ouvrir" } });
    dialogues.reponses = [null];
    await js.proposerPhraseJournal();
    expect(dialogues.askPassword).toHaveBeenCalledTimes(1);
    await js.proposerPhraseJournal();
    expect(dialogues.askPassword).toHaveBeenCalledTimes(1);
    // Les Paramètres, eux, la proposent toujours.
    await js.rendreJournalSession();
    expect($("param-jsess-phrase").hidden).toBe(false);
  });

  it("après la bascule, l'avis dit ce que le cœur relit : seconde instance ou index en défaut", async () => {
    let lu = 0;
    const apres = [
      { ...REGLAGES, provenance: "phrase", seconde_instance: true },
      { ...REGLAGES, provenance: "phrase", alerte: "index du journal indisponible" },
    ];
    for (const relu of apres) {
      session.clear();
      vi.clearAllMocks();
      lu = 0;
      repondre({
        journal_reglages: () => (lu++ === 0 ? { ...REGLAGES, provenance: "ephemere", phrase: "ouvrir" } : relu),
        journal_phrase_definir: undefined,
      });
      dialogues.reponses = ["la bonne phrase"];
      await js.proposerPhraseJournal();
      expect(lu).toBe(2);
      expect(avis.notify).not.toHaveBeenCalledWith(expect.anything(), "succes");
    }
    expect(avis.notify).toHaveBeenCalledWith("Phrase de passe posée, mais l'enregistrement est en défaut : index du journal indisponible", "info");
  });

  it("rien n'est demandé quand la clé est durable", async () => {
    repondre({ journal_reglages: REGLAGES });
    await js.proposerPhraseJournal();
    expect(dialogues.askPassword).not.toHaveBeenCalled();
  });
});

// L'export asciicast du menu du terminal. Sans les frappes, un
// appel direct ; avec, l'avertissement (mots de passe en clair, archive que
// l'Explorateur de Windows n'ouvre pas), puis une phrase neuve saisie deux
// fois. Le cœur ouvre la boîte d'enregistrement et ne rend que le chemin.
describe("export asciicast", () => {
  it("n'est proposé qu'à un onglet qui a annoncé un journal", () => {
    annoncer({ id: 41, etat: "actif", detail: null });
    annoncer({ id: 42, etat: "inactif", detail: null });
    expect(js.exportable(41)).toBe(true);
    expect(js.exportable(42)).toBe(false);
    expect(js.exportable(43)).toBe(false);
  });

  it("sans les frappes, avertit que tout ce qui s'est affiché sort en clair, sans demander de phrase", async () => {
    repondre({ journal_exporter_asciicast: "/home/moi/srv.cast" });
    dialogues.askConfirm.mockResolvedValueOnce(true);
    await js.exporterAsciicast(7, false);
    expect(dialogues.askConfirm.mock.calls[0][0]).toContain(
      "Le fichier contient en clair tout ce qui s'est affiché à l'écran, y compris un secret affiché ; les frappes n'y sont pas.",
    );
    expect(dialogues.askPassword).not.toHaveBeenCalled();
    expect(tauri.invoke).toHaveBeenCalledWith("journal_exporter_asciicast", { idOnglet: 7, avecFrappes: false, phrase: null });
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("/home/moi/srv.cast"), "succes");
  });

  it("sans les frappes, renoncer à l'avertissement n'exporte rien", async () => {
    repondre({ journal_exporter_asciicast: "/home/moi/srv.cast" });
    dialogues.askConfirm.mockResolvedValueOnce(false);
    await js.exporterAsciicast(7, false);
    expect(tauri.invoke).not.toHaveBeenCalled();
  });

  it("l'avertissement de l'export en clair existe en anglais", () => {
    i18n.setLangue("en");
    expect(i18n.t("jsess-cast-clair-avertir")).toContain("everything that was displayed on screen, including a displayed secret");
  });

  it("avec les frappes, avertit puis demande une phrase de 16 caractères, saisie deux fois", async () => {
    repondre({ journal_exporter_asciicast: "/home/moi/srv.zip" });
    dialogues.askConfirm.mockResolvedValueOnce(true);
    dialogues.reponses = ["quinze caractèr", "une phrase bien longue", "une phrase bien longue"];
    await js.exporterAsciicast(7, true);
    expect(dialogues.askConfirm.mock.calls[0][0]).toContain("7-Zip");
    expect(dialogues.askConfirm.mock.calls[0][0]).toContain("mots de passe");
    const erreurs = dialogues.askPassword.mock.calls.map((c) => c[1]);
    expect(erreurs[1]).toContain("16 caractères au moins");
    // La première boîte propose la phrase forte ; la confirmation, non.
    expect(dialogues.askPassword.mock.calls[0][3]).toMatchObject({ generer: "Générer une phrase forte" });
    expect(dialogues.askPassword.mock.calls[2][3].generer).toBeUndefined();
    expect(tauri.invoke).toHaveBeenCalledWith("journal_exporter_asciicast", {
      idOnglet: 7,
      avecFrappes: true,
      phrase: "une phrase bien longue",
    });
    expect(avis.notify).toHaveBeenCalledWith(expect.stringContaining("Archive chiffrée"), "succes");
  });

  it("la phrase forte vient du cœur, se montre une fois avec de quoi la copier, puis quitte le DOM", async () => {
    const FORTE = "ABCD-EFGH-IJKL-MNOP-QRST-UV23";
    repondre({ journal_exporter_asciicast: "/home/moi/srv.zip", journal_phrase_generer: FORTE });
    dialogues.askConfirm.mockResolvedValueOnce(true);
    dialogues.reponses = [GENERER];
    const fini = js.exporterAsciicast(7, true);
    await vi.waitFor(() => expect($("phrase-forte-modal").classList.contains("open")).toBe(true));
    expect($("phrase-forte-texte").textContent).toBe(FORTE);
    $("phrase-forte-copier").click();
    // Par le chemin qui la retire du presse-papiers après 45 s.
    expect(secret.copierSecretPuisEffacer).toHaveBeenCalledWith(FORTE);
    $("phrase-forte-ok").click();
    await fini;
    expect($("phrase-forte-modal").classList.contains("open")).toBe(false);
    expect($("phrase-forte-texte").textContent).toBe("");
    // Pas de seconde saisie : la phrase tirée part telle quelle.
    expect(dialogues.askPassword).toHaveBeenCalledTimes(1);
    expect(tauri.invoke).toHaveBeenCalledWith("journal_exporter_asciicast", { idOnglet: 7, avecFrappes: true, phrase: FORTE });
  });

  it("annuler la phrase forte ramène à la saisie, sans rien exporter", async () => {
    repondre({ journal_exporter_asciicast: "/home/moi/srv.zip", journal_phrase_generer: "ABCD-EFGH-IJKL-MNOP-QRST-UV23" });
    dialogues.askConfirm.mockResolvedValueOnce(true);
    dialogues.reponses = [GENERER, null];
    const fini = js.exporterAsciicast(7, true);
    await vi.waitFor(() => expect($("phrase-forte-modal").classList.contains("open")).toBe(true));
    $("phrase-forte-annuler").click();
    await fini;
    expect(dialogues.askPassword).toHaveBeenCalledTimes(2);
    expect($("phrase-forte-texte").textContent).toBe("");
    expect(tauri.invoke).not.toHaveBeenCalledWith("journal_exporter_asciicast", expect.anything());
  });

  it("renoncer à l'avertissement ou à la phrase n'exporte rien", async () => {
    repondre({ journal_exporter_asciicast: "/home/moi/srv.zip" });
    dialogues.askConfirm.mockResolvedValueOnce(false);
    await js.exporterAsciicast(7, true);
    dialogues.askConfirm.mockResolvedValueOnce(true);
    dialogues.reponses = [null];
    await js.exporterAsciicast(7, true);
    expect(tauri.invoke).not.toHaveBeenCalledWith("journal_exporter_asciicast", expect.anything());
  });

  it("un refus du cœur est traduit, et l'utilisateur qui renonce à la boîte n'est pas notifié", async () => {
    repondre({ journal_exporter_asciicast: new Error("cet onglet n'est pas enregistré dans le journal") });
    dialogues.askConfirm.mockResolvedValue(true);
    i18n.setLangue("en");
    await js.exporterAsciicast(7, false);
    expect(avis.notifyErreur).toHaveBeenCalledWith("This tab is not recorded in the session log: nothing to export.");
    repondre({ journal_exporter_asciicast: null });
    await js.exporterAsciicast(7, false);
    expect(avis.notify).not.toHaveBeenCalled();
    dialogues.askConfirm.mockReset();
  });

  it("les refus connus de l'export sont traduits", () => {
    i18n.setLangue("en");
    const cas: [string, string][] = [
      ["onglet inconnu ou déjà fermé (7)", "This tab no longer exists"],
      ["ce fichier existe déjà : /home/moi/a.cast", "This file already exists"],
      ["Le chemin de l'export doit être absolu.", "The export path must be absolute."],
      ["la clé de cette session n'est plus disponible (…)", "This session's key is no longer available"],
      ["phrase d'archive trop courte : 16 caractères au moins", "at least 16 characters"],
    ];
    for (const [brut, attendu] of cas) expect(js.expliquer(brut)).toContain(attendu);
  });
});
