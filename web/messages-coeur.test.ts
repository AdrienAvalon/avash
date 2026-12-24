// @vitest-environment jsdom
// Les messages du cœur, écrits en français par le Rust, dans la langue de
// l'interface : inchangés en français, traduits en anglais sans jamais toucher
// au contenu d'un trou.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { nettoyerMarqueurs, raisonDesCles } from "./filters";
import { setLangue } from "./i18n";
import { diagnosticCoeur, messageCoeur, messageNomme } from "./messages-coeur";
import { CONTEXTES, MESSAGES } from "./messages-coeur-en";

const TOUTES = Object.entries({ ...CONTEXTES, ...MESSAGES });

beforeEach(() => setLangue("en"));
afterEach(() => setLangue("fr"));

describe("en français", () => {
  it("rend chaque texte à l'octet près", () => {
    setLangue("fr");
    for (const texte of [...TOUTES.map(([cle]) => cle), "", "  é \u0000\r\n[AVASH_ANNULE] ", "Lecture de /a : b"]) {
      expect(messageCoeur(texte)).toBe(texte);
      expect(messageNomme(texte)).toBe(texte);
      expect(diagnosticCoeur(texte)).toBe(texte);
    }
    expect(messageCoeur(new Error("Transfert annulé."))).toBe("Error: Transfert annulé.");
  });
});

describe("en anglais", () => {
  it("traduit une phrase simple, et une phrase à trous", () => {
    expect(messageCoeur("Transfert annulé.")).toBe("Transfer cancelled.");
    expect(messageCoeur(new Error("Transfert annulé."))).toBe("Error: Transfer cancelled.");
    expect(messageCoeur("Le trousseau du système ne répond pas (Unlock dismissed). Les mots de passe mémorisés ne peuvent pas être relus : saisissez-les."))
      .toBe("The system keyring is not responding (Unlock dismissed). Saved passwords cannot be read: type them in.");
  });

  it("traduit chaque maillon d'un message enchaîné, et garde la cause du système", () => {
    expect(messageCoeur("Connexion SSH à srv:22 via le rebond: Le rebond n'a pas pu joindre srv:22: Connection refused (os error 111)"))
      .toBe("SSH connection to srv:22 through the jump host: The jump host could not reach srv:22: Connection refused (os error 111)");
    expect(messageCoeur("Hôte modifié, mais le mot de passe mémorisé n'a pas pu être déplacé : Lecture dans le trousseau impossible : locked"))
      .toBe("Host updated, but the saved password could not be moved: Could not read from the keyring: locked");
  });

  it("garde les marqueurs, et traduit les raisons d'une clé qui n'a pas servi", () => {
    const brut = "[AVASH_PASSWORD_REFUSED] Authentification échouée pour jean.dupont. Le serveur propose encore : password. (la clé /k (1)/a a une phrase de passe : chargez-la dans l'agent SSH (ssh-add) ; la clé /k/b n'a pas pu être utilisée : format)";
    const raisons = "he key /k (1)/a has a passphrase: load it into the SSH agent (ssh-add); the key /k/b could not be used: format";
    expect(messageCoeur(brut)).toBe(`[AVASH_PASSWORD_REFUSED] Authentication failed for jean.dupont. The server still offers: password. (t${raisons})`);
    expect(nettoyerMarqueurs(messageCoeur(brut))).toMatch(/^Authentication failed for jean\.dupont\./);
    expect(raisonDesCles(brut, messageCoeur)).toBe(`T${raisons}`);
  });

  it("laisse un message inconnu tel quel", () => {
    for (const texte of ["", "Permission denied (os error 13)", "Une phrase que personne n'a écrite.", "Mot de passe vide", "Transfert annulé. Ou pas."]) {
      expect(messageCoeur(texte)).toBe(texte);
    }
  });

  it("traduit un bilan de transfert, le chemin et les noms intacts", () => {
    expect(messageCoeur("/r/conf (12 octets) ; 3 lien(s) ou fichier(s) spécial(aux) non copié(s) : a, $&"))
      .toBe("/r/conf (12 bytes); 3 link(s) or special file(s) not copied: a, $&");
    expect(messageCoeur("/r/conf ; 2 élément(s) laissé(s), accès refusé ou disparu(s) : a, b"))
      .toBe("/r/conf; 2 item(s) skipped, access denied or gone: a, b");
  });

  it("ne lit un nom en tête de ligne que là où l'on en attend un", () => {
    expect(messageNomme("a : b.txt : incomplet, 3 octets reçus sur 10")).toBe("a : b.txt: incomplete, 3 bytes received out of 10");
    expect(messageNomme("f : taille inconnue")).toBe("f: unknown size");
    // Sans cela, un texte de serveur finirait par passer pour une phrase du cœur.
    expect(messageCoeur("Permission denied: f : taille inconnue")).toBe("Permission denied: f : taille inconnue");
  });

  it("traduit le diagnostic d'un bureau, causes comprises, sans changer le nombre de lignes", () => {
    const diag = "connecté : 1280x800\nautre ligne\nError: fin de la séquence de connexion\n\nCaused by:\n    0: lecture PDU\n    1: early eof\n";
    expect(diagnosticCoeur(diag)).toBe("connected: 1280x800\nautre ligne\nError: end of the connection sequence\n\nCaused by:\n    0: reading a PDU\n    1: early eof\n");
    const change = `Error: ${Object.keys(MESSAGES).find((c) => c.startsWith("Le certificat de {} a changé."))!.replaceAll("{}", "srv:3389")}`;
    expect(diagnosticCoeur(change)).toContain("The certificate of srv:3389 has changed.");
    expect(diagnosticCoeur(change).split("\n")).toHaveLength(change.split("\n").length);
  });
});

