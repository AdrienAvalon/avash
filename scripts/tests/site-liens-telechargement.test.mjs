// #190 (audit du 2 décembre 2026) : site/site.js posait en `href` le
// `browser_download_url` rendu par l'API GitHub sans le regarder. Rien
// n'empêchait une URL en clair, hors de GitHub, ou en `javascript:`. Seule une
// URL de téléchargement d'une version du dépôt devient un lien ; sinon la page
// garde ses liens statiques vers la page des versions.
//
// site.js est un script de page sans module : on le joue dans un bac `vm`
// avec un document et un `fetch` simulés, au plus près de ce qu'il touche.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const SOURCE = readFileSync(new URL("../../site/site.js", import.meta.url), "utf8");

/** Un élément réduit à ce que site.js lit et écrit. */
function element(tag) {
  return {
    tag, href: "", textContent: "", enfants: [], dataset: {}, attributs: {},
    appendChild(e) { this.enfants.push(e); return e; },
    setAttribute(k, v) { this.attributs[k] = v; },
    removeAttribute(k) { delete this.attributs[k]; },
    addEventListener() {},
  };
}

/** Joue site.js contre une réponse simulée de l'API, rend les listes. */
async function jouer(assets) {
  const listes = { linux: element("ul"), windows: element("ul"), macos: element("ul") };
  const statique = element("li");
  for (const ul of Object.values(listes)) ul.enfants.push(statique);
  // `ul.textContent = ""` vide la liste, comme dans un vrai DOM.
  for (const ul of Object.values(listes)) {
    let texte = "";
    Object.defineProperty(ul, "textContent", { get: () => texte, set: (v) => { texte = v; ul.enfants = []; } });
  }
  const document = {
    documentElement: { lang: "fr" },
    querySelectorAll: () => [],
    querySelector: (sel) => {
      const m = /data-famille="([a-z]+)"/.exec(sel);
      return m ? listes[m[1]] : null;
    },
    createElement: element,
  };
  const reponse = { tag_name: "v9.9.9", assets };
  const fetch = () => Promise.resolve({ ok: true, json: () => Promise.resolve(reponse) });
  vm.runInNewContext(SOURCE, { document, fetch, navigator: { userAgent: "Linux" }, Promise, Array, Object, Error, String, URL });
  for (let i = 0; i < 10; i++) await new Promise((r) => setImmediate(r));
  return { listes, statique };
}

const BONNE = "https://github.com/AdrienAvalon/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage";

test("une URL de téléchargement d'une version du dépôt devient le lien", async () => {
  const { listes } = await jouer([{ name: "Avash_9.9.9_amd64.AppImage", size: 1048576, browser_download_url: BONNE }]);
  assert.equal(listes.linux.enfants.length, 1);
  assert.equal(listes.linux.enfants[0].enfants[0].href, BONNE);
});

test("une URL en clair, hors de GitHub ou d'un autre dépôt ne devient jamais un lien", async () => {
  for (const url of [
    "http://github.com/AdrienAvalon/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage",
    "https://evil.example/AdrienAvalon/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage",
    "https://github.com.evil.example/AdrienAvalon/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage",
    "https://github.com/autre/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage",
    "javascript:alert(1)//Avash_9.9.9_amd64.AppImage",
    "https://github.com/AdrienAvalon/avash/blob/main/x.AppImage",
    // Relecture adverse : `..` et sa forme encodée sortent du préfixe une fois
    // le chemin normalisé par le navigateur, la regex sur le texte brut ne le
    // voyait pas.
    "https://github.com/AdrienAvalon/avash/releases/download/../../../autre/depot/raw/x.AppImage",
    "https://github.com/AdrienAvalon/avash/releases/download/%2e%2e/%2E%2E/%2e%2e/autre/x.AppImage",
    "https://github.com:8443/AdrienAvalon/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage",
    "https://user@github.com/AdrienAvalon/avash/releases/download/v9.9.9/Avash_9.9.9_amd64.AppImage",
    42,
    undefined,
  ]) {
    const { listes, statique } = await jouer([{ name: "Avash_9.9.9_amd64.AppImage", size: 1, browser_download_url: url }]);
    // Rien d'acceptable : la liste garde son lien statique.
    assert.deepEqual(listes.linux.enfants, [statique], `URL acceptée à tort : ${url}`);
  }
});

test("seuls les fichiers aux URL sûres sont listés quand il y en a", async () => {
  const { listes } = await jouer([
    { name: "Avash_9.9.9_amd64.AppImage", size: 1, browser_download_url: BONNE },
    { name: "Avash_9.9.9_amd64.deb", size: 1, browser_download_url: "http://exemple.org/Avash_9.9.9_amd64.deb" },
  ]);
  assert.deepEqual(listes.linux.enfants.map((li) => li.enfants[0].href), [BONNE]);
});
