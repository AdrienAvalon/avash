// #192 (audit du 2 décembre 2026) : `t()` insérait ses variables sans les
// échapper. Il les échappe désormais (`&`, `<`, `>`, `"`, `'`), et la variante
// brute `tTexte()` sert à `textContent`, aux boîtes de dialogue et au
// terminal, où le navigateur n'interprète rien. Cette garde refuse que la
// variante brute nourrisse un puits HTML (`innerHTML`, `outerHTML`,
// `insertAdjacentHTML`, `document.write`) : là, seul `t()` est permis.
//
// Limite : la garde lit l'expression écrite dans le puits. Un `tTexte()`
// rangé d'abord dans une variable puis passé à `innerHTML` lui échappe ;
// c'est pourquoi le nom par défaut, `t()`, est le chemin sûr.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const WEB = new URL("../../web/", import.meta.url).pathname;

/** L'expression qui suit `debut` jusqu'à la fin de l'instruction (`;` au
 *  niveau zéro) ou de l'appel ouvert (`)` qui le ferme), chaînes et gabarits
 *  (avec leurs `${}`) compris. */
function expression(src, debut, dansUnAppel) {
  let prof = 0;
  const pile = [];
  for (let i = debut; i < src.length; i++) {
    const c = src[i];
    const haut = pile[pile.length - 1];
    if (haut === "`") {
      if (c === "\\") i++;
      else if (c === "`") pile.pop();
      else if (c === "$" && src[i + 1] === "{") { pile.push("${"); i++; }
      continue;
    }
    if (c === "\"" || c === "'") {
      let k = i + 1;
      while (k < src.length && src[k] !== c) k += src[k] === "\\" ? 2 : 1;
      i = k;
      continue;
    }
    if (c === "/" && src[i + 1] === "/") { i = src.indexOf("\n", i); if (i < 0) break; continue; }
    if (c === "`") pile.push("`");
    else if (c === "{") pile.push("{");
    else if (c === "}") { if (pile.length) pile.pop(); }
    else if (c === "(" || c === "[") prof++;
    else if (c === ")" || c === "]") {
      if (prof === 0 && dansUnAppel && !pile.length) return src.slice(debut, i);
      prof--;
    } else if (c === ";" && prof === 0 && !pile.length) return src.slice(debut, i);
  }
  return src.slice(debut);
}

