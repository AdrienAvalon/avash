// « Générer un document » : la fenêtre qui tire du journal des sessions une
// procédure, un compte rendu ou un audit, l'écran de relecture avant le compte
// rendu, et le repère posé à la main (Ctrl+Maj+M).
//
// La page ne voit jamais le contenu brut d'une session. Elle reçoit des
// résumés (hôte, heure, état), puis, pour le compte rendu seulement, un aperçu
// que le cœur a déjà masqué ; elle renvoie les indices des éléments à retirer
// avec l'empreinte de l'aperçu relu, et le cœur refuse si les sessions ont
// changé depuis. Les chemins viennent des boîtes natives, et
// le cœur revalide le bandeau du document : la page ne fait que proposer.

import { invoke } from "@tauri-apps/api/core";
import { accueilVisible } from "./calque";
import { askText } from "./dialogues";
import { $, state } from "./etat";
import { horodatage } from "./fin-session";
import { journalAuRepos } from "./journal-en-vol";
import { PAGE } from "./page";
import { langue, t, tTexte } from "./i18n";
import { exportable, expliquer, phraseArchive } from "./journal-session";
import { notify, notifyErreur } from "./notifications";

type Profil = "procedure" | "compte-rendu" | "audit";

type SessionDoc = {
  id: string;
  ouverture_ms: number;
  fin_ms: number | null;
  protocole: string;
  hote: string;
  utilisateur: string;
  alias: string;
  /** `en_cours` : ouverte dans un onglet de ce lancement (sans fin écrite,
   *  elle se relirait tronquée). */
  etat: "intacte" | "en_cours" | "tronquee" | "alteree";
  motif: string | null;
};

type SessionsDoc = { sessions: SessionDoc[]; auteur: string };

type ElementApercu = {
  index: number;
  genre: "etape" | "repere" | "probleme";
  machine: string;
  heure: string;
  commande: string | null;
  cwd: string | null;
  code: number | null;
  sortie: string[];
  omises: number | null;
  repere: string | null;
};

type Apercu = { elements: ElementApercu[]; empreinte: string };

/** Les options d'un document, telles que le cœur les lit (`OptionsDoc`). */
export type OptionsDoc = {
  profil: Profil;
  langue: "fr" | "en";
  reutilisable: boolean;
  /** Le bandeau du document, facultatif : vide, aucun ; sinon un texte
   *  libre que le cœur borne et place en tête du document. */
  bandeau: string;
  titre: string;
  auteur: string;
  /** Absents pour l'audit : le cœur prend les valeurs du profil. */
  nettoyer?: boolean;
  sorties_completes?: boolean;
  couleurs?: boolean;
  mots_de_passe: boolean;
};

const modale = () => $("jdoc-modal");
const caseA = (id: string) => $(id) as HTMLInputElement;
const champ = (id: string) => $(id) as HTMLInputElement;
const choix = (id: string) => $(id) as HTMLSelectElement;

/** L'ordre de génération : le compte rendu, qui demande une relecture, vient
 *  après la procédure ; l'audit, dont la phrase est demandée d'abord, en
 *  dernier. */
const PROFILS: Profil[] = ["procedure", "compte-rendu", "audit"];

let sessions: SessionDoc[] = [];
let enCours = false;

// ---------- Période et liste des sessions ----------

