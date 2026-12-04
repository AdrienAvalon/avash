// Hôte « doom » : l'image du moteur (320 x 200) devient du texte de terminal.
// Chaque cellule porte deux pixels, l'un au-dessus de l'autre, par le
// demi-bloc « ▀ » : sa couleur de texte peint le haut, sa couleur de fond le
// bas. Seules les portions de ligne qui ont changé depuis l'image précédente
// sont réécrites.
//
// Deux jeux de couleurs. Les couleurs vraies (24 bits) quand le terminal est
// dessiné par WebGL. Sinon la palette de 256 couleurs : le rendu DOM de
// xterm.js pose les couleurs vraies par un attribut `style`, que la CSP de
// l'application refuse, alors que celles de la palette passent par des
// classes ; la première capture dans l'application sortait en une seule
// couleur.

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
  /** Couleurs vraies, ou palette de 256 couleurs. */
  vraies: boolean;
  /** Rien n'est encore à l'écran : la prochaine image s'écrit en entier. */
  vierge: boolean;
};

/** Cadre l'image dans un terminal de `cols` x `rows` : rapport 4:3, comme
 *  l'écran d'origine. `rapport` est la hauteur d'une cellule rapportée à sa
 *  largeur (2 pour une cellule deux fois plus haute que large) : la première
 *  capture, cadrée sur 2 d'office, sortait étirée en hauteur. */
export function creerEtatRendu(cols: number, rows: number, vraies = true, rapport = 2): EtatRendu {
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
    vraies,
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

const NIVEAUX = [0, 95, 135, 175, 215, 255] as const;

function niveau(v: number): number {
  let meilleur = 0;
  for (let i = 1; i < 6; i++) if (Math.abs(NIVEAUX[i]! - v) < Math.abs(NIVEAUX[meilleur]! - v)) meilleur = i;
  return meilleur;
}

/** L'indice de la palette de 256 couleurs le plus proche de `c` : le cube
 *  6 x 6 x 6 (16 à 231) ou la rampe de gris (232 à 255). Les seize premières
 *  couleurs sont celles du thème, on ne les emploie pas. */
export function indice256(c: number): number {
  const r = (c >> 16) & 255, v = (c >> 8) & 255, b = c & 255;
  const ir = niveau(r), iv = niveau(v), ib = niveau(b);
  const dCube = (NIVEAUX[ir]! - r) ** 2 + (NIVEAUX[iv]! - v) ** 2 + (NIVEAUX[ib]! - b) ** 2;
  const ig = Math.max(0, Math.min(23, Math.round(((r + v + b) / 3 - 8) / 10)));
  const g = 8 + 10 * ig;
  const dGris = (g - r) ** 2 + (g - v) ** 2 + (g - b) ** 2;
  return dGris < dCube ? 232 + ig : 16 + 36 * ir + 6 * iv + ib;
}

const sgrVraie = (base: number, c: number) => `${base};2;${(c >> 16) & 255};${(c >> 8) & 255};${c & 255}`;
const sgr256 = (base: number, c: number) => `${base};5;${c}`;

/**
 * Le texte à écrire dans le terminal pour passer de l'image précédente à
 * `px` (un pixel par entier, 0xRRGGBB). Chaîne vide si rien n'a changé.
 */
export function rendreImage(px: Uint32Array, e: EtatRendu): string {
  const { l, h } = e;
  const hautPx = h * 2;
  const sgr = e.vraies ? sgrVraie : sgr256;
  let out = "";
  if (e.vierge) out += "\x1b[0m\x1b[2J";
  for (let cy = 0; cy < h; cy++) {
    let premier = -1, dernier = -1;
    for (let cx = 0; cx < l; cx++) {
      const x1 = Math.floor((cx * LARGEUR) / l);
      const x2 = Math.max(x1 + 1, Math.floor(((cx + 1) * LARGEUR) / l));
      const ya = Math.floor((cy * 2 * HAUTEUR) / hautPx);
      const yb = Math.floor(((cy * 2 + 1) * HAUTEUR) / hautPx);
      const yc = Math.floor(((cy * 2 + 2) * HAUTEUR) / hautPx);
      let ht = moyenne(px, x1, x2, ya, Math.max(ya + 1, yb));
      let bs = moyenne(px, x1, x2, yb, Math.max(yb + 1, yc));
      if (!e.vraies) {
        ht = indice256(ht);
        bs = indice256(bs);
      }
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
