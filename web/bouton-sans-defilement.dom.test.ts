// @vitest-environment jsdom
// Un bouton à moitié visible dans une fenêtre qui défile se clique du premier
// coup : l'appui ne laisse pas WebKit faire défiler la fenêtre sous le pointeur.
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => Promise.resolve(null)) }));

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
  await import("./dialogues");
});

describe("appui sur un bouton d'une fenêtre", () => {
  let focus: ReturnType<typeof vi.spyOn>;
  beforeEach(() => { focus = vi.spyOn(HTMLElement.prototype, "focus"); focus.mockClear(); });
  /** Rend vrai si le navigateur garde son geste d'origine (focus et défilement). */
  const appuyer = (sel: string, button = 0) =>
    document.querySelector(sel)!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, button }));

  it("donne le clavier sans faire défiler", () => {
    expect(appuyer("#move-cancel")).toBe(false);
    expect(focus.mock.calls).toEqual([[{ preventScroll: true }]]);
    expect(focus.mock.contexts[0]).toBe(document.getElementById("move-cancel"));
  });

  it("remet la fenêtre et la liste où elles étaient si le changement de clavier les fait défiler", () => {
    const fenetre = document.querySelector<HTMLElement>("#move-modal .modal")!;
    const liste = document.getElementById("move-list")!;
    liste.innerHTML = '<button type="button" class="move-row">prod</button>';
    [fenetre.scrollTop, liste.scrollTop] = [156, 40];
    focus.mockImplementationOnce(() => { fenetre.scrollTop = 116; liste.scrollTop = 0; });
    appuyer("#move-list .move-row");
    expect([fenetre.scrollTop, liste.scrollTop]).toEqual([156, 40]);
  });

  it("laisse un champ, le clic droit et les boutons hors des fenêtres au navigateur", () => {
    expect([appuyer("#move-new"), appuyer("#move-cancel", 2), appuyer("#theme-toggle")]).toEqual([true, true, true]);
    expect(focus).not.toHaveBeenCalled();
  });
});
