// @vitest-environment jsdom
// Après un collage (menu du clic droit ou confirmation multiligne), le focus
// revient au terminal. Ctrl+Maj+V empêche le collage natif du navigateur, sans
// quoi le texte arrive deux fois. Le presse-papiers se lit par le plugin de
// Tauri, seule lecture qui marche partout (WebKitGTK refuse navigator.clipboard).
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0-test") }));
const lecture = vi.hoisted(() => ({ readText: vi.fn<() => Promise<string>>() }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: lecture.readText, writeText: vi.fn() }));

/** Le corps de index.html. Ses scripts n'y gênent pas : jsdom n'exécute pas
 *  ceux qu'on insère par innerHTML. */
function corpsIndex(): string {
  return indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
}

let dialogues: typeof import("./dialogues");

beforeAll(async () => {
  document.body.innerHTML = corpsIndex();
  (await import("./i18n")).setLangue("fr");
  dialogues = await import("./dialogues");
});

beforeEach(() => {
  lecture.readText.mockReset();
});

function terminal() {
  return { paste: vi.fn<(t: string) => void>(), focus: vi.fn<() => void>() };
}

describe("collage : le terminal garde le focus", () => {
  it("après une ligne collée, le focus revient au terminal", async () => {
    const term = terminal();
    await dialogues.collerDansTerminal(term, "ls -la");
    expect(term.paste).toHaveBeenCalledWith("ls -la");
    expect(term.focus).toHaveBeenCalled();
  });

  it("après la confirmation d'un collage de plusieurs lignes, refusée ou acceptée", async () => {
    for (const bouton of ["confirm-cancel", "confirm-ok"]) {
      const term = terminal();
      const collage = dialogues.collerDansTerminal(term, "a\nb");
      document.getElementById(bouton)!.click();
      await collage;
      expect(term.paste).toHaveBeenCalledTimes(bouton === "confirm-ok" ? 1 : 0);
      expect(term.focus).toHaveBeenCalled();
    }
  });
});

describe("collerPressePapiers : une seule lecture, par le plugin de Tauri", () => {
  it("colle une fois ce que le plugin a lu", async () => {
    lecture.readText.mockResolvedValue("uname -a");
    const term = terminal();
    await dialogues.collerPressePapiers(term);
    expect(lecture.readText).toHaveBeenCalledTimes(1);
    expect(term.paste).toHaveBeenCalledTimes(1);
    expect(term.paste).toHaveBeenCalledWith("uname -a");
    expect(term.focus).toHaveBeenCalled();
  });

  it("un presse-papiers illisible (image, vide) ne colle rien et rend le focus", async () => {
    lecture.readText.mockRejectedValue(new Error("clipboard is empty"));
    const term = terminal();
    await dialogues.collerPressePapiers(term);
    expect(term.paste).not.toHaveBeenCalled();
    expect(term.focus).toHaveBeenCalled();
  });
});
