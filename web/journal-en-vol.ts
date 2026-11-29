// Les écritures du journal de session encore en route vers le cœur
// (`journal_session_cmd`, `journal_session_exit`), et ce qu'on attend d'elles
// avant un document tiré du journal.
import { state } from "./etat";

const enVol = new Set<Promise<unknown>>();

/** Suit une écriture du journal de session jusqu'à son arrivée au cœur ;
 *  son échec est ignoré ici (le journal le dit par le voyant de l'onglet). */
export function suivre(p: Promise<unknown>): void {
  enVol.add(p);
  void p.catch(() => {}).finally(() => enVol.delete(p));
}

/** Ce que les onglets doivent encore au journal de session, rendu au cœur
 *  avant un document : chaque capteur lit la commande dont il attendait
 *  l'écho, puis on attend que chaque écriture en route soit arrivée. Sans
 *  cela, la dernière commande d'une session encore ouverte (lue jusqu'à
 *  1,5 s après Entrée, puis envoyée par une commande Tauri) arrivait après
 *  le vidage de l'onglet, et manquait au document (bout en bout Windows,
 *  PR #136). */
export async function journalAuRepos(): Promise<void> {
  for (const s of state.sessions.values()) s.capteur?.vider();
  await Promise.allSettled([...enVol]);
}
