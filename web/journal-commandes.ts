// Journal des commandes passées en SSH : le capteur de chaque onglet, le
// repère d'onglet et la fenêtre du journal (recherche, export, conservation).
// Voir `journal-capteur.ts` pour ce qui est noté et pourquoi.

import { PAGE } from "./page";
import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import { $, state, type Session } from "./etat";
import { langue, t, tTexte } from "./i18n";
import { CapteurCommandes } from "./journal-capteur";
import { enFile, suivre } from "./journal-en-vol";
import { notify, notifyErreur } from "./notifications";
import { askConfirm } from "./dialogues";
import { dureeJournal, journalActifPour, journalGlobal, setDureeJournal, setJournalGlobal } from "./prefs";

/** `annulee` : une demande plus récente a remplacé celle-ci (le cœur arrête
 *  la lecture qu'elle remplace) ; la réponse est ignorée. */
type FenetreCommandes = { entrees: Entree[]; sessions_indisponibles: boolean; annulee?: boolean };
type Entree = { t: number; s: number; session: string; cible: string; commande: string; code?: number; cwd?: string };

/** Au-delà, la fenêtre n'affiche plus : elle invite à filtrer. */
const AFFICHAGE_MAX = 500;

/** Le journal vaut-il pour cet onglet ? Jamais pour une console série. */
export function journalActifPourOnglet(s: Session): boolean {
  return !s.serie && !s.closed && s.etat === "live" && journalActifPour(s.alias);
}

// Une écriture refusée (disque plein, dossier en lecture seule) se dit une
// fois par lancement, pas à chaque commande.
let echecSignale = false;
function signalerEchec(e: unknown) {
  if (echecSignale) return;
  echecSignale = true;
  notifyErreur(tTexte("journal-ecriture-impossible", { e: String(e) }));
}

/** Le capteur relève-t-il les commandes de cet onglet pour le journal de
 *  session ? Toujours, pour un onglet SSH vivant (la session est
 *  enregistrée quoi qu'on pense du journal des commandes) ; jamais pour une
 *  console série, que le capteur ne sait pas lire. */
export function capteurActifPourOnglet(s: Session): boolean {
  return !s.serie && !s.closed && s.etat === "live";
}

/** Pose le capteur de commandes sur le terminal d'un onglet. */
export function brancherJournal(s: Session, term: Terminal): CapteurCommandes | undefined {
  // Un journal en panne ne doit jamais empêcher d'ouvrir une session : on le
  // dit, et l'onglet s'ouvre sans lui.
  try {
    return creerCapteur(s, term);
  } catch (e) {
    signalerEchec(e);
    return undefined;
  }
}

function creerCapteur(s: Session, term: Terminal): CapteurCommandes {
  // Une commande qui finit aussitôt (`ls /absent`) est notée avec son code
  // dans la même lecture du terminal : envoyé de son côté, le code peut
  // arriver au cœur avant elle, qui ne le rattache alors à rien. Chaque
  // journal reçoit donc ses annotations l'une après l'autre.
  const session = enFile();
  const clair = enFile();
  // La dernière commande de l'onglet est-elle partie au journal en clair ? Son
  // code n'y va qu'à cette condition : journal allumé pendant qu'elle tournait,
  // le code seul se rattacherait à la dernière commande sans code du même
  // numéro d'onglet, celle d'un autre lancement d'Avash.
  let commandeEnClair = false;
  return new CapteurCommandes(
    term,
    (commande, cwd) => {
      // Le journal de session (chiffré) reçoit toujours la commande, et c'est
      // lui que la fenêtre lit d'abord ; le journal des commandes en clair ne la
      // reçoit que s'il est allumé pour cet onglet.
      suivre(session(() => invoke("journal_session_cmd", { id: s.id, ligne: commande, cwd })));
      commandeEnClair = journalActifPourOnglet(s);
      if (commandeEnClair) clair(() => invoke("journal_noter", { id: s.id, commande })).catch(signalerEchec);
    },
    (code) => {
      suivre(session(() => invoke("journal_session_exit", { id: s.id, code })));
      const enClair = commandeEnClair && journalActifPourOnglet(s);
      commandeEnClair = false;
      if (enClair) clair(() => invoke("journal_noter_code", { id: s.id, code })).catch(signalerEchec);
    },
    () => capteurActifPourOnglet(s),
    () => journalActifPourOnglet(s),
  );
}