/** `AAAA-MM-JJ` d'une date, à l'heure locale. */
function jourLocal(d: Date): string {
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const jj = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${mm}-${jj}`;
}

/** Les bornes de la période choisie, en millisecondes : du début du premier
 *  jour à la fin du dernier, à l'heure locale. `null` si un champ est vide. */
export function bornes(de: string, a: string): { deMs: number; aMs: number } | null {
  if (!de || !a) return null;
  const debut = new Date(`${de}T00:00:00`).getTime();
  const fin = new Date(`${a}T23:59:59.999`).getTime();
  if (!Number.isFinite(debut) || !Number.isFinite(fin)) return null;
  return { deMs: debut, aMs: fin };
}

function etat(texte: string, occupe = false): void {
  const el = $("jdoc-etat");
  el.textContent = texte;
  el.setAttribute("aria-busy", occupe ? "true" : "false");
}

/** Le nom lisible d'une session : son alias, puis `utilisateur@hôte`. */
function nomSession(s: SessionDoc): string {
  const cible = s.utilisateur ? `${s.utilisateur}@${s.hote}` : s.hote;
  return s.alias && s.alias !== s.hote ? `${s.alias} (${cible})` : cible;
}

const heureLisible = (ms: number): string => horodatage(new Date(ms));

function afficherSessions(): void {
  const zone = $("jdoc-sessions");
  zone.replaceChildren();
  if (sessions.length === 0) {
    const p = document.createElement("p");
    p.className = "field-hint";
    p.textContent = t("jdoc-sessions-vide");
    zone.append(p);
    return;
  }
  const ul = document.createElement("ul");
  for (const s of sessions) {
    const li = document.createElement("li");
    const label = document.createElement("label");
    label.className = "check";
    const c = document.createElement("input");
    c.type = "checkbox";
    c.checked = true;
    c.value = s.id;
    const nom = document.createElement("span");
    nom.className = "jdoc-session-nom";
    nom.textContent = nomSession(s);
    const quand = document.createElement("span");
    quand.className = "jdoc-session-heure";
    quand.textContent = heureLisible(s.ouverture_ms);
    const integrite = document.createElement("span");
    integrite.className = `jdoc-session-etat ${s.etat}`;
    integrite.textContent = t(s.etat === "en_cours" ? "jdoc-etat-en-cours" : `jdoc-etat-${s.etat}`);
    if (s.etat === "tronquee") integrite.title = t("jsess-tronquee");
    else if (s.etat === "en_cours") integrite.title = t("jdoc-etat-en-cours-detail");
    else if (s.etat === "alteree") integrite.title = t(`jsess-motif-${s.motif ?? "illisible"}`);
    label.append(c, nom, quand, integrite);
    li.append(label);
    ul.append(li);
  }
  zone.append(ul);
}

/** Le numéro de la dernière lecture demandée : deux changements de période
 *  rapprochés ne laissent pas la réponse la plus lente écraser la plus
 *  récente. */
// Le numéro de la dernière lecture demandée, propre à cette page ; le cœur
// garde le plus grand vu pour l'identifiant de page (un numéro tiré de
// l'horloge deviendrait périmé si l'horloge reculait).
let lecture = 0;

/** Relit les sessions de la période choisie. */
export async function chargerSessions(): Promise<void> {
  const b = bornes(champ("jdoc-de").value, champ("jdoc-a").value);
  const tour = ++lecture;
  sessions = [];
  if (!b) {
    afficherSessions();
    return;
  }
  const zone = $("jdoc-sessions");
  zone.textContent = t("jdoc-sessions-chargement");
  try {
    // Le numéro de la demande : le cœur arrête la lecture qu'elle remplace.
    const r = await invoke<SessionsDoc>("journal_doc_sessions", { ...b, page: PAGE, demande: tour });
    if (tour !== lecture) return;
    sessions = r.sessions;
    if (!champ("jdoc-auteur").value) champ("jdoc-auteur").value = r.auteur;
    afficherSessions();
  } catch (e) {
    if (tour === lecture) zone.textContent = expliquer(e);
  }
}

function idsCoches(): string[] {
  return [...$("jdoc-sessions").querySelectorAll<HTMLInputElement>("input[type=checkbox]:checked")].map((c) => c.value);
}

// ---------- Options ----------

/** Montre ce qui dépend des choix : options de chaque document. */
function majOptions(): void {
  const procedure = caseA("jdoc-procedure").checked;
  caseA("jdoc-reutilisable").disabled = !procedure;
  for (const id of ["jdoc-procedure-nettoyer", "jdoc-procedure-completes", "jdoc-procedure-couleurs", "jdoc-procedure-mdp"]) caseA(id).disabled = !procedure;
  for (const id of ["jdoc-compte-rendu-nettoyer", "jdoc-compte-rendu-completes", "jdoc-compte-rendu-couleurs"]) caseA(id).disabled = !caseA("jdoc-compte-rendu").checked;
  // L'aperçu passe par la page, qui ne voit jamais un secret en clair : une
  // procédure aux mots de passe ne se relit pas (le cœur le refuse aussi).
  const mdp = caseA("jdoc-procedure-mdp").checked;
  const relire = caseA("jdoc-relire-procedure");
  relire.disabled = !procedure || mdp;
  if (mdp) relire.checked = false;
  relire.title = mdp ? t("jdoc-relire-mdp") : "";
}

/** Les options du document `profil`, d'après la fenêtre. */
export function optionsPour(profil: Profil): OptionsDoc {
  return {
    profil,
    langue: choix("jdoc-langue").value === "en" ? "en" : "fr",
    reutilisable: profil === "procedure" && caseA("jdoc-reutilisable").checked,
    // Champ vide : pas de bandeau.
    bandeau: champ("jdoc-bandeau").value,
    titre: champ("jdoc-titre-doc").value,
    auteur: champ("jdoc-auteur").value,
    // Nettoyage et sorties entières, document par document ; l'audit garde
    // tout, le cœur l'ignore.
    ...(profil === "audit"
      ? {}
      : {
          nettoyer: caseA(`jdoc-${profil}-nettoyer`).checked,
          sorties_completes: caseA(`jdoc-${profil}-completes`).checked,
          // Les couleurs en HTML : la procédure par défaut.
          couleurs: caseA(`jdoc-${profil}-couleurs`).checked,
        }),
    // La procédure seulement ; le cœur le refuse ailleurs, et le confirme
    // par une boîte native avant d'écrire.
    mots_de_passe: profil === "procedure" && caseA("jdoc-procedure-mdp").checked,
  };
}

// ---------- Relecture du compte rendu ----------

let relectureResolve: ((v: number[] | null) => void) | null = null;

function majCompte(total: number): void {
  const n = $("jdoc-relecture-liste").querySelectorAll("input:checked").length;
  $("jdoc-relecture-compte").textContent = tTexte(n > 1 ? "jdoc-relecture-compte-pluriel" : "jdoc-relecture-compte", { n, total });
}

function bloc(lignes: string[], classe: string): HTMLElement {
  const pre = document.createElement("pre");
  pre.className = classe;
  pre.textContent = lignes.join("\n");
  return pre;
}

/** Un élément de la relecture. Tout passe par `textContent` : une sortie
 *  qui affiche du HTML reste du texte. */
function elementRelu(e: ElementApercu): HTMLElement {
  const li = document.createElement("li");
  li.className = `jdoc-element ${e.genre}`;
  const tete = document.createElement("label");
  tete.className = "check";
  const retirer = document.createElement("input");
  retirer.type = "checkbox";
  retirer.value = String(e.index);
  retirer.setAttribute("aria-label", t("jdoc-relecture-retirer"));
  const quoi = document.createElement("span");
  quoi.className = "jdoc-element-tete";
  const morceaux = [t(`jdoc-genre-${e.genre}`), e.machine, e.heure];
  if (e.code !== null && e.code !== 0) morceaux.push(tTexte("jdoc-code", { code: e.code }));
  quoi.textContent = morceaux.join(" · ");
  const libelle = document.createElement("span");
  libelle.className = "jdoc-element-retirer";
  libelle.textContent = t("jdoc-relecture-retirer");
  tete.append(retirer, quoi, libelle);
  li.append(tete);
  if (e.repere !== null) {
    const r = document.createElement("p");
    r.className = "jdoc-element-repere";
    r.textContent = e.repere;
    li.append(r);
  }
  if (e.cwd !== null) {
    // Le répertoire vient du serveur (OSC 7) et sort dans le document : il
    // se relit comme le reste.
    const c = document.createElement("p");
    c.className = "jdoc-element-cwd";
    c.textContent = tTexte("jdoc-cwd", { cwd: e.cwd });
    li.append(c);
  }
  if (e.commande !== null) li.append(bloc([e.commande], "jdoc-element-commande"));
  if (e.sortie.length > 0) li.append(bloc(e.sortie, "jdoc-element-sortie"));
  if (e.omises !== null) {
    const o = document.createElement("p");
    o.className = "field-hint";
    o.textContent = tTexte(new Intl.PluralRules(langue()).select(e.omises) === "one" ? "jdoc-omises-un" : "jdoc-omises", { n: e.omises });
    li.append(o);
  }
  retirer.addEventListener("change", () => li.classList.toggle("retire", retirer.checked));
  return li;
}

function fermerRelecture(v: number[] | null): void {
  $("jdoc-relecture-modal").classList.remove("open");
  // L'aperçu, bien que masqué, quitte le DOM avec la relecture.
  $("jdoc-relecture-liste").replaceChildren();
  const r = relectureResolve;
  relectureResolve = null;
  r?.(v);
}

/** Montre l'aperçu masqué et rend les indices des éléments retirés, ou
 *  `null` si l'utilisateur renonce. */
export function relire(a: Apercu, profil: "compte-rendu" | "procedure" = "compte-rendu"): Promise<number[] | null> {
  // Le même écran pour le compte rendu et, sur demande, la procédure : seuls
  // ses titres changent.
  const suffixe = profil === "procedure" ? "-procedure" : "";
  for (const id of ["jdoc-relecture-titre", "jdoc-relecture-vide", "jdoc-relecture-ok"]) $(id).textContent = t(`${id}${suffixe}`);
  const liste = $("jdoc-relecture-liste");
  liste.replaceChildren(...a.elements.map(elementRelu));
  $("jdoc-relecture-vide").hidden = a.elements.length > 0;
  majCompte(a.elements.length);
  liste.onchange = () => majCompte(a.elements.length);
  $("jdoc-relecture-modal").classList.add("open");
  setTimeout(() => ($("jdoc-relecture-ok") as HTMLButtonElement).focus(), 30);
  relectureResolve?.(null);
  return new Promise((resolve) => {
    relectureResolve = resolve;
  });
}

function retenus(): number[] {
  return [...$("jdoc-relecture-liste").querySelectorAll<HTMLInputElement>("input:checked")].map((c) => Number(c.value));
}

// ---------- Génération ----------

/** Génère les documents cochés, l'un après l'autre. Un document écrit est
 *  décoché : si la suite échoue (les sessions ont changé depuis la
 *  relecture, par exemple), un nouveau clic ne refait que les documents
 *  restants, et l'état le dit. */
export async function generer(): Promise<void> {
  if (enCours) return;
  const ids = idsCoches();
  if (ids.length === 0) {
    etat(t("jdoc-selection-vide"));
    return;
  }
  const profils = PROFILS.filter((p) => caseA(`jdoc-${p}`).checked);
  if (profils.length === 0) {
    etat(t("jdoc-aucun-document"));
    return;
  }
  enCours = true;
  const bouton = $("jdoc-generer") as HTMLButtonElement;
  bouton.disabled = true;
  const ecrits: Profil[] = [];
  try {
    for (const profil of profils) {
      const options = optionsPour(profil);
      let exclusions: number[] = [];
      let empreinte: string | null = null;
      // La phrase de l'audit n'est demandée qu'au moment de l'écrire (il
      // vient en dernier) et n'est gardée que le temps de l'appel.
      let phrase: string | null = null;
      // Le compte rendu se relit toujours ; la procédure, sur demande :
      // même écran, même empreinte, que le cœur vérifie.
      const relireProcedure = caseA("jdoc-relire-procedure").checked && !caseA("jdoc-procedure-mdp").checked;
      if (profil === "compte-rendu" || (profil === "procedure" && relireProcedure)) {
        await journalAuRepos();
        etat(t("jdoc-relecture-preparation"), true);
        const a = await invoke<Apercu>("journal_doc_apercu", { ids, options });
        etat("");
        const retires = await relire(a, profil);
        if (retires === null) {
          notify(t(profil === "compte-rendu" ? "jdoc-compte-rendu-abandonnee" : "jdoc-procedure-abandonnee"), "info");
          continue;
        }
        exclusions = retires;
        empreinte = a.empreinte;
      } else if (profil === "audit") {
        etat("");
        phrase = await phraseArchive(t("jdoc-audit-phrase-cible"));
        if (phrase === null) {
          notify(t("jdoc-audit-abandonne"), "info");
          continue;
        }
      }
      // Ce que les onglets doivent encore au journal arrive au cœur avant
      // qu'il vide leur file et relise les sessions, sans quoi la dernière
      // commande d'une session ouverte manquerait.
      await journalAuRepos();
      etat(t("jdoc-generation"), true);
      const appel = invoke<string | null>("journal_doc_generer", { ids, options, exclusions, empreinte, phrase });
      phrase = null;
      const chemin = await appel;
      if (chemin) {
        ecrits.push(profil);
        caseA(`jdoc-${profil}`).checked = false;
        notify(tTexte("jdoc-ecrit", { document: t(`jdoc-nom-${profil}`), chemin }), "succes");
      }
    }
    etat("");
  } catch (e) {
    let message = expliquer(e);
    const restants = PROFILS.filter((p) => caseA(`jdoc-${p}`).checked);
    if (ecrits.length > 0 && restants.length > 0) {
      const noms = (l: Profil[]) => l.map((p) => t(`jdoc-nom-${p}`)).join(", ");
      message = `${message} ${tTexte("jdoc-reprise", { ecrits: noms(ecrits), restants: noms(restants) })}`;
    }
    etat(message);
    notifyErreur(message);
  } finally {
    enCours = false;
    bouton.disabled = false;
    majOptions();
  }
}

// ---------- Fenêtre ----------

/** Ouvre la fenêtre sur la période du jour, toutes ses sessions cochées. */
export async function ouvrirGenerationDoc(): Promise<void> {
  const aujourdhui = jourLocal(new Date());
  champ("jdoc-de").value = aujourdhui;
  champ("jdoc-a").value = aujourdhui;
  choix("jdoc-langue").value = langue();
  // Une génération réussie décoche ses documents : la fenêtre rouverte en
  // repropose au moins la procédure.
  if (!PROFILS.some((p) => caseA(`jdoc-${p}`).checked)) caseA("jdoc-procedure").checked = true;
  etat("");
  modale().classList.add("open");
  majOptions();
  await chargerSessions();
  champ("jdoc-de").focus();
}

function fermer(): void {
  if (enCours) return;
  modale().classList.remove("open");
  $("jdoc-sessions").replaceChildren();
  sessions = [];
}

/** Les boîtes qui s'ouvrent par-dessus la fenêtre : Échap est à elles. */
const AU_DESSUS = "#jdoc-relecture-modal.open, #pass-modal.open, #phrase-forte-modal.open, #confirm-modal.open, #ask-modal.open";

/** Pose les écouteurs de la fenêtre et de la relecture. */
export function brancherGenerationDoc(): void {
  $("jdoc-fermer").addEventListener("click", fermer);
  $("jdoc-generer").addEventListener("click", () => void generer());
  champ("jdoc-de").addEventListener("change", () => void chargerSessions());
  champ("jdoc-a").addEventListener("change", () => void chargerSessions());
  for (const id of ["jdoc-procedure", "jdoc-compte-rendu", "jdoc-audit", "jdoc-procedure-mdp"]) $(id).addEventListener("change", majOptions);
  $("jdoc-relecture-ok").addEventListener("click", () => fermerRelecture(retenus()));
  $("jdoc-relecture-annuler").addEventListener("click", () => fermerRelecture(null));
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape") return;
      if ($("jdoc-relecture-modal").classList.contains("open")) {
        e.stopImmediatePropagation();
        fermerRelecture(null);
        return;
      }
      if (modale().classList.contains("open") && !document.querySelector(AU_DESSUS)) fermer();
    },
    true,
  );
}

// ---------- Repère (Ctrl+Maj+M) ----------

/** Demande le titre d'un repère et le pose dans le journal de l'onglet `id`. */
export async function poserRepere(id: number): Promise<void> {
  if (!exportable(id)) {
    notify(t("jsess-err-non-enregistre"), "info");
    return;
  }
  const titre = await askText(t("jdoc-repere-titre"), t("jdoc-repere-label"), "");
  if (!titre) return;
  try {
    await invoke("journal_repere", { idOnglet: id, titre });
    notify(tTexte("jdoc-repere-pose", { titre }), "succes");
  } catch (e) {
    notifyErreur(expliquer(e));
  }
}

/** Ctrl+Maj+M sur un terminal SSH ou série : un repère. En phase de capture
 *  et arrêté là, comme Ctrl+Maj+E : sans quoi xterm verrait la touche d'abord
 *  et enverrait Ctrl+M, un retour chariot, au shell distant. */
export function installerRaccourciRepere(cible: Window): void {
  cible.addEventListener(
    "keydown",
    (e) => {
      if (!(e.ctrlKey || e.metaKey) || !e.shiftKey || e.altKey) return;
      // La lettre M, où qu'elle soit (AZERTY : touche `Semicolon`) ; la
      // position de QWERTY seulement pour une disposition sans lettres
      // latines (cyrillique), sinon le « ? » d'AZERTY poserait un repère.
      const lettre = e.key.toLowerCase();
      const autreAlphabet = /^\p{L}$/u.test(lettre) && !/^[a-z]$/.test(lettre);
      if (lettre !== "m" && !(e.code === "KeyM" && autreAlphabet)) return;
      if (document.querySelector(".modal-backdrop.open, .palette-backdrop.open")) return;
      const id = state.active;
      if (id === null || !state.sessions.has(id)) return;
      e.preventDefault();
      e.stopPropagation();
      // Pas de repère pour une session que l'écran des hôtes cache.
      if (accueilVisible()) return;
      void poserRepere(id);
    },
    true,
  );
}
