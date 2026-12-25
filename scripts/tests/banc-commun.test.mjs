// La bibliothèque commune du banc de mesures (e2e/banc/commun.js) : ses
// statistiques, son relevé de processus et son format de résultat. Le banc n'a
// pas d'assertion sur les chiffres qu'il mesure ; ce qu'il calcule, lui, doit
// être juste, sans quoi le comparateur juge sur du faux.
import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  stats, pente, arbreDeProcessus, releveProcessus,
  nouveauResultat, ajouter, ecrireResultat, lireResultat, lireBandeau, verser, mesuresPerdues,
} from "../../e2e/banc/commun.js";

test("stats : médiane, quartiles, bornes", () => {
  const s = stats([5, 1, 3, 2, 4]);
  assert.equal(s.n, 5);
  assert.equal(s.mediane, 3);
  assert.equal(s.p25, 2);
  assert.equal(s.p75, 4);
  assert.equal(s.min, 1);
  assert.equal(s.max, 5);
});

test("stats : une liste vide n'a pas de statistiques, les null sont ignorés", () => {
  assert.equal(stats([]), null);
  assert.equal(stats([null, null]), null);
  assert.equal(stats([null, 2]).n, 1);
});

test("pente : moindres carrés en unités par heure", () => {
  assert.equal(pente([{ t: 0, v: 100 }, { t: 3600, v: 110 }]), 10);
  assert.equal(pente([{ t: 0, v: 5 }, { t: 1800, v: 5 }, { t: 3600, v: 5 }]), 0);
  assert.equal(pente([]), null);
  assert.equal(pente([{ t: 0, v: 1 }]), null);
});

test("ajouter concatène les échantillons d'une même clé", () => {
  const r = nouveauResultat({ reference: "HEAD", commit: "abc", plateforme: "linux" });
  ajouter(r, "frappe/echo-1-session", { unite: "ms", sens: "bas" }, [1, 2]);
  ajouter(r, "frappe/echo-1-session", { unite: "ms", sens: "bas" }, [3]);
  assert.deepEqual(r.metriques["frappe/echo-1-session"], { unite: "ms", sens: "bas", echantillons: [1, 2, 3] });
});

test("un résultat écrit puis relu est identique", () => {
  const dossier = mkdtempSync(join(tmpdir(), "avash-banc-test-"));
  try {
    const r = nouveauResultat({ reference: "v1.2.3", commit: "9a9b303", plateforme: "linux" });
    ajouter(r, "bureau/fps-mire", { unite: "i/s", sens: "haut" }, [25, 24, 25]);
    r.absents.push("charge/memoire-30 : onglet jamais ouvert");
    const chemin = join(dossier, "r.json");
    ecrireResultat(r, chemin);
    assert.deepEqual(lireResultat(chemin), r);
  } finally {
    rmSync(dossier, { recursive: true, force: true });
  }
});

test("relevé d'un processus disparu : rien de mesuré, pas un zéro", async () => {
  assert.deepEqual(await releveProcessus([999999999]), { memoireMo: null, processeurS: null, vivants: 0 });
});

test("relevé du processus courant : vivant, avec de la mémoire", async () => {
  const r = await releveProcessus([process.pid]);
  assert.equal(r.vivants, 1);
  assert.ok(r.memoireMo > 0, `mémoire ${r.memoireMo}`);
  assert.ok(r.processeurS >= 0, `processeur ${r.processeurS}`);
});

test("l'arbre de processus contient la racine et ses enfants", async () => {
  const enfant = spawn(process.execPath, ["-e", "setTimeout(() => {}, 5000)"], { stdio: "ignore" });
  try {
    await new Promise((res) => setTimeout(res, 300));
    const arbre = await arbreDeProcessus(process.pid);
    assert.ok(arbre.includes(process.pid));
    assert.ok(arbre.includes(enfant.pid), `enfant ${enfant.pid} absent de ${arbre}`);
  } finally {
    enfant.kill();
  }
});

/** `debitLisible` de web/filters.ts, prise dans sa source : le module entier
 *  tire l'interface avec lui. Un format qui change se voit donc ici. */
async function debitLisible() {
  const source = readFileSync(new URL("../../web/filters.ts", import.meta.url), "utf8");
  const debut = source.indexOf("const UNITES_BINAIRES");
  const fonction = source.indexOf("export function debitLisible");
  assert.ok(debut >= 0 && fonction > debut, "debitLisible a bougé dans web/filters.ts");
  const js = stripTypeScriptTypes(source.slice(debut, source.indexOf("\n}\n", fonction) + 3));
  return (await import(`data:text/javascript,${encodeURIComponent(js)}`)).debitLisible;
}

test("bandeau du bureau : lu tel que l'interface l'écrit, dans les deux langues", async () => {
  const debit = await debitLisible();
  for (const langue of ["fr", "en"]) {
    for (const [kio, mo] of [[0, 0], [512, 0.5], [25_600, 25], [2 * 1024 * 1024, 2048]]) {
      const b = lireBandeau(`30 fps · ${debit(kio, langue)} · 12 ms`);
      assert.deepEqual(b, { fps: 30, moParS: mo, ms: 12 }, `${kio} Kio/s en ${langue}`);
    }
  }
});

test("bandeau du bureau : vide ou illisible, aucune valeur", () => {
  for (const texte of ["", "30 images · 8 Mo/s · 12 ms", "30 fps · beaucoup · 12 ms"]) assert.equal(lireBandeau(texte), null, texte);
});

test("verser : une série sans aucune valeur est consignée comme non mesurée", () => {
  const dossier = mkdtempSync(join(tmpdir(), "avash-banc-test-"));
  const avant = process.env.BANC_SORTIE;
  process.env.BANC_SORTIE = join(dossier, "r.json");
  try {
    verser("bureau/fps-mire", { unite: "i/s", sens: "haut" }, []);
    verser("bureau/fps-mire", { unite: "i/s", sens: "haut" }, [null]);
    verser("demarrage/dcl", { unite: "ms", sens: "bas" }, [null, 12]);
    const r = lireResultat(process.env.BANC_SORTIE);
    assert.deepEqual(r.absents, ["bureau/fps-mire : aucune valeur relevée"]);
    assert.deepEqual(r.metriques["demarrage/dcl"].echantillons, [null, 12]);
    assert.deepEqual(mesuresPerdues(r), ["bureau/fps-mire"]);
    // Relevée à une autre répétition, elle n'est pas perdue.
    verser("bureau/fps-mire", { unite: "i/s", sens: "haut" }, [12]);
    const complet = lireResultat(process.env.BANC_SORTIE);
    assert.deepEqual(mesuresPerdues(complet), []);
    // Contre la base : une répétition perdue sur trois passe, deux non, une
    // métrique jamais versée non plus.
    const serie = (n) => ajouter(nouveauResultat({ reference: "x", commit: "c", plateforme: "linux" }), "a/b", { unite: "ms", sens: "bas" }, Array(n).fill(1));
    assert.deepEqual(mesuresPerdues(serie(2), serie(3)), []);
    assert.deepEqual(mesuresPerdues(serie(1), serie(3)), ["a/b"]);
    assert.deepEqual(mesuresPerdues(complet, serie(3)), ["a/b"]);
  } finally {
    if (avant === undefined) delete process.env.BANC_SORTIE; else process.env.BANC_SORTIE = avant;
    rmSync(dossier, { recursive: true, force: true });
  }
});
