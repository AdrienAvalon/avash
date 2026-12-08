// Ce que le terminal écrit quand une session se termine.

import { t } from "./i18n";
import { nettoyerPourTerminal } from "./filters";

const ROUGE = "\x1b[31m";
const ATTENUE = "\x1b[90m";
const GRAS = "\x1b[1m";
const FIN = "\x1b[0m";

/**
 * La raison de la fin, les lignes qui l'expliquent, puis les deux gestes
 * possibles. Seul un échec s'écrit en rouge : une fin normale (`exit`) est
 * atténuée comme le reste.
 *
 * La raison et les lignes peuvent porter du texte du serveur (invite
 * `keyboard-interactive` recopiée par le cœur) : leurs séquences ANSI
 * pourraient effacer l'écran ou imiter une invite locale.
 */
export function texteFinSession(raison: string, suite: readonly string[], echec: boolean): string {
  const couleur = echec ? ROUGE : ATTENUE;
  return (
    `\r\n${couleur}${nettoyerPourTerminal(raison)}${FIN}\r\n` +
    suite.map((l) => `${ATTENUE}${nettoyerPourTerminal(l)}${FIN}\r\n`).join("") +
    `${GRAS}${t("touche-entree")}${FIN}${ATTENUE} : ${t("se-reconnecter")} · ${FIN}` +
    `${GRAS}Ctrl+W${FIN}${ATTENUE} : ${t("fermer-l-onglet")}${FIN}\r\n`
  );
}