/** Les compteurs de diagnostic des capteurs ouverts (voir
 *  `CapteurCommandes.diagnostic`) : des nombres et des formes de frappes, rien
 *  de ce qui a été tapé. Lus par la suite bout en bout quand le journal reste
 *  vide. */
declare global {
  interface Window {
    __journalDiagnostic?: () => unknown[];
  }
}
window.__journalDiagnostic = () => [...state.sessions.values()].map((s) => s.capteur?.diagnostic ?? null);

/** Le repère de l'onglet suit le réglage : à appeler quand il change, ou quand
 *  l'onglet devient vivant. */
export function majReperesJournal(): void {
  for (const s of state.sessions.values()) {
    const actif = journalActifPourOnglet(s);
    s.tab.classList.toggle("journal", actif);
    let repere = s.tab.querySelector<HTMLElement>(".journal-repere");
    if (actif && !repere) {
      repere = document.createElement("span");
      repere.className = "journal-repere";
      repere.setAttribute("role", "img");
      s.tab.querySelector(".label")?.after(repere);
    }
    if (repere) {
      repere.hidden = !actif;
      repere.title = t("onglet-journal");
      repere.setAttribute("aria-label", t("onglet-journal"));
    }
  }
}

/** Efface les jours trop vieux : au démarrage, et quand la durée change. */
export function purgerJournal(): void {
  invoke("journal_purger", { jours: dureeJournal() }).catch(() => {});
}

// ---------- Fenêtre du journal ----------

const modal = () => $("journal-modal");
let entrees: Entree[] = [];

/** Le formateur des dates de la fenêtre, un par langue : le même style que
 *  la fenêtre « Générer un document » (date courte), et construit une fois,
 *  pas à chaque entrée ni à chaque frappe du filtre. */
let formateur: { langue: string; f: Intl.DateTimeFormat } | null = null;
/** La date affichée de chaque entrée, calculée une fois. */
let dates = new WeakMap<Entree, string>();

function quand(e: Entree): string {
  const l = langue();
  if (formateur?.langue !== l) {
    formateur = { langue: l, f: new Intl.DateTimeFormat(l, { dateStyle: "short", timeStyle: "medium" }) };
    dates = new WeakMap();
  }
  let d = dates.get(e);
  if (d === undefined) {
    d = formateur.f.format(new Date(e.t * 1000));
    dates.set(e, d);
  }
  return d;
}

/** `n` s'accorde-t-il au singulier dans la langue de l'interface (en
 *  français 0 et 1, en anglais 1 seulement) ? */
export function auSingulier(n: number): boolean {
  return new Intl.PluralRules(langue()).select(n) === "one";
}

/** Les commandes qui contiennent chacun des mots du filtre, où qu'ils soient
 *  (connexion, cible, date, commande), sans tenir compte de la casse. */
export function filtrerJournal<T extends { session: string; cible: string; commande: string }>(
  liste: T[],
  filtre: string,
  date: (e: T) => string,
): T[] {
  const mots = filtre.toLowerCase().split(/\s+/).filter(Boolean);
  if (mots.length === 0) return liste;
  return liste.filter((e) => {
    const texte = `${e.session} ${e.cible} ${date(e)} ${e.commande}`.toLowerCase();
    return mots.every((m) => texte.includes(m));
  });
}

