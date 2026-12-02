// #192 (audit du 2 décembre 2026) : `t()` insérait ses variables sans les
// échapper. Il les échappe désormais (`&`, `<`, `>`, `"`, `'`), et la variante
// brute `tTexte()` sert à `textContent`, aux boîtes de dialogue, aux
// notifications et au terminal, où le navigateur n'interprète rien.
//
// Deux règles, sur web/*.ts (hors tests) :
// 1. liste blanche : un `t(…, {…})` (avec variables) n'est permis qu'À
//    L'INTÉRIEUR de l'expression d'un puits HTML. Partout ailleurs (variable,
//    `return`, `push`, `textContent`, `confirm`, presse-papiers…), ses valeurs
//    échappées se liraient « a&amp;b » : c'est `tTexte()`. La relecture
//    adverse a montré qu'une liste noire de puits de texte en oubliait (un
//    `return`, un `push`, `createTextNode`, `dataset`…) ;
// 2. `tTexte()` ne nourrit jamais un puits HTML écrit tel quel.
//
// Limite : un `tTexte()` rangé d'abord dans une variable puis passé à un
// `innerHTML` échappe à la règle 2. C'est pourquoi le chemin par défaut,
// `t()`, est le sûr, et pourquoi la règle 1 oblige à l'écrire dans le puits
// même : un balisage composé à côté puis injecté ne passe plus.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const WEB = new URL("../../web/", import.meta.url).pathname;

/**
 * La fin de l'expression qui commence à `debut`, chaînes, gabarits (avec
 * leurs `${}`) et commentaires de ligne compris :
 * - "instruction" : au premier `;` de niveau zéro ;
 * - "appel" : à la `)` qui ferme l'appel ouvert ;
 * - "propriete" : à la `,` ou la `}` de niveau zéro (clé d'un objet).
 */
function finExpression(src, debut, mode) {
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
    if (c === "/" && src[i + 1] === "/") { i = src.indexOf("\n", i); if (i < 0) return src.length; continue; }
    if (c === "`") { pile.push("`"); continue; }
    if (pile.length) {
      if (c === "{") pile.push("{");
      else if (c === "}") pile.pop();
      continue;
    }
    if (c === "(" || c === "[" || c === "{") prof++;
    else if (c === ")" || c === "]" || c === "}") {
      if (prof === 0) return i; // fin d'appel, d'objet ou de bloc englobant
      prof--;
    } else if (prof === 0 && (c === ";" || (mode === "propriete" && c === ","))) return i;
  }
  return src.length;
}

