// Les messages du cœur dans la langue de l'interface.
//
// Le cœur (crates/, rdp-sidecar/) écrit ses erreurs en français. En anglais,
// ce module les traduit au moment de les afficher, par motifs tirés des
// phrases du Rust (messages-coeur-en.ts). En français il rend le texte tel
// quel, à l'octet près.
//
// Ce qui LIT un message (`causeEchec`, `relanceMotDePasse`, les marqueurs
// `[AVASH_…]`) reçoit toujours l'original : on traduit en dernier, juste avant
// les échappements (HTML, terminal), qui restent à faire sur le résultat.
//
// Le contenu d'un trou (nom de fichier, d'hôte, texte d'un serveur) n'est ni
// modifié ni lu comme un motif. Quand une phrase se découpe de deux façons
// (un nom de fichier qui porte lui-même le séparateur), rien ne dit où finit le
// trou : elle reste en français plutôt que d'en abîmer le contenu. Pour la même
// raison, un contexte qui finit par un trou libre (« Lecture de {} ») garde
// tout ce qui le suit tel quel, cause comprise.

import { langue } from "./i18n";
import { CONTEXTES, MESSAGES } from "./messages-coeur-en";

/** Ce que contient un trou : voir l'en-tête de messages-coeur-en.ts. Vide,
 *  c'est un texte quelconque. */
type Genre = "" | "n" | "h" | "p" | "s" | "d" | "m" | "M";

interface Motif {
  /** Les textes fixes autour des trous : un de plus que de trous. */
  fixes: string[];
  genres: Genre[];
  /** La traduction : textes, et rangs des trous à y remettre. */
  sortie: (string | number)[];
  /** Une cause peut suivre (`CONTEXTES`). */
  contexte: boolean;
  /** Longueur du texte fixe : le motif le plus précis s'essaie d'abord. */
  poids: number;
}

/** L'état d'une traduction : borne le travail sur un texte hostile. */
interface Travail {
  /** Découpages encore permis. */
  essais: number;
  /** Les motifs qui commencent par un trou libre sont admis (`messageNomme`). */
  nomme: boolean;
}

const ESSAIS_MAX = 2000;
const PROFONDEUR_MAX = 16;

const ACCOLADES: Record<string, string> = { "{{": "{", "}}": "}" };

function compiler(cle: string, traduction: string, contexte: boolean): Motif {
  const fixes = [""];
  for (const m of cle.matchAll(/\{\{|\}\}|\{\}|[^{}]+/g)) {
    if (m[0] === "{}") fixes.push("");
    else fixes[fixes.length - 1] += ACCOLADES[m[0]] ?? m[0];
  }
  const genres: Genre[] = fixes.slice(1).map(() => "");
  const sortie: (string | number)[] = [];
  let rang = 0;
  for (const m of traduction.matchAll(/\{\{|\}\}|\{(\d*)(?::([a-zA-Z]))?\}|[^{}]+/g)) {
    if (m[1] === undefined) {
      sortie.push(ACCOLADES[m[0]] ?? m[0]);
      continue;
    }
    const n = m[1] === "" ? rang : Number(m[1]);
    rang++;
    genres[n] = (m[2] ?? "") as Genre;
    sortie.push(n);
  }
  return { fixes, genres, sortie, contexte, poids: fixes.join("").length };
}

/** Les motifs à essayer pour un texte, par son premier caractère, du plus
 *  précis au moins précis : ceux qui commencent ainsi, et ceux qui commencent
 *  par un trou (sous la clé vide, eux seuls). Compilés au premier usage. */
let motifs: Map<string, Motif[]> | null = null;

function motifsPour(debut: string): Motif[] {
  motifs ??= ranger();
  return motifs.get(debut) ?? motifs.get("")!;
}

function ranger(): Map<string, Motif[]> {
  const tous = [
    ...Object.entries(CONTEXTES).map(([c, v]) => compiler(c, v, true)),
    ...Object.entries(MESSAGES).map(([c, v]) => compiler(c, v, false)),
  ].sort((a, b) => b.poids - a.poids);
  const debuts = new Set(["", ...tous.map((m) => m.fixes[0].charAt(0))]);
  return new Map([...debuts].map((d) => [d, tous.filter((m) => m.fixes[0].charAt(0) === d || m.fixes[0] === "")]));
}

const NOMBRE = /\d+/y;
const MARQUEUR = /\[AVASH_[A-Z_]+\]/y;
const MARQUEUR_FACULTATIF = /(?:\[AVASH_[A-Z_]+\] )?/y;
const CHEMIN = /^(?:[/~]|[A-Za-z]:[\\/]|\\\\)/;

/** La fin d'un trou qui se délimite seul, ou -1 s'il n'en est pas un. */
function finPropre(genre: Genre, texte: string, debut: number): number | null {
  const motif = genre === "n" ? NOMBRE : genre === "m" ? MARQUEUR : genre === "M" ? MARQUEUR_FACULTATIF : null;
  if (!motif) return null;
  motif.lastIndex = debut;
  return motif.test(texte) ? motif.lastIndex : -1;
}

