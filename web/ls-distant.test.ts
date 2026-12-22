// Les colonnes du panneau de fichiers se lisent comme celles de `ls -lh`.
import { describe, expect, it } from "vitest";
import { dateLs, droitsLs, tailleLs } from "./filters";

describe("droits", () => {
  it.each([
    [0o040755, "drwxr-xr-x"], [0o100644, "-rw-r--r--"], [0o120777, "lrwxrwxrwx"],
    [0o104755, "-rwsr-xr-x"], [0o102644, "-rw-r-Sr--"], [0o041777, "drwxrwxrwt"], [0o020620, "crw--w----"],
  ])("%o", (mode, attendu) => expect(droitsLs(mode)).toBe(attendu));

  it("vides quand le serveur ne les donne pas", () => {
    expect(droitsLs(null)).toBe("");
    expect(droitsLs(undefined)).toBe("");
  });
});

describe("taille", () => {
  it.each([[0, "0"], [812, "812"], [1024, "1,0K"], [2100, "2,1K"], [244_600, "239K"], [1_048_000, "1,0M"], [5_368_709_120, "5,0G"]])(
    "%i", (octets, attendu) => expect(tailleLs(octets)).toBe(attendu));
  it("avec un point en anglais", () => expect(tailleLs(2100, "en")).toBe("2.1K"));
});

describe("date", () => {
  const maintenant = new Date(2026, 11, 22, 9, 0);
  const jourMois = new Intl.DateTimeFormat("fr", { day: "numeric", month: "short" });
  const le = (...a: [number, number, number, number, number]) => new Date(...a).getTime() / 1000;

  it("l'heure le jour même, le jour dans l'année, l'année au-delà", () => {
    expect(dateLs(le(2026, 11, 22, 7, 5), maintenant, jourMois)).toBe("07:05");
    expect(dateLs(le(2026, 11, 18, 7, 5), maintenant, jourMois)).toBe("18 déc.");
    expect(dateLs(le(2024, 2, 3, 7, 5), maintenant, jourMois)).toBe("2024");
    expect(dateLs(null, maintenant, jourMois)).toBe("");
  });
});
