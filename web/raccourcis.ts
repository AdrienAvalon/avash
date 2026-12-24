// Raccourcis d'onglets et d'accueil.

import { $, state } from "./etat";
import { closeRdp, focusRdp, rdpSessions } from "./rdp";
import { closeSession, focusSession } from "./main";
import { keysOpen } from "./cles";
import { manualOpen, manualSyncSaveRow } from "./connexion-directe";
import { basculerPartage } from "./vue-partagee";
import { askConfirm } from "./dialogues";
import { accueilVisible, montrerAccueil } from "./calque";
import { majTouches } from "./touches";
import { estTab, libelleSur, rangOnglet } from "./filters";
import { pluriel, t, tTexte } from "./i18n";
import { confirmerFermetureOnglet } from "./prefs";
import { installerGardesRechargement } from "./rechargement";
import { brancherSessionsPourMaj } from "./maj";
import { figerLaMemoire } from "./onglets-restauration";
import { brancherFermeture } from "./titre";
import { installerRaccourciRepere } from "./journal-doc";

// ---------- Raccourcis d'onglets ----------

/** Liste ordonnee des identifiants de session, pour naviguer par position. */
/** Tous les onglets (SSH + RDP) dans l'ordre du DOM. */
export function orderedTabs(): { kind: "ssh" | "rdp"; id: number }[] {
  const byEl = new Map<HTMLElement, { kind: "ssh" | "rdp"; id: number }>();
  for (const [id, sess] of state.sessions) byEl.set(sess.tab, { kind: "ssh", id });
  for (const [id, sess] of rdpSessions) byEl.set(sess.tab, { kind: "rdp", id });
  const out: { kind: "ssh" | "rdp"; id: number }[] = [];
  for (const el of $("tabs").querySelectorAll<HTMLElement>(".tab")) {
    const t = byEl.get(el);
    if (t) out.push(t);
  }
  return out;
}
export function focusTab(t: { kind: "ssh" | "rdp"; id: number }) {
  if (t.kind === "ssh") focusSession(t.id);
  else focusRdp(t.id);
}

/** Ce qu'on a sous les yeux, à remettre après avoir ouvert un onglet derrière. */
export function devant(): { remettre: () => void } {
  const accueil = accueilVisible();
  const actif = state.active === null ? undefined : orderedTabs().find((o) => o.id === state.active);
  // Où l'on écrit : une fiche, une recherche, le chemin du panneau SFTP.
  const focus = document.activeElement;
  const ici = focus instanceof HTMLElement && focus !== document.body && !focus.closest("#terminal") ? focus : null;
  const champ = ici instanceof HTMLInputElement || ici instanceof HTMLTextAreaElement ? ici : null;
  const texte = champ?.value;
  const recherche = $("term-search").classList.contains("open");
  return {
    remettre: () => {
      if (actif && orderedTabs().some((o) => o.id === actif.id)) focusTab(actif);
      if (accueil) montrerAccueil(true);
      else $("term-search").classList.toggle("open", recherche);
      majTouches();
      if (!ici?.isConnected) return;
      if (champ && texte !== undefined && champ.value !== texte) champ.value = texte;
      ici.focus();
    },
  };
}

/** Ferme un onglet (croix, Ctrl+W). Un onglet vivant, session SSH ou série
 *  ouverte ou bureau connecté, demande d'abord confirmation ; fermé ou en
 *  connexion, il se ferme sans question.
 *
 *  La fermeture est irréversible pour ce qui tourne dedans, et Ctrl+W se tape
 *  par réflexe readline. « Ne plus demander » se règle à la palette
 *  (`prefs.ts`). */
export async function fermerOnglet(o: { kind: "ssh" | "rdp"; id: number }): Promise<void> {
  const ssh = o.kind === "ssh" ? state.sessions.get(o.id) : undefined;
  const rdp = o.kind === "rdp" ? rdpSessions.get(o.id) : undefined;
  const vivant = ssh ? ssh.etat === "live" && !ssh.closed : rdp?.etat === "live";
  if (vivant && confirmerFermetureOnglet()) {
    const nom = ssh?.alias ?? rdp?.tab.querySelector(".label")?.textContent ?? "";
    const ok = await askConfirm(tTexte("onglet-fermer-question", { nom: libelleSur(nom) }), { ok: t("fermer-l-onglet-maj") });
    if (!ok) return;
  }
  if (o.kind === "ssh") closeSession(o.id);
  else closeRdp(o.id);
}
function closeActiveTab() {
  if (state.active === null) return;
  void fermerOnglet({ kind: rdpSessions.has(state.active) ? "rdp" : "ssh", id: state.active });
}

// Ce que la mise à jour Windows doit savoir avant que l'installeur ne ferme
// Avash : combien de sessions seraient
// coupées, et de quoi les fermer proprement.
const sessionsVivantes = () =>
  [...state.sessions.values()].filter((s) => !s.closed).length +
  [...rdpSessions.values()].filter((r) => r.etat !== "closed").length;