/** Les puits HTML d'un source nourris par `tTexte(`, avec leur ligne. */
export function fuitesHtml(src) {
  const fuites = [];
  const puits = /\.(?:innerHTML|outerHTML)\s*\+?=(?!=)|\.insertAdjacentHTML\s*\(|document\.write(?:ln)?\s*\(/g;
  for (const m of src.matchAll(puits)) {
    const expr = expression(src, m.index + m[0].length, m[0].endsWith("("));
    if (/\btTexte\s*\(/.test(expr)) fuites.push(src.slice(0, m.index).split("\n").length);
  }
  return fuites;
}

/** Les appels `t(` à variables (une virgule au niveau zéro) d'une expression. */
function appelsTAVariables(expr) {
  let n = 0;
  for (const m of expr.matchAll(/(?<![\w.$])t\(/g)) {
    const args = expression(expr, m.index + m[0].length, true);
    if (virguleAuNiveauZero(args)) n++;
  }
  return n;
}

function virguleAuNiveauZero(args) {
  let prof = 0;
  const pile = [];
  for (let i = 0; i < args.length; i++) {
    const c = args[i];
    const haut = pile[pile.length - 1];
    if (haut === "`") {
      if (c === "\\") i++;
      else if (c === "`") pile.pop();
      else if (c === "$" && args[i + 1] === "{") { pile.push("${"); i++; }
      continue;
    }
    if (c === "\"" || c === "'") {
      let k = i + 1;
      while (k < args.length && args[k] !== c) k += args[k] === "\\" ? 2 : 1;
      i = k;
      continue;
    }
    if (c === "`") pile.push("`");
    else if (c === "{") pile.push("{");
    else if (c === "}") pile.pop();
    else if (c === "(" || c === "[") prof++;
    else if (c === ")" || c === "]") prof--;
    else if (c === "," && prof === 0 && !pile.length) return true;
  }
  return false;
}

/** Les puits de TEXTE (rien n'y est interprété) nourris par `t(…, {…})` :
 *  les valeurs y apparaîtraient échappées, « a&amp;b » à l'écran. C'est la
 *  preuve, côté source, que la bascule de `t()` ne change rien de visible. */
export function doublesEchappements(src) {
  const fuites = [];
  const puits = /\.(?:textContent|innerText|nodeValue|title|placeholder|value)\s*\+?=(?!=)|\b(?:setAttribute|notify|notifyErreur|askConfirm|askPassword|askText|markClosed|montrerConnexion|nettoyerPourTerminal|libelleSur)\s*\(|\.write(?:ln)?\s*\(/g;
  for (const m of src.matchAll(puits)) {
    const expr = expression(src, m.index + m[0].length, m[0].endsWith("("));
    if (appelsTAVariables(expr) > 0) fuites.push(src.slice(0, m.index).split("\n").length);
  }
  return fuites;
}

test("aucun puits de texte ne reçoit une traduction échappée pour le HTML", () => {
  const fautifs = [];
  for (const f of readdirSync(WEB).filter((n) => n.endsWith(".ts") && !n.endsWith(".test.ts") && !n.endsWith(".d.ts"))) {
    for (const ligne of doublesEchappements(readFileSync(join(WEB, f), "utf8"))) fautifs.push(`web/${f}:${ligne}`);
  }
  assert.deepEqual(fautifs, [], `t() à variables dans un puits de texte (utiliser tTexte()) :\n${fautifs.join("\n")}`);
});

test("la garde du double échappement voit t() à variables, pas t() sans variable ni tTexte()", () => {
  assert.deepEqual(doublesEchappements('el.textContent = t("x", { nom });'), [1]);
  assert.deepEqual(doublesEchappements('notify(\n  t(n > 1 ? "a" : "b", { n }),\n  "info");'), [1]);
  assert.deepEqual(doublesEchappements('term.write(`\\x1b[90m${t("x", { e })}\\x1b[0m`);'), [1]);
  assert.deepEqual(doublesEchappements('el.textContent = t("x");'), []);
  assert.deepEqual(doublesEchappements('el.textContent = tTexte("x", { nom });'), []);
  assert.deepEqual(doublesEchappements('el.title = f(t("x"), 2);'), []);
});

test("aucun puits HTML du front n'est nourri par la variante brute tTexte()", () => {
  const fautifs = [];
  for (const f of readdirSync(WEB).filter((n) => n.endsWith(".ts") && !n.endsWith(".test.ts") && !n.endsWith(".d.ts"))) {
    for (const ligne of fuitesHtml(readFileSync(join(WEB, f), "utf8"))) fautifs.push(`web/${f}:${ligne}`);
  }
  assert.deepEqual(fautifs, [], `tTexte() dans un puits HTML (utiliser t(), qui échappe) :\n${fautifs.join("\n")}`);
});

test("la garde voit la variante brute dans un gabarit, une concaténation, un appel", () => {
  assert.deepEqual(fuitesHtml('el.innerHTML = `<p>${tTexte("x", { nom })}</p>`;'), [1]);
  assert.deepEqual(fuitesHtml('el.innerHTML =\n  "<p>" +\n  tTexte("x", { nom }) + "</p>";'), [1]);
  assert.deepEqual(fuitesHtml('a;\nel.insertAdjacentHTML("beforeend", `<i>${tTexte("x", { n })}</i>`);'), [2]);
  assert.deepEqual(fuitesHtml('el.outerHTML += tTexte("x", { n });'), [1]);
  assert.deepEqual(fuitesHtml('el.innerHTML = `<p>${cond ? `<b>${tTexte("x", { n })}</b>` : ""}</p>`;'), [1]);
});

test("la garde laisse passer t(), textContent et une instruction voisine", () => {
  assert.deepEqual(fuitesHtml('el.innerHTML = `<p>${t("x", { nom })}</p>`;'), []);
  assert.deepEqual(fuitesHtml('el.textContent = tTexte("x", { nom });'), []);
  assert.deepEqual(fuitesHtml('el.innerHTML = "";\nautre.textContent = tTexte("x", { n });'), []);
  assert.deepEqual(fuitesHtml('if (el.innerHTML === tTexte("x", { n })) {}'), []);
});
