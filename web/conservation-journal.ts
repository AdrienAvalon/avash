// Durée de conservation du journal des commandes : changer la durée et purger.
//
// La purge efface des fichiers sans retour possible. Elle ne part donc que
// d'une durée relue telle que l'utilisateur la voit : au démarrage, une
// préférence illisible, ou absente avec tout le reste (stockage de la page
// perdu), ne purge rien. Un journal allumé sans durée choisie suit celle
// qu'affichent les réglages. Et raccourcir la durée se confirme d'abord, en
// disant ce qui va partir.

import { invoke } from "@tauri-apps/api/core";
import { askConfirm } from "./dialogues";
import { t, tTexte } from "./i18n";
import { dureeJournal, dureeJournalAFixer, dureeJournalChoisie, setDureeJournal } from "./prefs";

const LIBELLES: Record<number, string> = {
  30: "journal-duree-30j",
  90: "journal-duree-90j",
  180: "journal-duree-180j",
  365: "journal-duree-1an",
  730: "journal-duree-2ans",
  1095: "jsess-duree-3ans",
  3650: "jsess-duree-10ans",
};

/** « 90 jours », « 1 an », ou « 45 jours » pour une durée hors liste. */
export function libelleDuree(jours: number): string {
  const cle = LIBELLES[jours];
  return cle ? t(cle) : tTexte("journal-duree-jours", { n: jours });
}

function purger(jours: number): void {
  invoke("journal_purger", { jours }).catch(() => {});
}

/** Au démarrage : purge selon la durée choisie, et seulement si elle se relit. */
export function purgerJournalAuDemarrage(): void {
  if (dureeJournalAFixer()) setDureeJournal(dureeJournal());
  const jours = dureeJournalChoisie();
  if (jours !== null) purger(jours);
}

/** L'utilisateur choisit une durée dans `liste`. Plus courte que l'actuelle,
 *  elle se confirme avant d'être retenue et de purger ; refusée, la liste
 *  revient à l'actuelle. Plus longue, rien n'est effacé. */
export async function changerDureeJournal(liste: HTMLSelectElement): Promise<void> {
  const jours = Number(liste.value);
  if (!Number.isInteger(jours) || jours < 1) return;
  const avant = dureeJournalChoisie() ?? dureeJournal();
  if (jours >= avant) {
    setDureeJournal(jours);
    return;
  }
  const ok = await askConfirm(
    tTexte("journal-duree-raccourcir-question", { apres: libelleDuree(jours) }) +
      "\n\n" +
      tTexte("journal-duree-raccourcir-detail", { apres: libelleDuree(jours), avant: libelleDuree(avant) }),
    { ok: t("journal-duree-raccourcir-ok") },
  );
  if (!ok) {
    if (![...liste.options].some((o) => o.value === String(avant))) liste.add(new Option(libelleDuree(avant), String(avant)));
    liste.value = String(avant);
    return;
  }
  setDureeJournal(jours);
  purger(jours);
}
