// Mise à jour automatique et version affichée.

import { check as checkUpdate } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { invoke } from "@tauri-apps/api/core";
import { $ } from "./etat";
import { askChoix, askConfirm } from "./dialogues";
import { notify, notifyErreur } from "./notifications";
import { pluriel, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { estWindows } from "./vnc-clavier";

/** La mise à jour rendue par `check`, nommée ici plutôt qu'importée : la
 *  garde des permissions (scripts/tests/permissions-utilisees-par-le-front.sh)
 *  lit les imports du greffon comme autant de permissions demandées. Ses
 *  `download` et `install` relèvent d'`updater:default`, déjà accordé. */
type Update = NonNullable<Awaited<ReturnType<typeof checkUpdate>>>;

// ---------- Sessions ouvertes au moment d'installer ----------

/** Ce que la mise à jour doit savoir des onglets, branché par `raccourcis.ts`
 *  (ce module ne dépend pas de la page entière, ses tests non plus). */
export type SessionsOuvertes = {
  /** Sessions SSH, consoles série et bureaux distants non fermés. */
  nombre(): number;
  /** Ferme tous les onglets, comme Ctrl+W sans confirmation. */
  fermerTout(): Promise<void>;
};
let sessions: SessionsOuvertes = { nombre: () => 0, fermerTout: async () => {} };
export function brancherSessionsPourMaj(s: SessionsOuvertes): void {
  sessions = s;
}

/** La mise à jour reportée au prochain lancement : sa version. */
const CLE_AU_LANCEMENT = "avash.maj.au-prochain-lancement";
function lireReport(): string | null {
  try {
    return localStorage.getItem(CLE_AU_LANCEMENT);
  } catch {
    return null;
  }
}
function ecrireReport(version: string | null): void {
  try {
    if (version === null) localStorage.removeItem(CLE_AU_LANCEMENT);
    else localStorage.setItem(CLE_AU_LANCEMENT, version);
  } catch {
    /* stockage refusé : la mise à jour se reproposera au prochain clic */
  }
}

/** Sous Windows, l'installeur ferme Avash : le greffon lance le setup NSIS
 *  puis termine le processus (`std::process::exit`), sans retour à la page.
 *
 *  Installer couperait toutes les sessions, transferts SFTP compris. Si des
 *  sessions sont ouvertes, on demande : installer
 *  maintenant (les onglets sont fermés proprement avant, ce qui arrête aussi
 *  les processus de bureau avant que l'installeur ne remplace leur exécutable),
 *  ou au prochain lancement. Rend vrai pour installer tout de suite. */
async function accordAvantFermeture(version: string): Promise<boolean> {
  const n = sessions.nombre();
  if (n === 0) return true;
  const choix = await askChoix(
    tTexte(pluriel(n) ? "maj-sessions-fermees-pluriel" : "maj-sessions-fermees", { n }) + "\n\n" + t("maj-sessions-question"),
    { danger: true, ok: t("maj-installer-maintenant"), annuler: t("maj-au-prochain-lancement") },
  );
  // Échap (ou une boîte fermée sans réponse) ne reporte rien : seul le bouton
  // « Au prochain lancement » programme l'installation.
  if (choix === null) return false;
  if (choix === "second") {
    ecrireReport(version);
    notify(tTexte("maj-reportee", { version }), "info");
    return false;
  }
  await sessions.fermerTout();
  return true;
}

/** Clôt le journal des sessions (fichiers et index) avant que l'installeur ou
 *  le redémarrage ne quitte Avash : ni l'un ni l'autre ne passe par la sortie
 *  normale, où le cœur le fait de lui-même. Un échec n'empêche pas la mise à
 *  jour : les sessions se reliraient seulement « tronquées ». */
async function cloreLeJournal(): Promise<void> {
  await invoke("journal_arreter").catch(() => {});
}

/** Télécharge puis installe sous Windows, après accord si des sessions sont
 *  ouvertes. Le téléchargement passe d'abord : un réseau coupé ne ferme rien. */
async function installerSousWindows(update: Update): Promise<void> {
  try {
    await update.download();
  } catch (e) {
    notifyErreur(tTexte("maj-installation-impossible", { e: messageCoeur(e) }));
    return;
  }
  // L'installeur ferme toutes les fenêtres d'Avash, pas seulement celle-ci.
  const autre = (await invoke("maj_autre_fenetre").catch(() => false)) === true;
  if (autre && !(await askConfirm(tTexte("maj-autre-fenetre"), { ok: t("maj-installer-maintenant") }))) return;
  if (!(await accordAvantFermeture(update.version))) return;
  ecrireReport(null);
  await cloreLeJournal();
  try {
    await update.install(); // ne revient pas : l'installeur prend la main
  } catch (e) {
    notifyErreur(tTexte("maj-installation-impossible", { e: messageCoeur(e) }));
  }
}

/** Au lancement, la mise à jour reportée s'installe, avant que l'utilisateur
 *  n'ait rouvert ses sessions. Si une session s'est ouverte pendant le
 *  téléchargement, la même question revient. */
export async function installerLaMajReportee(): Promise<void> {
  if (!lireReport()) return;
  const canal = await invoke<string>("canal_de_mise_a_jour").catch(() => "greffon");
  if (canal !== "greffon" || !estWindows()) {
    ecrireReport(null);
    return;
  }
  let update: Update | null;
  try {
    update = await checkUpdate();
  } catch {
    return; // hors ligne : on réessaiera au prochain lancement
  }
  if (!update) {
    ecrireReport(null); // déjà installée, ou retirée
    return;
  }
  // Redemandé : l'installeur ferme Avash, qu'on vient peut-être de lancer
  // pour une opération en cours. « Plus tard » garde le report, Échap y renonce.
  const choix = await askChoix(
    tTexte("maj-reportee-question", { version: update.version }) + "\n\n" + t("maj-reportee-detail"),
    { danger: false, ok: t("maj-installer-maintenant"), annuler: t("maj-plus-tard") },
  );
  if (choix !== "ok") {
    if (choix === null) ecrireReport(null);
    return;
  }
  notify(tTexte("maj-installation-reportee", { version: update.version }), "info");
  await installerSousWindows(update);
}

// ---------- Mise à jour ----------

/** Durée de l'annonce « à jour » sur la pastille, avant le retour de la version. */
export const A_JOUR_MS = 1800;

let updateBusy = false;
/** La version que la pastille affiche hors vérification, et la minuterie qui
 *  la lui rend après « à jour ». Gardée à part : relue dans la pastille, un
 *  second clic dans les 1,8 s prendrait « à jour » pour la version. */
let versionPastille: string | null = null;
let retourPastille: ReturnType<typeof setTimeout> | undefined;
async function checkForUpdates() {
  if (updateBusy) return;
  updateBusy = true;
  const pastille = $("app-version");
  if (retourPastille !== undefined) {
    clearTimeout(retourPastille);
    retourPastille = undefined;
  } else {
    versionPastille = pastille.textContent;
  }
  const prev = versionPastille;
  const bouton = document.getElementById("param-maj") as HTMLButtonElement | null;
  if (bouton) bouton.disabled = true;
  // L'état se dit à deux endroits : la pastille de version, et la ligne des
  // Paramètres d'où la vérification peut aussi partir. `null` rend à la
  // pastille sa version et vide la ligne. Absente (tests qui ne montent que la
  // pastille), la ligne est simplement ignorée.
  const montrer = (texte: string | null) => {
    pastille.textContent = texte ?? prev;
    const etat = document.getElementById("param-maj-etat");
    if (etat) etat.textContent = texte ?? "";
  };
  montrer("…");
  try {
    // Le greffon updater ne peut pas installer sur plusieurs emballages, car
    // latest.json ne sert que l'AppImage, le setup NSIS et l'app macOS. Sur
    // Flatpak (/app en lecture seule), AUR et Flathub, il retombe sur l'AppImage
    // et échoue après ~100 Mo : c'est le gestionnaire de paquets qui met à jour.
    // Un .deb ou un .rpm installé à la main n'a aucun dépôt qui le mette à
    // jour : on renvoie télécharger le nouveau paquet. Sur l'archive portable
    // Windows (avash-ui.exe brut, non estampillé), le greffon installerait le
    // setup NSIS ailleurs en laissant le dossier portable en arrière : on
    // renvoie télécharger la nouvelle archive. La commande dit qui installe ;
    // « greffon » (défaut) garde la mise à jour intégrée, les autres canaux la
    // court-circuitent avec le bon message.
    const canal = await invoke<string>("canal_de_mise_a_jour").catch(() => "greffon");
    if (canal === "gestionnaire") {
      montrer(null);
      notify(t("maj-gere-par-paquet"), "info");
      return;
    }
    if (canal === "archive" || canal === "paquet") {
      // Archive portable, .deb ou .rpm : le manifeste se lit comme ailleurs ;
      // rien n'est téléchargé ni installé : l'URL qu'il donne est celle du
      // setup NSIS ou de l'AppImage, pas de ce qui est installé ici.
      const update = await checkUpdate();
      if (!update) {
        montrer(t("maj-a-jour"));
        retourPastille = setTimeout(() => {
          pastille.textContent = prev;
          retourPastille = undefined;
        }, A_JOUR_MS);
        return;
      }
      montrer(null);
      notify(tTexte(canal === "paquet" ? "maj-paquet-deb-rpm" : "maj-archive-portable", { version: update.version }), "info");
      return;
    }
    const update = await checkUpdate();
    if (!update) {
      montrer(t("maj-a-jour"));
      retourPastille = setTimeout(() => {
          pastille.textContent = prev;
          retourPastille = undefined;
        }, A_JOUR_MS);
      return;
    }
    montrer(null);
    const ok = await askConfirm(
      tTexte("maj-disponible", { version: update.version, actuelle: update.currentVersion }) +
        `\n\n${update.body ?? ""}\n\n` + t("maj-installer-question"),
      { danger: false, ok: t("maj-installer") },
    );
    if (!ok) return;
    if (estWindows()) {
      await installerSousWindows(update);
      return;
    }
    // Un catch par étape : une signature invalide, un réseau coupé ou un
    // AppImage non inscriptible ne doivent pas passer pour « Vérification
    // impossible ». La pastille affiche déjà `prev` (posé plus haut).
    try {
      await update.downloadAndInstall();
    } catch (e) {
      notifyErreur(tTexte("maj-installation-impossible", { e: messageCoeur(e) }));
      return;
    }
    // La mise à jour est sur le disque : si le redémarrage échoue, le
    // dire explicitement (« prendra effet au prochain lancement »), sinon
    // l'utilisateur relance un cycle de vérification pour une mise à jour déjà
    // appliquée.
    if (await askConfirm(t("maj-installee-redemarrer"), { danger: false, ok: t("maj-redemarrer") })) {
      try {
        await cloreLeJournal();
        await relaunch();
      } catch (e) {
        notifyErreur(tTexte("maj-redemarrage-impossible", { e: messageCoeur(e) }));
      }
    }
  } catch (e) {
    // Endpoint injoignable / pas encore configuré / hors ligne : on le dit
    // sans dramatiser. Ne reste ici que l'échec de vérification (checkUpdate).
    montrer(null);
    notifyErreur(tTexte("maj-verification-impossible", { e: messageCoeur(e) }));
  } finally {
    updateBusy = false;
    if (bouton) bouton.disabled = false;
  }
}
$("app-version").addEventListener("click", checkForUpdates);
document.getElementById("param-maj")?.addEventListener("click", () => void checkForUpdates());
void installerLaMajReportee();
