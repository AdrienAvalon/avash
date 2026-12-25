// @vitest-environment jsdom
// Dans une fenêtre ouverte, la tabulation tourne en rond : la page derrière est
// masquée à l'œil, mais resterait atteignable au clavier.
import { describe, it, expect, beforeAll, beforeEach, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve([])) }));

const $id = (id: string) => document.getElementById(id)!;
const tab = (maj = false) => {
  const e = new KeyboardEvent("keydown", { key: "Tab", shiftKey: maj, bubbles: true, cancelable: true });
  (document.activeElement ?? document.body).dispatchEvent(e);
  return e.defaultPrevented;
};

beforeAll(async () => {
  // Le module se branche sur les fenêtres de la page : la vraie, et deux à nous.
  const page = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
  document.body.innerHTML = `${page}
    <button id="dehors">page</button>
    <div class="modal-backdrop" id="dessous-modal"><div class="modal" role="dialog"><button id="d1">1</button></div></div>
    <div class="modal-backdrop" id="fiche-modal"><div class="modal" role="dialog" id="boite" tabindex="-1">
      <button id="cachee" disabled>non</button><a id="premier" href="#">a</a><input id="milieu"><button id="dernier">ok</button>
      <span tabindex="-1" id="hors-tour">x</span></div></div>`;
  // jsdom ne met rien en page : tout y serait « masqué ».
  Object.defineProperty(HTMLElement.prototype, "offsetParent", { configurable: true, get() { return document.body; } });
  await import("./dialogues");
});
afterEach(() => { for (const m of document.querySelectorAll(".modal-backdrop")) m.classList.remove("open"); });

describe("tabulation dans une fenêtre", () => {
  beforeEach(() => $id("fiche-modal").classList.add("open"));

  it("du dernier élément revient au premier, et l'inverse avec Maj", () => {
    $id("dernier").focus();
    expect(tab()).toBe(true);
    expect(document.activeElement?.id).toBe("premier");
    expect(tab(true)).toBe(true);
    expect(document.activeElement?.id).toBe("dernier");
  });

  it("laisse le navigateur avancer entre les deux", () => {
    $id("milieu").focus();
    expect(tab()).toBe(false);
    expect(tab(true)).toBe(false);
    $id("premier").focus();
    expect(tab()).toBe(false);
    $id("dernier").focus();
    expect(tab(true)).toBe(false);
    expect(document.activeElement?.id).toBe("dernier");
  });

  it("ramène dans la fenêtre un clavier resté sur la page", () => {
    $id("dehors").focus();
    expect(tab()).toBe(true);
    expect(document.activeElement?.id).toBe("premier");
    $id("dehors").focus();
    expect(tab(true)).toBe(true);
    expect(document.activeElement?.id).toBe("dernier");
  });

  it("depuis la fenêtre elle-même, Maj+Tab va au dernier, Tab suit son cours", () => {
    $id("boite").focus();
    expect(tab()).toBe(false);
    expect(tab(true)).toBe(true);
    expect(document.activeElement?.id).toBe("dernier");
  });

  it("de deux fenêtres ouvertes, celle du dessus retient le clavier", () => {
    $id("dessous-modal").classList.add("open");
    $id("d1").focus();
    expect(tab()).toBe(true);
    expect(document.activeElement?.id).toBe("premier");
  });
});

it("sans fenêtre ouverte, la tabulation est libre", () => {
  $id("dehors").focus();
  expect(tab()).toBe(false);
});
