import { describe, expect, it } from "vitest";
import { creerEtatRendu, HAUTEUR, indice256, LARGEUR, rendreImage } from "./doom-rendu";
import { toucheDoom } from "./doom-touches";

const unie = (couleur: number) => new Uint32Array(LARGEUR * HAUTEUR).fill(couleur);

describe("hôte doom : image du moteur en texte de terminal", () => {
  it("cadre l'image en 4:3 au centre du terminal", () => {
    // 160 colonnes x 50 lignes : la hauteur limite, 133 colonnes pour 49 lignes.
    const e = creerEtatRendu(160, 50);
    expect(e.l).toBe(133);
    expect(e.h).toBe(49);
    expect(e.x0).toBe(14);
    expect(e.y0).toBe(1);
    // Terminal étroit : la largeur limite.
    const f = creerEtatRendu(80, 60);
    expect(f.l).toBe(80);
    expect(f.h).toBe(30);
    expect(f.y0).toBe(16);
  });

  it("suit la forme réelle des cellules", () => {
    // Cellules de 8 x 14 : 4:3 demande 21 lignes pour 49 colonnes.
    const e = creerEtatRendu(200, 21, true, 14 / 8);
    expect(e.l).toBe(49);
    expect(e.h).toBe(21);
    // Un rapport absurde (terminal pas encore mesuré) retombe sur 2.
    expect(creerEtatRendu(160, 50, true, 0).l).toBe(133);
    expect(creerEtatRendu(160, 50, true, Number.NaN).h).toBe(49);
  });

  it("ne déborde jamais du terminal, même minuscule", () => {
    for (const [c, r] of [[1, 1], [2, 1], [5, 40], [300, 2], [0, 0]] as const) {
      const e = creerEtatRendu(c, r);
      expect(e.l).toBeGreaterThanOrEqual(1);
      expect(e.h).toBeGreaterThanOrEqual(1);
      expect(e.x0 + e.l - 1).toBeLessThanOrEqual(Math.max(1, c));
      expect(e.y0 + e.h - 1).toBeLessThanOrEqual(Math.max(1, r));
      expect(() => rendreImage(unie(0x112233), e)).not.toThrow();
    }
  });

  it("écrit la première image en entier, avec ses couleurs", () => {
    const e = creerEtatRendu(40, 12);
    const s = rendreImage(unie(0x102030), e);
    expect(s.startsWith("\x1b[0m\x1b[2J")).toBe(true);
    expect(s).toContain("\x1b[38;2;16;32;48;48;2;16;32;48m");
    expect(s.split("▀").length - 1).toBe(e.l * e.h);
    expect(s.endsWith("\x1b[0m")).toBe(true);
  });

  it("ne réécrit rien quand l'image n'a pas changé", () => {
    const e = creerEtatRendu(40, 12);
    rendreImage(unie(0x102030), e);
    expect(rendreImage(unie(0x102030), e)).toBe("");
  });

  it("ne réécrit que la portion de ligne qui a changé", () => {
    const e = creerEtatRendu(40, 12);
    const px = unie(0);
    rendreImage(px, e);
    // Un pavé rouge en haut à gauche de l'image source.
    for (let y = 0; y < 20; y++) for (let x = 0; x < 40; x++) px[y * LARGEUR + x] = 0xff0000;
    const s = rendreImage(px, e);
    expect(s).not.toContain("\x1b[2J");
    const blocs = s.split("▀").length - 1;
    expect(blocs).toBeGreaterThan(0);
    expect(blocs).toBeLessThan(e.l * e.h / 4);
    expect(s).toContain(`\x1b[${e.y0};${e.x0}H`);
  });

  it("ignore l'octet de poids fort des pixels", () => {
    const e = creerEtatRendu(40, 12);
    expect(rendreImage(unie(0xff102030), e)).toContain("38;2;16;32;48");
  });
});

describe("hôte doom : palette de 256 couleurs", () => {
  it("choisit le cube pour une couleur, la rampe pour un gris", () => {
    expect(indice256(0xff0000)).toBe(196);
    expect(indice256(0x000000)).toBe(16);
    expect(indice256(0xffffff)).toBe(231);
    expect(indice256(0x808080)).toBe(244);
    expect(indice256(0x5f87af)).toBe(67);
  });

  it("n'écrit aucune couleur vraie quand le terminal ne les affiche pas", () => {
    // Vu dans l'application : sous le rendu DOM, la CSP refuse l'attribut
    // `style` des couleurs vraies et l'image sortait en une seule couleur.
    const e = creerEtatRendu(40, 12, false);
    const s = rendreImage(unie(0xff0000), e);
    expect(s).toContain("\x1b[38;5;196;48;5;196m");
    expect(s).not.toContain(";2;");
    expect(rendreImage(unie(0xfe0101), e)).toBe("");
  });
});

describe("hôte doom : touches", () => {
  it("traduit les touches de jeu par leur position", () => {
    expect(toucheDoom({ code: "ArrowUp", key: "ArrowUp" })).toBe(0xad);
    expect(toucheDoom({ code: "ControlLeft", key: "Control" })).toBe(0xa3);
    expect(toucheDoom({ code: "Space", key: " " })).toBe(0xa2);
    expect(toucheDoom({ code: "Enter", key: "Enter" })).toBe(13);
    expect(toucheDoom({ code: "Escape", key: "Escape" })).toBe(27);
  });

  it("passe les lettres par le caractère produit, en minuscule", () => {
    // AZERTY : la touche physique KeyQ produit « a ».
    expect(toucheDoom({ code: "KeyQ", key: "a" })).toBe(97);
    expect(toucheDoom({ code: "KeyY", key: "Y" })).toBe(121);
    expect(toucheDoom({ code: "Digit1", key: "1" })).toBe(49);
  });

  it("laisse passer ce que le moteur ne connaît pas", () => {
    expect(toucheDoom({ code: "F5", key: "F5" })).toBeNull();
    expect(toucheDoom({ code: "KeyE", key: "é" })).toBeNull();
    expect(toucheDoom({ code: "MetaLeft", key: "Meta" })).toBeNull();
  });
});
