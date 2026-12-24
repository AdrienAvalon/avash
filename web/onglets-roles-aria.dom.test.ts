// @vitest-environment jsdom
// La barre d'onglets se lit et se parcourt au clavier : rôles tablist/tab,
// sélection annoncée, un seul arrêt de tabulation (l'onglet actif), flèches
// pour passer d'un onglet à l'autre, croix nommée.
import { describe, it, expect, beforeEach } from "vitest";
import { annoncer, brancherOngletsAria } from "./onglets-aria";

let barre: HTMLElement;
function onglet(actif: boolean): HTMLElement {
  const tab = document.createElement("div");
  tab.className = actif ? "tab active" : "tab";
  tab.innerHTML = `<span class="label">srv</span><span class="close">✕</span>`;
  barre.appendChild(tab);
  return tab;
}
const microtache = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  document.body.innerHTML = `<div id="annonces" role="status"></div><div id="tabs"></div>`;
  barre = document.getElementById("tabs")!;
  brancherOngletsAria(barre);
});

describe("barre d'onglets accessible", () => {
  it("les onglets ont leur rôle, leur sélection et un seul arrêt de tabulation", async () => {
    const a = onglet(true);
    const b = onglet(false);
    await microtache();
    expect(barre.getAttribute("role")).toBe("tablist");
    expect(a.getAttribute("role")).toBe("tab");
    expect(a.getAttribute("aria-selected")).toBe("true");
    expect(b.getAttribute("aria-selected")).toBe("false");
    expect(a.tabIndex).toBe(0);
    expect(b.tabIndex).toBe(-1);
    expect(b.querySelector(".close")!.getAttribute("role")).toBe("button");
    expect(b.querySelector(".close")!.getAttribute("aria-label")).toBeTruthy();
  });

  // Une liste d'onglets vide (« Aucune session ») n'en est pas une : le rôle
  // `tablist` sans enfant `tab` est une erreur d'accessibilité (axe-core,
  // aria-required-children). Il apparaît avec le premier onglet.
  it("la barre n'est une liste d'onglets que si elle en contient", async () => {
    barre.setAttribute("aria-label", "Sessions");
    barre.innerHTML = `<span class="no-session">Aucune session</span>`;
    await microtache();
    expect(barre.hasAttribute("role")).toBe(false);
    expect(barre.hasAttribute("aria-label")).toBe(false);
    const a = onglet(true);
    await microtache();
    expect(barre.getAttribute("role")).toBe("tablist");
    expect(barre.getAttribute("aria-label")).toBe("Sessions");
    a.remove();
    await microtache();
    expect(barre.hasAttribute("role")).toBe(false);
  });

  // L'actif fermé depuis l'écran des hôtes, aucun autre ne le devient.
  it("sans onglet actif, Tab en atteint encore un", async () => {
    const a = onglet(true);
    const b = onglet(false);
    const c = onglet(false);
    await microtache();
    a.remove();
    await microtache();
    expect([b.tabIndex, c.tabIndex]).toEqual([0, -1]);
    expect(b.getAttribute("aria-selected")).toBe("false");
    // Celui où l'on est allé aux flèches garde l'arrêt au rendu suivant.
    b.focus();
    b.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    b.classList.add("dead");
    await microtache();
    expect([b.tabIndex, c.tabIndex]).toEqual([-1, 0]);
  });

  it("la sélection suit la classe active", async () => {
    const a = onglet(true);
    const b = onglet(false);
    a.classList.remove("active");
    b.classList.add("active");
    await microtache();
    expect(a.getAttribute("aria-selected")).toBe("false");
    expect(b.getAttribute("aria-selected")).toBe("true");
    expect(b.tabIndex).toBe(0);
  });

  it("les flèches déplacent le focus, Entrée active, Suppr ferme", async () => {
    const a = onglet(true);
    const b = onglet(false);
    await microtache();
    let active = 0;
    let fermes = 0;
    b.addEventListener("click", () => active++);
    b.querySelector(".close")!.addEventListener("click", () => fermes++);
    a.focus();
    a.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(document.activeElement).toBe(b);
    b.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(active).toBe(1);
    b.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    expect(fermes).toBe(1);
  });

  it("une annonce s'écrit dans la zone vivante", async () => {
    annoncer("srv — Connexion refusée");
    await microtache();
    expect(document.getElementById("annonces")!.textContent).toBe("srv — Connexion refusée");
  });
});