/** Remplit les trous d'une entrée : la phrase française, la traduction
 *  attendue, et les valeurs posées dans les trous libres. */
function remplir([cle, traduction]: [string, string], libre: (n: number) => string): { fr: string; en: string; libres: string[] } {
  const exemples: Record<string, [string, string]> = {
    n: ["7", "7"], h: ["srv", "srv"], p: ["/a/b", "/a/b"], d: ["", ""], M: ["", ""],
    m: ["[AVASH_ESSAI]", "[AVASH_ESSAI]"], s: ["Mot de passe vide.", "Empty password."],
  };
  const valeurs: [string, string][] = [];
  const libres: string[] = [];
  let rang = 0;
  const accolades = (s: string) => s.replaceAll("{{", "{").replaceAll("}}", "}");
  const en = traduction.replace(/\{(\d*)(?::([a-zA-Z]))?\}/g, (_, n: string, genre: string | undefined) => {
    const i = n === "" ? rang : Number(n);
    rang++;
    const v: [string, string] = genre ? exemples[genre] : [libre(i), libre(i)];
    if (!genre) libres.push(v[0]);
    valeurs[i] = v;
    return v[1];
  });
  let k = 0;
  return { fr: accolades(cle.replace(/\{\}/g, () => valeurs[k++][0])), en: accolades(en), libres };
}

describe("chaque entrée du dictionnaire", () => {
  it("se retrouve dans sa phrase et rend sa traduction", () => {
    const ecarts = TOUTES.map((e) => remplir(e, (n) => `val${n}`))
      .map(({ fr, en }) => ({ fr, en, lu: messageNomme(fr) }))
      .filter(({ en, lu }) => lu !== en);
    expect(ecarts).toEqual([]);
  });

  // Un nom de fichier, un texte de serveur : jamais modifié, même quand il
  // porte une phrase du cœur, un marqueur, un séparateur ou les signes que
  // `String.replace` interpréterait.
  it.each([
    "Mot de passe vide.",
    "a: Mot de passe vide.",
    "a : Lecture de /b : c",
    "$& $1 $` $' $$ {} {0} {e}",
    "[AVASH_HOST_KEY_CHANGED] x",
    "», ({}) « ; 3 lien(s) .",
    "x\n\nCaused by:\n    Mot de passe vide.",
    " (la clé /a a une phrase de passe : chargez-la dans l'agent SSH (ssh-add))",
  ])("ne touche pas au contenu de ses trous : %j", (hostile) => {
    // Un contexte n'arrive jamais seul : sa cause le suit.
    const abimes = TOUTES.map((e) => ({ ...remplir(e, () => hostile), cause: e[0] in CONTEXTES ? ": refus" : "" }))
      .map(({ fr, libres, cause }) => ({ fr: fr + cause, libres, lu: messageCoeur(fr + cause) }))
      .filter(({ libres, lu }) => lu.split(hostile).length - 1 < libres.length);
    expect(abimes).toEqual([]);
  });
});

describe("un long texte de serveur", () => {
  const LONG = 100 * 1024;
  it.each([
    ["sans séparateur", "x".repeat(LONG)],
    ["fait d'espaces", " ".repeat(LONG)],
    ["fait de séparateurs", " : ".repeat(LONG / 3)],
    ["fait de contextes", "Lecture distante: ".repeat(LONG / 18)],
    ["fait de raisons", " ; 3 lien(s) ou fichier(s) spécial(aux) non copié(s) : a".repeat(LONG / 56)],
    ["fait de guillemets", "« a » ".repeat(LONG / 6)],
    ["fait de lignes", "Error: a\n".repeat(LONG / 9)],
  ])("%s ne bloque pas l'interface", (_, long) => {
    const debut = performance.now();
    for (const texte of [long, `/a${long}`, `Lecture de ${long}`, `Le serveur a refusé la connexion. Il dit : « ${long} »`, `Un hôte « ${long}`]) {
      messageCoeur(texte);
      messageNomme(texte);
      diagnosticCoeur(texte);
    }
    // Quinze passages : large pour une machine de CI chargée, hors de portée
    // d'un retour arrière.
    expect(performance.now() - debut).toBeLessThan(3000);
    expect(messageCoeur(`Le serveur a refusé la connexion. Il dit : « ${long} »`)).toBe(`The server refused the connection. It says: “${long}”`);
  });
});
