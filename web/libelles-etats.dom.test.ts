// @vitest-environment jsdom
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false),
    minimize: vi.fn(),
    toggleMaximize: () => Promise.resolve(),
    close: vi.fn(),
    onResized: () => Promise.resolve(() => {}),
    onCloseRequested: () => Promise.resolve(() => {}), onFocusChanged: () => Promise.resolve(() => {}),
    startResizeDragging: vi.fn(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
}));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas).
 *  Les balises sont retirées par le DOM d'un `<template>`, qui n'exécute
 *  rien, plutôt que par une expression régulière (refusée par CodeQL). */
function corpsIndex(): string {
  const gabarit = document.createElement("template");
  gabarit.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  for (const script of gabarit.content.querySelectorAll("script")) script.remove();
  return gabarit.innerHTML;
}

/** jsdom n'a pas matchMedia, que theme.ts (importé en cascade) appelle au chargement. */
function shimsNavigateur(): void {
  window.matchMedia = ((): MediaQueryList =>
    ({
      matches: false,
      media: "",
      onchange: null,
      addEventListener: () => {},
      removeEventListener: () => {},
      addListener: () => {},
      removeListener: () => {},
      dispatchEvent: () => false,
    }) as unknown as MediaQueryList) as typeof window.matchMedia;
}


// Les libellés et les états disent ce qui se passe réellement.
let etat: typeof import("./etat");
let dialogues: typeof import("./dialogues");
let dossiers: typeof import("./dossiers");
let tunnels: typeof import("./tunnels");
let i18n: typeof import("./i18n");

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
  etat = await import("./etat");
  dialogues = await import("./dialogues");
  dossiers = await import("./dossiers");
  tunnels = await import("./tunnels");
  i18n = await import("./i18n");
});

beforeEach(() => {
  invoke.mockClear();
  invoke.mockResolvedValue([]);
});

const $id = (id: string) => document.getElementById(id)!;

describe("boutons qui disent l'action", () => {
  it("la boîte de saisie prend le libellé demandé, puis revient à « OK »", () => {
    void dialogues.askText("Nouveau dossier", "Nom", "", i18n.t("creer"));
    expect($id("ask-submit").textContent).toBe("Create");
    // Une demande attend la réponse à la précédente : on répond d'abord.
    $id("ask-cancel").click();
    void dialogues.askText("Repère", "Titre", "");
    expect($id("ask-submit").textContent).toBe("OK");
    $id("ask-cancel").click();
  });

  it("supprimer un hôte se confirme par « Supprimer », pas « Confirmer »", async () => {
    etat.state.hosts = [{ alias: "bastion", hostname: "203.0.113.10", user: "ops", port: 22, folder: "prod" } as never];
    const menu = $id("host-context");
    menu.dataset.alias = "bastion";
    menu.querySelector<HTMLElement>('[data-act="delete"]')!.click();
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    expect($id("confirm-ok").textContent).toBe(i18n.t("supprimer"));
    $id("confirm-cancel").click();
  });
});

describe("déplacer un hôte", () => {
  it("nomme l'hôte, marque son dossier actuel et n'active « Créer et déplacer » qu'avec un nom", () => {
    etat.state.hosts = [{ alias: "bastion", hostname: "203.0.113.10", user: "ops", port: 22, folder: "prod" } as never];
    etat.state.folders = ["prod", "lab"];
    dossiers.openMoveModal(["ssh:bastion"]);
    expect($id("move-modal-title").textContent).toBe(i18n.tTexte("deplacer-hote-vers", { nom: "bastion" }));
    const lignes = [...document.querySelectorAll<HTMLButtonElement>("#move-list .move-row")];
    const actuelle = lignes.filter((l) => l.disabled);
    expect(actuelle).toHaveLength(1);
    expect(actuelle[0].textContent).toBe(i18n.tTexte("dossiers-actuel", { dossier: "prod" }));
    const bouton = $id("move-submit") as HTMLButtonElement;
    expect(bouton.disabled).toBe(true);
    const champ = $id("move-new") as HTMLInputElement;
    champ.value = "prod/web";
    champ.dispatchEvent(new Event("input"));
    expect(bouton.disabled).toBe(false);
    dossiers.closeMoveModal();
  });
});

describe("tunnels ouverts depuis une session", () => {
  it("proposent l'hôte de l'onglet actif, et rien pour une connexion directe", () => {
    etat.state.hosts = [
      { alias: "web-1", hostname: "10.0.0.1", user: "deploy", port: 22, folder: "" } as never,
      { alias: "test-ssh", hostname: "127.0.0.1", user: "moi", port: 22, folder: "" } as never,
    ];
    etat.state.sessions.set(42, { alias: "test-ssh" } as never);
    etat.state.active = 42;
    expect(tunnels.hoteDeLOngletActif()).toBe("test-ssh");
    etat.state.sessions.set(43, { alias: "deploy@203.0.113.9" } as never);
    etat.state.active = 43;
    expect(tunnels.hoteDeLOngletActif()).toBeUndefined();
    etat.state.active = null;
    etat.state.sessions.delete(42);
    etat.state.sessions.delete(43);
  });
});
