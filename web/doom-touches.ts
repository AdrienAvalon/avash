// Hôte « doom » : une touche du clavier devient un code de touche du moteur
// (doomkeys.h). Les lettres passent telles quelles, par le caractère produit
// et non par la position : les codes de triche se tapent comme ils s'écrivent,
// sur un clavier AZERTY comme sur un QWERTY.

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