// Fermer un onglet vivant demande ; les fermer tous d'un coup aussi. Une seule
// question à la fois : un second clic sur la croix ne la repose pas.
let demandeEnCours = false;
brancherFermeture(async () => {
  const n = sessionsVivantes();
  if (n === 0 || !confirmerFermetureOnglet()) return true;
  if (demandeEnCours) return false;
  demandeEnCours = true;
  try {
    return await askConfirm(tTexte(pluriel(n) ? "fenetre-fermer-pluriel" : "fenetre-fermer", { n }), { ok: t("quitter-avash") });
  } finally {
    demandeEnCours = false;
  }
});

brancherSessionsPourMaj({
  nombre: sessionsVivantes,
  fermerTout: async () => {
    figerLaMemoire();
    for (const o of orderedTabs()) {
      if (o.kind === "ssh") closeSession(o.id);
      else closeRdp(o.id);
    }
    // `pty_close` et `rdp_close` partent sans être attendus : on leur laisse
    // le temps d'arrêter les processus de bureau, dont l'installeur remplace
    // l'exécutable, et d'envoyer le `disconnect` SSH.
    await new Promise((r) => setTimeout(r, 800));
  },
});

// F5, Ctrl+R et le menu « Recharger » ne rechargent pas l'interface : voir
// rechargement.ts.
installerGardesRechargement(window);

// Ctrl+Maj+E : l'onglet suivant côte à côte, ou la vue partagée refermée (le
// raccourci de Terminator). En phase de capture et arrêté là : quand un
// terminal a le focus, xterm voit la touche avant les écouteurs de la fenêtre
// et la remonte ensuite : le partage s'ouvrirait puis se refermerait dans la
// même frappe. Ici, une seule fois, avant tout le monde.
window.addEventListener("keydown", (e) => {
  if (!(e.ctrlKey || e.metaKey) || !e.shiftKey || e.altKey) return;
  if (e.code !== "KeyE" && e.key.toLowerCase() !== "e") return;
  if (document.querySelector(".modal-backdrop.open, .palette-backdrop.open")) return;
  e.preventDefault();
  e.stopPropagation();
  // Sur l'écran des hôtes, une session qu'on ne voit pas ne surgit pas.
  if (accueilVisible()) return;
  basculerPartage();
}, true);

// Ctrl+Maj+M : un repère dans le journal de la session, le titre de l'étape
// qui commence dans les documents. En capture pour la même raison que
// Ctrl+Maj+E : xterm enverrait sinon Ctrl+M, un retour chariot, au shell.
installerRaccourciRepere(window);

window.addEventListener("keydown", (e) => {
  // Les modificateurs d'abord : le balayage du document qui suit coûterait à
  // chaque frappe (plusieurs dizaines de ms avec 10 000 entrées SFTP).
  const mod = e.ctrlKey || e.metaKey;
  if (!mod) return;
  // Ne pas capturer pendant qu'un formulaire OU la palette est ouvert :
  // l'utilisateur y tape, Ctrl+W fermerait un onglet sous ses doigts.
  if (document.querySelector(".modal-backdrop.open, .palette-backdrop.open")) return;

  // Sur l'écran des hôtes, Ctrl+W ne ferme pas une session qu'on ne voit pas.
  if (e.key.toLowerCase() === "w" && accueilVisible()) {
    e.preventDefault();
    return;
  }
  if (e.key.toLowerCase() === "w" && state.active !== null) {
    e.preventDefault();
    closeActiveTab();
    return;
  }
  const tabs = orderedTabs();
  if (estTab(e)) {
    if (tabs.length < 2) return;
    e.preventDefault();
    const i = tabs.findIndex((t) => t.id === state.active);
    const step = e.shiftKey ? -1 : 1;
    focusTab(tabs[(Math.max(0, i) + step + tabs.length) % tabs.length]);
    return;
  }
  // Ctrl+1..9 : acces direct a un onglet (SSH ou RDP) par sa position.
  const idx = rangOnglet(e);
  if (idx !== null && idx < tabs.length) {
    e.preventDefault();
    focusTab(tabs[idx]);
  }
});

// L'ecran d'accueil s'adapte : sans hote declare, le conseil « double-clic
// sur un hote » est inapplicable.
$("empty-connect").addEventListener("click", manualOpen);
$("empty-keys").addEventListener("click", keysOpen);
// Tunnels et import passent par leurs boutons de la barre latérale : une seule
// porte d'entrée par écran, quel que soit l'endroit d'où l'on vient.
$("empty-tunnels").addEventListener("click", () => $("tunnels-btn").click());
$("empty-import").addEventListener("click", () => $("import-btn").click());
manualSyncSaveRow();
