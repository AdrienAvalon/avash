// Séparateurs d'un menu contextuel dont certaines entrées sont masquées.

/**
 * Un séparateur ne s'affiche qu'entre deux entrées visibles : jamais en tête,
 * jamais en fin, jamais deux de suite. Les menus qui masquent un groupe
 * entier selon le contexte (SFTP sans entrée sélectionnée) laisseraient sinon
 * des traits orphelins.
 */
export function rangerSeparateurs(menu: HTMLElement): void {
  // Le dernier séparateur vu depuis la dernière entrée visible : il ne se
  // montre que si une autre entrée visible le suit.
  let enAttente: HTMLElement | null = null;
  let entreeVue = false;
  for (const el of menu.children) {
    if (!(el instanceof HTMLElement)) continue;
    if (el.classList.contains("ctx-sep")) {
      el.hidden = true;
      if (entreeVue) enAttente = el;
      continue;
    }
    if (el.hidden) continue;
    if (enAttente) enAttente.hidden = false;
    enAttente = null;
    entreeVue = true;
  }
}
