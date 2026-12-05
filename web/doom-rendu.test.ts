import { describe, expect, it } from "vitest";
import { creerEtatRendu, HAUTEUR, LARGEUR, rendreImage, rendrePixels } from "./doom-rendu";
import { DEPLACEMENT, deplacementDoom, toucheDoom } from "./doom-touches";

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
    const e = creerEtatRendu(200, 21, 14 / 8);
    expect(e.l).toBe(49);
    expect(e.h).toBe(21);
    // Un rapport absurde (terminal pas encore mesuré) retombe sur 2.
    expect(creerEtatRendu(160, 50, 0).l).toBe(133);
    expect(creerEtatRendu(160, 50, Number.NaN).h).toBe(49);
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

describe("hôte doom : image en pixels (terminal dessiné par la page)", () => {
  it("donne un pixel par demi-cellule, opaque, aux couleurs de l'image", () => {
    const e = creerEtatRendu(40, 12);
    const p = rendrePixels(unie(0x102030), e);
    expect(p?.length).toBe(e.l * e.h * 2 * 4);
    expect([...p!.slice(0, 4)]).toEqual([16, 32, 48, 255]);
    expect([...p!.slice(-4)]).toEqual([16, 32, 48, 255]);
  });

  it("ne rend rien quand l'image n'a pas changé", () => {
    const e = creerEtatRendu(40, 12);
    rendrePixels(unie(0x102030), e);
    expect(rendrePixels(unie(0x102030), e)).toBeNull();
    expect(rendrePixels(unie(0x102031), e)).not.toBeNull();
  });

  it("place le haut de l'image sur les premières lignes", () => {
    const e = creerEtatRendu(40, 12);
    const px = unie(0);
    for (let x = 0; x < LARGEUR; x++) px[x] = 0xff0000; // première ligne source
    const p = rendrePixels(px, e)!;
    expect(p[0]).toBeGreaterThan(0); // haut de la première cellule : du rouge
    const bas = (e.h * 2 - 1) * e.l * 4;
    expect([...p.slice(bas, bas + 3)]).toEqual([0, 0, 0]);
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

  it("déplace par la position : ZQSD en AZERTY, WASD en QWERTY", () => {
    // La touche physique KeyW porte « z » en AZERTY et « w » en QWERTY.
    expect(deplacementDoom({ code: "KeyW" })).toBe(DEPLACEMENT);
    expect(deplacementDoom({ code: "KeyA" })).toBe(DEPLACEMENT + 1);
    expect(deplacementDoom({ code: "KeyS" })).toBe(DEPLACEMENT + 2);
    expect(deplacementDoom({ code: "KeyD" })).toBe(DEPLACEMENT + 3);
    expect(deplacementDoom({ code: "KeyE" })).toBeNull();
    expect(deplacementDoom({ code: "ArrowUp" })).toBeNull();
    // La lettre part toujours à côté : les codes de triche restent tapables.
    expect(toucheDoom({ code: "KeyW", key: "z" })).toBe(122);
    // Aucun code de touche du moteur n'atteint la plage des déplacements.
    expect(toucheDoom({ code: "Backspace", key: "Backspace" })).toBeLessThan(DEPLACEMENT);
  });

  it("laisse passer ce que le moteur ne connaît pas", () => {
    expect(toucheDoom({ code: "F5", key: "F5" })).toBeNull();
    expect(toucheDoom({ code: "KeyE", key: "é" })).toBeNull();
    expect(toucheDoom({ code: "MetaLeft", key: "Meta" })).toBeNull();
  });
});
