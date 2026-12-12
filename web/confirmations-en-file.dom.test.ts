// @vitest-environment jsdom
// La boîte de confirmation est unique : une seconde demande (venue d'un
// événement réseau, comme « se connecter sans NLA ») attend que la première ait
// sa réponse. Elle ne remplace jamais la question affichée sous le clic de
// l'utilisateur, et chaque réponse va à la question qui était à l'écran.
import { describe, it, expect, beforeAll, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("1.2.3") }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: vi.fn(), writeText: vi.fn() }));

let dialogues: typeof import("./dialogues");
const el = (id: string) => document.getElementById(id) as HTMLElement;
const ouverte = (id: string) => el(id).classList.contains("open");

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  dialogues = await import("./dialogues");
});

afterEach(async () => {
  // Rien ne doit rester ouvert ni en file pour le test suivant.
  for (let i = 0; i < 5 && ouverte("confirm-modal"); i++) el("confirm-cancel").click();
  for (let i = 0; i < 5 && ouverte("ask-modal"); i++) el("ask-cancel").click();
  await vi.runAllTimersAsync().catch(() => {});
  vi.useRealTimers();
  (document.activeElement as HTMLElement | null)?.blur();
});

describe("confirmations en file", () => {
  it("une seconde confirmation ne remplace pas la question affichée", async () => {
    vi.useFakeTimers();
    const a = dialogues.askConfirm("Fermer l'onglet ?", { ok: "Fermer" });
    const b = dialogues.askConfirm("Se connecter sans NLA ?", { ok: "Se connecter sans NLA", danger: true });
    expect(el("confirm-title").textContent).toBe("Fermer l'onglet ?");
    expect(el("confirm-ok").textContent).toBe("Fermer");
    let bResolue = false;
    void b.then(() => (bResolue = true));
    el("confirm-ok").click();
    expect(await a).toBe(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(bResolue).toBe(false);
    // La seconde question s'affiche seulement maintenant, et attend sa propre réponse.
    expect(ouverte("confirm-modal")).toBe(true);
    expect(el("confirm-title").textContent).toBe("Se connecter sans NLA ?");
    el("confirm-cancel").click();
    expect(await b).toBe(false);
    expect(ouverte("confirm-modal")).toBe(false);
  });

  it("une demande en file dont l'objet a disparu n'ouvre pas la boîte", async () => {
    vi.useFakeTimers();
    const a = dialogues.askConfirm("Première ?");
    let voulu = true;
    const b = dialogues.askConfirm("Oublier l'ancienne clé ?", { encoreVoulu: () => voulu });
    voulu = false;
    el("confirm-cancel").click();
    expect(await a).toBe(false);
    expect(await b).toBe(false);
    expect(ouverte("confirm-modal")).toBe(false);
  });

  it("une touche Entrée répétée ne valide pas la question suivante", async () => {
    vi.useFakeTimers();
    const a = dialogues.askConfirm("Installer la mise à jour ?", { danger: false });
    const b = dialogues.askConfirm("Oublier l'ancienne clé ?", { danger: true });
    await vi.advanceTimersByTimeAsync(30);
    expect(document.activeElement).toBe(el("confirm-ok"));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(await a).toBe(true);
    // La touche reste enfoncée : la répétition arrive avant le focus différé.
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", repeat: true }));
    let bResolue = false;
    void b.then(() => (bResolue = true));
    await vi.advanceTimersByTimeAsync(0);
    expect(bResolue).toBe(false);
    // Un nouvel appui avant le focus différé ne valide pas non plus.
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(await b).toBe(false);
  });

  it("la saisie de texte attend aussi son tour", async () => {
    vi.useFakeTimers();
    const a = dialogues.askText("Renommer", "Nom", "a.txt");
    const b = dialogues.askText("Nouveau dossier", "Nom", "");
    expect(el("ask-title").textContent).toBe("Renommer");
    (el("ask-input") as HTMLInputElement).value = "b.txt";
    el("ask-submit").click();
    expect(await a).toBe("b.txt");
    expect(el("ask-title").textContent).toBe("Nouveau dossier");
    el("ask-cancel").click();
    expect(await b).toBeNull();
  });
});
