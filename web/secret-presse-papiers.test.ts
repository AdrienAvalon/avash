// Revue finale de la phase 1 du journal des sessions : la phrase forte copiée
// restait dans le presse-papiers. Elle en part après 45 s, sans toucher à ce
// que l'utilisateur a copié entre-temps.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";

const presse = vi.hoisted(() => {
  const p = { contenu: "", readText: vi.fn(), writeText: vi.fn() };
  p.readText.mockImplementation(() => Promise.resolve(p.contenu));
  p.writeText.mockImplementation((t: string) => {
    p.contenu = t;
    return Promise.resolve();
  });
  return p;
});
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: presse.readText, writeText: presse.writeText }));

import { copierSecretPuisEffacer } from "./secret-presse-papiers";

describe("phrase forte copiée", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    presse.contenu = "";
  });
  afterEach(() => vi.useRealTimers());

  it("quitte le presse-papiers après 45 s", async () => {
    copierSecretPuisEffacer("cheval-agrafe-pile-correcte");
    await vi.advanceTimersByTimeAsync(0);
    expect(presse.contenu).toBe("cheval-agrafe-pile-correcte");
    await vi.advanceTimersByTimeAsync(44_000);
    expect(presse.contenu).toBe("cheval-agrafe-pile-correcte");
    await vi.advanceTimersByTimeAsync(1_000);
    expect(presse.contenu).toBe("");
  });

  it("n'efface pas ce que l'utilisateur a copié depuis", async () => {
    copierSecretPuisEffacer("cheval-agrafe-pile-correcte");
    await vi.advanceTimersByTimeAsync(0);
    presse.contenu = "autre chose";
    await vi.advanceTimersByTimeAsync(45_000);
    expect(presse.contenu).toBe("autre chose");
  });
});