/** Ce qui suit un contexte : la cause (« : »), ou la raison suivante d'une
 *  liste (« ; »). `null` si le contexte ne s'arrête pas ici. */
function suite(texte: string, prof: number, w: Travail): string | null {
  if (texte === "") return "";
  if (texte.startsWith(": ")) return ": " + phraseOuBrut(texte.slice(2), prof, w);
  if (texte.startsWith(" ; ")) return connue(texte, prof, w) ?? "; " + phraseOuBrut(texte.slice(3), prof, w);
  return null;
}

/** La valeur d'un trou telle qu'elle s'affiche, ou `null` si elle ne peut pas
 *  être le contenu de ce trou. `tete` : la phrase commence par lui. */
function valeur(genre: Genre, brut: string, tete: boolean, prof: number, w: Travail): string | null {
  switch (genre) {
    case "h":
      return brut !== "" && !/\s/.test(brut) ? brut : null;
    case "p":
      return CHEMIN.test(brut) ? brut : null;
    case "d":
      return brut === "" ? "" : connue(brut, prof, w);
    case "s": {
      const phrase = connue(brut, prof, w);
      return phrase ?? (tete && /\s/.test(brut) ? null : brut);
    }
    default:
      return tete && !w.nomme ? null : brut;
  }
}

/** Applique un motif à tout le texte : la traduction, ou `null` s'il ne
 *  convient pas ou s'il convient de deux façons différentes. */
function appliquer(m: Motif, texte: string, prof: number, w: Travail): string | null {
  const n = m.genres.length;
  if (n === 0) {
    const fin = m.contexte ? suite(texte.slice(m.fixes[0].length), prof + 1, w) : texte.length === m.fixes[0].length ? "" : null;
    return fin === null ? null : m.sortie.join("") + fin;
  }
  // Rejet rapide : chaque texte fixe doit se trouver, dans l'ordre.
  const dernier = m.fixes[n];
  if (!m.contexte && !texte.endsWith(dernier)) return null;
  let p = 0;
  for (const f of m.fixes) {
    p = texte.indexOf(f, p);
    if (p < 0) return null;
    p += f.length;
  }

  const valeurs: string[] = [];
  let trouvee: string | null = null;
  let ambigu = false;
  const conclure = (fin: string): void => {
    const rendu = m.sortie.map((x) => (typeof x === "number" ? valeurs[x] : x)).join("") + fin;
    if (trouvee !== null && trouvee !== rendu) ambigu = true;
    trouvee = rendu;
  };
  /** Pose le trou `i`, qui commence en `debut`, puis ceux qui le suivent. */
  const poser = (i: number, debut: number): void => {
    if (i === n) {
      const fin = m.contexte ? suite(texte.slice(debut), prof + 1, w) : debut === texte.length ? "" : null;
      if (fin !== null) conclure(fin);
      return;
    }
    const genre = m.genres[i];
    const fixe = m.fixes[i + 1];
    const tete = i === 0 && m.fixes[0] === "";
    const seul = finPropre(genre, texte, debut);
    if (seul !== null) {
      if (seul < 0 || !texte.startsWith(fixe, seul)) return;
      valeurs[i] = texte.slice(debut, seul);
      poser(i + 1, seul + fixe.length);
      return;
    }
    if (fixe === "") {
      // Dernier trou, sans rien derrière : il prend tout le reste.
      const reste = texte.slice(debut);
      const v = (genre === "d" && m.contexte ? suite(reste, prof + 1, w) : null) ?? valeur(genre, reste, tete, prof + 1, w);
      if (v === null) return;
      valeurs[i] = v;
      conclure("");
      return;
    }
    const enFin = i === n - 1 && !m.contexte;
    for (let j = enFin ? texte.length - fixe.length : texte.indexOf(fixe, debut); j >= debut; j = texte.indexOf(fixe, j + 1)) {
      if (ambigu || w.essais-- <= 0) {
        ambigu = true;
        return;
      }
      const v = valeur(genre, texte.slice(debut, j), tete, prof + 1, w);
      if (v !== null) {
        valeurs[i] = v;
        poser(i + 1, j + fixe.length);
      }
      if (enFin) return;
    }
  };
  poser(0, m.fixes[0].length);
  return ambigu ? null : trouvee;
}

/** Les erreurs d'IronRDP : « [contexte] nature: phrase ». Le contexte et la
 *  phrase viennent parfois de nos copies portées, en français. */
