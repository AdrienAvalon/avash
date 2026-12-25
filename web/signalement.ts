// « Signaler un problème » : un rapport que l'utilisateur relit, corrige, copie
// et colle lui-même. Rien ne part d'Avash : ni télémétrie, ni envoi, et l'adresse
// ouverte ne porte aucun mot du rapport.

import { invoke } from "@tauri-apps/api/core";
import { writeText as ecrirePressePapiers } from "@tauri-apps/plugin-clipboard-manager";
import { $ } from "./etat";
import { t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { notify, notifyErreur } from "./notifications";

const PAGE = "https://github.com/AdrienAvalon/avash/issues/new?template=signalement.yml";

const modale = () => $("signaler-modal");
const zone = (id: string) => $(id) as HTMLTextAreaElement;
const boutons = () => ["signaler-copier", "signaler-page"].map((id) => $(id) as HTMLButtonElement);
/** L'ouverture en cours : une réponse tardive n'écrase pas la suivante. */
let ouverture = 0;

/** Les détails tels que préparés : tant que le champ les montre, ils se
 *  préparent de nouveau à chaque ouverture, pour dater du défaut. */
let prepares = "";
/** Le rapport a été copié : la prochaine ouverture en commence un autre. */
let copieFaite = false;

/** Ouvre la fenêtre. Ce que l'utilisateur a corrigé et pas encore copié reste :
 *  un nom retiré à la main ne revient pas à la réouverture. */
export async function ouvrirSignalement(): Promise<void> {
  const moi = ++ouverture;
  const technique = zone("signaler-technique");
  if (copieFaite) {
    for (const id of ["signaler-fait", "signaler-vu"]) zone(id).value = "";
    technique.value = prepares;
    copieFaite = false;
  }
  modale().classList.add("open");
  zone("signaler-fait").focus();
  if (technique.value !== prepares) return;
  prepares = technique.value = t("signaler-preparation");
  technique.disabled = true;
  for (const b of boutons()) b.disabled = true;
  // Une phrase fixe à l'échec : le message d'une erreur est un texte libre.
  const details = await invoke<string>("signalement_apercu").catch(() => t("signaler-sans-details"));
  if (moi !== ouverture) return;
  technique.value = details;
  // Relu du champ, qui réécrit les fins de ligne à sa façon.
  prepares = technique.value;
  technique.disabled = false;
  for (const b of boutons()) b.disabled = false;
}

function fermer(): void {
  ouverture++;
  modale().classList.remove("open");
}

/** Le texte copié : ce que montrent les trois champs, rien d'autre. */
export function composerRapport(): string {
  const partie = (cle: "signaler-fait" | "signaler-vu") => {
    const texte = zone(cle).value.trim();
    return texte ? `**${t(cle)}**\n${texte}\n\n` : "";
  };
  const technique = zone("signaler-technique");
  // Un détail qui porte lui-même des accents graves ne referme pas le bloc.
  const details = technique.value.trim();
  const cloture = "`".repeat(Math.max(3, ...[...details.matchAll(/`+/g)].map((m) => m[0].length + 1)));
  return `${partie("signaler-fait")}${partie("signaler-vu")}${details ? `${cloture}text\n${details}\n${cloture}\n` : ""}`;
}

async function copier(): Promise<boolean> {
  const rapport = composerRapport();
  if (!rapport) {
    notify(t("signaler-vide"), "attention");
    return false;
  }
  try {
    await ecrirePressePapiers(rapport);
    copieFaite = true;
    return true;
  } catch (e) {
    notifyErreur(tTexte("signaler-copie-impossible", { e: messageCoeur(e) }));
    return false;
  }
}

$("param-signaler").addEventListener("click", () => {
  $("parametres-modal").classList.remove("open");
  void ouvrirSignalement();
});
$("signaler-fermer").addEventListener("click", fermer);
$("signaler-copier").addEventListener("click", async () => {
  if (await copier()) notify(t("signaler-copie"), "succes");
});
$("signaler-page").addEventListener("click", async () => {
  if (!(await copier())) return;
  try {
    await invoke("open_external", { url: PAGE });
    notify(t("signaler-copie-page"), "succes");
  } catch (e) {
    notifyErreur(messageCoeur(e));
  }
});
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && modale().classList.contains("open")) fermer();
});
