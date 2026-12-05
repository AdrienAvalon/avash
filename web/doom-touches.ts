// Hôte « doom » : une touche du clavier devient un code de touche du moteur
// (doomkeys.h). Les lettres passent telles quelles, par le caractère produit
// et non par la position : les codes de triche se tapent comme ils s'écrivent,
// sur un clavier AZERTY comme sur un QWERTY.
//
// Le déplacement, lui, suit la position, et tout se joue de la main gauche :
// ZQSD en AZERTY (WASD en QWERTY) avancent, reculent et tournent ; les deux
// touches au-dessus (A et E en AZERTY, Q et E en QWERTY) font le pas de côté ;
// Ctrl, Espace et Maj sont sous la même main. Les flèches restent. La lettre
// part quand même : le moteur n'en fait rien en jeu, sauf pour les codes de
// triche.

const PAR_CODE: Readonly<Record<string, number>> = {
  ArrowLeft: 0xac,
  ArrowUp: 0xad,
  ArrowRight: 0xae,
  ArrowDown: 0xaf,
  ControlLeft: 0xa3, // tirer
  ControlRight: 0xa3,
  Space: 0xa2, // ouvrir, actionner
  ShiftLeft: 0xb6, // courir
  ShiftRight: 0xb6,
  AltLeft: 0xb8, // pas de côté, avec les flèches
  AltRight: 0xb8,
  Enter: 13,
  NumpadEnter: 13,
  Escape: 27,
  Tab: 9,
  Backspace: 0x7f,
};

/** Le code du moteur pour cette touche, ou `null` si elle ne lui dit rien. */
export function toucheDoom(e: { code: string; key: string }): number | null {
  const fixe = PAR_CODE[e.code];
  if (fixe !== undefined) return fixe;
  if (e.key.length !== 1) return null;
  const c = e.key.toLowerCase().charCodeAt(0);
  return c > 32 && c < 127 ? c : null;
}

/** Premier code de déplacement : au-dessus de tout code de touche du moteur. */
export const DEPLACEMENT = 0x100;

const DIRECTIONS: Readonly<Record<string, number>> = { KeyW: 0, KeyA: 1, KeyS: 2, KeyD: 3, KeyQ: 4, KeyE: 5 };

/** `DEPLACEMENT` + la direction (avancer, tourner à gauche, reculer, tourner
 *  à droite, pas à gauche, pas à droite) pour une des six touches de
 *  déplacement, par leur position ; sinon `null`. */
export function deplacementDoom(e: { code: string }): number | null {
  const d = DIRECTIONS[e.code];
  return d === undefined ? null : DEPLACEMENT + d;
}
