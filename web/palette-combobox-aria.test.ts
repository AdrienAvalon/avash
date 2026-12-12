// La palette suit le motif combobox : #palette-input en role="combobox" piloté
// par aria-expanded, #palette-results en role="listbox" (ARIA exige ce parent
// pour des options, règle axe aria-required-parent), et aria-activedescendant
// vidé quand aucun hôte ne correspond (il pointerait sur une option retirée).
//
// On analyse ici le texte brut de index.html (balisage source) ; le câblage
// ARIA (aria-expanded, aria-activedescendant) se vérifie sur la vraie palette
// dans barre-laterale-reconciliee.dom.test.ts.
// L'analyse axe de la palette ouverte est faite en bout en bout
// (e2e/specs/axe.spec.js).
import { describe, it, expect } from "vitest";
import indexHtml from "./index.html?raw";

/** La balise ouvrante de l'élément d'id `id` dans index.html. */
function baliseParId(id: string): string {
  const m = indexHtml.match(new RegExp(`<[a-z]+\\b[^>]*\\bid="${id}"[^>]*>`));
  expect(m, `balise #${id} introuvable`).not.toBeNull();
  return m![0];
}

describe("La palette forme un combobox/listbox valide pour les lecteurs d'écran", () => {
  it("#palette-input est un combobox qui pilote #palette-results", () => {
    const input = baliseParId("palette-input");
    // Sans role="combobox" + aria-controls, les role="option" enfants sont
    // orphelins : axe rapporte aria-required-parent.
    expect(input, input).toMatch(/\brole="combobox"/);
    expect(input, input).toMatch(/\baria-autocomplete="list"/);
    expect(input, input).toMatch(/\baria-controls="palette-results"/);
    expect(input, input).toMatch(/\baria-expanded=/);
  });

  it("#palette-results est un listbox nommé", () => {
    const results = baliseParId("palette-results");
    expect(results, results).toMatch(/\brole="listbox"/);
    // Un nom accessible (via data-i18n-aria) pour que la liste soit annoncée.
    expect(results, results).toMatch(/\bdata-i18n-aria=/);
  });

  // aria-expanded et aria-activedescendant se vérifient sur la vraie palette,
  // dans barre-laterale-reconciliee.dom.test.ts : une expression régulière sur
  // le source passait aussi quand les deux valeurs étaient inversées.
});
