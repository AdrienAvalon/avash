// La file d'envois au cœur : l'ordre d'arrivée de ce qui doit se suivre.
import { describe, expect, it, vi } from "vitest";

vi.mock("./etat", () => ({ state: { sessions: new Map() } }));

const { enFile } = await import("./journal-en-vol");

function differe() {
  let arriver!: () => void;
  let echouer!: (e: unknown) => void;
  const promesse = new Promise<void>((r, x) => {
    arriver = r;
    echouer = x;
  });
  return { promesse, arriver, echouer };
}

describe("file d'envois au cœur", () => {
  it("file vide : l'envoi part tout de suite", () => {
    const file = enFile();
    const envoi = vi.fn(() => Promise.resolve());
    void file(envoi);
    expect(envoi).toHaveBeenCalledTimes(1);
  });

  it("le suivant ne part qu'une fois le précédent arrivé", async () => {
    const file = enFile();
    const premier = differe();
    const second = vi.fn(() => Promise.resolve());
    void file(() => premier.promesse);
    const p = file(second);
    await Promise.resolve();
    expect(second).not.toHaveBeenCalled();
    premier.arriver();
    await p;
    expect(second).toHaveBeenCalledTimes(1);
  });

  it("un envoi qui échoue rend son échec, et ne retient pas le suivant", async () => {
    const file = enFile();
    const premier = differe();
    const second = vi.fn(() => Promise.resolve("arrivé"));
    const p1 = file(() => premier.promesse);
    const p2 = file(second);
    premier.echouer(new Error("disque plein"));
    await expect(p1).rejects.toThrow("disque plein");
    await expect(p2).resolves.toBe("arrivé");
  });

  it("un envoi qui lève au lieu de rendre une promesse est un échec comme un autre", async () => {
    const file = enFile();
    const p1 = file(() => {
      throw new Error("pont fermé");
    });
    await expect(p1).rejects.toThrow("pont fermé");
    await expect(file(() => Promise.resolve("suivant"))).resolves.toBe("suivant");
  });

  it("la file redevenue vide, l'envoi repart tout de suite", async () => {
    const file = enFile();
    await file(() => Promise.resolve());
    await Promise.resolve();
    const envoi = vi.fn(() => Promise.resolve());
    void file(envoi);
    expect(envoi).toHaveBeenCalledTimes(1);
  });
});
