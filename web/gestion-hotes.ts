// Supprimer, ranger, annuler : les gestes sur un ou plusieurs hôtes.
//
// Le natif fait passer chaque lot entier ou pas du tout, et garde de quoi le
// défaire trente secondes. Le bandeau « Annuler » dure moins longtemps que lui.

import { invoke } from "@tauri-apps/api/core";
import { $, deplacerOs, state } from "./etat";
import { askConfirm } from "./dialogues";
import { accueilVisible } from "./calque";
import { closeAllContextMenus } from "./menu-hote";
import { loadHosts } from "./main";
import { notify, notifyErreur } from "./notifications";
import { deplacerExceptionJournal } from "./prefs";
import { choisis, cibles, viderSelection } from "./selection";
import { deplacerUsage } from "./usages";
import { deplacerEpingle } from "./epingles";
import { habitants, oublierProtection } from "./protection";
import { type Avis, direAvis } from "./avis";
import { openMoveModal } from "./dossiers";
import { pluriel, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

/** Reflet de `commands::gestion::Operation`. */
export type Operation = { id: number | null; avis: string | null; alertes?: Avis[] };

/** Reflet de `avash::citations::Citations`. */
type Citations = { hotes: string[]; dossiers: string[]; tunnels: string[] };

const DUREE_ANNULER = 15000;
/** Noms cités dans une demande de suppression ; au-delà, leur nombre. */
const NOMS_CITES = 8;

const separer = (cles: readonly string[]) => ({
  alias: cles.filter((c) => c.startsWith("ssh:")).map((c) => c.slice(4)),
  bureaux: cles.filter((c) => c.startsWith("rdp:")).map((c) => c.slice(4)),
});

/** Le nom qu'affiche la barre latérale pour cette clé. */
export function nomDe(cle: string): string {
  const id = cle.slice(4);
  return cle.startsWith("rdp:") ? (state.rdpHosts.find((h) => h.id === id)?.name ?? id) : id;
}

const dossierDe = (cle: string): string => {
  const id = cle.slice(4);
  const h = cle.startsWith("rdp:") ? state.rdpHosts.find((x) => x.id === id) : state.hosts.find((x) => x.alias === id);
  return h?.folder ?? "";
};

/** Les noms d'un lot, abrégés au-delà de [`NOMS_CITES`]. */
function citer(cles: readonly string[]): string {
  const noms = cles.slice(0, NOMS_CITES).map(nomDe).join(", ");
  return cles.length > NOMS_CITES ? tTexte("hotes-et-autres", { noms, n: cles.length - NOMS_CITES }) : noms;
}

/** Ce qui passe par ces hôtes et ne pourra plus se connecter, à la suite de la
 *  question ; rien si rien n'en dépend. `parti` : le dossier supprimé avec eux. */
async function avertirCites(alias: string[], parti?: string): Promise<string> {
  if (alias.length === 0) return "";
  const c = await invoke<Partial<Citations> | null>("hotes_cites", { alias }).catch(() => null);
  const noms = [
    ...(c?.hotes ?? []),
    ...(c?.dossiers ?? []).filter((d) => parti === undefined || (d !== parti && !d.startsWith(`${parti}/`))).map((nom) => tTexte("cites-dossier", { nom })),
    ...(c?.tunnels ?? []).map((nom) => tTexte("cites-tunnel", { nom })),
  ];
  return noms.length === 0 ? "" : `\n\n${tTexte("cites-attention", { noms: noms.join(", ") })}`;
}

let questionEnVue = false;

/** Pose la question de suppression, dépendances comprises. Le temps de les lire,
 *  une touche répétée n'en pose pas une seconde. */
async function confirmerSuppression(question: string, alias: string[], parti?: string): Promise<boolean> {
  if (questionEnVue) return false;
  questionEnVue = true;
  const suite = await avertirCites(alias, parti);
  questionEnVue = false;
  return askConfirm(question + suite, { ok: t("supprimer") });
}

/** Retire le bandeau « Annuler » affiché. */
let retirerAnnuler = () => {};

/** Annonce une opération et propose de la défaire, à la place de la précédente :
 *  seule la dernière s'annule. `definitif` se joue si le
 *  bandeau s'en va sans que rien n'ait été annulé, `defait` si tout l'a été. */
export function annoncer(op: Operation, message: string, definitif: () => void = () => {}, defait: () => void = () => {}): void {
  if (op.avis) notify(messageCoeur(op.avis), "attention");
  direAvis(op.alertes);
  const { id } = op;
  if (id === null) {
    definitif();
    return;
  }
  retirerAnnuler();
  retirerAnnuler = notify(message, "succes", {
    duree: DUREE_ANNULER,
    action: {
      libelle: t("annuler"),
      agir: () => void invoke<string | null>("operation_annuler", { id })
        .then((reste) => {
          // Fichiers rendus, même si un mot de passe ne l'est pas : les réglages suivent.
          defait();
          if (reste) notify(messageCoeur(reste), "attention");
          else notify(t("operation-annulee"), "succes");
        })
        .catch((e) => notifyErreur(tTexte("annulation-impossible", { e: messageCoeur(e) })))
        .finally(() => void loadHosts()),
    },
    sansAction: definitif,
  });
}

/** Supprime des hôtes, après confirmation. */
export async function supprimerHotes(cles: string[]): Promise<void> {
  if (cles.length === 0) return;
  // Les noms se lisent avant : après, les bureaux n'ont plus que leur identifiant.
  const quoi = citer(cles);
  const question = cles.length === 1
    ? tTexte(cles[0].startsWith("rdp:") ? "rdp-supprimer-question" : "hote-supprimer-question", { alias: quoi, nom: quoi })
    : tTexte("hotes-supprimer-question", { n: cles.length, noms: quoi });
  const { alias, bureaux } = separer(cles);
  if (!(await confirmerSuppression(question, alias))) return;
  try {
    const op = await invoke<Operation>("hotes_supprimer", { alias, bureaux });
    viderSelection();
    await loadHosts();
    // Les réglages rangés par alias ne partent que si la suppression tient.
    annoncer(op, tTexte("avis-supprime", { quoi }), () => oublierReglages(alias, bureaux));
  } catch (e) {
    notifyErreur(tTexte("suppression-impossible", { e: messageCoeur(e) }));
  }
}

/** Oublie ce que la page range par hôte (dates, épingles, système, exception du
 *  journal), pour ceux qui n'ont pas été recréés depuis. */
function oublierReglages(alias: string[], bureaux: string[]): void {
  for (const a of alias) {
    if (state.hosts.some((h) => h.alias === a)) continue;
    deplacerExceptionJournal(a, null);
    deplacerOs(a, null);
    deplacerUsage(`ssh:${a}`, null);
    deplacerEpingle(`ssh:${a}`, null);
  }
  for (const b of bureaux) {
    if (state.rdpHosts.some((h) => h.id === b)) continue;
    deplacerUsage(`rdp:${b}`, null);
    deplacerEpingle(`rdp:${b}`, null);
  }
}

/** Range des hôtes dans `dossier` (vide : hors des dossiers). */
export async function rangerHotes(cles: string[], dossier: string): Promise<void> {
  // Redéposer un hôte dans son dossier ne réécrit pas ~/.ssh/config.
  const bougent = cles.filter((c) => dossierDe(c) !== dossier);
  if (bougent.length === 0) return;
  try {
    const op = await invoke<Operation>("hotes_ranger", { ...separer(bougent), dossier });
    viderSelection();
    await loadHosts();
    annoncer(op, tTexte(dossier ? "avis-deplace" : "avis-sorti", { quoi: citer(bougent), dossier }));
  } catch (e) {
    notifyErreur(tTexte("deplacement-impossible", { e: messageCoeur(e) }));
  }
}

/** Supprime un dossier, avec ses hôtes ou en les rendant à la racine. */
export async function supprimerDossier(chemin: string, avecHotes: boolean): Promise<void> {
  const range = (h: { folder?: string | null }) => (h.folder ?? "") === chemin || (h.folder ?? "").startsWith(`${chemin}/`);
  const alias = state.hosts.filter(range).map((h) => h.alias);
  const bureaux = state.rdpHosts.filter(range).map((h) => h.id);
  const dedans = alias.length + bureaux.length;
  const question = avecHotes
    ? tTexte("dossier-et-hotes-question", { chemin, n: dedans })
    : tTexte("dossiers-supprimer-question", { chemin });
  if (!(await confirmerSuppression(question, avecHotes ? alias : [], chemin))) return;
  try {
    const op = await invoke<Operation>("dossier_supprimer", { chemin, avecHotes });
    viderSelection();
    await loadHosts();
    annoncer(op, tTexte("avis-supprime", { quoi: chemin }), () => {
      // Sinon recréé depuis, ou encore habité par un bloc à plusieurs noms.
      if (!state.folders.includes(chemin) && habitants(chemin).length === 0) oublierProtection(chemin);
      if (avecHotes) oublierReglages(alias, bureaux);
    });
  } catch (e) {
    notifyErreur(tTexte("suppression-impossible", { e: messageCoeur(e) }));
  }
}

/** La barre d'actions suit ce qu'on regarde : au-dessus du tableau quand il
 *  est affiché, au-dessus de la liste de la barre latérale sinon. */
export function placerBarre(): void {
  const tableau = $("terminal-empty").classList.contains("avec-hotes") && accueilVisible();
  const avant = $(tableau ? "hotes-defile" : "host-list");
  if (avant.previousElementSibling !== $("selection-barre")) avant.before($("selection-barre"));
}

/** Marque les lignes choisies et montre la barre d'actions. */
export function majSelection(): void {
  for (const el of $("host-list").querySelectorAll<HTMLElement>(".host[data-cle]")) {
    const oui = choisis.has(el.dataset.cle ?? "");
    el.classList.toggle("choisi", oui);
    if (oui) el.setAttribute("aria-pressed", "true");
    else el.removeAttribute("aria-pressed");
  }
  for (const el of $("hotes-corps").querySelectorAll<HTMLElement>("tr[data-cle]")) {
    el.setAttribute("aria-selected", String(choisis.has(el.dataset.cle ?? "")));
  }
  placerBarre();
  const n = choisis.size;
  $("selection-barre").hidden = n === 0;
  $("selection-compte").textContent = n === 0 ? "" : tTexte(pluriel(n) ? "hotes-choisis" : "hote-choisi", { n });
}

$("selection-deplacer").addEventListener("click", () => openMoveModal([...choisis]));
$("selection-supprimer").addEventListener("click", () => void supprimerHotes([...choisis]));
$("selection-vider").addEventListener("click", () => {
  viderSelection();
  majSelection();
});

/** Suppr depuis une ligne : la sélection si la ligne en fait partie. */
export function supprimerDepuis(cle: string): void {
  closeAllContextMenus();
  void supprimerHotes(cibles(cle));
}
