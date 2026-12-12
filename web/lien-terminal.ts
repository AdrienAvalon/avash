// Liens OSC 8 du terminal : la destination se montre avant d'ouvrir.
//
// Un lien OSC 8 porte un texte affiché libre et une adresse cachée : un
// serveur, un fichier affiché par `cat` ou la sortie d'un outil peut écrire
// « https://intranet.exemple.invalid » et mener ailleurs. Le gestionnaire fourni à
// xterm remplace sa confirmation d'office ; celui-ci ouvre sans question
// quand le texte cliqué est l'adresse elle-même, et demande sinon, adresse
// complète affichée.

import type { IBufferRange, Terminal } from "@xterm/xterm";
import { libelleSur } from "./filters";

/** Le texte affiché sous la plage d'un lien (lignes jointes), ou `null` si le
 *  tampon ne le rend pas. */
export function texteAffiche(term: Pick<Terminal, "buffer">, range: IBufferRange | undefined): string | null {
  if (!range) return null;
  const buf = term.buffer.active;
  let texte = "";
  for (let y = range.start.y; y <= range.end.y; y++) {
    const ligne = buf.getLine(y - 1);
    if (!ligne) return null;
    const debut = y === range.start.y ? range.start.x - 1 : 0;
    const fin = y === range.end.y ? range.end.x : undefined;
    texte += ligne.translateToString(true, debut, fin);
  }
  return texte;
}

/** Vrai quand le texte cliqué dit déjà où mène le lien. */
export function lienSansSurprise(texte: string | null, uri: string): boolean {
  if (texte === null) return false;
  const sansFin = (s: string) => s.trim().replace(/\/$/, "");
  return sansFin(texte) === sansFin(uri);
}

export type DepsLien = {
  confirmer: (uri: string) => Promise<boolean>;
  ouvrir: (uri: string) => void;
};

/** Ouvre un lien du terminal : d'office si son texte est son adresse, après
 *  confirmation sinon. */
export async function activerLien(uri: string, texte: string | null, deps: DepsLien): Promise<void> {
  if (lienSansSurprise(texte, uri) || (await deps.confirmer(libelleSur(uri)))) deps.ouvrir(uri);
}
