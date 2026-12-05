import { describe, expect, it } from "vitest";
import { cadrer, creerPrecedente, HAUTEUR, LARGEUR, versPixels } from "./doom-rendu";
import { DEPLACEMENT, deplacementDoom, toucheDoom } from "./doom-touches";

const unie = (couleur: number) => new Uint32Array(LARGEUR * HAUTEUR).fill(couleur);

describe("hôte doom : cadre de l'image", () => {
  it("prend le plus grand rectangle 4:3, centré", () => {
    // Surface large : la hauteur limite.
    expect(cadrer(1600, 900)).toEqual({ gauche: 200, haut: 0, largeur: 1200, hauteur: 900 });
    // Surface étroite : la largeur limite.
    expect(cadrer(800, 1000)).toEqual({ gauche: 0, haut: 200, largeur: 800, hauteur: 600 });
  });

  it("ne déborde jamais de la surface, même minuscule ou pas encore mesurée", () => {
    for (const [l, h] of [[1, 1], [2, 1], [5, 400], [3000, 2], [0, 0], [Number.NaN, 300], [-4, -4]] as const) {
      const c = cadrer(l, h);
      expect(c.largeur).toBeGreaterThanOrEqual(1);
      expect(c.hauteur).toBeGreaterThanOrEqual(1);
      expect(c.gauche).toBeGreaterThanOrEqual(0);
      expect(c.haut).toBeGreaterThanOrEqual(0);
      if (l >= 2 && h >= 2) {
        expect(c.gauche + c.largeur).toBeLessThanOrEqual(l);
        expect(c.haut + c.hauteur).toBeLessThanOrEqual(h);
      }
    }
  });
});

describe("hôte doom : image en pixels", () => {
  it("rend l'image entière, opaque, à sa taille d'origine", () => {
    const p = versPixels(unie(0x102030), creerPrecedente());
    expect(p?.length).toBe(LARGEUR * HAUTEUR * 4);
    expect([...p!.slice(0, 4)]).toEqual([16, 32, 48, 255]);
    expect([...p!.slice(-4)]).toEqual([16, 32, 48, 255]);
  });

  it("rend la première image même noire, puis rien tant qu'elle ne change pas", () => {
    const prec = creerPrecedente();
    expect(versPixels(unie(0), prec)).not.toBeNull();
    expect(versPixels(unie(0), prec)).toBeNull();
    const px = unie(0);
    px[LARGEUR * HAUTEUR - 1] = 1;
    expect(versPixels(px, prec)).not.toBeNull();
    expect(versPixels(px, prec)).toBeNull();
  });

  it("garde chaque pixel à sa place, sans mélange avec ses voisins", () => {
    const px = unie(0);
    px[0] = 0xff0000;
    px[1] = 0x00ff00;
    px[LARGEUR] = 0x0000ff; // premier pixel de la deuxième ligne
    const p = versPixels(px, creerPrecedente())!;
    expect([...p.slice(0, 8)]).toEqual([255, 0, 0, 255, 0, 255, 0, 255]);
    expect([...p.slice(LARGEUR * 4, LARGEUR * 4 + 4)]).toEqual([0, 0, 255, 255]);
    expect([...p.slice(8, 12)]).toEqual([0, 0, 0, 255]);
  });

  it("ignore l'octet de poids fort des pixels", () => {
    const prec = creerPrecedente();
    expect([...versPixels(unie(0xff102030), prec)!.slice(0, 4)]).toEqual([16, 32, 48, 255]);
    expect(versPixels(unie(0x00102030), prec)).toBeNull();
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

  it("déplace par la position, d'une seule main", () => {
    // La touche physique KeyW porte « z » en AZERTY et « w » en QWERTY.
    expect(deplacementDoom({ code: "KeyW" })).toBe(DEPLACEMENT); // avancer
    expect(deplacementDoom({ code: "KeyA" })).toBe(DEPLACEMENT + 1); // tourner à gauche
    expect(deplacementDoom({ code: "KeyS" })).toBe(DEPLACEMENT + 2); // reculer
    expect(deplacementDoom({ code: "KeyD" })).toBe(DEPLACEMENT + 3); // tourner à droite
    // Les deux touches au-dessus (A et E en AZERTY) : le pas de côté.
    expect(deplacementDoom({ code: "KeyQ" })).toBe(DEPLACEMENT + 4);
    expect(deplacementDoom({ code: "KeyE" })).toBe(DEPLACEMENT + 5);
    expect(deplacementDoom({ code: "KeyR" })).toBeNull();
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
