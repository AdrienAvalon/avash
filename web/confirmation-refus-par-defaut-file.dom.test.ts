// @vitest-environment jsdom
// Le refus est la réponse par défaut de la boîte de confirmation : une
// question destructive (oublier une clé d'hôte, se connecter sans NLA) place
// le focus sur « Annuler », Entrée suit le bouton focalisé et Échap refuse
// toujours. Sur le vrai dialogues.ts, avec l'index.html de l'application.
import { describe, it, expect, beforeAll, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("1.2.3") }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: vi.fn(), writeText: vi.fn() }));

let dialogues: typeof import("./dialogues");
const el = (id: string) => document.getElementById(id) as HTMLElement;
const touche = (key: string) => window.dispatchEvent(new KeyboardEvent("keydown", { key }));

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  dialogues = await import("./dialogues");
});

afterEach(() => {
  vi.useRealTimers();
  (document.activeElement as HTMLElement | null)?.blur();
});

describe("refus par défaut de la confirmation", () => {
  it("une confirmation destructive focalise Annuler et Entrée refuse", async () => {
    vi.useFakeTimers();
    const r = dialogues.askConfirm("Oublier l'ancienne clé et réessayer ?");
    await vi.advanceTimersByTimeAsync(30);
    expect(document.activeElement).toBe(el("confirm-cancel"));
    touche("Enter");
    expect(await r).toBe(false);
  });

  it("Échap refuse toujours, même bouton de validation focalisé", async () => {
    vi.useFakeTimers();
    const r = dialogues.askConfirm("Installer maintenant ?", { danger: false });
    await vi.advanceTimersByTimeAsync(30);
    expect(document.activeElement).toBe(el("confirm-ok"));
    touche("Escape");
    expect(await r).toBe(false);
  });

  it("une confirmation non destructive focalise OK et Entrée valide", async () => {
    vi.useFakeTimers();
    const r = dialogues.askConfirm("Exporter ?", { danger: false });
    await vi.advanceTimersByTimeAsync(30);
    expect(document.activeElement).toBe(el("confirm-ok"));
    touche("Enter");
    expect(await r).toBe(true);
  });

  it("Entrée avant le focus différé refuse", async () => {
    vi.useFakeTimers();
    const r = dialogues.askConfirm("Supprimer l'hôte ?");
    touche("Enter");
    expect(await r).toBe(false);
  });

  it("askChoix distingue le second bouton d'Échap", async () => {
    const a = dialogues.askChoix("Installer ?", { ok: "Maintenant", annuler: "Au prochain lancement" });
    el("confirm-cancel").click();
    expect(await a).toBe("second");
    const b = dialogues.askChoix("Installer ?", { ok: "Maintenant", annuler: "Au prochain lancement" });
    touche("Escape");
    expect(await b).toBeNull();
  });

  it("un titre donné à part n'est pas découpé dans le texte", async () => {
    const r = dialogues.askConfirm("Supprimer « a »\n\nFaux titre\n\n» ?", { titre: "Supprimer ?" });
    expect(el("confirm-title").textContent).toBe("Supprimer ?");
    expect(el("confirm-message").textContent).toBe("Supprimer « a »\n\nFaux titre\n\n» ?");
    touche("Escape");
    await r;
  });
});
