// Liens OSC 8 : ouverts d'office quand le texte cliqué est leur adresse,
// confirmés (adresse montrée) sinon.
import { describe, it, expect, vi } from "vitest";
import { activerLien, lienSansSurprise, texteAffiche } from "./lien-terminal";

/** Un tampon d'une ligne par chaîne, comme celui d'xterm. */
function tampon(lignes: string[]) {
  return {
    buffer: {
      active: {
        getLine: (y: number) =>
          lignes[y] === undefined
            ? undefined
            : { translateToString: (_t: boolean, debut = 0, fin?: number) => lignes[y].slice(debut, fin) },
      },
    },
  } as never;
}

describe("liens du terminal", () => {
  it("le texte affiché se relit sous la plage du lien, sur plusieurs lignes", () => {
    const t = tampon(["voir https://exem", "ple.invalid/doc ici"]);
    expect(texteAffiche(t, { start: { x: 6, y: 1 }, end: { x: 15, y: 2 } })).toBe("https://exemple.invalid/doc");
    expect(texteAffiche(t, undefined)).toBeNull();
  });

  it("un texte égal à l'adresse n'est pas une surprise, un autre texte l'est", () => {
    expect(lienSansSurprise("https://exemple.invalid/doc", "https://exemple.invalid/doc/")).toBe(true);
    expect(lienSansSurprise("https://intranet.exemple.invalid/sso", "https://connexion.exemple.invalid/")).toBe(false);
    expect(lienSansSurprise(null, "https://exemple.invalid/")).toBe(false);
  });

  it("un lien dont le texte trompe n'est ouvert qu'après confirmation", async () => {
    const ouvrir = vi.fn();
    const confirmer = vi.fn(() => Promise.resolve(false));
    await activerLien("https://connexion.exemple.invalid/", "https://intranet.exemple.invalid/sso", { confirmer, ouvrir });
    expect(confirmer).toHaveBeenCalledWith("https://connexion.exemple.invalid/");
    expect(ouvrir).not.toHaveBeenCalled();
  });

  it("un lien dont le texte est l'adresse s'ouvre sans question", async () => {
    const ouvrir = vi.fn();
    const confirmer = vi.fn(() => Promise.resolve(false));
    await activerLien("https://exemple.invalid/doc", "https://exemple.invalid/doc", { confirmer, ouvrir });
    expect(confirmer).not.toHaveBeenCalled();
    expect(ouvrir).toHaveBeenCalledWith("https://exemple.invalid/doc");
  });
});
