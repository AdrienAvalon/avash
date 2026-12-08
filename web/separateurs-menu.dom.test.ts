// @vitest-environment jsdom
// Un séparateur de menu ne s'affiche qu'entre deux entrées visibles.
import { describe, it, expect } from "vitest";
import indexHtml from "./index.html?raw";
import { rangerSeparateurs } from "./separateurs-menu";

/** Un menu de `ctx-item` (« - » : séparateur, « (x) » : entrée masquée). */
function menu(plan: string[]): HTMLElement {
  const m = document.createElement("div");
  for (const p of plan) {
    const el = document.createElement("div");
    if (p === "-") el.className = "ctx-sep";
    else {
      el.className = "ctx-item";
      el.textContent = p.replace(/[()]/g, "");
      el.hidden = p.startsWith("(");
    }
    m.appendChild(el);
  }
  return m;
}

/** Ce qui se voit, dans l'ordre. */
const visible = (m: HTMLElement): string[] =>
  [...m.children].filter((e) => !(e as HTMLElement).hidden).map((e) => (e.classList.contains("ctx-sep") ? "-" : e.textContent!));

describe("séparateurs de menu contextuel", () => {
  it("aucun séparateur en tête, en fin, ni deux de suite", () => {
    const m = menu(["(a)", "-", "b", "-", "(c)", "-", "d", "-", "(e)"]);
    rangerSeparateurs(m);
    expect(visible(m)).toEqual(["b", "-", "d"]);
  });

  it("un séparateur masqué reparaît quand son groupe revient", () => {
    const m = menu(["a", "-", "(b)"]);
    rangerSeparateurs(m);
    expect(visible(m)).toEqual(["a"]);
    (m.children[2] as HTMLElement).hidden = false;
    rangerSeparateurs(m);
    expect(visible(m)).toEqual(["a", "-", "b"]);
  });

  it("le menu SFTP ouvert dans le vide n'a qu'un trait, entre ses deux groupes", () => {
    document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
    const m = document.getElementById("sftp-context")!;
    // Ce que masque l'ouverture sans entrée sélectionnée (`sftpOpenMenu`).
    for (const act of ["download", "copy-to", "rename", "delete", "copy"]) {
      (m.querySelector(`[data-act="${act}"]`) as HTMLElement).hidden = true;
    }
    rangerSeparateurs(m);
    const texte = (act: string) => m.querySelector(`[data-act="${act}"]`)!.textContent;
    expect(visible(m)).toEqual([texte("cd"), "-", texte("mkdir")]);
  });
});
