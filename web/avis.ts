// Ce que le natif dit d'une écriture réussie : une valeur saisie sans effet, un
// nom encore cité, un fichier voisin qui n'a pas suivi. Il rend les faits, la page
// compose la phrase dans sa langue.

import { notify } from "./notifications";
import { t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

/** Reflet de `avash::avis::Avis`. */
export type Avis =
  | { genre: "sans-effet"; champ: string; voulu: string; effectif: string }
  | { genre: "heritage-change"; champ: string; avant: string; apres: string }
  | { genre: "cle-suivante"; cle: string }
  | { genre: "encore-cite"; nom: string; lignes: string[] }
  | { genre: "reste-declare"; nom: string }
  | { genre: "tunnels-non-suivis" | "dossier-non-enregistre" | "secret-non-deplace"; detail: string };

/** Lignes citées dans un avis ; au-delà, elles se devinent. */
const LIGNES_CITEES = 4;

function texteAvis(a: Avis): string {
  switch (a.genre) {
    case "sans-effet":
      return tTexte(a.effectif ? "alerte-sans-effet" : "alerte-sans-effet-ecarte", a);
    case "heritage-change":
      return tTexte("alerte-heritage-change", { champ: a.champ, avant: a.avant || t("alerte-rien"), apres: a.apres || t("alerte-rien") });
    case "encore-cite":
      return tTexte("alerte-encore-cite", {
        nom: a.nom,
        lignes: a.lignes.slice(0, LIGNES_CITEES).join(" ; ") + (a.lignes.length > LIGNES_CITEES ? " …" : ""),
      });
    case "tunnels-non-suivis":
    case "dossier-non-enregistre":
    case "secret-non-deplace":
      return tTexte(`alerte-${a.genre}`, { detail: messageCoeur(a.detail) });
    default:
      return tTexte(`alerte-${a.genre}`, a);
  }
}

/** Montre chaque avis. `alias` : l'hôte concerné, quand l'opération en a plusieurs. */
export function direAvis(avis: readonly Avis[] | undefined, alias?: string): void {
  for (const a of avis ?? []) notify(alias === undefined ? texteAvis(a) : `${alias} : ${texteAvis(a)}`, "attention");
}