/** Les puits HTML : leur motif, et où finit l'expression qui les nourrit. */
const PUITS = [
  [/\.(?:innerHTML|outerHTML|srcdoc)\s*\+?=(?!=)/g, "instruction"],
  [/\[\s*["'`](?:innerHTML|outerHTML|srcdoc)["'`]\s*\]\s*\+?=(?!=)/g, "instruction"],
  [/(?<![\w.$])["']?(?:innerHTML|outerHTML|srcdoc)["']?\s*:(?!:)/g, "propriete"],
  [/\.(?:insertAdjacentHTML|setHTMLUnsafe|parseFromString|createContextualFragment)\s*\(/g, "appel"],
  [/\bdocument\.write(?:ln)?\s*\(/g, "appel"],
];

/** Les plages [début, fin[ des expressions qui nourrissent un puits HTML. */
function plagesHtml(src) {
  const plages = [];
  for (const [motif, mode] of PUITS) {
    for (const m of src.matchAll(motif)) {
      const debut = m.index + m[0].length;
      plages.push([debut, finExpression(src, debut, mode)]);
    }
  }
  return plages;
}

/** Un appel ouvert à `debut` (juste après sa parenthèse) a-t-il plusieurs
 *  arguments ? */
function aDesVariables(src, debut) {
  const fin = finExpression(src, debut, "appel");
  let prof = 0;
  const pile = [];
  for (let i = debut; i < fin; i++) {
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
      while (k < fin && src[k] !== c) k += src[k] === "\\" ? 2 : 1;
      i = k;
      continue;
    }
    if (c === "`") { pile.push("`"); continue; }
    if (pile.length) {
      if (c === "{") pile.push("{");
      else if (c === "}") pile.pop();
      continue;
    }
    if (c === "(" || c === "[" || c === "{") prof++;
    else if (c === ")" || c === "]" || c === "}") prof--;
    else if (c === "," && prof === 0) return true;
  }
  return false;
}

const ligneDe = (src, i) => src.slice(0, i).split("\n").length;
const dedans = (plages, i) => plages.some(([a, b]) => i >= a && i < b);

/** Règle 1 : les `t(…, {…})` hors de toute expression de puits HTML. */
export function tHorsHtml(src) {
  const plages = plagesHtml(src);
  const fautes = [];
  for (const m of src.matchAll(/(?<![\w.$])t\(/g)) {
    if (aDesVariables(src, m.index + m[0].length) && !dedans(plages, m.index)) fautes.push(ligneDe(src, m.index));
  }
  return fautes;
}

/** Règle 2 : les `tTexte(` écrits dans l'expression d'un puits HTML. */
export function tTexteDansHtml(src) {
  const plages = plagesHtml(src);
  return [...src.matchAll(/(?<![\w.$])tTexte\(/g)].filter((m) => dedans(plages, m.index)).map((m) => ligneDe(src, m.index));
}

function sourcesDuFront() {
  return readdirSync(WEB)
    .filter((n) => n.endsWith(".ts") && !n.endsWith(".test.ts") && !n.endsWith(".d.ts") && n !== "i18n.ts")
    .map((n) => [n, readFileSync(join(WEB, n), "utf8")]);
}

test("règle 1 : t() à variables n'apparaît que dans l'expression d'un puits HTML", () => {
  const fautifs = sourcesDuFront().flatMap(([f, src]) => tHorsHtml(src).map((l) => `web/${f}:${l}`));
  assert.deepEqual(fautifs, [], `t() à variables hors d'un puits HTML (utiliser tTexte()) :\n${fautifs.join("\n")}`);
});

test("règle 2 : aucun puits HTML n'est nourri par tTexte()", () => {
  const fautifs = sourcesDuFront().flatMap(([f, src]) => tTexteDansHtml(src).map((l) => `web/${f}:${l}`));
  assert.deepEqual(fautifs, [], `tTexte() dans un puits HTML (utiliser t(), qui échappe) :\n${fautifs.join("\n")}`);
});

test("la liste blanche refuse t() à variables partout hors d'un puits HTML (cas de la relecture)", () => {
  for (const src of [
    'el.textContent = t("x", { n });',
    'el.appendChild(document.createTextNode(t("x", { n })));',
    'el.append(t("x", { n }));',
    'el.ariaLabel = t("x", { n });',
    'const m = t("x", { n }); el.textContent = m;',
    'function f() { return t("x", { n }); }',
    'parties.push(t("x", { n })); el.textContent = parties.join(" ");',
    'confirm(t("x", { n }));',
    'invoke("dialogue", { message: t("x", { n }) });',
    'navigator.clipboard.writeText(t("x", { n }));',
    'new Option(t("x", { n }));',
    'opt.label = t("x", { n });',
    'document.title = t("x", { n });',
    'el.dataset.tip = t("x", { n });',
    'notify(\n  t(n > 1 ? "a" : "b", { n }),\n  "info");',
    'el.innerHTML = "";\nautre.textContent = t("x", { n });',
    'const html = `<p>${t("x", { n })}</p>`;\nel.innerHTML = html;',
  ]) assert.equal(tHorsHtml(src).length, 1, `non vu : ${src}`);
});

test("la liste blanche laisse passer t() dans un puits HTML, et t() sans variable partout", () => {
  for (const src of [
    'el.innerHTML = `<p>${t("x", { nom })}</p>`;',
    'el.innerHTML =\n  "<p>" +\n  t("x", { nom }) + "</p>";',
    'el.insertAdjacentHTML("beforeend", `<i>${t("x", { n })}</i>`);',
    'el["innerHTML"] = t("x", { n });',
    'Object.assign(el, { innerHTML: t("x", { n }), title: "a" });',
    'f.srcdoc = t("x", { n });',
    'el.setHTMLUnsafe(t("x", { n }));',
    'new DOMParser().parseFromString(t("x", { n }), "text/html");',
    'el.innerHTML = `<p>${c ? `<b>${t("x", { n })}</b>` : ""}</p>`;',
    'el.textContent = t("x");',
    'el.title = f(t("x"), 2);',
  ]) assert.deepEqual(tHorsHtml(src), [], `refusé à tort : ${src}`);
});

test("la règle 2 voit tTexte() dans chaque forme de puits HTML", () => {
  for (const src of [
    'el.innerHTML = `<p>${tTexte("x", { nom })}</p>`;',
    'el.innerHTML = s.replace(/x/g, "") + tTexte("x", { n });',
    'el["innerHTML"] = tTexte("x", { n });',
    'Object.assign(el, { innerHTML: tTexte("x", { n }) });',
    'new DOMParser().parseFromString(tTexte("x", { n }), "text/html");',
    'f.srcdoc = tTexte("x", { n });',
    'el.setHTMLUnsafe(tTexte("x", { n }));',
    'el.outerHTML += tTexte("x", { n });',
    'document.write(tTexte("x", { n }));',
  ]) assert.equal(tTexteDansHtml(src).length, 1, `non vu : ${src}`);
  assert.deepEqual(tTexteDansHtml('el.textContent = tTexte("x", { n });'), []);
  assert.deepEqual(tTexteDansHtml('if (el.innerHTML === tTexte("x", { n })) {}'), []);
});
