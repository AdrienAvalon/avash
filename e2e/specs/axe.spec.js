// Audit d'accessibilité automatisé (axe-core), sur l'application compilée.
//
// a11y.spec.js vérifie à la main rôles des modales, piège et retour du focus ;
// axe-core couvre le reste (contrastes, noms accessibles, ordre des titres).
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const SOURCE_AXE = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");

// On écarte ce qui suppose un document web complet (langue de page, points de
// repère de navigation), sans objet dans une fenêtre native.
const HORS_PERIMETRE = new Set([
  "html-has-lang",
  "landmark-one-main",
  "page-has-heading-one",
  "region",
]);

// Un audit de contraste doit lire un état stable : mesuré pendant une
// transition CSS, il invente des violations (d'où figerLesAnimations).
// Le rapport détaillé va dans l'assertion, seule trace sûre dans le journal
// de l'intégration continue.
const AUCUNE = "aucune violation";
function rapport(violations) {
  return violations.length ? raconter(violations) : AUCUNE;
}

async function figerLesAnimations() {
  // Une feuille construite, et non un <style> : la CSP de la page refuse les
  // styles en ligne (style-src sans 'unsafe-inline'), le CSSOM n'y est pas
  // soumis.
  await browser.execute(() => {
    if (window.__axeFige) return;
    const feuille = new CSSStyleSheet();
    feuille.replaceSync("*,*::before,*::after{transition:none!important;animation:none!important}");
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, feuille];
    window.__axeFige = true;
  });
}

async function auditer(contexte) {
  await figerLesAnimations();
  await browser.execute(SOURCE_AXE);
  // Commande de protocole `executeAsyncScript`, et non l'aide `executeAsync` :
  // WebdriverIO 10 a retiré cette dernière. Le rappel de fin est le dernier
  // argument ; le pilote WebKit et le serveur embarqué la servent tous deux.
  const resultat = await browser.executeAsyncScript(
    `const ctx = arguments[0];
     const done = arguments[arguments.length - 1];
     window.axe
       .run(ctx || document, { resultTypes: ["violations"] })
       .then((r) =>
         done(
           r.violations.map((v) => ({
             id: v.id,
             impact: v.impact,
             aide: v.help,
             cibles: v.nodes.slice(0, 3).map((n) => n.target.join(" ")),
           })),
         ),
       )
       .catch((e) => done([{ id: "axe-erreur", impact: "critical", aide: String(e), cibles: [] }]));`,
    [contexte ?? null],
  );
  return resultat.filter((v) => !HORS_PERIMETRE.has(v.id));
}

function raconter(violations) {
  return violations
    .map((v) => `  [${v.impact}] ${v.id}, ${v.aide}\n      ${v.cibles.join("\n      ")}`)
    .join("\n");
}

describe("Audit d'accessibilité (axe-core)", () => {
  it("la vue principale ne présente aucune violation", async () => {
    await $("#host-list").waitForExist({ timeout: 15000 });
    const violations = await auditer(null);
    expect(rapport(violations)).toBe(AUCUNE);
  });

  // Les autres scénarios tournent en sombre : le thème clair a son audit.
  it("le thème clair ne présente aucune violation non plus", async () => {
    await $("#host-list").waitForExist({ timeout: 15000 });
    // Passer par le bouton de thème : l'application repilote `data-theme`
    // depuis sa préférence. Geler avant de basculer, sans quoi les couleurs
    // resteraient figées au milieu de la transition.
    await figerLesAnimations();
    const bouton = await $("#theme-toggle");
    for (let i = 0; i < 4; i++) {
      const clair = await browser.execute(
        () => document.documentElement.getAttribute("data-theme") === "light");
      if (clair) break;
      await bouton.click();
    }
    expect(
      await browser.execute(() => document.documentElement.getAttribute("data-theme")),
    ).toBe("light");
    // Changer de thème redessine la liste d'hôtes : on attend qu'elle soit
    // repeuplée, et on regèle par sécurité.
    await browser.waitUntil(
      async () => (await $$("#host-list .host")).length > 0,
      { timeout: 5000, timeoutMsg: "la liste d'hôtes n'est pas revenue après la bascule" },
    );
    await figerLesAnimations();
    const violations = await auditer(null);
    for (let i = 0; i < 4; i++) {
      const sombre = await browser.execute(
        () => document.documentElement.getAttribute("data-theme") === "dark");
      if (sombre) break;
      await bouton.click();
    }
    expect(rapport(violations)).toBe(AUCUNE);
  });

  it("la boîte de connexion manuelle ne présente aucune violation", async () => {
    // Ce test doit tenir seul, sans le gel du précédent. Une modale s'ouvre
    // sur deux animations (`fade`, `pop`) pendant lesquelles le fond est
    // translucide : axe y lirait un contraste faux.
    await figerLesAnimations();
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await browser.waitUntil(
      async () =>
        browser.execute(() => {
          const f = document.querySelector(".modal-backdrop.open");
          return !!f && f.getAnimations().length === 0
            && getComputedStyle(f).opacity === "1";
        }),
      { timeout: 5000, timeoutMsg: "la modale s'anime encore" },
    );
    const violations = await auditer("#manual-modal");
    await browser.keys("Escape");
    expect(rapport(violations)).toBe(AUCUNE);
  });

  it("la palette de commandes ouverte ne présente aucune violation", async () => {
    // La vue principale garde la palette masquée : on l'ouvre (Ctrl+K). À
    // requête vide, renderPalette liste toutes les commandes en role="option",
    // ce qui exerce aria-required-parent (listbox, combobox) sans dépendre des
    // hôtes semés.
    await $("#host-list").waitForExist({ timeout: 15000 });
    await figerLesAnimations();
    await browser.keys(["Control", "k"]);
    await $("#palette.open").waitForDisplayed({ timeout: 5000 });
    await browser.waitUntil(
      async () => (await $$("#palette-results .item")).length > 0,
      { timeout: 5000, timeoutMsg: "la palette n'a rendu aucun résultat" },
    );
    await figerLesAnimations();
    const violations = await auditer("#palette");
    await browser.keys("Escape");
    expect(rapport(violations)).toBe(AUCUNE);
  });
});
