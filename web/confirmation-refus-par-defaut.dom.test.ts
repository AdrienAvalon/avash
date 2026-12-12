// @vitest-environment jsdom
// La boîte de confirmation de la page refuse par défaut quand l'action est
// destructive : le focus initial est sur « Annuler », Entrée suit le bouton
// focalisé, Échap refuse toujours. Une touche Entrée restée enfoncée depuis
// l'action précédente ne doit jamais valider une suppression.
import { describe, it, expect, beforeAll, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0-test") }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

function $(id: string): HTMLElement {
  return document.getElementById(id) as HTMLElement;
}

let askConfirm: (t: string, o?: { ok?: string; danger?: boolean }) => Promise<boolean>;

beforeAll(async () => {
  document.body.innerHTML = corpsIndex();
  askConfirm = (await import("./dialogues")).askConfirm;
});

afterEach(() => {
  (document.activeElement as HTMLElement | null)?.blur();
  vi.useRealTimers();
});

/** Ouvre une confirmation et laisse passer le focus différé (30 ms). */
function ouvrir(opts?: { danger?: boolean }): Promise<boolean> {
  vi.useFakeTimers();
  const reponse = askConfirm("Supprimer l'hôte ?\n\nCette action est définitive.", opts);
  vi.advanceTimersByTime(50);
  return reponse;
}

function touche(key: string): void {
  window.dispatchEvent(new KeyboardEvent("keydown", { key, cancelable: true, bubbles: true }));
}

describe("confirmation de la page : refus par défaut", () => {
  it("une_confirmation_destructive_focalise_annuler_et_entree_refuse", async () => {
    const reponse = ouvrir();
    expect(document.activeElement).toBe($("confirm-cancel"));
    touche("Enter");
    await expect(reponse).resolves.toBe(false);
    expect($("confirm-modal").classList.contains("open")).toBe(false);
  });

  it("echap_refuse_toujours", async () => {
    const destructive = ouvrir();
    touche("Escape");
    await expect(destructive).resolves.toBe(false);
    const anodine = ouvrir({ danger: false });
    expect(document.activeElement).toBe($("confirm-ok"));
    touche("Escape");
    await expect(anodine).resolves.toBe(false);
  });

  it("danger_false_focalise_ok_et_entree_valide", async () => {
    const reponse = ouvrir({ danger: false });
    expect(document.activeElement).toBe($("confirm-ok"));
    touche("Enter");
    await expect(reponse).resolves.toBe(true);
  });

  it("seul_le_clic_sur_le_bouton_rouge_valide_une_confirmation_destructive", async () => {
    const reponse = ouvrir();
    $("confirm-ok").click();
    await expect(reponse).resolves.toBe(true);
  });
});
