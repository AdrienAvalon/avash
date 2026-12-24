// Les réglages SSH d'un dossier : utilisateur, clé et rebond que ses hôtes
// reprennent quand leur fiche n'en donne pas. Le natif les tient dans
// ~/.ssh/config, où `ssh` les lit aussi.

import { invoke } from "@tauri-apps/api/core";
import { $ } from "./etat";
import { type Operation, annoncer } from "./gestion-hotes";
import { loadHosts } from "./main";
import { notifyErreur } from "./notifications";
import { pluriel, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";

type Valeurs = { user: string | null; identity_file: string | null; proxy_jump: string | null };
/** Reflet de `avash::reglages_dossier::Etat`. */
type Etat = Valeurs & { herite: Valeurs; hotes: number; rebonds: string[] };

const champ = (id: string) => $(id) as HTMLInputElement;

/** Montre en filigrane ce qu'un champ vide reprendra, sinon son exemple. */
function filigrane(prefixe: string, v: Valeurs): void {
  const poser = (id: string, valeur: string | null, exemple: string) => {
    champ(id).placeholder = valeur ? tTexte("herite-du-dossier", { valeur }) : exemple;
  };
  poser(`${prefixe}-user`, v.user, "");
  poser(`${prefixe}-key`, v.identity_file, "~/.ssh/id_ed25519");
  poser(`${prefixe}-jump`, v.proxy_jump, t("bastion-deploy-10-0-0-1-2222"));
}

const RIEN: Valeurs = { user: null, identity_file: null, proxy_jump: null };

/** La dernière fiche demandée : une réponse tardive n'écrit pas dans la suivante. */
let demande = 0;

/** La fiche d'un hôte dit ce que son dossier lui donne. */
export async function montrerHeritage(dossier: string, alias: string): Promise<void> {
  const mienne = ++demande;
  filigrane("e", RIEN);
  if (!dossier) return;
  try {
    const e = await invoke<Etat>("dossier_reglages", { chemin: dossier });
    if (mienne !== demande) return;
    // Le rebond du dossier n'en suit pas les réglages, seulement ceux des parents.
    if (e.rebonds.includes(alias)) return filigrane("e", e.herite);
    filigrane("e", {
      user: e.user ?? e.herite.user,
      identity_file: e.identity_file ?? e.herite.identity_file,
      proxy_jump: e.proxy_jump ?? e.herite.proxy_jump,
    });
  } catch { /* la fiche reste utilisable sans ce rappel */ }
}

export async function ouvrirReglagesDossier(chemin: string): Promise<void> {
  try {
    const e = await invoke<Etat>("dossier_reglages", { chemin });
    $("fr-modal-title").textContent = tTexte("dossier-reglages-titre", { dossier: chemin });
    $("folder-settings-form").dataset.path = chemin;
    champ("fr-user").value = e.user ?? "";
    champ("fr-key").value = e.identity_file ?? "";
    champ("fr-jump").value = e.proxy_jump ?? "";
    filigrane("fr", e.herite);
    const portee = tTexte(pluriel(e.hotes) ? "dossier-reglages-portee-pluriel" : "dossier-reglages-portee", { n: e.hotes });
    $("fr-portee").textContent = e.rebonds.length
      ? `${portee} ${tTexte("dossier-reglages-rebonds", { noms: e.rebonds.join(", ") })}`
      : portee;
    $("fr-error").hidden = true;
    $("folder-settings-modal").classList.add("open");
    setTimeout(() => champ("fr-user").focus(), 30);
  } catch (e) {
    notifyErreur(tTexte("dossier-reglages-illisibles", { e: messageCoeur(e) }));
  }
}

export function fermerReglagesDossier(): void {
  $("folder-settings-modal").classList.remove("open");
}

$("fr-cancel").addEventListener("click", fermerReglagesDossier);
$("folder-settings-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const chemin = $("folder-settings-form").dataset.path ?? "";
  const envoyer = $("fr-submit") as HTMLButtonElement;
  envoyer.disabled = true;
  try {
    const op = await invoke<Operation>("dossier_regler", {
      chemin, user: champ("fr-user").value, keyPath: champ("fr-key").value, proxyJump: champ("fr-jump").value,
    });
    fermerReglagesDossier();
    await loadHosts();
    // Rien n'a changé : rien à annoncer.
    if (op.id !== null) annoncer(op, tTexte("avis-dossier-regle", { dossier: chemin }));
  } catch (e) {
    $("fr-error").textContent = messageCoeur(e);
    $("fr-error").hidden = false;
  } finally {
    envoyer.disabled = false;
  }
});
