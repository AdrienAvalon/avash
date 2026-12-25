// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { garderLaPlaceDesAvis } from "./place-des-avis";

// Les observateurs rendent la main avant de jouer.
const observes = () => new Promise((r) => setTimeout(r, 0));

describe("la fenêtre ouverte laisse leur place aux avis", () => {
  let arreter: () => void;
  let zone: HTMLElement;
  let haut = 0;
  const reservee = () => document.documentElement.style.getPropertyValue("--avis");
  const fenetre = () => document.getElementById("f")!;
  const avis = (n: number, hauteur: number) => {
    haut = window.innerHeight - 16 - hauteur;
    zone.replaceChildren(...Array.from({ length: n }, () => document.createElement("div")));
  };

  beforeEach(() => {
    document.body.innerHTML = '<div class="modal-backdrop" id="f"></div><div id="toasts"></div>';
    zone = document.getElementById("toasts")!;
    zone.getBoundingClientRect = () => ({ top: haut }) as DOMRect;
    arreter = garderLaPlaceDesAvis(zone);
  });
  afterEach(() => arreter());

  it("un_avis_deja_la_compte_a_l_ouverture", async () => {
    avis(1, 80);
    await observes();
    expect(reservee()).toBe("");
    fenetre().classList.add("open");
    await observes();
    expect(reservee()).toBe("96px");
  });

  it("un_avis_arrive_pendant_que_la_fenetre_est_ouverte", async () => {
    fenetre().classList.add("open");
    await observes();
    expect(reservee()).toBe("");
    avis(1, 80);
    await observes();
    expect(reservee()).toBe("96px");
    avis(2, 170);
    await observes();
    expect(reservee()).toBe("186px");
  });

  // Rendre la place aussitôt ferait bouger le bouton sous le pointeur.
  it("la_place_ne_se_rend_qu_a_la_fermeture", async () => {
    fenetre().classList.add("open");
    avis(2, 170);
    await observes();
    avis(0, 0);
    await observes();
    expect(reservee()).toBe("186px");
    fenetre().classList.remove("open");
    await observes();
    expect(reservee()).toBe("");
  });

  // Mesurée en grand, elle réduirait à rien la boîte d'une petite fenêtre.
  it("redimensionner_remesure_la_place", async () => {
    fenetre().classList.add("open");
    avis(2, 400);
    await observes();
    avis(1, 80);
    window.dispatchEvent(new Event("resize"));
    expect(reservee()).toBe("96px");
    zone.replaceChildren();
    window.dispatchEvent(new Event("resize"));
    expect(reservee()).toBe("");
  });
});