function rendre() {
  const zone = $("journal-liste");
  zone.replaceChildren();
  const filtre = ($("journal-filtre") as HTMLInputElement).value;
  const retenues = filtrerJournal(entrees, filtre, quand);
  if (retenues.length === 0) {
    const vide = document.createElement("div");
    vide.className = "empty";
    vide.textContent = t(entrees.length === 0 ? "journal-aucun" : "journal-aucun-filtre");
    zone.appendChild(vide);
    return;
  }
  for (const e of retenues.slice(0, AFFICHAGE_MAX)) {
    // textContent partout : une commande est du texte venu d'un serveur.
    const row = document.createElement("div");
    row.className = "journal-row";
    const tete = document.createElement("div");
    tete.className = "journal-tete";
    const date = document.createElement("span");
    date.className = "quand";
    date.textContent = quand(e);
    const ou = document.createElement("span");
    ou.className = "ou";
    ou.textContent = `${e.session} · ${e.cible}`;
    tete.append(date, ou);
    if (e.code !== undefined) {
      const code = document.createElement("span");
      code.className = e.code === 0 ? "code ok" : "code echec";
      code.textContent = tTexte("journal-code", { code: String(e.code) });
      tete.append(code);
    }
    const cmd = document.createElement("code");
    cmd.className = "commande";
    cmd.textContent = e.commande;
    row.append(tete, cmd);
    if (e.cwd) {
      const cwd = document.createElement("span");
      cwd.className = "cwd";
      cwd.textContent = e.cwd;
      row.append(cwd);
    }
    zone.appendChild(row);
  }
  if (retenues.length > AFFICHAGE_MAX) {
    const plus = document.createElement("div");
    plus.className = "empty";
    const n = retenues.length - AFFICHAGE_MAX;
    plus.textContent = tTexte(auSingulier(n) ? "journal-plus-un" : "journal-plus", { n: String(n) });
    zone.appendChild(plus);
  }
}

/** L'interrupteur du journal des commandes en clair ne se montre dans la
 *  fenêtre que s'il reste des fichiers en clair à lire, ou qu'il est allumé
 *  (il faut pouvoir le couper) : le journal de session, lui, est toujours
 *  actif. */
export function interrupteurEnClairVisible(fichiersEnClair: boolean, actif: boolean): boolean {
  return fichiersEnClair || actif;
}

/** Reste-t-il des fichiers en clair ? Relevé à l'ouverture de la fenêtre. */
let fichiersEnClair = false;
/** Le numéro de la dernière lecture demandée : rouvrir la fenêtre pendant
 *  une lecture longue ne laisse pas l'ancienne réponse écraser la nouvelle,
 *  et le cœur arrête l'ancienne lecture. */
// Le numéro de la dernière lecture demandée, propre à cette page (voir
// web/page.ts).
let lecture = 0;

function rendreEtat() {
  const actif = journalGlobal();
  const visible = interrupteurEnClairVisible(fichiersEnClair, actif);
  $("journal-etat-ligne").hidden = !visible;
  $("journal-etat").textContent = t(actif ? "journal-etat-actif" : "journal-etat-coupe");
  $("journal-bascule").textContent = t(actif ? "journal-couper" : "journal-activer");
  const choix = $("journal-duree") as HTMLSelectElement;
  const duree = String(dureeJournal());
  if (![...choix.options].some((o) => o.value === duree)) {
    choix.add(new Option(tTexte("journal-duree-jours", { n: duree }), duree));
  }
  choix.value = duree;
}

/** Allume ou coupe le journal pour toutes les connexions sans exception. */
export function basculerJournal(): void {
  const actif = !journalGlobal();
  setJournalGlobal(actif);
  majReperesJournal();
  notify(t(actif ? "journal-active" : "journal-coupe"), "succes");
  if (modal().classList.contains("open")) rendreEtat();
}

