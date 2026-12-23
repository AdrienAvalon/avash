import { $ } from "./etat";

/** Une boîte de dialogue ou la palette couvre-t-elle l'application ? Le clavier
 *  lui appartient alors : une session qui aboutit derrière elle ne prend pas le
 *  focus, sinon la fin d'un mot de passe tapé partirait sur ce serveur. */
export function calqueOuvert(): boolean {
  return document.querySelector(".modal-backdrop.open, .palette-backdrop.open") !== null;
}

/** La session active est-elle hors de vue, derrière une boîte ou l'écran des
 *  hôtes ? Un fichier déposé là n'est pas pour elle. */
export function sessionCouverte(): boolean {
  return calqueOuvert() || $("terminal-empty").style.display !== "none";
}
