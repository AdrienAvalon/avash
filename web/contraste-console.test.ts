// L'habillage « Console » tient le contraste AA (4,5:1) pour chaque encre posée
// sur chaque fond, en sombre et dans les deux blocs clairs. axe ne voit ni les
// états (ligne courante, dossier choisi) ni la barre de touches.
import { describe, expect, it } from "vitest";
import { THEME_CONSOLE_DARK, THEME_CONSOLE_LIGHT, THEME_DARK, THEME_LIGHT } from "./etat";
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

/** Les deux habillages, avec les jetons qu'ils posent réellement. */
const encreSombre = regles(indexHtml, ":root").find((r) => "bg" in r)!;
const encreClairs = [
  regles(indexHtml, ':root:not([data-theme="dark"])')[0],
  regles(indexHtml, ':root[data-theme="light"]')[0],
];
const tous: [string, Jetons, { background: string; brightBlack: string }][] = [
  ["Encre sombre", encreSombre, THEME_DARK],
  ["Encre clair du système", { ...encreSombre, ...encreClairs[0] }, THEME_LIGHT],
  ["Encre clair choisi", { ...encreSombre, ...encreClairs[1] }, THEME_LIGHT],
  ["Console sombre", themes[0][1], THEME_CONSOLE_DARK],
  ["Console clair du système", themes[1][1], THEME_CONSOLE_LIGHT],
  ["Console clair choisi", themes[2][1], THEME_CONSOLE_LIGHT],
];
/** Le corps d'une règle d'index.html, sélecteur exact. */
const corps = (selecteur: string): string => {
  const m = new RegExp(`(?:^|[\\s}])${selecteur.replace(/[[\](){}.*+?^$|\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`).exec(indexHtml);
  expect(m, `règle « ${selecteur} » introuvable`).not.toBeNull();
  return m![1];
};

describe("les deux habillages : contrôles à 3:1, textes gris à 4,5:1", () => {
  it.each(tous)("%s : bord des champs, anneau de focus, croix d'un onglet", (_nom, j) => {
    for (const fond of ["bg", "panel", "card"]) expect(contraste(j.champ, j[fond]), `champ sur ${fond}`).toBeGreaterThanOrEqual(3);
    for (const fond of ["bg", "bg-soft", "panel", "card", "card-hover"]) {
      expect(contraste(j.accent, j[fond]), `anneau sur ${fond}`).toBeGreaterThanOrEqual(3);
      expect(contraste(j["text-dim"], j[fond]), `croix sur ${fond}`).toBeGreaterThanOrEqual(4.5);
    }
  });

  it.each(tous)("%s : les messages gris d'Avash se lisent dans le terminal", (_nom, _j, terminal) => {
    expect(contraste(terminal.brightBlack, terminal.background)).toBeGreaterThanOrEqual(4.5);
  });

  it("les règles emploient ces jetons, sans opacité qui les délaverait", () => {
    expect(corps(":focus-visible")).toContain("2px solid var(--accent);");
    for (const champ of ['.modal input:not([type="checkbox"], [type="radio"]), .modal select', ".modal textarea", ".hotes-recherche"]) {
      expect(corps(champ), champ).toContain("1px solid var(--champ)");
    }
    expect(indexHtml).not.toMatch(/\.host-empty \.sub\s*\{[^}]*opacity/);
  });

  it("sur la barre du bas colorée, l'anneau prend son encre", () => {
    expect(consoleCss).toMatch(/\.touche:focus-visible span \{ outline: 2px solid currentcolor;/);
    expect(consoleCss).toMatch(/\.bs-deplier:focus-visible \{ outline-color: currentcolor;/);
  });
});
