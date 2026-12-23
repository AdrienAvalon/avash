// La barre du bas : ce qu'on peut faire ici, et la touche qui le fait. Dans une
// session, F1 à F12 restent au serveur (htop, mc) : seuls les raccourcis
// Ctrl+Maj d'Avash y figurent. Un bureau distant n'a ni panneau de fichiers ni
// recherche dans le texte.

import { accueilVisible } from "./calque";
import { $, state } from "./etat";
import { t } from "./i18n";

export type Touche = { touche: string; libelle: string; agir: () => void };
type Jeu = "hotes" | "session" | "bureau" | "vide";

let jeux: Record<Exclude<Jeu, "vide">, Touche[]> | null = null;
let affiche = "";

export function brancherTouches(j: Record<Exclude<Jeu, "vide">, Touche[]>): void {
  jeux = j;
  majTouches();
}

const tableauVisible = (): boolean => {
  const accueil = $("terminal-empty");
  return accueil.classList.contains("avec-hotes") && accueilVisible();
};

export function majTouches(): void {
  document.body.classList.toggle("sur-hotes", tableauVisible());
  const jeu: Jeu = tableauVisible() ? "hotes" : state.active === null ? "vide" : state.sessions.has(state.active) ? "session" : "bureau";
  // Redessiner à chaque changement d'état d'une session ferait perdre le focus.
  const cle = `${jeu}:${t("touche-ouvrir")}`;
  if (!jeux || cle === affiche) return;
  affiche = cle;
  $("touches").replaceChildren(...(jeu === "vide" ? [] : jeux[jeu]).map(({ touche, libelle, agir }) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "touche";
    const k = document.createElement("kbd");
    k.textContent = touche.includes("-") ? t(touche) : touche;
    const nom = document.createElement("span");
    nom.textContent = t(libelle);
    b.append(k, nom);
    // Le focus reste où il est : la touche agit sur la ligne courante.
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", agir);
    return b;
  }));
}
