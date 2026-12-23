// Une couleur par dossier de premier niveau : on reconnaît d'où vient une
// session sans lire. Les sous-dossiers prennent celle de leur parent.

import { PRODUCTION } from "./protection";

/** Les dossiers que leur nom suffit à situer : la production en rouge, ce qui
 *  la précède en violet, les essais en bleu. */
const CONNUES: [RegExp, string][] = [
  [/^(pre-?prod|pré-?prod|staging|recette|uat)/, "teinte-2"],
  [PRODUCTION, "teinte-1"],
  [/^(lab|dev|test|essai|bac)/, "teinte-4"],
];
/** Celles que se partagent les autres dossiers. */
const AUTRES = [3, 5, 6];

/** La classe CSS de la teinte (`teinte-1` à `teinte-6`), `teinte-0` hors dossier.
 *  Tirée du nom, elle ne change pas quand d'autres dossiers vont et viennent. */
export function teinteDossier(dossier: string): string {
  const racine = dossier.split("/")[0].toLowerCase();
  if (!racine) return "teinte-0";
  const connue = CONNUES.find(([motif]) => motif.test(racine));
  if (connue) return connue[1];
  let h = 0;
  for (const c of racine) h = (h * 31 + (c.codePointAt(0) ?? 0)) >>> 0;
  return `teinte-${AUTRES[h % AUTRES.length]}`;
}
