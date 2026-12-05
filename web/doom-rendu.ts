// Hôte « doom » : l'image du moteur (320 x 200) est peinte telle quelle sur
// un canevas posé sur le terminal, agrandie sans lissage (voir doom-hote.ts).
//
// Elle a d'abord été du texte : deux pixels par cellule, par le demi-bloc
// « ▀ ». Un terminal de 130 colonnes ne donnait alors que 130 points de
// large, moins de la moitié de l'image d'origine, et chaque point était une
// moyenne : l'image sortait floue (retour du mainteneur sur la 0.18.6).

export const LARGEUR = 320;
export const HAUTEUR = 200;

export type Cadre = { gauche: number; haut: number; largeur: number; hauteur: number };

/** Le plus grand rectangle 4:3 (le rapport de l'écran d'origine), centré dans
 *  une surface de `l` x `h`. Jamais vide, jamais plus grand que la surface
 *  dès qu'elle fait au moins un point. */
export function cadrer(l: number, h: number): Cadre {
  const lu = Number.isFinite(l) && l > 0 ? l : 0;
  const hu = Number.isFinite(h) && h > 0 ? h : 0;
  let largeur = Math.min(lu, (hu * 4) / 3);
  let hauteur = (largeur * 3) / 4;
  largeur = Math.max(1, Math.floor(largeur));
  hauteur = Math.max(1, Math.floor(hauteur));
  return {
    gauche: Math.max(0, Math.floor((lu - largeur) / 2)),
    haut: Math.max(0, Math.floor((hu - hauteur) / 2)),
    largeur,
    hauteur,
  };
}

/** Une mémoire de l'image précédente, vide. */
export function creerPrecedente(): Uint32Array {
  // 0xff000000 : aucun pixel du moteur n'a cet octet de poids fort une fois
  // masqué, la première image est donc toujours rendue.
  return new Uint32Array(LARGEUR * HAUTEUR).fill(0xff000000);
}

/**
 * L'image `px` (un pixel par entier, 0xRRGGBB, octet de poids fort ignoré) en
 * quatre octets par pixel : rouge, vert, bleu, opacité. `null` si rien n'a
 * changé depuis l'image gardée dans `precedente`, qui est mise à jour.
 */
export function versPixels(px: Uint32Array, precedente: Uint32Array): Uint8ClampedArray<ArrayBuffer> | null {
  const n = LARGEUR * HAUTEUR;
  let change = false;
  for (let i = 0; i < n; i++) {
    const c = px[i]! & 0xffffff;
    if (precedente[i] !== c) {
      precedente[i] = c;
      change = true;
    }
  }
  if (!change) return null;
  const out = new Uint8ClampedArray(new ArrayBuffer(n * 4));
  for (let i = 0; i < n; i++) {
    const c = precedente[i]!;
    const o = i * 4;
    out[o] = (c >> 16) & 255;
    out[o + 1] = (c >> 8) & 255;
    out[o + 2] = c & 255;
    out[o + 3] = 255;
  }
  return out;
}
