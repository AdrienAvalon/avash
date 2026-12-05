// Passe de cohérence du 5 décembre 2026 (#203), après le retour du mainteneur
// sur les libellés : l'interface tutoyait presque partout mais vouvoyait dans
// six messages, disait « cette machine », « ta machine » et « ce poste » pour
// la même chose, « journal des sessions » et « journal de session », et, en
// anglais, « session journal » à côté de « session log ». Ce garde tient le
// vocabulaire retenu, pour qu'un nouveau message ne rouvre pas l'écart.
import { describe, it, expect } from "vitest";
import { FR, EN } from "./i18n";

const fautifs = (dico: Record<string, string>, motif: RegExp) =>
  Object.entries(dico).filter(([, v]) => motif.test(v)).map(([k]) => k);

describe("vocabulaire de l'interface", () => {
  it("le français tutoie partout", () => {
    expect(fautifs(FR, /\b(vous|votre|vos|veuillez)\b|[a-zéèê]{3,}ez\b/i)).toEqual([]);
  });

  it("l'ordinateur de l'utilisateur est « ce poste » ou « ton poste »", () => {
    expect(fautifs(FR, /\b(cette|ta) machine\b|\b(cet|ton) ordinateur\b/i)).toEqual([]);
    expect(fautifs(EN, /\b(this|your) machine\b/i)).toEqual([]);
  });

  it("le journal chiffré s'appelle « journal des sessions », « session log » en anglais", () => {
    expect(fautifs(FR, /journal de session\b/i)).toEqual([]);
    expect(fautifs(EN, /session journals?/i)).toEqual([]);
  });

  it("on importe des hôtes : « session » reste le mot de PuTTY et de MobaXterm", () => {
    expect(FR["importer-des-sessions"]).toBe("Importer des hôtes");
    expect(EN["importer-des-sessions"]).toBe("Import hosts");
  });
});
