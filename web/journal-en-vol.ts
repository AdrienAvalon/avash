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

/** Une file d'envois au cœur : chacun part quand le précédent est arrivé, ou
 *  a échoué ; le premier, file vide, part tout de suite. Le cœur traite deux
 *  commandes Tauri envoyées coup sur coup sans ordre garanti ; ce qui doit y
 *  arriver dans l'ordre (une commande, puis son code de retour) passe par
 *  une même file. La promesse rendue est celle de l'envoi, échec compris. */
export function enFile(): (envoi: () => Promise<unknown>) => Promise<unknown> {
  let dernier: Promise<unknown> | null = null;
  return (envoi) => {
    const p = dernier ? dernier.then(envoi) : new Promise<unknown>((r) => r(envoi()));
    // L'échec d'un envoi ne retient pas les suivants.
    const fini = p.catch(() => {});
    dernier = fini;
    void fini.then(() => {
      if (dernier === fini) dernier = null;
    });
    return p;
  };
}

/** Ce que les onglets doivent encore au journal de session, rendu au cœur
 *  avant un document : chaque capteur lit la commande dont il attendait
 *  l'écho, puis on attend que chaque écriture en route soit arrivée. Sans
 *  cela, la dernière commande d'une session encore ouverte (lue jusqu'à
 *  1,5 s après Entrée, puis envoyée par une commande Tauri) arrive après
 *  le vidage de l'onglet et manque au document. */
export async function journalAuRepos(): Promise<void> {
  for (const s of state.sessions.values()) s.capteur?.vider();
  await Promise.allSettled([...enVol]);
}
