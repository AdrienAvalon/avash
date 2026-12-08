// @vitest-environment jsdom
// Les flèches gauche et droite passent d'un bouton à l'autre dans une rangée de boîte, sans toucher
// aux champs ni aux listes.
import { describe, it, expect, beforeEach } from "vitest";
import "./fleches-boutons";

function rangee(html: string, classe = "modal-actions"): HTMLElement {
  document.body.innerHTML = `<div class="${classe}">${html}</div>`;
  return document.body.firstElementChild as HTMLElement;
}

function fleche(touche: "ArrowLeft" | "ArrowRight", options: KeyboardEventInit = {}): KeyboardEvent {
  const e = new KeyboardEvent("keydown", { key: touche, bubbles: true, cancelable: true, ...options });
  (document.activeElement ?? document.body).dispatchEvent(e);
  return e;
}

const actif = () => (document.activeElement as HTMLElement).id;

describe("flèches entre les boutons d'une boîte", () => {
  beforeEach(() => {
    document.body.innerHTML = "";
  });

  it("droite et gauche passent au voisin, en bouclant", () => {
    rangee(`<button id="a">A</button><button id="b">B</button><button id="c">C</button>`);
    document.getElementById("a")!.focus();
    expect(fleche("ArrowRight").defaultPrevented).toBe(true);
    expect(actif()).toBe("b");
    fleche("ArrowRight");
    expect(actif()).toBe("c");
    fleche("ArrowRight");
    expect(actif()).toBe("a");
    fleche("ArrowLeft");
    expect(actif()).toBe("c");
  });

  it("saute les boutons désactivés ou masqués", () => {
    rangee(`<button id="a">A</button><button id="b" disabled>B</button><button id="c" hidden>C</button><span hidden><button id="d">D</button></span><button id="e">E</button>`);
    document.getElementById("a")!.focus();
    fleche("ArrowRight");
    expect(actif()).toBe("e");
  });

  it("l'écran de fin d'un bureau distant se parcourt aussi", () => {
    rangee(`<button id="reco">Reconnecter</button><button id="autres">Autres identifiants…</button><button id="fermer">Fermer l'onglet</button>`, "rdp-closed-actions");
    document.getElementById("reco")!.focus();
    fleche("ArrowRight");
    expect(actif()).toBe("autres");
  });

  it("une liste déroulante de la rangée garde ses flèches", () => {
    rangee(`<label><select id="duree"><option>30</option><option>90</option></select></label><button id="a">A</button><button id="b">B</button>`);
    document.getElementById("duree")!.focus();
    expect(fleche("ArrowRight").defaultPrevented).toBe(false);
    expect(actif()).toBe("duree");
  });

  it("hors d'une rangée de boîte, ou avec un modificateur, rien ne change", () => {
    document.body.innerHTML = `<div><button id="a">A</button><button id="b">B</button></div>`;
    document.getElementById("a")!.focus();
    expect(fleche("ArrowRight").defaultPrevented).toBe(false);
    expect(actif()).toBe("a");
    rangee(`<button id="a">A</button><button id="b">B</button>`);
    document.getElementById("a")!.focus();
    expect(fleche("ArrowRight", { shiftKey: true }).defaultPrevented).toBe(false);
    expect(actif()).toBe("a");
  });
});
