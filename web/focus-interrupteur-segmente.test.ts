// `.modal input:focus { outline: none }` exclut radios et cases à cocher : il
// écraserait l'anneau `:focus-visible` global des interrupteurs segmentés et
// des cases RDP (WCAG 2.4.7). Ces tests lisent le CSS de index.html et exigent
// cette exclusion et un anneau sur la pastille d'une radio focalisée.
//
// On analyse le texte du bloc <style> plutôt que le CSSOM de jsdom : rrweb-cssom
// abandonne en silence toute règle à `:not(a, b)` (niveau 4), la forme de notre
// exclusion. L'anneau affiché est vérifié aussi par e2e/specs/a11y.spec.js.
import { describe, it, expect } from "vitest";
import indexHtml from "./index.html?raw";

/** Le texte de la feuille de style inline de index.html. */
function css(): string {
  const bloc = indexHtml.match(/<style>([\s\S]*?)<\/style>/);
  if (!bloc) throw new Error("aucun bloc <style> dans index.html");
  return bloc[1];
}

/** Les groupes de sélecteurs (le texte avant `{`) de chaque règle du CSS. */
function selecteurs(source: string): string[] {
  return [...source.matchAll(/([^{}]*)\{/g)]
    .map((m) => m[1].replace(/\/\*[\s\S]*?\*\//g, "").trim())
    .filter(Boolean);
}

describe("Focus clavier des interrupteurs segmentés et des cases de la modale", () => {
  const regles = selecteurs(css());

  it("la règle qui coupe l'anneau des champs de la modale exclut radios et cases", () => {
    // Sans cette exclusion, l'`outline: none` retirerait aussi le focus-visible
    // des radios cachées et des cases à cocher visibles.
    const coupures = regles.filter((s) => /\.modal\s+input\b/.test(s) && /:focus\b/.test(s));
    expect(coupures.length).toBeGreaterThan(0);
    for (const s of coupures) {
      expect(s).toContain('[type="radio"]');
      expect(s).toContain('[type="checkbox"]');
    }
  });

  it("une pastille de l'interrupteur segmenté montre le focus clavier", () => {
    // C'est la règle qui rend visible la tabulation sur SSH/RDP/… : sans elle,
    // la radio étant 0×0 et opacity 0, aucun indicateur n'apparaîtrait.
    const anneau = regles.some((s) =>
      /\.auth-switch\s+\.radio:has\(input:focus-visible\)/.test(s),
    );
    expect(anneau).toBe(true);
  });
});
