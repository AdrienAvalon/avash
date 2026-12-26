// Ce que le terminal écrit quand une session se termine.

import { langue, t, tTexte } from "./i18n";
import { nettoyerPourTerminal } from "./filters";

const ROUGE = "\x1b[31m";
const ATTENUE = "\x1b[90m";
const GRAS = "\x1b[1m";
const FIN = "\x1b[0m";

/** Ce qui a coupé une session établie, tel que `pty-closed` le porte. */
export type Coupure = { genre: "silence" | "reseau" } | { genre: "serveur"; message: string };

/** La date compte autant que l'heure : une coupure se découvre parfois le
 *  lundi. */
export const horodatage = (quand = new Date()): string =>
  new Intl.DateTimeFormat(langue(), { dateStyle: "short", timeStyle: "short" }).format(quand);

/** La coupure en clair, puis quoi vérifier. Un port série ne se ferme jamais
 *  de lui-même : sa fin est toujours une perte. */
export function direCoupure(coupure: Coupure | undefined, serie: boolean): { raison: string; suite: string[] } | null {
  if (serie) return { raison: t("coupure-serie"), suite: [t("coupure-serie-action")] };
  if (!coupure) return null;
  if (coupure.genre === "serveur") {
    return {
      raison: t("coupure-serveur"),
      suite: coupure.message ? [tTexte("coupure-serveur-message", { message: coupure.message })] : [],
    };
  }
  return coupure.genre === "silence"
    ? { raison: t("coupure-silence"), suite: [t("coupure-silence-action")] }
    : { raison: t("coupure-reseau"), suite: [t("coupure-reseau-action")] };
}

/**
 * L'heure et la raison de la fin, les lignes qui l'expliquent, puis les deux gestes
 * possibles. Seul un échec s'écrit en rouge : une fin normale (`exit`) est
 * atténuée comme le reste.
 *
 * La raison et les lignes peuvent porter du texte du serveur (invite
 * `keyboard-interactive` recopiée par le cœur) : leurs séquences ANSI
 * pourraient effacer l'écran ou imiter une invite locale.
 *
 * `local` : un shell du poste se relance, il ne se rejoint pas.
 */
export function texteFinSession(raison: string, suite: readonly string[], echec: boolean, quand = new Date(), local = false): string {
  const couleur = echec ? ROUGE : ATTENUE;
  return (
    `\r\n${ATTENUE}${horodatage(quand)} · ${FIN}${couleur}${nettoyerPourTerminal(raison)}${FIN}\r\n` +
    suite.map((l) => `${ATTENUE}${nettoyerPourTerminal(l)}${FIN}\r\n`).join("") +
    `${GRAS}${t("touche-entree")}${FIN}${ATTENUE} : ${t(local ? "local-relancer" : "se-reconnecter")} · ${FIN}` +
    `${GRAS}Ctrl+W${FIN}${ATTENUE} : ${t("fermer-l-onglet")}${FIN}\r\n`
  );
}
