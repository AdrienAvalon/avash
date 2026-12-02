// Outils du terminal : zoom de police, recherche, menu clic droit.

import { invoke } from "@tauri-apps/api/core";
import { $, FONT_MAX, FONT_MIN, type Session, state } from "./etat";
import { notify, notifyErreur } from "./notifications";
import { t, tTexte } from "./i18n";
import { collerPressePapiers, copierSelection } from "./dialogues";
import { placerMenu } from "./menu-hote";
import { setTailleTexte } from "./prefs";
import { exportable, exporterAsciicast } from "./journal-session";

// ---------- Zoom de police, recherche, menu clic droit ----------

/** Applique une taille de police à tous les terminaux et la borne. */
export function setFontSize(px: number) {
  state.terminalFontSize = Math.max(FONT_MIN, Math.min(FONT_MAX, px));
  // Retenue : Ctrl+ et Ctrl- ne valaient que pour la session (26 novembre
  // 2026, avec la fenêtre des paramètres).
  setTailleTexte(state.terminalFontSize);
  for (const s of state.sessions.values()) {
    s.term.options.fontSize = state.terminalFontSize;
    // `fit()` déclenche `onResize`, qui envoie la taille au shell après une
    // courte accalmie (main.ts) : le `pty_resize` direct qui suivait doublait
    // l'IPC pour chaque session et chaque cran (audit du 12 septembre 2026,
    // C-front-13).
    s.fit.fit();
  }
}

/** Ouvre la barre de recherche du terminal actif. */
export function openTermSearch(id: number) {
  if (state.active !== id) return;
  const bar = $("term-search");
  bar.classList.add("open");
  const input = $("term-search-input") as HTMLInputElement;
  input.value = "";
  input.focus();
}

function closeTermSearch() {
  $("term-search").classList.remove("open");
  const s = state.active !== null ? state.sessions.get(state.active) : undefined;
  s?.search.clearDecorations();
  s?.term.focus();
}

function runTermSearch(next: boolean) {
  if (state.active === null) return;
  const s = state.sessions.get(state.active);
  if (!s) return;
  const q = ($("term-search-input") as HTMLInputElement).value;
  if (!q) return;
  const opts = { decorations: { matchOverviewRuler: "#4ade9f", activeMatchColorOverviewRuler: "#86efc0" } };
  if (next) s.search.findNext(q, opts);
  else s.search.findPrevious(q, opts);
}

$("term-search-input").addEventListener("keydown", (e) => {
  const k = e as KeyboardEvent;
  if (k.key === "Enter") { k.preventDefault(); runTermSearch(!k.shiftKey); }
  else if (k.key === "Escape") { k.preventDefault(); closeTermSearch(); }
});
$("term-search-next").addEventListener("click", () => runTermSearch(true));
$("term-search-prev").addEventListener("click", () => runTermSearch(false));
$("term-search-close").addEventListener("click", closeTermSearch);

// Menu contextuel du terminal : copier / coller / rechercher / tout sélectionner.
const ctxMenu = () => $("term-context");
function hideContext() { ctxMenu().classList.remove("open"); }

