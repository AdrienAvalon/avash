// @vitest-environment jsdom
// Au démarrage, `ensureFontLoaded` ne charge que la graisse régulière : la
// grasse, que seul le terminal utilise, attend le premier terminal, qui
// l'attend avant de mesurer ses caractères.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";

vi.mock("./main", () => ({ renderHosts: vi.fn() }));

const charges: string[] = [];

beforeAll(() => {
  window.matchMedia = ((): MediaQueryList =>
    ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }) as unknown as MediaQueryList) as typeof window.matchMedia;
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { load: (f: string) => { charges.push(f); return Promise.resolve([]); }, ready: Promise.resolve() },
  });
});

// Chaque cas part d'un module neuf et d'une liste vide : `theme.ts` retient ce
// qu'il a déjà chargé, et l'ordre des cas ne doit rien décider.
beforeEach(() => {
  vi.resetModules();
  charges.length = 0;
});

describe("chargement des polices", () => {
  it("l_accueil_ne_charge_que_la_graisse_reguliere", async () => {
    const { ensureFontLoaded } = await import("./theme");
    await ensureFontLoaded();
    expect(charges.some((f) => f.startsWith("400"))).toBe(true);
    expect(charges.some((f) => f.startsWith("600"))).toBe(false);
  });

  it("la_graisse_grasse_vient_avec_le_premier_terminal", async () => {
    const { ensureFontLoaded, ensureGrasseChargee } = await import("./theme");
    await ensureFontLoaded();
    await ensureGrasseChargee();
    await ensureGrasseChargee();
    expect(charges.filter((f) => f.startsWith("600"))).toHaveLength(1);
  });
});
