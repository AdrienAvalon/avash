// @vitest-environment jsdom
// Rejeu des sessions enregistrées dans un vrai pty (correctif de la 0.18.1,
// corpus des commandes de base demandé par le mainteneur le 30 novembre
// 2026). `scripts/enregistrer-rejeu.py` garde les frappes et la sortie d'un
// vrai shell ; ce test les rejoue dans un vrai xterm et le vrai capteur du
// front, et note les commandes et les codes là où le capteur les note. Le
// fichier de rejeu du cœur (`crates/avash/src/journal/doc/rejeux/`) doit
// porter exactement ces `cmd` et ces `exit` : les tests Rust du modèle
// rejouent alors ce que l'application aurait écrit au journal, et non une
// supposition sur le front.
//
// Pour réécrire un fichier après un nouvel enregistrement :
// `AVASH_REJEUX_ECRIRE=1 npx vitest run journal-rejeux`.
import { afterEach, describe, expect, it, vi } from "vitest";
import { Terminal } from "@xterm/xterm";
import { CapteurCommandes } from "./journal-capteur";

/** Le système de fichiers de Node, sous Vitest : le front n'a pas ses types,
 *  et le dossier des rejeux est hors de la racine que Vite sert. */
type Fs = {
  readdirSync(chemin: string): string[];
  readFileSync(chemin: string, codage: "utf8"): string;
  writeFileSync(chemin: string, d: string): void;
};
const fs = (await import(/* @vite-ignore */ `node:${"fs"}`)) as Fs;
const node = (globalThis as unknown as { process: { cwd(): string; env: Record<string, string | undefined> } }).process;
/** Vitest tourne depuis `web/`. */
const DOSSIER = `${node.cwd()}/../crates/avash/src/journal/doc/rejeux/`;
/** Les sessions rejouées par le capteur : le corpus, tous shells, et les
 *  commandes tapées en avance (ticket #221). */
const FICHIERS = fs.readdirSync(DOSSIER).filter((n) => /^(corpus|avance)-.*\.json$/.test(n)).sort();
/** Le mode réécriture : la variable d'environnement de Node. */
const environnement = node.env;

type Evenement = [string, string | number];

/** Le temps simulé entre deux événements : un shell local répond vite, et le
 *  capteur attend l'écho au plus 1,5 s. */
const PAS_MS = 20;

async function rejouer(evenements: Evenement[], cols: number): Promise<Evenement[]> {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  const term = new Terminal({ cols, rows: 30, allowProposedApi: true, scrollback: 5000 });
  const sortie: Evenement[] = [];
  const capteur = new CapteurCommandes(
    term,
    (c) => sortie.push(["c", c]),
    (code) => sortie.push(["x", code]),
    () => true,
  );
  try {
    for (const [genre, donnee] of evenements) {
      if (genre === "c" || genre === "x") continue;
      sortie.push([genre, donnee]);
      if (genre === "o") {
        let ecrit = false;
        term.write(String(donnee), () => {
          ecrit = true;
        });
        while (!ecrit) await vi.advanceTimersByTimeAsync(1);
      } else {
        capteur.frappe(String(donnee));
      }
      await vi.advanceTimersByTimeAsync(PAS_MS);
    }
    await vi.advanceTimersByTimeAsync(2000);
    capteur.vider();
  } finally {
    capteur.dispose();
    term.dispose();
    vi.useRealTimers();
  }
  return sortie;
}

function ecrireFichier(chemin: string, evenements: Evenement[]): void {
  fs.writeFileSync(chemin, `[\n${evenements.map((e) => JSON.stringify(e)).join(",\n")}\n]\n`);
}

describe("rejeu des sessions enregistrées : le capteur note ce que le fichier dit", () => {
  afterEach(() => vi.useRealTimers());

  it("le corpus existe pour chaque shell", () => {
    expect(FICHIERS).toEqual(expect.arrayContaining(["corpus-bash.json", "corpus-zsh.json", "corpus-fish.json", "corpus-pwsh.json", "corpus-cmd.json"]));
    expect(FICHIERS).toEqual(expect.arrayContaining(["avance-bash.json", "avance-bash-nu.json", "avance-zsh.json", "avance-fish.json"]));
  });

  for (const nom of FICHIERS) {
    it(`${nom} : mêmes commandes et mêmes codes, aux mêmes places`, async () => {
      const chemin = DOSSIER + nom;
      const lu = JSON.parse(fs.readFileSync(chemin, "utf8")) as Evenement[];
      // Les sessions Windows (ConPTY) sont enregistrées à 120 colonnes,
      // celles des shells Unix à 100.
      const cols = nom.includes("pwsh") || nom.includes("cmd") ? 120 : 100;
      const rejoue = await rejouer(lu, cols);
      if (environnement.AVASH_REJEUX_ECRIRE === "1") {
        ecrireFichier(chemin, rejoue);
        return;
      }
      expect(rejoue.filter(([g]) => g === "c" || g === "x")).toEqual(lu.filter(([g]) => g === "c" || g === "x"));
      expect(rejoue).toEqual(lu);
    }, 60000);
  }
});
