// Cohérence des libellés : vouvoiement partout, un seul terme pour
// l'ordinateur local, « journal des sessions » (« session log » en anglais). Ce garde tient
// le vocabulaire retenu pour tout nouveau message.
import { describe, it, expect } from "vitest";
import { FR, EN } from "./i18n";

const fautifs = (dico: Record<string, string>, motif: RegExp) =>
  Object.entries(dico).filter(([, v]) => motif.test(v)).map(([k]) => k);

describe("vocabulaire de l'interface", () => {
  it("le français vouvoie partout", () => {
    // Pronoms de la deuxième personne du singulier, puis impératifs au
    // singulier à refuser. Bornes en \p{L} : \b ne
    // connaît pas les lettres accentuées (« hôtes » finirait par « tes »).
    expect(fautifs(FR, /(?<!\p{L})((tu|te|toi|ton|ta|tes)(?!\p{L})|t['’])/iu)).toEqual([]);
    // Formes sans ambiguïté, puis formes à pronom accolé : « garde »,
    // « réessaie » ou « choisis » seuls peuvent être une troisième personne
    // ou un participe (« Avash réessaie », « les fichiers choisis »).
    const imperatifs =
      /(?<!\p{L})((coche|décoche|saisis|clique|glisse|relis|utilise|recommence|attends|reviens|rafraîchis|définis|affine|libère|reconnecte|corrige|donne|recharge|pense)(?!\p{L})|(garde|note|copie|crée|retire|redémarre|importe|rends|vérifie|change|colle|installe|reconnecte)-(le|la|les|en|toi|lui|moi)(?!\p{L}))/iu;
    expect(fautifs(FR, imperatifs)).toEqual([]);
  });

  it("l'ordinateur de l'utilisateur est « cet ordinateur » ou « votre ordinateur »", () => {
    // Un nom d'hôte dans une invite ou un chemin n'est pas de la prose.
    const nomsDHote = ["invite-qui", "chemin-poste"];
    expect(fautifs(FR, /\bpostes?\b|\b(cette|votre) machine\b/i).filter((k) => !nomsDHote.includes(k))).toEqual([]);
    expect(fautifs(EN, /\b(this|your) machine\b/i)).toEqual([]);
  });

  it("le journal chiffré s'appelle « journal des sessions », « session log » en anglais", () => {
    expect(fautifs(FR, /journal de session\b/i)).toEqual([]);
    expect(fautifs(EN, /session journals?/i)).toEqual([]);
  });

  it("pas de tiret cadratin dans les libellés français", () => {
    // La typographie française du projet n'en emploie pas ; deux-points,
    // parenthèses ou phrase à part.
    expect(fautifs(FR, /—/)).toEqual([]);
  });

  it("on importe des hôtes : « session » reste le mot de PuTTY et de MobaXterm", () => {
    expect(FR["importer-des-sessions"]).toBe("Importer des hôtes");
    expect(EN["importer-des-sessions"]).toBe("Import hosts");
  });
});
