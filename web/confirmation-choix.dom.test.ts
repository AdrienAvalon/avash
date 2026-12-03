// @vitest-environment jsdom
// Confirmation à deux réponses positives (ticket #212, sécurité RDP standard) :
// « pour cette fois » et « toujours pour cet hôte » ne sont pas la même
// décision, et le renoncement doit rester la réponse d'un Entrée réflexe.
import { describe, it, expect, beforeAll, beforeEach, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

// dialogues.ts lit la version au chargement via getVersion() : on la mocke.
vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0-test") }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

const $ = (id: string) => document.getElementById(id) as HTMLElement;
type Dialogues = typeof import("./dialogues");
let d: Dialogues;

beforeAll(async () => {
  window.__AVASH_LANGUE = "fr";
  document.body.innerHTML = corpsIndex();
  d = await import("./dialogues");
});
// askChoix arme un focus différé : faux minuteurs, vidés avant de rendre la
// main (voir confirmation-langue.dom.test.ts).
beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.runAllTimers(); vi.useRealTimers(); });

const QUESTION = "vieux n'accepte que l'ancienne sécurité RDP\n\nChiffrement faible (RC4).";
const CHOIX = { ok: "Continuer pour cette fois", autre: "Toujours pour cet hôte" };

describe("confirmation à deux réponses positives", () => {
  it("les_trois_boutons_rendent_trois_reponses_distinctes", async () => {
    for (const [bouton, attendu] of [["confirm-ok", "ok"], ["confirm-autre", "autre"], ["confirm-cancel", null]] as const) {
      const reponse = d.askChoix(QUESTION, CHOIX);
      expect($("confirm-modal").classList.contains("open")).toBe(true);
      expect($("confirm-title").textContent).toBe("vieux n'accepte que l'ancienne sécurité RDP");
      expect($("confirm-message").textContent).toBe("Chiffrement faible (RC4).");
      expect($("confirm-autre").hidden).toBe(false);
      expect($("confirm-autre").textContent).toBe("Toujours pour cet hôte");
      expect($("confirm-ok").textContent).toBe("Continuer pour cette fois");
      $(bouton).click();
      expect(await reponse).toBe(attendu);
      expect($("confirm-modal").classList.contains("open")).toBe(false);
    }
  });

  it("le_focus_va_au_renoncement_et_entree_ne_consent_pas", async () => {
    const reponse = d.askChoix(QUESTION, CHOIX);
    vi.runAllTimers();
    expect(document.activeElement).toBe($("confirm-cancel"));
    expect($("confirm-ok").classList.contains("btn-danger")).toBe(true);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(await reponse).toBeNull();
  });

  it("entree_suit_le_bouton_focalise_et_echap_renonce", async () => {
    let reponse = d.askChoix(QUESTION, CHOIX);
    vi.runAllTimers();
    $("confirm-autre").focus();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(await reponse).toBe("autre");
    reponse = d.askChoix(QUESTION, CHOIX);
    vi.runAllTimers();
    $("confirm-ok").focus();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(await reponse).toBeNull();
  });

  it("une_confirmation_ordinaire_ne_montre_pas_le_second_choix", async () => {
    // Le bouton ne doit pas rester d'une question à l'autre : masqué, il sort
    // du piège de focus et de l'arbre d'accessibilité.
    const premiere = d.askChoix(QUESTION, CHOIX);
    $("confirm-cancel").click();
    await premiere;
    const seconde = d.askConfirm("Supprimer l'hôte ?");
    expect($("confirm-autre").hidden).toBe(true);
    expect($("confirm-autre").textContent).toBe("");
    $("confirm-ok").click();
    expect(await seconde).toBe(true);
    // Sans second choix demandé, askChoix non plus n'en montre pas.
    const troisieme = d.askChoix(QUESTION, { ok: CHOIX.ok });
    expect($("confirm-autre").hidden).toBe(true);
    $("confirm-cancel").click();
    expect(await troisieme).toBeNull();
  });

  it("une_question_chassee_par_une_autre_vaut_renoncement", async () => {
    const chassee = d.askChoix(QUESTION, CHOIX);
    const suivante = d.askConfirm("Autre question ?");
    expect(await chassee).toBeNull();
    $("confirm-cancel").click();
    expect(await suivante).toBe(false);
  });
});
