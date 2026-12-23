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

/** La session active est-elle hors de vue, derrière une boîte ou l'écran des
 *  hôtes ? Un fichier déposé là n'est pas pour elle. */
export function sessionCouverte(): boolean {
  return calqueOuvert() || $("terminal-empty").style.display !== "none";
}
