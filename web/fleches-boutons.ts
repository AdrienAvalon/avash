// Flèches gauche et droite entre les boutons d'une même rangée.
//
// Une boîte native se parcourt aux flèches : « Reconnecter », « Autres
// identifiants… », « Fermer l'onglet » ne se choisissaient qu'à la
// tabulation, qui passe aussi par les champs. Les flèches ne valent que quand
// le focus est déjà sur un bouton : un champ, une liste déroulante, une case
// ou un interrupteur segmenté gardent leur comportement, et le terminal comme
// le bureau distant ne sont jamais concernés (le focus n'y est pas sur un
// bouton).

/** Les rangées de boutons parcourues aux flèches. */
const RANGEES = ".modal-actions, .rdp-closed-actions, .jsess-actions, .empty-actions";

/** Les boutons utilisables d'une rangée, dans l'ordre affiché. */
function boutonsDeLaRangee(rangee: Element): HTMLButtonElement[] {
  return [...rangee.querySelectorAll<HTMLButtonElement>("button")].filter(
    (b) => !b.disabled && !b.closest("[hidden]") && getComputedStyle(b).display !== "none",
  );
}

/** Passe au bouton voisin ; la rangée boucle d'un bout à l'autre. */
function surFlecheBouton(e: KeyboardEvent): void {
  if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
  if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const actif = document.activeElement;
  if (!(actif instanceof HTMLButtonElement)) return;
  const rangee = actif.closest(RANGEES);
  if (!rangee) return;
  const boutons = boutonsDeLaRangee(rangee);
  const i = boutons.indexOf(actif);
  if (i < 0 || boutons.length < 2) return;
  const pas = e.key === "ArrowRight" ? 1 : -1;
  boutons[(i + pas + boutons.length) % boutons.length].focus();
  e.preventDefault();
}

document.addEventListener("keydown", surFlecheBouton);
