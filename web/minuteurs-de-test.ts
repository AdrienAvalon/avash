// Chargé avant chaque fichier de tests. Un minuteur encore en attente à la fin du
// fichier (la frappe d'un champ de recherche, un avis qui s'efface) se
// déclencherait sur une page déjà détruite, et ferait échouer la suite sur une
// machine lente alors que tous les essais ont passé.
import { afterAll } from "vitest";

const vrai = globalThis.setTimeout;
const enAttente = new Set<ReturnType<typeof setTimeout>>();

globalThis.setTimeout = Object.assign(
  (rappel: (...args: unknown[]) => void, delai?: number, ...args: unknown[]) => {
    const minuteur = vrai(() => {
      enAttente.delete(minuteur);
      rappel(...args);
    }, delai);
    enAttente.add(minuteur);
    return minuteur;
  },
  vrai,
) as typeof setTimeout;

afterAll(() => {
  for (const minuteur of enAttente) clearTimeout(minuteur);
});
