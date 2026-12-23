// @vitest-environment jsdom
// Ce que couvre l'écran des hôtes n'a plus le clavier, et une boîte qui se ferme
// ne le reprend pas à qui l'a reçu entre-temps.
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";

const plein = vi.hoisted(() => vi.fn(() => Promise.resolve()));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(undefined)) }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0") }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ setFullscreen: plein }) }));

let calque: typeof import("./calque");
beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
  calque = await import("./calque");
  await import("./dialogues");
});

const id = (x: string) => document.getElementById(x)!;
let shell: HTMLTextAreaElement;
beforeEach(() => {
  shell?.remove();
  shell = document.createElement("textarea");
  id("terminal").append(shell);
  calque.montrerAccueil(false);
});

describe("montrerAccueil", () => {
  it("retire le clavier à la session couverte, sa recherche comprise, et le rend", () => {
    shell.focus();
    id("term-search").classList.add("open");
    calque.montrerAccueil(true);
    expect(document.activeElement).not.toBe(shell);
    expect(id("terminal").hasAttribute("inert")).toBe(true);
    expect(id("term-search").hasAttribute("inert")).toBe(true);
    expect(id("term-search").classList.contains("open")).toBe(false);
    calque.montrerAccueil(false);
    expect(id("terminal").hasAttribute("inert")).toBe(false);
  });

  it("sort du plein écran d'un bureau, qui cache tout le reste", () => {
    document.body.classList.add("rdp-full");
    calque.montrerAccueil(true);
    expect(document.body.classList.contains("rdp-full")).toBe(false);
    expect(plein).toHaveBeenCalledWith(false);
  });
});

describe("une boîte qui se ferme", () => {
  const ouvrirPuisFermer = async (pendant: () => void) => {
    shell.focus();
    const fond = id("palette-backdrop") ?? document.querySelector<HTMLElement>(".palette-backdrop")!;
    fond.classList.add("open");
    id("palette-input").focus();
    await Promise.resolve();
    fond.classList.remove("open");
    pendant();
    await Promise.resolve();
  };
  it("rend le clavier à la session d'où elle s'est ouverte", async () => {
    await ouvrirPuisFermer(() => {});
    expect(document.activeElement).toBe(shell);
  });
  it("le laisse à la recherche des hôtes que son choix vient d'ouvrir", async () => {
    await ouvrirPuisFermer(() => { calque.montrerAccueil(true); id("hotes-q").focus(); });
    expect(document.activeElement).toBe(id("hotes-q"));
  });
});