const ENVELOPPE = /\[(?!AVASH_)([^\][\n]{1,200})\] (other \(|(?:general|custom|PDU|encode|decode) error: |reason: )?/y;

function enveloppe(texte: string, prof: number, w: Travail): string | null {
  ENVELOPPE.lastIndex = 0;
  const m = ENVELOPPE.exec(texte);
  if (!m) return null;
  const nature = m[2] ?? "";
  const ferme = nature.endsWith("(") && texte.endsWith(")") ? ")" : "";
  const contexte = connue(m[1], prof, w);
  const phrase = connue(texte.slice(m[0].length, texte.length - ferme.length), prof, w);
  if (contexte === null && phrase === null) return null;
  return `[${contexte ?? m[1]}] ${nature}${phrase ?? texte.slice(m[0].length, texte.length - ferme.length)}${ferme}`;
}

/** Le séparateur d'anyhow, là où la typographie française met une espace. */
const CAUSE = /[^ ]: /;

/** Un contexte qui finit par un trou libre : il prend tout ce qui suit. */
const gardeTout = (m: Motif): boolean => m.contexte && m.genres.at(-1) === "" && m.fixes.at(-1) === "";

/** La traduction d'une phrase du cœur, ou `null` si elle n'est pas connue. */
function connue(texte: string, prof: number, w: Travail): string | null {
  if (texte === "" || prof > PROFONDEUR_MAX || w.essais <= 0) return null;
  const candidats = motifsPour(texte.charAt(0)).filter((m) => texte.startsWith(m.fixes[0]));
  for (const m of candidats) {
    const r = appliquer(m, texte, prof, w);
    if (r === null) continue;
    // « Lecture de {} : {} » se confond avec « Lecture de {} » suivi de sa
    // cause quand le nom de fichier porte « : » : le second garde tout.
    const large = !m.contexte && CAUSE.test(texte) ? candidats.find((c) => gardeTout(c) && c !== m) : undefined;
    return (large && appliquer(large, texte, prof, w)) ?? r;
  }
  return enveloppe(texte, prof, w);
}

function phraseOuBrut(texte: string, prof: number, w: Travail): string {
  return connue(texte, prof, w) ?? texte;
}

/** « /chemin ; 3 lien(s)… » : le bilan d'un envoi, un chemin suivi de ce qui
 *  n'est pas parti. */
function bilanDEnvoi(texte: string, w: Travail): string | null {
  if (!CHEMIN.test(texte)) return null;
  let rendu: string | null = null;
  for (let i = texte.indexOf(" ; "); i >= 0; i = texte.indexOf(" ; ", i + 1)) {
    if (w.essais-- <= 0) return null;
    if (!NOMBRE_EN_TETE.test(texte.slice(i, i + 5))) continue;
    const r = connue(texte.slice(i), 1, w);
    if (r === null) continue;
    if (rendu !== null) return null;
    rendu = texte.slice(0, i) + r;
  }
  return rendu;
}
const NOMBRE_EN_TETE = /^ ; \d/;

/** Le séparateur qu'anyhow met avant les causes, dans ce que le processus de
 *  bureau distant écrit en s'arrêtant. */
const CAUSES = "\n\nCaused by:\n";

function traduire(texte: string, nomme: boolean): string {
  const w: Travail = { essais: ESSAIS_MAX, nomme };
  const entier = connue(texte, 0, w) ?? bilanDEnvoi(texte, w);
  if (entier !== null) return entier;
  if (texte.startsWith("Error: ")) return "Error: " + traduire(texte.slice(7), nomme);
  const i = texte.indexOf(CAUSES);
  if (i < 0) return texte;
  const causes = texte.slice(i + CAUSES.length).split("\n").map((l) => {
    const marge = /^ {4,}(?:\d+: )?/.exec(l)?.[0] ?? "";
    return marge + phraseOuBrut(l.slice(marge.length), 0, w);
  });
  return phraseOuBrut(texte.slice(0, i), 0, w) + CAUSES + causes.join("\n");
}

/** Le texte d'une erreur de `invoke`, ou d'un message du cœur, dans la langue
 *  de l'interface. Inconnu, il reste tel quel. */
export function messageCoeur(e: unknown): string {
  const texte = String(e);
  return langue() === "fr" ? texte : traduire(texte, false);
}

/** Le même, pour une ligne « nom : raison » (fichiers d'un bureau distant,
 *  hôtes importés) : elle commence par un nom quelconque. */
export function messageNomme(ligne: string): string {
  return langue() === "fr" ? ligne : traduire(ligne, true);
}

/** Le diagnostic d'un bureau distant : ses lignes une à une, puis l'erreur qui
 *  l'a arrêté (« Error: … », jusqu'à la fin, comme `message_arret` la lit).
 *  Le nombre de lignes ne change pas. */
export function diagnosticCoeur(diagnostic: string): string {
  if (langue() === "fr") return diagnostic;
  const parLigne = (s: string): string => s.split("\n").map((l) => traduire(l, false)).join("\n");
  const i = diagnostic.startsWith("Error: ") ? 0 : diagnostic.lastIndexOf("\nError: ") + 1;
  if (i === 0 && !diagnostic.startsWith("Error: ")) return parLigne(diagnostic);
  const bloc = diagnostic.slice(i);
  const corps = bloc.trimEnd();
  const traduit = traduire(corps, false);
  return (i > 0 ? parLigne(diagnostic.slice(0, i - 1)) + "\n" : "") + (traduit === corps ? parLigne(corps) : traduit) + bloc.slice(corps.length);
}
