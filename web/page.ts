/** L'identifiant de cette page, tiré à son chargement : le cœur suit les
 *  demandes numérotées (listes du journal) par page, et une page rechargée,
 *  qui recompte depuis zéro, remplace la précédente au lieu de passer pour
 *  périmée. Tiré au hasard plutôt que de l'horloge, qui peut reculer. */
export const PAGE: number = crypto.getRandomValues(new Uint32Array(1))[0];
