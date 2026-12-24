// Journal des sessions :
// le voyant de chaque onglet, la section des Paramètres, et la phrase de
// passe proposée au lancement quand le trousseau manque.
//
// Le cœur tient tout : réglages dans `journal.yaml`, clés dans le fil du
// journal. La page ne reçoit jamais ni clé ni contenu ; elle lit l'état,
// envoie les phrases de passe saisies, et montre ce que le cœur répond.
//
// L'état d'un onglet arrive par l'événement `journal-etat`, et le premier
// part AVANT la réponse de `pty_open` : l'écoute est posée au chargement du
// module, et chaque état est retenu par identifiant d'onglet, puis appliqué
// dès que l'onglet pose son voyant.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { askConfirm, askPassword, type OptionsMotDePasse } from "./dialogues";
import { $ } from "./etat";
import { langue, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { humanSize } from "./filters";
import { notify, notifyErreur } from "./notifications";
import { libelleDuree } from "./conservation-journal";
import { copierSecretPuisEffacer } from "./secret-presse-papiers";

type EtatOnglet = "actif" | "alerte" | "ephemere" | "inactif" | "coupe";
type Annonce = { id: number; etat: EtatOnglet; detail: string | null };

type Reglages = {
  retention_jours: number;
  /** L'enregistrement des sessions, pour toutes les connexions. */
  enregistrer: boolean;
  /** Les alias dont les sessions ne sont jamais enregistrées. */
  hotes_non_enregistres: string[];
  espace_octets: number;
  provenance: "trousseau" | "phrase" | "ephemere";
  sessions: number;
  phrase: "creer" | "ouvrir" | "fusionner" | null;
  seconde_instance: boolean;
  /** L'alerte que les onglets reçoivent à l'ouverture (index indisponible,
   *  par exemple), `null` si l'enregistrement va bien. */
  alerte: string | null;
};

type SessionVerifiee = {
  id: string;
  fichier: string;
  ouverture: string;
  etat: "intacte" | "tronquee" | "alteree";
  motif: string | null;
  raison: string | null;
  octets: number;
};

/** Longueur minimale d'une phrase de passe, en caractères (`PHRASE_MIN` du
 *  cœur, qui la vérifie aussi). */
const PHRASE_MIN = 12;

// ---------- Erreurs du cœur ----------

/** Les refus connus du cœur (en français dans le code Rust), reconnus à leur
 *  texte et traduits ; une erreur inconnue reste telle quelle, avec sa
 *  cause. */
const ERREURS_CONNUES: [string, string][] = [
  ["phrase de passe trop courte", "jsess-err-courte"],
  ["phrase de passe incorrecte", "jsess-err-incorrecte"],
  ["le journal tourne sous une clé éphémère", "jsess-err-ephemere"],
  ["journal des sessions indisponible", "jsess-err-indisponible"],
  ["journal tenu par une autre instance", "jsess-err-seconde-instance"],
  ["journal en attente du trousseau", "jsess-err-attente"],
  ["clés fusionnées dans le trousseau, mais keys.avk", "jsess-err-fusion-inachevee"],
  ["phrase de passe exigée", "jsess-err-phrase-exigee"],
  ["cet onglet n'est pas enregistré dans le journal", "jsess-err-non-enregistre"],
  // Avant l'export : le vidage d'une session en cours refusé pour un
  // document (même début de texte que l'export, plus précis d'abord).
  ["la fin de la session n'est pas sur le disque, document refusé", "jdoc-err-vidage-panne"],
  ["la fin de la session n'est pas sur le disque", "jsess-err-export-panne"],
  ["journal de session altéré", "jsess-err-alteree"],
  ["phrase d'archive trop courte", "jsess-err-archive-courte"],
  ["onglet inconnu ou déjà fermé", "jsess-err-onglet-inconnu"],
  ["ce fichier existe déjà", "jsess-err-fichier-existant"],
  ["Le chemin de l'export doit être absolu", "jsess-err-chemin-relatif"],
  ["la clé de cette session n'est plus disponible", "jsess-err-cle-session-absente"],
  // « Générer un document » et les repères.
  ["aucune session sélectionnée", "jdoc-err-selection-vide"],
  ["aucune session à mettre dans le document", "jdoc-err-selection-vide"],
  ["le compte rendu se relit avant", "jdoc-err-relecture-exigee"],
  ["les mots de passe en clair ne vont que dans la procédure", "jdoc-err-mdp-procedure"],
  ["une procédure aux mots de passe en clair ne se relit pas", "jdoc-err-apercu-mdp"],
  ["les sessions ont changé depuis la relecture", "jdoc-err-relecture-perimee"],
  ["la période se termine avant de commencer", "jdoc-err-periode"],
  ["l'audit n'a pas d'aperçu", "jdoc-err-apercu-audit"],
  ["phrase d'archive exigée", "jdoc-err-phrase-audit"],
  ["l'audit ne s'écrit que dans une archive", "jdoc-err-audit-archive"],
  ["la procédure et le compte rendu s'écrivent dans un dossier", "jdoc-err-doc-dossier"],
  ["trop de documents du même nom", "jdoc-err-noms-epuises"],
  ["sélection trop lourde pour un seul document", "jdoc-err-selection-lourde"],
  ["» dépasse", "jdoc-err-champ-long"],
  ["contient un caractère de contrôle", "jdoc-err-champ-controle"],
  ["le titre du repère est vide", "jdoc-err-repere-vide"],
  ["file du journal pleine (écriture en panne) : repère non noté", "jdoc-err-repere-file-pleine"],
  ["l'audit garde tout : aucune étape ne s'en retire", "jdoc-err-audit-exclusion"],
  ["session inconnue du journal", "jdoc-err-session-inconnue"],
  ["le texte du bandeau dépasse", "jdoc-err-bandeau-long"],
  ["existe déjà : rien n'est écrasé", "jsess-err-fichier-existant"],
];

/** Le message à montrer pour un refus d'une commande du journal. */
export function expliquer(e: unknown): string {
  const brut = String(e);
  const connu = ERREURS_CONNUES.find(([motif]) => brut.includes(motif));
  return connu ? t(connu[1]) : messageCoeur(brut);
}

// ---------- Voyant de l'onglet ----------

const etats = new Map<number, Annonce>();
const voyants = new Map<number, HTMLElement>();
/** Les onglets fermés : un `journal-etat` tardif (l'arrêt du journal, la
 *  clôture) ne les fait pas revenir dans `etats`.
 *  Les identifiants ne servent qu'une fois ; l'ensemble reste petit. */
const fermes = new Set<number>();

function appliquer(el: HTMLElement, a: Annonce | undefined): void {
  const etat = a?.etat ?? "inactif";
  el.className = `jsess-voyant ${etat}`;
  el.hidden = etat === "inactif";
  const base = etat === "inactif" ? "" : t(`jsess-voyant-${etat}`);
  const titre = a?.detail && etat !== "actif" ? `${base}\n${messageCoeur(a.detail)}` : base;
  el.title = titre;
  el.setAttribute("aria-label", titre);
}

/** Les causes d'alerte que le cœur annonce (en français dans le code Rust),
 *  reconnues à leur texte et traduites pour la notification. */
const CAUSES_D_ALERTE: [string, string][] = [
  ["écriture du journal refusée", "jsess-alerte-ecriture"],
  ["création du journal trop lente", "jsess-alerte-creation-lente"],
  ["journal de la session impossible à créer", "jsess-alerte-creation-impossible"],
  ["journal en attente du trousseau", "jsess-alerte-attente"],
  ["journal tenu par une autre instance", "jsess-alerte-seconde-instance"],
  ["index du journal indisponible", "jsess-alerte-index-indisponible"],
  ["index du journal arrêté", "jsess-alerte-index-arrete"],
  ["journal arrêté (mise à jour ou fermeture", "jsess-alerte-arrete"],
  ["journal des sessions arrêté", "jsess-alerte-arrete"],
  ["aucun répertoire de données", "jsess-alerte-sans-repertoire"],
];

/** Les causes dont le voyant suffit : « journal arrêté » vient de
 *  `journal_arreter` (avant une mise à jour) ou de la fermeture d'Avash, que
 *  l'utilisateur vient de demander, et toucherait tous les onglets ouverts à
 *  la fois : une notification par onglet n'apprendrait rien. Le voyant passe
 *  en alerte, l'info-bulle le dit. */
const CAUSES_SANS_NOTIFICATION = new Set(["journal arrêté (mise à jour ou fermeture"]);

/** Les causes déjà notifiées, par onglet : une notification par cause et par
 *  onglet, pas à chaque annonce (un disque plein se réannonce à chaque
 *  reprise suivie d'un nouveau refus). */
const notifiees = new Map<number, Set<string>>();

/** Quand un onglet passe en alerte, une notification dit pourquoi, le voyant
 *  seul passant inaperçu. Attend que l'onglet ait posé son voyant, pour le
 *  nommer : le premier `journal-etat` part avant la réponse de `pty_open`. */
function notifierAlerte(id: number): void {
  const a = etats.get(id);
  const el = voyants.get(id);
  if (a?.etat !== "alerte" || !el) return;
  if ([...CAUSES_SANS_NOTIFICATION].some((motif) => a.detail?.includes(motif))) return;
  const connue = CAUSES_D_ALERTE.find(([motif]) => a.detail?.includes(motif));
  const cle = connue?.[1] ?? a.detail ?? "";
  const vues = notifiees.get(id) ?? new Set<string>();
  if (vues.has(cle)) return;
  vues.add(cle);
  notifiees.set(id, vues);
  const onglet = el.parentElement?.querySelector(".label")?.textContent ?? String(id);
  const cause = connue ? t(connue[1]) : messageCoeur(a.detail ?? "");
  notify(tTexte("jsess-alerte-notif", { onglet, cause }).trim(), "erreur");
}

/** Retenu le temps de la webview (`sessionStorage`) : un rechargement de la
 *  page (F5, retour d'une mise en veille) ne repose pas la question à qui
 *  l'a déjà déclinée, et ne répète pas le rappel. Le lancement suivant, si. */
const CLE_PROPOSEE = "avash.journal-sessions.phrase-proposee";

/** Sans stockage, la page le retient elle-même : le rappel d'une session
 *  éphémère ne doit pas revenir à chaque onglet. */
let proposeeSansStockage = false;

/** Vrai si la phrase a déjà été proposée ou rappelée depuis le lancement ;
 *  sinon le retient et rend faux. Sans stockage, un rechargement de la page
 *  la repropose (au pire une fois de trop). */
function dejaProposee(): boolean {
  try {
    if (sessionStorage.getItem(CLE_PROPOSEE)) return true;
    sessionStorage.setItem(CLE_PROPOSEE, "1");
  } catch {
    if (proposeeSansStockage) return true;
    proposeeSansStockage = true;
  }
  return false;
}

/** La première session enregistrée sous la clé éphémère le dit, sans boîte :
 *  au lancement, rien n'a été demandé à qui n'a ni trousseau ni fichier de
 *  clés (`proposerPhraseJournal`). Une fois par lancement, et pas après une
 *  phrase déjà proposée. Attend le voyant, comme `notifierAlerte`. */
function rappelerEphemere(id: number): void {
  if (etats.get(id)?.etat !== "ephemere" || !voyants.has(id)) return;
  if (!dejaProposee()) notify(t("jsess-ephemere-rappel"), "attention");
}

/** Retient l'état annoncé et l'applique au voyant de l'onglet, s'il existe. */
export function recevoirEtat(a: Annonce): void {
  if (fermes.has(a.id)) return;
  etats.set(a.id, a);
  const el = voyants.get(a.id);
  if (el) appliquer(el, a);
  notifierAlerte(a.id);
  rappelerEphemere(a.id);
}

/** Pose le voyant dans l'onglet `id`, avec l'état déjà reçu s'il y en a un. */
export function poserVoyant(id: number, tab: HTMLElement): void {
  const el = document.createElement("span");
  el.setAttribute("role", "img");
  tab.querySelector(".close")?.before(el);
  voyants.set(id, el);
  appliquer(el, etats.get(id));
  notifierAlerte(id);
  rappelerEphemere(id);
}

/** L'onglet est fermé : on oublie son voyant et son état. */
export function oublierVoyant(id: number): void {
  voyants.delete(id);
  etats.delete(id);
  notifiees.delete(id);
  fermes.add(id);
}

/** Retraduit les info-bulles (changement de langue). */
export function majVoyants(): void {
  for (const [id, el] of voyants) appliquer(el, etats.get(id));
}

void listen<Annonce>("journal-etat", (ev) => recevoirEtat(ev.payload)).catch((e) =>
  console.warn("Écoute du journal des sessions indisponible :", e),
);

// ---------- Phrases de passe ----------

const optionsPhrase = (): OptionsMotDePasse => ({ titre: t("jsess-phrase-titre"), bouton: t("jsess-valider"), sansMemoire: true });

/** Une phrase neuve, saisie deux fois et de 12 caractères au moins ; `null`
 *  si l'utilisateur renonce. */
async function phraseNeuve(cible: string): Promise<string | null> {
  let erreur: string | undefined;
  for (;;) {
    const premiere = await askPassword(cible, erreur, undefined, optionsPhrase());
    if (!premiere) return null;
    if ([...premiere.password].length < PHRASE_MIN) {
      erreur = t("jsess-phrase-courte");
      continue;
    }
    const seconde = await askPassword(t("jsess-phrase-confirmer"), undefined, undefined, optionsPhrase());
    if (!seconde) return null;
    if (seconde.password !== premiere.password) {
      erreur = t("jsess-phrase-differente");
      continue;
    }
    return premiere.password;
  }
}

/** Demande une phrase et la confie à `essayer` ; un refus du cœur (phrase
 *  incorrecte) est montré dans la boîte, qui se rouvre. `true` si c'est fait. */
async function phraseEssayee(cible: string, essayer: (phrase: string) => Promise<void>): Promise<boolean> {
  let erreur: string | undefined;
  for (;;) {
    const r = await askPassword(cible, erreur, undefined, optionsPhrase());
    if (!r) return false;
    try {
      await essayer(r.password);
      return true;
    } catch (e) {
      erreur = expliquer(e);
    }
  }
}

/** La phrase que le cœur demande (`creer`, `ouvrir`, `fusionner`) ; `true`
 *  si elle est posée. */
async function demanderPhrase(phrase: NonNullable<Reglages["phrase"]>): Promise<boolean> {
  const cible = t(`jsess-demarrage-${phrase}`);
  if (phrase === "fusionner") {
    let ajoutees = 0;
    const fait = await phraseEssayee(cible, async (p) => {
      ajoutees = await invoke<number>("journal_fusionner", { phrase: p });
    });
    if (fait) notify(tTexte(ajoutees > 1 ? "jsess-fusion-faite-pluriel" : "jsess-fusion-faite", { n: ajoutees }), "succes");
    return fait;
  }
  let fait: boolean;
  if (phrase === "creer") {
    const p = await phraseNeuve(cible);
    fait = false;
    if (p !== null) {
      try {
        await invoke("journal_phrase_definir", { phrase: p });
        fait = true;
      } catch (e) {
        notifyErreur(expliquer(e));
      }
    }
  } else {
    fait = await phraseEssayee(cible, (p) => invoke("journal_phrase_definir", { phrase: p }));
  }
  if (!fait) {
    notify(t("jsess-reste-ephemere"), "info");
    return false;
  }
  await annoncerBascule();
  return true;
}

/** Dit ce que la bascule a vraiment donné, relu au cœur plutôt que supposé :
 *  une autre instance qui tient le journal, ou un
 *  index indisponible, ne sont pas un « enregistré durablement ». */
async function annoncerBascule(): Promise<void> {
  let r: Reglages | null = null;
  try {
    r = (await invoke<Reglages | null>("journal_reglages")) ?? null;
  } catch {
    /* relu impossible : on dit ce que la commande a dit, sans plus */
  }
  if (r?.seconde_instance) notify(t("jsess-phrase-posee-seconde"), "info");
  else if (r?.alerte) notify(tTexte("jsess-phrase-posee-alerte", { detail: messageCoeur(r.alerte) }), "info");
  else notify(t("jsess-phrase-posee"), "succes");
}

/** Au lancement : si le cœur attend la phrase d'un `keys.avk` qui existe (à
 *  ouvrir, ou à fusionner), la proposer, une fois par lancement. Jamais
 *  imposée : l'annuler laisse les sessions éphémères, et les Paramètres la
 *  reproposent. Sans trousseau ni `keys.avk` (`creer`), rien au lancement :
 *  la boîte couvrirait l'accueil avant toute connexion ; la première session
 *  éphémère le dit (`rappelerEphemere`) et les Paramètres posent la phrase. */
export async function proposerPhraseJournal(): Promise<void> {
  let r: Reglages | null;
  try {
    r = await invoke<Reglages | null>("journal_reglages");
  } catch {
    return;
  }
  if (r?.phrase && r.phrase !== "creer" && !dejaProposee()) await demanderPhrase(r.phrase);
}

// ---------- Section des Paramètres ----------

/** Une taille en octets, en unités binaires, dans la langue de l'interface :
 *  la même fonction que le SFTP et les tunnels, pour qu'un octet se
 *  lise pareil partout. */
export function tailleLisible(octets: number): string {
  return humanSize(octets, langue());
}

/** Pose un texte traduit qui suit les changements de langue (`data-i18n`). */
function traduit(el: HTMLElement, cle: string): void {
  el.dataset.i18n = cle;
  el.textContent = t(cle);
}

let dernier: Reglages | null = null;

/** Relit les réglages du cœur et remet la section à jour. */
export async function rendreJournalSession(): Promise<void> {
  try {
    dernier = (await invoke<Reglages | null>("journal_reglages")) ?? null;
  } catch (e) {
    dernier = null;
    const prov = $("param-jsess-provenance");
    delete prov.dataset.i18n;
    prov.textContent = expliquer(e);
  }
  afficher();
}

function afficher(): void {
  const r = dernier;
  const liste = $("param-jsess-retention") as HTMLSelectElement;
  const boutons = ["param-jsess-exporter", "param-jsess-importer", "param-jsess-renouveler", "param-jsess-verifier"];
  if (!r) {
    for (const id of [...boutons, "param-jsess-retention", "param-jsess-actif"]) ($(id) as HTMLButtonElement).disabled = true;
    $("param-jsess-phrase").hidden = true;
    return;
  }
  const duree = String(r.retention_jours);
  // Une durée hors de la liste (réglage écrit par une version qui offrait
  // davantage, ou à la main) reste affichée et gardée telle quelle.
  // Une durée hors liste posée pour un réglage précédent ne reste pas
  // proposée quand le réglage a changé.
  for (const o of [...liste.options]) if (o.dataset.horsListe && o.value !== duree) o.remove();
  if (![...liste.options].some((o) => o.value === duree)) {
    const o = new Option(tTexte("journal-duree-jours", { n: r.retention_jours }), duree);
    o.dataset.horsListe = "1";
    liste.add(o);
  }
  liste.value = duree;
  liste.disabled = false;
  const actif = $("param-jsess-actif") as HTMLInputElement;
  actif.checked = r.enregistrer;
  actif.disabled = false;
  const exclus = $("param-jsess-exclus");
  exclus.hidden = r.hotes_non_enregistres.length === 0;
  exclus.textContent = r.hotes_non_enregistres.length
    ? tTexte("jsess-hotes-exclus", { liste: r.hotes_non_enregistres.join(", ") })
    : "";
  $("param-jsess-espace").textContent = `${tailleLisible(r.espace_octets)} · ${tTexte(r.sessions === 1 ? "jsess-sessions-1" : "jsess-sessions-n", { n: r.sessions })}`;
  traduit($("param-jsess-provenance"), r.seconde_instance ? "jsess-seconde-instance" : `jsess-prov-${r.provenance}`);
  $("param-jsess-provenance").classList.toggle("alerte", r.provenance === "ephemere" || r.seconde_instance);
  // Sous clé éphémère, ni export ni renouvellement : la clé meurt avec ce
  // lancement, et le cœur refuserait. Une autre instance tient les clés.
  const durable = r.provenance !== "ephemere" && !r.seconde_instance;
  for (const id of boutons) ($(id) as HTMLButtonElement).disabled = !durable;
  const phrase = $("param-jsess-phrase") as HTMLButtonElement;
  phrase.hidden = r.phrase === null;
  if (r.phrase) traduit(phrase, `jsess-phrase-${r.phrase}`);
}

/** Retraduit la section sans rien relire (changement de langue). */
export function majJournalSession(): void {
  afficher();
}

async function exporter(): Promise<void> {
  const phrase = await phraseNeuve(t("jsess-exporter-cible"));
  if (phrase === null) return;
  try {
    const chemin = await invoke<string | null>("journal_cle_exporter", { phrase });
    if (chemin) notify(tTexte("jsess-exporte", { chemin }), "succes");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}

async function importer(): Promise<void> {
  const r = await askPassword(t("jsess-importer-cible"), undefined, undefined, optionsPhrase());
  if (!r) return;
  try {
    const n = await invoke<number | null>("journal_cle_importer", { phrase: r.password });
    if (n === null) return;
    notify(n > 0 ? tTexte(n > 1 ? "jsess-importe-pluriel" : "jsess-importe", { n }) : t("jsess-importe-rien"), "succes");
    await rendreJournalSession();
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}

async function renouveler(): Promise<void> {
  if (!(await askConfirm(t("jsess-renouveler-question"), { ok: t("jsess-renouveler-ok"), danger: false }))) return;
  try {
    await invoke("journal_cle_renouveler");
    notify(t("jsess-renouvele"), "succes");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}

/** L'explication d'une session qui n'est pas intacte, en clair. */
export function explication(s: SessionVerifiee): string {
  if (s.etat === "tronquee") return t("jsess-tronquee");
  return t(`jsess-motif-${s.motif ?? "illisible"}`);
}

/** Au-delà, la liste se résume : un journal entier effacé ne doit pas
 *  remplir la fenêtre de milliers de lignes. */
const LIGNES_MAX = 50;

/** Montre le bilan de la vérification et chaque session qui n'est pas
 *  intacte, avec son explication. */
export function afficherVerification(sessions: SessionVerifiee[]): void {
  const zone = $("param-jsess-verif");
  zone.hidden = false;
  zone.replaceChildren();
  const bilan = document.createElement("p");
  const compte = (e: SessionVerifiee["etat"]) => sessions.filter((s) => s.etat === e).length;
  bilan.textContent =
    sessions.length === 0
      ? t("jsess-verif-vide")
      : tTexte("jsess-verif-bilan", { intactes: compte("intacte"), tronquees: compte("tronquee"), alterees: compte("alteree") });
  zone.append(bilan);
  const defauts = sessions.filter((s) => s.etat !== "intacte");
  if (defauts.length === 0) return;
  const ul = document.createElement("ul");
  for (const s of defauts.slice(0, LIGNES_MAX)) {
    const li = document.createElement("li");
    li.className = s.etat;
    const nom = document.createElement("code");
    nom.textContent = s.fichier || s.id;
    li.append(nom, document.createTextNode(` : ${explication(s)}`));
    if (s.raison) li.title = messageCoeur(s.raison);
    ul.append(li);
  }
  if (defauts.length > LIGNES_MAX) {
    const li = document.createElement("li");
    li.textContent = tTexte("jsess-verif-reste", { n: defauts.length - LIGNES_MAX });
    ul.append(li);
  }
  zone.append(ul);
}

async function verifier(): Promise<void> {
  const bouton = $("param-jsess-verifier") as HTMLButtonElement;
  const zone = $("param-jsess-verif");
  bouton.disabled = true;
  zone.hidden = false;
  zone.textContent = t("jsess-verif-en-cours");
  try {
    afficherVerification(await invoke<SessionVerifiee[]>("journal_verifier"));
  } catch (e) {
    zone.textContent = expliquer(e);
  } finally {
    bouton.disabled = false;
  }
}

/** L'enregistrement vaut-il pour cet alias, d'après les réglages du cœur ?
 *  `null` quand ils ne se lisent pas. Relit le cœur : l'entrée du menu de
 *  l'hôte dit ce qu'elle fera. */
export async function sessionsEnregistreesPour(alias: string): Promise<boolean | null> {
  try {
    dernier = (await invoke<Reglages | null>("journal_reglages")) ?? null;
  } catch {
    return null;
  }
  if (!dernier) return null;
  return !dernier.hotes_non_enregistres.includes(alias);
}

/** Coupe ou reprend l'enregistrement des sessions d'un hôte. Reprendre se
 *  confirme dans une boîte native du cœur : la page ne peut pas rallumer
 *  seule ce que l'utilisateur a coupé. */
export async function basculerEnregistrementHote(alias: string): Promise<void> {
  const courant = await sessionsEnregistreesPour(alias);
  if (courant === null) {
    notifyErreur(t("jsess-err-indisponible"));
    return;
  }
  try {
    const retenu = await invoke<boolean>("journal_enregistrement_hote", { alias, actif: !courant, anglais: langue() === "en" });
    const cle = retenu === courant ? "hote-jsess-inchange" : retenu ? "hote-jsess-repris" : "hote-jsess-coupe";
    notify(tTexte(cle, { alias }), retenu === courant ? "info" : "succes");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
  await rendreJournalSession();
}

/** Coupe ou reprend l'enregistrement de toutes les sessions (case des
 *  Paramètres). La case montre ensuite l'état que le cœur a retenu. */
async function basculerEnregistrement(voulu: boolean): Promise<void> {
  try {
    const retenu = await invoke<boolean>("journal_enregistrement", { actif: voulu, anglais: langue() === "en" });
    notify(t(retenu === voulu ? (retenu ? "jsess-repris-notif" : "jsess-coupe-notif") : "jsess-inchange-notif"), retenu === voulu ? "succes" : "info");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
  await rendreJournalSession();
}

/** Change la durée de conservation. Plus courte que l'actuelle, elle se confirme
 *  d'abord, comme celle du journal en clair : le cœur efface de lui-même, à la
 *  purge suivante, les sessions plus vieilles. */
async function changerRetention(jours: number): Promise<void> {
  const avant = dernier?.retention_jours ?? jours;
  if (jours < avant && !(await askConfirm(
    tTexte("journal-duree-raccourcir-question", { apres: libelleDuree(jours) }) +
      "\n\n" +
      tTexte("jsess-duree-raccourcir-detail", { apres: libelleDuree(jours), avant: libelleDuree(avant) }),
    { ok: t("journal-duree-raccourcir-ok") },
  ))) {
    afficher(); // la liste revient à la durée actuelle
    return;
  }
  try {
    const retenue = await invoke<number>("journal_retention", { jours });
    // Une copie : l'objet relu peut être partagé (réponse mise en cache,
    // ou réutilisée par un test), il ne change pas sous son détenteur.
    if (dernier) dernier = { ...dernier, retention_jours: retenue };
    afficher();
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}

/** Pose les écouteurs de la section. */
export function brancherJournalSession(): void {
  const actif = $("param-jsess-actif") as HTMLInputElement;
  actif.addEventListener("change", () => void basculerEnregistrement(actif.checked));
  const liste = $("param-jsess-retention") as HTMLSelectElement;
  liste.addEventListener("change", () => void changerRetention(Number(liste.value)));
  $("param-jsess-exporter").addEventListener("click", () => void exporter());
  $("param-jsess-importer").addEventListener("click", () => void importer());
  $("param-jsess-renouveler").addEventListener("click", () => void renouveler());
  $("param-jsess-verifier").addEventListener("click", () => void verifier());
  $("param-jsess-phrase").addEventListener("click", () => {
    const p = dernier?.phrase;
    if (p) void demanderPhrase(p).then(() => rendreJournalSession());
  });
}

// ---------- Export asciicast (menu du terminal) ----------

/** Vrai si l'onglet `id` a annoncé un journal (actif, éphémère, ou en
 *  alerte : une écriture refusée garde son journal, le cœur dit le reste). */
export function exportable(id: number): boolean {
  const etat = etats.get(id)?.etat;
  return etat !== undefined && etat !== "inactif";
}

/** Longueur minimale d'une phrase d'archive (`PHRASE_MIN_ARCHIVE` du cœur,
 *  qui la vérifie aussi) : une archive zip dérive sa clé par 1 000 tours de
 *  PBKDF2, bien moins qu'Argon2id pour les clés du journal. */
const PHRASE_MIN_ARCHIVE = 16;

/** Montre une seule fois la phrase tirée au hasard, avec de quoi la copier ;
 *  `true` si l'utilisateur dit l'avoir mise à l'abri. Le texte quitte le DOM
 *  dès la fermeture. */
function montrerPhraseForte(phrase: string): Promise<boolean> {
  const modale = $("phrase-forte-modal");
  const texte = $("phrase-forte-texte");
  texte.textContent = phrase;
  modale.classList.add("open");
  setTimeout(() => ($("phrase-forte-ok") as HTMLButtonElement).focus(), 30);
  return new Promise((resolve) => {
    const fermer = (ok: boolean) => {
      modale.classList.remove("open");
      texte.textContent = "";
      $("phrase-forte-ok").removeEventListener("click", oui);
      $("phrase-forte-annuler").removeEventListener("click", non);
      $("phrase-forte-copier").removeEventListener("click", copier);
      window.removeEventListener("keydown", echap, true);
      resolve(ok);
    };
    const oui = () => fermer(true);
    const non = () => fermer(false);
    const copier = () => {
      copierSecretPuisEffacer(phrase);
      notify(t("jsess-cast-copiee"), "info");
    };
    const echap = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopImmediatePropagation();
      fermer(false);
    };
    $("phrase-forte-ok").addEventListener("click", oui);
    $("phrase-forte-annuler").addEventListener("click", non);
    $("phrase-forte-copier").addEventListener("click", copier);
    window.addEventListener("keydown", echap, true);
  });
}

/** La phrase d'une archive : saisie deux fois et de 16 caractères au moins,
 *  ou tirée au hasard par le cœur (« Générer une phrase forte ») et montrée
 *  une fois ; `null` si l'utilisateur renonce. */
export async function phraseArchive(cible: string): Promise<string | null> {
  let erreur: string | undefined;
  for (;;) {
    const premiere = await askPassword(cible, erreur, undefined, { ...optionsPhrase(), generer: t("jsess-cast-generer") });
    if (!premiere) return null;
    erreur = undefined;
    if (premiere.generer) {
      let forte: string;
      try {
        forte = await invoke<string>("journal_phrase_generer");
      } catch (e) {
        erreur = expliquer(e);
        continue;
      }
      if (await montrerPhraseForte(forte)) return forte;
      continue;
    }
    if ([...premiere.password].length < PHRASE_MIN_ARCHIVE) {
      erreur = t("jsess-cast-phrase-courte");
      continue;
    }
    const seconde = await askPassword(t("jsess-phrase-confirmer"), undefined, undefined, optionsPhrase());
    if (!seconde) return null;
    if (seconde.password !== premiere.password) {
      erreur = t("jsess-phrase-differente");
      continue;
    }
    return premiere.password;
  }
}

/** « Exporter en asciicast » : la sortie seule, en clair, après un
 *  avertissement (tout ce que l'écran a montré y est) ; ou, avec les frappes,
 *  une archive chiffrée, après l'avertissement et une phrase d'archive. La
 *  boîte d'enregistrement est ouverte par le cœur, qui ne rend que le chemin
 *  écrit (rien du contenu ne passe par la page). */
export async function exporterAsciicast(id: number, avecFrappes: boolean): Promise<void> {
  let phrase: string | null = null;
  if (avecFrappes) {
    if (!(await askConfirm(t("jsess-cast-frappes-avertir"), { ok: t("jsess-cast-frappes-ok"), danger: false }))) return;
    phrase = await phraseArchive(t("jsess-cast-phrase-cible"));
    if (phrase === null) return;
  } else if (!(await askConfirm(t("jsess-cast-clair-avertir"), { ok: t("jsess-cast-clair-ok"), danger: false }))) {
    return;
  }
  try {
    const chemin = await invoke<string | null>("journal_exporter_asciicast", { idOnglet: id, avecFrappes, phrase });
    if (chemin) notify(tTexte(avecFrappes ? "jsess-cast-exporte-chiffre" : "jsess-cast-exporte", { chemin }), "succes");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}
