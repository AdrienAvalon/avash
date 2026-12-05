// Hôte « doom » : l'image du moteur (320 x 200) devient du texte de terminal.
// Chaque cellule porte deux pixels, l'un au-dessus de l'autre, par le
// demi-bloc « ▀ » : sa couleur de texte peint le haut, sa couleur de fond le
// bas. Seules les portions de ligne qui ont changé depuis l'image précédente
// sont réécrites.
//
// Les couleurs sont vraies (24 bits). Le rendu DOM de xterm.js les pose par un
// attribut `style` que la CSP refusait : styles-xterm.ts le relaie (#229).
//
// Sous ce rendu DOM, réécrire des milliers de cellules colorées coûte environ
// 100 ms par image (mesuré dans l'application : moteur 0,9 ms, ce module
// 0,9 ms, affichage 100 ms). `rendrePixels` donne alors la même image, cellule
// pour cellule, en pixels : l'hôte la peint sur un canevas posé sur le
// terminal (voir doom-hote.ts).

export const LARGEUR = 320;
export const HAUTEUR = 200;

export type EtatRendu = {
  cols: number;
  rows: number;
  /** Largeur et hauteur de l'image, en cellules. */
  l: number;
  h: number;
  /** Première colonne et première ligne de l'image (base 1). */
  x0: number;
  y0: number;
  haut: Uint32Array;
  bas: Uint32Array;
  rapport: number;
  /** Rien n'est encore à l'écran : la prochaine image s'écrit en entier. */
  vierge: boolean;
};

/** Cadre l'image dans un terminal de `cols` x `rows` : rapport 4:3, comme
 *  l'écran d'origine. `rapport` est la hauteur d'une cellule rapportée à sa
 *  largeur (2 pour une cellule deux fois plus haute que large) : la première
 *  capture, cadrée sur 2 d'office, sortait étirée en hauteur. */
export function creerEtatRendu(cols: number, rows: number, rapport = 2): EtatRendu {
  const c = Math.max(1, Math.floor(cols));
  const r = Math.max(1, Math.floor(rows));
  const k = Number.isFinite(rapport) && rapport > 0.5 && rapport < 5 ? rapport : 2;
  let l = Math.min(c, Math.floor((r * k * 4) / 3));
  let h = Math.floor((l * 3) / 4 / k);
  if (h > r) h = r;
  if (h < 1) h = 1;
  if (l < 1) l = 1;
  return {
    cols: c, rows: r, l, h,
    x0: 1 + Math.floor((c - l) / 2),
    y0: 1 + Math.floor((r - h) / 2),
    haut: new Uint32Array(l * h),
    bas: new Uint32Array(l * h),
    rapport: k,
    vierge: true,
  };
}

/** Moyenne des pixels sources couverts par un pixel de sortie. */
function moyenne(px: Uint32Array, x1: number, x2: number, y1: number, y2: number): number {
  let r = 0, v = 0, b = 0, n = 0;
  for (let y = y1; y < y2; y++) {
    const ligne = y * LARGEUR;
    for (let x = x1; x < x2; x++) {
      const p = px[ligne + x]!;
      r += (p >> 16) & 255;
      v += (p >> 8) & 255;
      b += p & 255;
      n++;
    }
  }
  return n === 0 ? 0 : ((Math.round(r / n) << 16) | (Math.round(v / n) << 8) | Math.round(b / n)) >>> 0;
}

/** Les deux couleurs de la cellule (`cx`, `cy`), haut puis bas, dans `paire`. */
const paire = new Uint32Array(2);
function cellule(px: Uint32Array, l: number, hautPx: number, cx: number, cy: number): void {
  const x1 = Math.floor((cx * LARGEUR) / l);
  const x2 = Math.max(x1 + 1, Math.floor(((cx + 1) * LARGEUR) / l));
  const ya = Math.floor((cy * 2 * HAUTEUR) / hautPx);
  const yb = Math.floor(((cy * 2 + 1) * HAUTEUR) / hautPx);
  const yc = Math.floor(((cy * 2 + 2) * HAUTEUR) / hautPx);
  paire[0] = moyenne(px, x1, x2, ya, Math.max(ya + 1, yb));
  paire[1] = moyenne(px, x1, x2, yb, Math.max(yb + 1, yc));
}

const sgr = (base: number, c: number) => `${base};2;${(c >> 16) & 255};${(c >> 8) & 255};${c & 255}`;

/**
 * Le texte à écrire dans le terminal pour passer de l'image précédente à
 * `px` (un pixel par entier, 0xRRGGBB). Chaîne vide si rien n'a changé.
 */
export function rendreImage(px: Uint32Array, e: EtatRendu): string {
  const { l, h } = e;
  const hautPx = h * 2;
  let out = "";
  if (e.vierge) out += "\x1b[0m\x1b[2J";
  for (let cy = 0; cy < h; cy++) {
    let premier = -1, dernier = -1;
    for (let cx = 0; cx < l; cx++) {
      cellule(px, l, hautPx, cx, cy);
      const ht = paire[0]!, bs = paire[1]!;
      const i = cy * l + cx;
      if (e.vierge || e.haut[i] !== ht || e.bas[i] !== bs) {
        if (premier < 0) premier = cx;
        dernier = cx;
        e.haut[i] = ht;
        e.bas[i] = bs;
      }
    }
    if (premier < 0) continue;
    out += `\x1b[${e.y0 + cy};${e.x0 + premier}H`;
    let fg = -1, bg = -1;
    for (let cx = premier; cx <= dernier; cx++) {
      const i = cy * l + cx;
      const ht = e.haut[i]!, bs = e.bas[i]!;
      if (ht !== fg && bs !== bg) out += `\x1b[${sgr(38, ht)};${sgr(48, bs)}m`;
      else if (ht !== fg) out += `\x1b[${sgr(38, ht)}m`;
      else if (bs !== bg) out += `\x1b[${sgr(48, bs)}m`;
      fg = ht;
      bg = bs;
      out += "▀";
    }
  }
  e.vierge = false;
  return out === "" ? "" : out + "\x1b[0m";
}

/**
 * La même image que `rendreImage`, en pixels : `l` de large, `2 h` de haut,
 * quatre octets par pixel (rouge, vert, bleu, opacité). `null` si rien n'a
 * changé depuis l'image précédente.
 */
export function rendrePixels(px: Uint32Array, e: EtatRendu): Uint8ClampedArray<ArrayBuffer> | null {
  const { l, h } = e;
  let change = e.vierge;
  for (let cy = 0; cy < h; cy++) {
    for (let cx = 0; cx < l; cx++) {
      cellule(px, l, h * 2, cx, cy);
      const i = cy * l + cx;
      if (e.haut[i] !== paire[0] || e.bas[i] !== paire[1]) {
        change = true;
        e.haut[i] = paire[0]!;
        e.bas[i] = paire[1]!;
      }
    }
  }
  e.vierge = false;
  if (!change) return null;
  const out = new Uint8ClampedArray(new ArrayBuffer(l * h * 8));
  for (let cy = 0; cy < h; cy++) {
    for (let cx = 0; cx < l; cx++) {
      const i = cy * l + cx;
      for (const [c, y] of [[e.haut[i]!, cy * 2], [e.bas[i]!, cy * 2 + 1]] as const) {
        const o = (y * l + cx) * 4;
        out[o] = (c >> 16) & 255;
        out[o + 1] = (c >> 8) & 255;
        out[o + 2] = c & 255;
        out[o + 3] = 255;
      }
    }
  }
  return out;
}
