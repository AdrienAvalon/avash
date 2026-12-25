// Notifications non bloquantes.

import { $ } from "./etat";
import { t } from "./i18n";

// ---------- Notifications ----------
//
// Remplace `notifyErreur()`, qui sous WebKitGTK/WRY ne bloque pas et n'affiche pas
// nécessairement quoi que ce soit : la même famille de piège que `confirm()`
// et `prompt()`. Un bandeau n'interrompt rien : l'utilisateur lit l'erreur
// sans perdre ce qu'il était en train de faire, et peut la faire disparaître.

/** Nature du message : change la couleur du liseré et l'insistance annoncée. */
type NatureAvis = "info" | "erreur" | "succes" | "attention";

/**
 * Affiche un bandeau temporaire en bas à droite.
 *
 * Les erreurs restent plus longtemps et sont annoncées de façon assertive aux
 * lecteurs d'écran : ce sont elles qu'il ne faut pas manquer. Une mise en
 * garde (`attention`) a la même insistance sans se dire un échec : ce qu'elle
 * signale a réussi.
 */
/** Raccourci : tous les anciens `alert()` signalaient un échec. */
export function notifyErreur(message: string): void {
  notify(message, "erreur");
}

/** Bandeaux visibles à la fois : au-delà, les plus anciens partent (une
 *  rafale d'avertissements ne recouvre pas la fenêtre). */
export const AVIS_MAX = 5;

/** Un geste proposé dans le bandeau (« Annuler »). */
type OptionsAvis = {
  duree?: number;
  action?: { libelle: string; agir: () => void };
  /** Le bandeau est parti (délai, clic, Échap) sans que l'action serve. */
  sansAction?: () => void;
};

/** Comment retirer chaque bandeau affiché, son `sansAction` compris. */
const retraits = new WeakMap<Element, () => void>();

/** Rend de quoi retirer le bandeau avant son heure. */
export function notify(message: string, nature: NatureAvis = "info", options: OptionsAvis = {}): () => void {
  const zone = $("toasts");
  const insistant = nature === "erreur" || nature === "attention";
  zone.setAttribute("aria-live", insistant ? "assertive" : "polite");
  const el = document.createElement("div");
  // Une mise en garde garde le liseré d'une erreur.
  el.className = nature === "attention" ? "toast erreur attention" : `toast ${nature}`;
  el.setAttribute("role", insistant ? "alert" : "status");
  const titre = document.createElement("span");
  titre.className = "titre";
  titre.textContent = nature === "erreur" ? t("notif-echec") : nature === "attention" ? t("notif-attention") : nature === "succes" ? t("notif-fait") : t("notif-information");
  const corps = document.createElement("span");
  corps.textContent = message; // textContent : le message peut venir d'un serveur
  const aide = document.createElement("span");
  aide.className = "fermer";
  aide.textContent = t("notif-cliquer-fermer");
  el.append(titre, corps, aide);
  let agi = false;
  const { action } = options;
  if (action) {
    const bouton = document.createElement("button");
    bouton.type = "button";
    bouton.className = "btn-ghost avis-action";
    bouton.textContent = action.libelle;
    // Entrée et Espace activent le bouton : sans cela, la touche remonterait
    // au bandeau, qui se fermerait.
    bouton.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
    bouton.addEventListener("click", (e) => {
      e.stopPropagation();
      agi = true;
      retirer();
      action.agir();
    });
    corps.after(bouton);
  }

  let parti = false;
  const retirer = () => {
    window.clearTimeout(minuteur);
    visibilite?.disconnect();
    el.remove();
    if (!parti) {
      parti = true;
      if (!agi) options.sansAction?.();
    }
    if (zone.children.length === 0) zone.setAttribute("aria-live", "polite");
  };
  el.addEventListener("click", retirer);
  // Focalisable et fermé au clavier (Échap, Entrée, Suppr). Survolé ou
  // focalisé, il ne part pas : le temps de lire une erreur longue ou de
  // sélectionner un chemin ; la minuterie repart entière ensuite.
  el.tabIndex = 0;
  el.addEventListener("keydown", (e) => {
    if (e.key === "Escape" || e.key === "Enter" || e.key === "Delete") {
      e.preventDefault();
      e.stopPropagation();
      retirer();
    }
  });
  const duree = options.duree ?? (insistant ? 9000 : 4500);
  let minuteur = 0;
  let survole = false;
  let focalise = false;
  let rogne = false;
  const armer = () => {
    window.clearTimeout(minuteur);
    if (!survole && !focalise && !rogne) minuteur = window.setTimeout(retirer, duree);
  };
  // Sous une fenêtre ouverte, les plus anciens sortent par le haut (index.html) :
  // leur délai ne court qu'une fois visibles, sinon ils partiraient sans avoir
  // été lus.
  const visibilite = typeof IntersectionObserver === "undefined" ? null : new IntersectionObserver((vues) => {
    const cache = (vues.at(-1)?.intersectionRatio ?? 1) < 0.5;
    if (cache !== rogne) { rogne = cache; armer(); }
  }, { root: zone, threshold: 0.5 });
  el.addEventListener("mouseenter", () => { survole = true; armer(); });
  el.addEventListener("mouseleave", () => { survole = false; armer(); });
  el.addEventListener("focusin", () => { focalise = true; armer(); });
  el.addEventListener("focusout", () => { focalise = false; armer(); });
  zone.appendChild(el);
  visibilite?.observe(el);
  retraits.set(el, retirer);
  while (zone.children.length > AVIS_MAX) retraits.get(zone.children[0])?.();
  armer();
  return retirer;
}
