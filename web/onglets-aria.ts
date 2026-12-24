// Accessibilité de la barre d'onglets et annonces aux lecteurs d'écran.
//
// Les onglets (terminal, bureau, série) sont créés et activés depuis plusieurs
// modules, qui posent la classe `active`. Plutôt que d'instrumenter chacun, on
// observe la barre : chaque onglet reçoit `role="tab"`, `aria-selected` suit
// la classe, et un seul onglet, l'actif s'il y en a un, est dans l'ordre de
// tabulation (tabindex glissant). Au clavier : flèches, Début et Fin d'un onglet
// à l'autre, Entrée ou Espace pour l'activer, Suppr pour le fermer. La croix
// est nommée pour le lecteur d'écran.

import { t } from "./i18n";

function majOnglet(tab: HTMLElement, atteint: boolean): void {
  const actif = tab.classList.contains("active");
  if (tab.getAttribute("role") !== "tab") tab.setAttribute("role", "tab");
  if (tab.getAttribute("aria-selected") !== String(actif)) tab.setAttribute("aria-selected", String(actif));
  const index = atteint ? "0" : "-1";
  if (tab.getAttribute("tabindex") !== index) tab.setAttribute("tabindex", index);
  const croix = tab.querySelector<HTMLElement>(".close");
  if (croix && croix.getAttribute("role") !== "button") {
    croix.setAttribute("role", "button");
    // `data-i18n-aria` : `appliquerLangue` le retraduit.
    croix.dataset.i18nAria = "fermer-l-onglet-maj";
    croix.setAttribute("aria-label", t("fermer-l-onglet-maj"));
  }
}

/** Nom de la barre mis de côté tant qu'elle n'a aucun onglet : sa clé de
 *  traduction et son texte. */
const nomsMisDeCote = new WeakMap<HTMLElement, { cle?: string; texte: string }>();

/** La barre n'est une liste d'onglets (`tablist`, nommée) que si elle en
 *  contient : vide, elle ne montre que « Aucune session », et un `tablist`
 *  sans `tab` est une erreur pour les lecteurs d'écran. */
function majBarre(barre: HTMLElement, aDesOnglets: boolean): void {
  if (aDesOnglets) {
    barre.setAttribute("aria-orientation", "vertical");
    if (barre.getAttribute("role") !== "tablist") barre.setAttribute("role", "tablist");
    const nom = nomsMisDeCote.get(barre);
    if (nom) {
      nomsMisDeCote.delete(barre);
      if (nom.cle) barre.dataset.i18nAria = nom.cle;
      barre.setAttribute("aria-label", nom.cle ? t(nom.cle) : nom.texte);
    }
    return;
  }
  barre.removeAttribute("role");
  barre.removeAttribute("aria-orientation");
  const texte = barre.getAttribute("aria-label");
  if (texte !== null) {
    nomsMisDeCote.set(barre, { cle: barre.dataset.i18nAria, texte });
    delete barre.dataset.i18nAria;
    barre.removeAttribute("aria-label");
  }
}

/** Remet rôles et états de la barre et de tous ses onglets. */
function majOngletsAria(barre: HTMLElement): void {
  const tabs = barre.querySelectorAll<HTMLElement>(":scope > .tab");
  majBarre(barre, tabs.length > 0);
  // Aucun onglet actif (le dernier vu a été fermé depuis l'écran des hôtes) : Tab
  // en atteint quand même un, celui où l'on était ou le premier.
  const liste = [...tabs];
  const arret = liste.find((x) => x.classList.contains("active")) ?? liste.find((x) => x.tabIndex === 0) ?? liste[0];
  for (const tab of tabs) majOnglet(tab, tab === arret);
  const compte = document.getElementById("sessions-compte");
  if (compte) compte.textContent = tabs.length > 0 ? String(tabs.length) : "";
}

/** Pose les rôles, observe la barre et branche son clavier. */
export function brancherOngletsAria(barre: HTMLElement): void {
  majOngletsAria(barre);
  new MutationObserver(() => majOngletsAria(barre)).observe(barre, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["class"],
  });
  barre.addEventListener("keydown", (e) => {
    const tab = (e.target as HTMLElement).closest<HTMLElement>(".tab");
    if (!tab || tab.parentElement !== barre) return;
    const tous = [...barre.querySelectorAll<HTMLElement>(":scope > .tab")];
    const i = tous.indexOf(tab);
    let cible: HTMLElement | undefined;
    if (e.key === "ArrowDown" || e.key === "ArrowRight") cible = tous[(i + 1) % tous.length];
    else if (e.key === "ArrowUp" || e.key === "ArrowLeft") cible = tous[(i - 1 + tous.length) % tous.length];
    else if (e.key === "Home") cible = tous[0];
    else if (e.key === "End") cible = tous.at(-1);
    else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      tab.click();
      return;
    } else if (e.key === "Delete") {
      e.preventDefault();
      tab.querySelector<HTMLElement>(".close")?.click();
      return;
    }
    if (!cible) return;
    e.preventDefault();
    for (const x of tous) x.setAttribute("tabindex", x === cible ? "0" : "-1");
    cible.focus();
  });
}

/** Annonce `texte` aux lecteurs d'écran (zone `#annonces`, polie), sans rien
 *  montrer : la fin d'une session, la cause d'un échec. Le même texte remis
 *  deux fois de suite est réannoncé. */
export function annoncer(texte: string): void {
  const zone = document.getElementById("annonces");
  if (!zone) return;
  zone.textContent = "";
  // Une microtâche plus tard : vider puis remplir dans le même tour ne
  // produirait aucun changement pour le lecteur d'écran.
  queueMicrotask(() => { zone.textContent = texte; });
}
