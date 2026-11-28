// Un secret copié dans le presse-papiers du poste : la phrase forte tirée au
// hasard pour une archive asciicast (tâche 8 de la phase 1 du journal).
//
// Revue finale de la phase 1 : la phrase copiée restait dans le presse-papiers
// indéfiniment, à portée de toute application qui le lit, et de l'historique
// du presse-papiers du système. Elle en est retirée après 45 s, et seulement
// si le presse-papiers la tient encore : ce que l'utilisateur a copié depuis
// n'est jamais effacé.
import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
import { avecReessais } from "./collage-rdp";

/** Le temps laissé pour coller la phrase dans un gestionnaire de mots de
 *  passe, avant qu'elle ne quitte le presse-papiers. */
const DELAI_EFFACEMENT_MS = 45_000;

/** Copie `secret`, puis vide le presse-papiers passé `DELAI_EFFACEMENT_MS`
 *  s'il le contient toujours. Un échec (presse-papiers refusé, occupé) reste
 *  muet, comme `copierSelection` : le geste se répète. */
export function copierSecretPuisEffacer(secret: string): void {
  if (!secret) return;
  avecReessais(() => writeText(secret)).catch(() => {});
  setTimeout(() => {
    readText()
      .then((actuel) => (actuel === secret ? avecReessais(() => writeText("")) : undefined))
      .catch(() => {});
  }, DELAI_EFFACEMENT_MS);
}