export async function journalOpen() {
  modal().classList.add("open");
  $("journal-avertissement").hidden = true;
  rendreEtat();
  ($("journal-filtre") as HTMLInputElement).focus();
  try {
    fichiersEnClair = (await invoke<boolean | null>("journal_anciens_fichiers")) === true;
  } catch {
    fichiersEnClair = false;
  }
  rendreEtat();
  try {
    // La durée de conservation borne la lecture : seules les sessions de la
    // période sont déchiffrées.
    const tour = ++lecture;
    const f = await invoke<FenetreCommandes>("journal_lister", { jours: dureeJournal(), page: PAGE, demande: tour });
    if (tour !== lecture || f.annulee) return;
    entrees = f.entrees;
    // Les dates une fois, à la réception : le filtre les relit à chaque
    // frappe.
    for (const e of entrees) quand(e);
    // Le journal de session illisible ne vide pas la fenêtre, mais elle le dit.
    $("journal-avertissement").hidden = !f.sessions_indisponibles;
  } catch (e) {
    entrees = [];
    notifyErreur(tTexte("journal-lecture-impossible", { e: String(e) }));
  }
  rendre();
}

function journalClose() {
  modal().classList.remove("open");
  entrees = [];
}

/** Les frappes du filtre sont regroupées : une liste de 20 000 entrées ne se
 *  refiltre pas à chaque lettre. */
const REGROUPEMENT_FILTRE_MS = 50;
let filtreEnAttente: ReturnType<typeof setTimeout> | null = null;
$("journal-filtre").addEventListener("input", () => {
  if (filtreEnAttente !== null) clearTimeout(filtreEnAttente);
  filtreEnAttente = setTimeout(() => {
    filtreEnAttente = null;
    rendre();
  }, REGROUPEMENT_FILTRE_MS);
});
$("journal-close").addEventListener("click", journalClose);
$("journal-bascule").addEventListener("click", basculerJournal);
/** Le libellé d'une durée tel que la liste le montre, sinon « N jours ». */
function libelleDuree(liste: HTMLSelectElement, jours: number): string {
  const o = [...liste.options].find((x) => x.value === String(jours));
  return o?.textContent ?? tTexte("journal-duree-jours", { n: String(jours) });
}

/** Une durée plus courte efface aussitôt des jours entiers : elle se
 *  confirme, comme dans les Paramètres. Refusée, la liste revient à la durée
 *  en vigueur. Allonger ne demande rien. */
async function changerDuree(liste: HTMLSelectElement): Promise<void> {
  const nouvelle = Number(liste.value);
  const actuelle = dureeJournal();
  if (nouvelle < actuelle) {
    const question = tTexte("journal-conservation-question", {
      nouvelle: libelleDuree(liste, nouvelle),
      actuelle: libelleDuree(liste, actuelle),
    });
    if (!(await askConfirm(question, { ok: t("journal-conservation-ok"), danger: true }))) {
      liste.value = String(actuelle);
      return;
    }
  }
  setDureeJournal(nouvelle);
  // La durée choisie, pas celle relue ensuite.
  invoke("journal_purger", { jours: nouvelle }).catch(() => {});
}

$("journal-duree").addEventListener("change", () => void changerDuree($("journal-duree") as HTMLSelectElement));
$("journal-dossier").addEventListener("click", () => {
  invoke<string>("journal_ouvrir_dossier").catch((e) => notifyErreur(tTexte("journal-dossier-impossible", { e: String(e) })));
});
$("journal-exporter").addEventListener("click", () => {
  // L'heure locale de l'export : minutes à ajouter au temps universel.
  invoke<string | null>("journal_exporter", { decalageMinutes: -new Date().getTimezoneOffset(), jours: dureeJournal() }).then(
    (chemin) => { if (chemin) notify(tTexte("journal-exporte", { chemin }), "succes"); },
    (e) => notifyErreur(tTexte("journal-export-impossible", { e: String(e) })),
  );
});
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && modal().classList.contains("open")) journalClose();
});
