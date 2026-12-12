// @vitest-environment jsdom
// La version écrite dans le pied par dialogues.ts survit aux bascules de
// langue : un data-i18n sur l'élément ferait remplacer son texte par
// appliquerLangue().
import { describe, it, expect, beforeAll, vi } from "vitest";
import indexHtml from "./index.html?raw";

// dialogues.ts lit la version au chargement via getVersion() : on la mocke.
vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0-test") }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

function $(id: string): HTMLElement {
  return document.getElementById(id) as HTMLElement;
}

let setLangue: (l: "fr" | "en") => void;

beforeAll(async () => {
  // Sous jsdom, dialogues.ts attache ses gestionnaires aux éléments de la page :
  // le corps doit être monté AVANT d'importer le module.
  document.body.innerHTML = corpsIndex();
  const i18n = await import("./i18n");
  setLangue = i18n.setLangue;
  // La langue de départ est posée : sans cela, le nom calculé au chargement
  // suivrait celle de jsdom, ou celle laissée par le cas précédent.
  setLangue("fr");
  // Importer dialogues déclenche getVersion().then(...) qui écrit le pied.
  await import("./dialogues");
});

// La version ne s'affiche qu'une fois, en haut : le pied ne la répète pas.
describe("pied de page : ni nom ni version répétés", () => {
  it("n'a plus de version : elle ne vit que dans la pastille du haut", async () => {
    await vi.waitFor(() => expect($("app-version").textContent).toBe("v0.0.0-test"));
    expect(document.getElementById("footer-version")).toBeNull();
    setLangue("en");
    expect($("app-version").textContent).toBe("v0.0.0-test");
    setLangue("fr");
  });
});

describe("pastille de version : nom accessible", () => {
  it("annonce la version puis l'action, dans la langue courante", async () => {
    // Le nom commence par le texte visible (WCAG 2.5.3 : « cliquer v0.0.0 »
    // trouve toujours le bouton) et dit ensuite ce que fait le clic.
    await vi.waitFor(() => expect($("app-version").getAttribute("aria-label")).toBe("v0.0.0-test, vérifier les mises à jour"));
    setLangue("en");
    expect($("app-version").getAttribute("aria-label")).toBe("v0.0.0-test, check for updates");
    setLangue("fr");
    expect($("param-version").textContent).toBe("v0.0.0-test");
  });
});
