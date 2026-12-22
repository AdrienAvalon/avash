// L'habillage « Console » tient le contraste AA (4,5:1) pour chaque encre posée
// sur chaque fond, en sombre et dans les deux blocs clairs. axe ne voit ni les
// états (ligne courante, dossier choisi) ni la barre de touches.
import { describe, expect, it } from "vitest";
import indexHtml from "./index.html?raw";

/** Vitest vide les feuilles importées, `?raw` compris : celle-ci se lit sur le
 *  disque, sans les types de Node que le front n'a pas. */
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as { readFileSync(chemin: string, codage: "utf8"): string };
const consoleCss = fs.readFileSync("console.css", "utf8");

type Jetons = Record<string, string>;

const jetons = (corps: string): Jetons =>
  Object.fromEntries([...corps.matchAll(/--([\w-]+)\s*:\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]));

/** Le corps de chaque règle dont le sélecteur est exactement `selecteur`. */
function regles(source: string, selecteur: string): Jetons[] {
  const motif = new RegExp(`(?:^|[\\s}])${selecteur.replace(/[[\](){}.*+?^$|\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`, "g");
  return [...source.matchAll(motif)].map((m) => jetons(m[1]));
}

function luminance(hex: string): number {
  const h = hex.length === 4 ? [...hex.slice(1)].map((c) => c + c).join("") : hex.slice(1);
  const [r, g, b] = [0, 2, 4].map((i) => {
    const s = parseInt(h.slice(i, i + 2), 16) / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contraste(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

const [sombre] = regles(consoleCss, ':root[data-look="console"]');
const [clairSysteme] = regles(consoleCss, ':root[data-look="console"]:not([data-theme="dark"])');
const [clairChoisi] = regles(consoleCss, ':root[data-look="console"][data-theme="light"]');
const dossiers = {
  sombre: regles(indexHtml, ":root").find((r) => "dossier-1" in r)!,
  clairs: [...indexHtml.matchAll(/--dossier-1: #b3261e;[\s\S]*?--dossier-encre: [^;]+;/g)].map((m) => jetons(m[0])),
};
const themes: [string, Jetons][] = [
  ["sombre", { ...dossiers.sombre, ...sombre }],
  ["clair du système", { ...sombre, ...dossiers.clairs[0], ...clairSysteme }],
  ["clair choisi", { ...sombre, ...dossiers.clairs[1], ...clairChoisi }],
];

const COUPLES: [string, string][] = [
  ...["text", "text-dim", "text-faint", "accent", "ok", "warn", "err", "err-text", "ok-text", "lien"].flatMap(
    (encre) => ["bg", "bg-soft", "card"].map((fond): [string, string] => [encre, fond])),
  ["text", "card-hover"], ["text-dim", "card-hover"], ["text", "panel"], ["text-dim", "panel"],
  ["text", "choix"], ["text-dim", "choix"],
  ["inverse-encre", "inverse"], ["touches-encre", "touches"],
  ["touches-encre", "touches-survol"], ["accent-ink", "accent"], ["err-ink", "err"], ["warn-ink", "warn"],
];

describe("habillage Console : contraste AA", () => {
  it("les deux blocs clairs disent la même chose", () => {
    expect(clairSysteme).toBeDefined();
    expect(clairSysteme).toEqual(clairChoisi);
    expect(dossiers.clairs).toHaveLength(2);
    expect(dossiers.clairs[0]).toEqual(dossiers.clairs[1]);
  });

  it.each(themes)("%s : chaque encre se lit sur chaque fond", (_nom, j) => {
    const faibles = COUPLES
      .map(([encre, fond]) => ({ couple: `${encre} sur ${fond}`, c: contraste(j[encre], j[fond]) }))
      .filter(({ c }) => !(c >= 4.5));
    expect(faibles).toEqual([]);
  });

  /** Une encre écrite en dur ne suit pas le thème : elle se perd dans l'un. */
  it("aucune règle n'écrit une encre en dur", () => {
    const enDur = [...consoleCss.matchAll(/[{;]\s*color:\s*(#[\da-f]+)/gi)].map((m) => m[1]);
    expect(enDur).toEqual([]);
  });

  it.each(themes)("%s : l'étiquette d'un dossier se lit, sa couleur se voit", (_nom, j) => {
    for (let i = 1; i <= 6; i++) {
      const teinte = j[`dossier-${i}`];
      expect(contraste(j["dossier-encre"], teinte), `encre sur dossier ${i}`).toBeGreaterThanOrEqual(4.5);
      expect(contraste(teinte, j["bg-soft"]), `dossier ${i}`).toBeGreaterThanOrEqual(3);
    }
  });
});
