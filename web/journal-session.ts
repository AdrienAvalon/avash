// Journal des sessions (conception du 28 novembre 2026, 6.3, 6.6 et 6.9) :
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
import { langue, t } from "./i18n";
import { notify, notifyErreur } from "./notifications";
import { copierSecretPuisEffacer } from "./secret-presse-papiers";

type EtatOnglet = "actif" | "alerte" | "ephemere" | "inactif";
type Annonce = { id: number; etat: EtatOnglet; detail: string | null };

type Reglages = {
  retention_jours: number;
  espace_octets: number;
  provenance: "trousseau" | "phrase" | "ephemere";
  sessions: number;
  phrase: "creer" | "ouvrir" | "fusionner" | null;
  seconde_instance: boolean;
  /** L'alerte que les onglets reçoivent à l'ouverture (index indisponible,
   *  par exemple), `null` si l'enregistrement va bien. */
  alerte: string | null;
  /** Les timbres Secret et Très Secret sont proposés (conception, 6.14). */
  classification_activee: boolean;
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
 *  texte et traduits ; une erreur inconnue reste telle quelle, avec sa cause
 *  (relecture de la tâche 6 : un refus s'affichait en français dans
 *  l'interface anglaise). */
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
  // « Générer une doc » et les repères (phase 2, tâche 8).
  ["aucune session sélectionnée", "jdoc-err-selection-vide"],
  ["aucune session à mettre dans le document", "jdoc-err-selection-vide"],
  ["les timbres de classification sont désactivés", "jdoc-err-classification"],
  ["la doc client se relit avant", "jdoc-err-relecture-exigee"],
  ["les mots de passe en clair ne vont que dans la procédure", "jdoc-err-mdp-procedure"],
  ["une procédure aux mots de passe en clair ne se relit pas", "jdoc-err-apercu-mdp"],
  ["les sessions ont changé depuis la relecture", "jdoc-err-relecture-perimee"],
  ["la période se termine avant de commencer", "jdoc-err-periode"],
  ["l'audit n'a pas d'aperçu", "jdoc-err-apercu-audit"],
  ["phrase d'archive exigée", "jdoc-err-phrase-audit"],
  ["l'audit ne s'écrit que dans une archive", "jdoc-err-audit-archive"],
  ["la procédure et la doc client s'écrivent dans un dossier", "jdoc-err-doc-dossier"],
  ["trop de documents du même nom", "jdoc-err-noms-epuises"],
  ["sélection trop lourde pour un seul document", "jdoc-err-selection-lourde"],
  ["« Spécial France » accompagne une classification", "jdoc-err-special-france"],
  ["» dépasse", "jdoc-err-champ-long"],
  ["contient un caractère de contrôle", "jdoc-err-champ-controle"],
  ["le titre du repère est vide", "jdoc-err-repere-vide"],
  ["file du journal pleine (écriture en panne) : repère non noté", "jdoc-err-repere-file-pleine"],
  ["l'audit garde tout : aucune étape ne s'en retire", "jdoc-err-audit-exclusion"],
  ["session inconnue du journal", "jdoc-err-session-inconnue"],
  ["est obligatoire pour un document classifié", "jdoc-err-champ-obligatoire"],
  ["est obligatoire en Très Secret", "jdoc-err-champ-obligatoire"],
  ["numéro d'exemplaire incohérent", "jdoc-err-exemplaire"],
  ["un document classifié ne porte pas de mention de protection", "jdoc-err-classif-protection"],
  ["le texte de protection est vide", "jdoc-err-protection-vide"],
  ["le texte de protection dépasse", "jdoc-err-protection-longue"],
  ["existe déjà : rien n'est écrasé", "jsess-err-fichier-existant"],
];

/** Le message à montrer pour un refus d'une commande du journal. */
export function expliquer(e: unknown): string {
  const brut = String(e);
  const connu = ERREURS_CONNUES.find(([motif]) => brut.includes(motif));
  return connu ? t(connu[1]) : brut;
}

// ---------- Voyant de l'onglet ----------

const etats = new Map<number, Annonce>();
const voyants = new Map<number, HTMLElement>();
/** Les onglets fermés : un `journal-etat` tardif (l'arrêt du journal, la
 *  clôture) ne les fait pas revenir dans `etats` (relecture de la tâche 6).
 *  Les identifiants ne servent qu'une fois ; l'ensemble reste petit. */
const fermes = new Set<number>();

function appliquer(el: HTMLElement, a: Annonce | undefined): void {
  const etat = a?.etat ?? "inactif";
  el.className = `jsess-voyant ${etat}`;
  el.hidden = etat === "inactif";
  const base = etat === "inactif" ? "" : t(`jsess-voyant-${etat}`);
  const titre = a?.detail && etat !== "actif" ? `${base}\n${a.detail}` : base;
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
 *  la fois : une notification par onglet n'apprendrait rien (revue ciblée de
 *  la vague finale). Le voyant passe en alerte, l'info-bulle le dit. */
const CAUSES_SANS_NOTIFICATION = new Set(["journal arrêté (mise à jour ou fermeture"]);

/** Les causes déjà notifiées, par onglet : une notification par cause et par
 *  onglet, pas à chaque annonce (un disque plein se réannonce à chaque
 *  reprise suivie d'un nouveau refus). */
const notifiees = new Map<number, Set<string>>();

/** Conception, 6.9 : quand un onglet passe en alerte, une notification dit
 *  pourquoi, le voyant seul passant inaperçu (revue finale de la phase 1 :
 *  le plan l'avait omise). Attend que l'onglet ait posé son voyant, pour le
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
  const cause = connue ? t(connue[1]) : (a.detail ?? "");
  notify(t("jsess-alerte-notif", { onglet, cause }).trim(), "erreur");
}

/** Retient l'état annoncé et l'applique au voyant de l'onglet, s'il existe. */
export function recevoirEtat(a: Annonce): void {
  if (fermes.has(a.id)) return;
  etats.set(a.id, a);
  const el = voyants.get(a.id);
  if (el) appliquer(el, a);
  notifierAlerte(a.id);
}

/** Pose le voyant dans l'onglet `id`, avec l'état déjà reçu s'il y en a un. */
export function poserVoyant(id: number, tab: HTMLElement): void {
  const el = document.createElement("span");
  el.setAttribute("role", "img");
  tab.querySelector(".close")?.before(el);
  voyants.set(id, el);
  appliquer(el, etats.get(id));
  notifierAlerte(id);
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
    if (fait) notify(t("jsess-fusion-faite", { n: ajoutees }), "succes");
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

/** Dit ce que la bascule a vraiment donné, relu au cœur plutôt que supposé
 *  (relecture de la tâche 6) : une autre instance qui tient le journal, ou un
 *  index indisponible, ne sont pas un « enregistré durablement ». */
async function annoncerBascule(): Promise<void> {
  let r: Reglages | null = null;
  try {
    r = (await invoke<Reglages | null>("journal_reglages")) ?? null;
  } catch {
    /* relu impossible : on dit ce que la commande a dit, sans plus */
  }
  if (r?.seconde_instance) notify(t("jsess-phrase-posee-seconde"), "info");
  else if (r?.alerte) notify(t("jsess-phrase-posee-alerte", { detail: r.alerte }), "info");
  else notify(t("jsess-phrase-posee"), "succes");
}

/** Retenu le temps de la webview (`sessionStorage`) : un rechargement de la
 *  page (F5, retour d'une mise en veille) ne repose pas la question à qui
 *  l'a déjà déclinée. Le lancement suivant, si. */
const CLE_PROPOSEE = "avash.journal-sessions.phrase-proposee";

/** Vrai si la phrase a déjà été proposée depuis le lancement ; sinon le
 *  retient et rend faux. Sans stockage, on propose (au pire une fois de trop). */
function dejaProposee(): boolean {
  try {
    if (sessionStorage.getItem(CLE_PROPOSEE)) return true;
    sessionStorage.setItem(CLE_PROPOSEE, "1");
  } catch {
    /* stockage indisponible : on propose */
  }
  return false;
}

/** Au lancement : si le cœur attend une phrase de passe (trousseau absent, ou
 *  `keys.avk` à fusionner), la proposer, une fois par lancement. Jamais
 *  imposée : l'annuler laisse les sessions éphémères, et les Paramètres la
 *  reproposent. */
export async function proposerPhraseJournal(): Promise<void> {
  let r: Reglages | null;
  try {
    r = await invoke<Reglages | null>("journal_reglages");
  } catch {
    return;
  }
  if (r?.phrase && !dejaProposee()) await demanderPhrase(r.phrase);
}

// ---------- Section des Paramètres ----------

/** Une taille en octets, en unités binaires, dans la langue de l'interface. */
export function tailleLisible(octets: number): string {
  const unites = ["jsess-o", "jsess-kio", "jsess-mio", "jsess-gio"];
  let v = octets;
  let i = 0;
  while (v >= 1024 && i < unites.length - 1) {
    v /= 1024;
    i++;
  }
  const nombre = new Intl.NumberFormat(langue(), { maximumFractionDigits: i === 0 ? 0 : 1 }).format(v);
  return `${nombre} ${t(unites[i])}`;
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
    for (const id of [...boutons, "param-jsess-retention", "param-jsess-classif"]) ($(id) as HTMLButtonElement).disabled = true;
    $("param-jsess-phrase").hidden = true;
    return;
  }
  const duree = String(r.retention_jours);
  if (![...liste.options].some((o) => o.value === duree)) liste.add(new Option(duree, duree));
  liste.value = duree;
  liste.disabled = false;
  $("param-jsess-espace").textContent = `${tailleLisible(r.espace_octets)} · ${t(r.sessions === 1 ? "jsess-sessions-1" : "jsess-sessions-n", { n: r.sessions })}`;
  traduit($("param-jsess-provenance"), r.seconde_instance ? "jsess-seconde-instance" : `jsess-prov-${r.provenance}`);
  $("param-jsess-provenance").classList.toggle("alerte", r.provenance === "ephemere" || r.seconde_instance);
  // Sous clé éphémère, ni export ni renouvellement : la clé meurt avec ce
  // lancement, et le cœur refuserait. Une autre instance tient les clés.
  const durable = r.provenance !== "ephemere" && !r.seconde_instance;
  for (const id of boutons) ($(id) as HTMLButtonElement).disabled = !durable;
  const phrase = $("param-jsess-phrase") as HTMLButtonElement;
  phrase.hidden = r.phrase === null;
  if (r.phrase) traduit(phrase, `jsess-phrase-${r.phrase}`);
  const classif = $("param-jsess-classif") as HTMLInputElement;
  classif.checked = r.classification_activee;
  classif.disabled = false;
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
    if (chemin) notify(t("jsess-exporte", { chemin }), "succes");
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
    notify(n > 0 ? t("jsess-importe", { n }) : t("jsess-importe-rien"), "succes");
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
      : t("jsess-verif-bilan", { intactes: compte("intacte"), tronquees: compte("tronquee"), alterees: compte("alteree") });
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
    if (s.raison) li.title = s.raison;
    ul.append(li);
  }
  if (defauts.length > LIGNES_MAX) {
    const li = document.createElement("li");
    li.textContent = t("jsess-verif-reste", { n: defauts.length - LIGNES_MAX });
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

/** L'interrupteur « Timbres de classification » (conception, 6.14) : allumé
 *  seulement après le rappel, confirmé (réservé aux personnes autorisées, sur
 *  un système homologué ; Avash et ce poste ne le sont pas). L'éteindre ne
 *  demande rien. La case revient à l'état que le cœur a écrit. */
export async function basculerClassification(activer: boolean): Promise<void> {
  const classif = $("param-jsess-classif") as HTMLInputElement;
  if (activer && !(await askConfirm(t("jsess-classif-rappel"), { ok: t("jsess-classif-ok"), danger: true }))) {
    classif.checked = false;
    return;
  }
  try {
    const ecrit = await invoke<boolean>("journal_classification", { activer });
    classif.checked = ecrit;
    if (dernier) dernier.classification_activee = ecrit;
    notify(t(ecrit ? "jsess-classif-activee" : "jsess-classif-desactivee"), "info");
  } catch (e) {
    classif.checked = dernier?.classification_activee ?? false;
    notifyErreur(expliquer(e));
  }
}

/** Pose les écouteurs de la section. */
export function brancherJournalSession(): void {
  const liste = $("param-jsess-retention") as HTMLSelectElement;
  liste.addEventListener("change", () => {
    void invoke<number>("journal_retention", { jours: Number(liste.value) })
      .then((retenue) => {
        if (dernier) dernier.retention_jours = retenue;
        afficher();
      })
      .catch((e: unknown) => notifyErreur(expliquer(e)));
  });
  $("param-jsess-exporter").addEventListener("click", () => void exporter());
  $("param-jsess-importer").addEventListener("click", () => void importer());
  $("param-jsess-renouveler").addEventListener("click", () => void renouveler());
  $("param-jsess-verifier").addEventListener("click", () => void verifier());
  const classif = $("param-jsess-classif") as HTMLInputElement;
  classif.addEventListener("change", () => void basculerClassification(classif.checked));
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
 *  PBKDF2, bien moins qu'Argon2id pour les clés du journal (relecture de la
 *  tâche 8). */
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
    if (chemin) notify(t(avecFrappes ? "jsess-cast-exporte-chiffre" : "jsess-cast-exporte", { chemin }), "succes");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}
