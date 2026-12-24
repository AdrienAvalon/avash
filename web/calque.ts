import { getCurrentWindow } from "@tauri-apps/api/window";
import { $ } from "./etat";

/** Une boîte de dialogue ou la palette couvre-t-elle l'application ? Le clavier
 *  lui appartient alors : une session qui aboutit derrière elle ne prend pas le
 *  focus, sinon la fin d'un mot de passe tapé partirait sur ce serveur. */
export function calqueOuvert(): boolean {
  return document.querySelector(".modal-backdrop.open, .palette-backdrop.open") !== null;
}

/** Joue `suite` quand plus rien ne couvre l'application, une fois. */
export function apresCalque(suite: () => void): void {
  const observateur = new MutationObserver(() => {
    if (calqueOuvert()) return;
    observateur.disconnect();
    // Après la boîte, qui rend d'abord le focus à son déclencheur.
    setTimeout(suite, 0);
  });
  for (const fond of document.querySelectorAll(".modal-backdrop, .palette-backdrop")) {
    observateur.observe(fond, { attributes: true, attributeFilter: ["class"] });
  }
}

/** L'accueil, écran des hôtes compris, couvre-t-il les sessions ? */
export function accueilVisible(): boolean {
  return $("terminal-empty").style.display !== "none";
}

/** Montre ou cache l'accueil, et lui seul décide du clavier de ce qu'il couvre :
 *  `inert` ôte aux sessions cachées le focus, Tab et la souris. Sans cela, un nom
 *  d'hôte tapé dans la recherche, puis Entrée, s'exécuterait sur le serveur
 *  resté dessous. */
export function montrerAccueil(visible: boolean): void {
  $("terminal-empty").style.display = visible ? "flex" : "none";
  for (const id of ["terminal", "term-search", "sftp-panel"]) document.getElementById(id)?.toggleAttribute("inert", visible);
  if (!visible) return;
  document.getElementById("term-search")?.classList.remove("open");
  const actif = document.activeElement;
  if (actif instanceof HTMLElement && actif.closest("#terminal, #term-search, #sftp-panel")) actif.blur();
  quitterPleinEcran();
}

/** Sort du plein écran d'un bureau : il masque les onglets et la colonne, dont
 *  tout autre écran a besoin. */
export function quitterPleinEcran(): void {
  if (!document.body.classList.contains("rdp-full")) return;
  document.body.classList.remove("rdp-full");
  getCurrentWindow().setFullscreen(false).catch(() => {});
}

/** La session active est-elle hors de vue, derrière une boîte ou l'écran des
 *  hôtes ? Un fichier déposé là n'est pas pour elle. */
export function sessionCouverte(): boolean {
  return calqueOuvert() || accueilVisible();
}
