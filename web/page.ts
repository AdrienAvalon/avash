/** L'identifiant de cette page, tiré à son chargement : le cœur suit les
 *  demandes numérotées (listes du journal) par page, et une page rechargée,
 *  qui recompte depuis zéro, remplace la précédente au lieu de passer pour
 *  périmée (vague 3 de la revue finale de la phase 2 : le numéro tiré de
 *  l'horloge devenait périmé quand l'horloge reculait). */
export const PAGE: number = crypto.getRandomValues(new Uint32Array(1))[0];