$("terminal").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (state.active === null) return;
  const m = ctxMenu();
  const s = state.sessions.get(state.active);
  const hasSel = !!s?.term.getSelection();
  // Griser « copier » sans sélection. aria-disabled double la classe (invisible
  // au lecteur d'écran) pour qu'Orca/NVDA annoncent l'entrée grisée après
  // Maj+F10 (audit du 7 septembre 2026).
  const copie = m.querySelector('[data-act="copy"]') as HTMLElement;
  copie.classList.toggle("disabled", !hasSel);
  copie.setAttribute("aria-disabled", String(!hasSel));
  // Une seule entrée d'enregistrement à la fois : démarrer, ou arrêter.
  const enCours = !!s?.tab.classList.contains("rec");
  (m.querySelector('[data-act="record"]') as HTMLElement).hidden = enCours;
  (m.querySelector('[data-act="record-stop"]') as HTMLElement).hidden = !enCours;
  // L'export relit le journal de session de l'onglet : sans journal, les
  // deux entrées sont grisées (le cœur refuserait).
  const sansJournal = !s || !exportable(s.id);
  for (const act of ["export-cast", "export-cast-frappes"]) {
    const el = m.querySelector(`[data-act="${act}"]`) as HTMLElement;
    el.classList.toggle("disabled", sansJournal);
    el.setAttribute("aria-disabled", String(sansJournal));
  }
  // Poser le menu aux coordonnées brutes du clic le laissait déborder de la
  // fenêtre près du bord bas/droit : le terminal occupant presque tout l'écran,
  // un clic droit dans son quart inférieur rendait « Tout sélectionner »,
  // « Effacer l'écran » et « Enregistrer la session » hors champ, et un menu de
  // 200 px était tronqué à droite (audit du 7 septembre 2026). On réutilise
  // placerMenu, qui mesure le menu et le rabat dans la fenêtre comme les cinq
  // autres menus contextuels. L'appel reste APRÈS les bascules disabled/hidden
  // pour que getBoundingClientRect mesure le bon jeu d'entrées ; placerMenu
  // ajoute déjà la classe `open`.
  placerMenu(m, e as MouseEvent);
});
window.addEventListener("click", hideContext);
window.addEventListener("blur", hideContext);
ctxMenu().addEventListener("click", (e) => {
  const act = (e.target as HTMLElement).closest("[data-act]")?.getAttribute("data-act");
  const s = state.active !== null ? state.sessions.get(state.active) : undefined;
  if (!s) return;
  if (act === "copy") {
    const sel = s.term.getSelection();
    // Copie de la sélection du terminal : un rejet reste muet à dessein, geste
    // répétable et sans conséquence (audit du 7 septembre 2026).
    copierSelection(sel);
  } else if (act === "paste") {
    // Par le plugin : navigator.clipboard.readText est refusé sous WebKitGTK,
    // et « Coller » ne faisait rien sous Linux (26 novembre 2026). Le focus
    // revient au terminal une fois le collage fait.
    void collerPressePapiers(s.term);
  } else if (act === "search") {
    openTermSearch(s.id);
  } else if (act === "selectall") {
    s.term.selectAll();
  } else if (act === "clear") {
    s.term.clear();
  } else if (act === "record") {
    void demarrerEnregistrement(s);
  } else if (act === "record-stop") {
    void arreterEnregistrement(s);
  } else if ((act === "export-cast" || act === "export-cast-frappes") && exportable(s.id)) {
    void exporterAsciicast(s.id, act === "export-cast-frappes");
  }
  hideContext();
  // Le clic sur l'entrée du menu a ôté le focus à la zone de saisie : sans
  // cela, la frappe qui suit une copie ou un effacement n'allait nulle part
  // (26 novembre 2026). La recherche et l'enregistrement ouvrent leur propre
  // fenêtre, qui prend le focus ; le collage le rend lui-même, une fois fait.
  if (act === "copy" || act === "selectall" || act === "clear") s.term.focus();
});

// ---------- Enregistrement de session (asciicast) ----------
//
// Seule la sortie du terminal est enregistrée, jamais les frappes ; le fichier
// se rejoue avec `asciinema play`. Le voyant rouge sur l'onglet dit que ça
// tourne ; fermer l'onglet ferme le fichier.

async function demarrerEnregistrement(s: Session) {
  try {
    // L'écran tel qu'il est : sans lui, un enregistrement lancé en cours de
    // session rejouait à partir d'un écran noir.
    const etatInitial = s.serialiser.serialize();
    const chemin = await invoke<string>("enregistrement_demarrer", { id: s.id, cols: s.term.cols, rows: s.term.rows, etatInitial });
    s.tab.classList.add("rec");
    notify(tTexte("enregistrement-demarre", { chemin }), "succes");
  } catch (e) {
    notifyErreur(tTexte("enregistrement-impossible", { e: String(e) }));
  }
}

async function arreterEnregistrement(s: Session) {
  try {
    const chemin = await invoke<string | null>("enregistrement_arreter", { id: s.id });
    s.tab.classList.remove("rec");
    // Un chemin nul veut dire qu'aucun enregistrement n'était en cours : le
    // dire, sinon le clic reste sans réponse. Trouvé par l'audit du 7 sept. 2026.
    if (chemin) notify(tTexte("enregistrement-termine", { chemin }), "succes");
    else notify(t("enregistrement-rien-a-arreter"), "info");
  } catch (e) {
    // Retirer le voyant aussi en cas d'échec : `arreter` peut rendre une erreur
    // (fichier incomplet) alors que l'enregistreur a déjà été retiré côté back ;
    // sans cela l'onglet gardait un « rec » qui ne correspondait plus à rien.
    s.tab.classList.remove("rec");
    notifyErreur(tTexte("enregistrement-impossible", { e: String(e) }));
  }
}
