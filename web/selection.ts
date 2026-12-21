// Sélection de plusieurs hôtes dans la barre latérale.
//
// Les clés sont celles des lignes (`ssh:alias`, `rdp:id`). Un dossier ne se
// sélectionne pas : ses gestes passent par son menu.

/** Les hôtes choisis. */
export const choisis = new Set<string>();

/** Le dernier hôte choisi un à un : Maj+clic étend à partir de lui. */
let ancre: string | null = null;

export const estHote = (cle: string): boolean => cle.startsWith("ssh:") || cle.startsWith("rdp:");

/** Les hôtes de `ordre` entre `a` et `b` compris, dans un sens ou l'autre. */
export function plage(ordre: readonly string[], a: string, b: string): string[] {
  const i = ordre.indexOf(a);
  const j = ordre.indexOf(b);
  if (i < 0 || j < 0) return j < 0 ? [] : [b];
  return ordre.slice(Math.min(i, j), Math.max(i, j) + 1).filter(estHote);
}

/** Ctrl+clic ajoute ou retire, Maj+clic étend, un clic simple vide la
 *  sélection. Rend vrai quand le geste portait sur la sélection. */
export function cliquer(
  cle: string,
  geste: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean },
  ordre: readonly string[],
): boolean {
  if (geste.shiftKey) {
    for (const c of plage(ordre, ancre ?? cle, cle)) choisis.add(c);
    ancre ??= cle;
    return true;
  }
  if (geste.ctrlKey || geste.metaKey) {
    if (!choisis.delete(cle)) choisis.add(cle);
    ancre = cle;
    return true;
  }
  choisis.clear();
  ancre = cle;
  return false;
}

/** Choisit tous les hôtes affichés. */
export function toutChoisir(ordre: readonly string[]): void {
  for (const c of ordre) if (estHote(c)) choisis.add(c);
}

export function viderSelection(): void {
  choisis.clear();
  ancre = null;
}

/** Oublie les hôtes disparus (supprimés, renommés ailleurs). */
export function garderExistants(existe: (cle: string) => boolean): void {
  for (const c of [...choisis]) if (!existe(c)) choisis.delete(c);
  if (ancre !== null && !existe(ancre)) ancre = null;
}

/** Ce que vise une action lancée depuis `cle` : toute la sélection si l'hôte
 *  en fait partie, lui seul sinon. */
export function cibles(cle: string): string[] {
  return choisis.has(cle) ? [...choisis] : [cle];
}
