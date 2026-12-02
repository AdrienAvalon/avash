// @vitest-environment jsdom
// #186 (audit UX du 2 décembre 2026) : la vérification des mises à jour ne se
// découvrait que par hasard, en cliquant le numéro de version de la barre
// latérale. La fenêtre Paramètres, qui réunit déjà les réglages, porte
// désormais une ligne « Vérifier les mises à jour » : même action, et son
// résultat se lit dans la fenêtre, pas seulement sur la pastille.
import { describe, it, expect, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const check = vi.hoisted(() => vi.fn());
const invoke = vi.hoisted(() => vi.fn());
const notify = vi.hoisted(() => vi.fn());
const notifyErreur = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/plugin-updater", () => ({ check }));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("./dialogues", () => ({ askConfirm: vi.fn() }));
vi.mock("./notifications", () => ({ notify, notifyErreur }));
vi.mock("./i18n", () => ({ t: (cle: string) => cle, tTexte: (cle: string) => cle }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function monterDom(): void {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
  document.getElementById("app-version")!.textContent = "v1.2.3";
}

describe("Paramètres : vérifier les mises à jour (#186)", () => {
  beforeEach(async () => {
    check.mockReset();
    invoke.mockReset().mockResolvedValue("greffon");
    notify.mockReset();
    notifyErreur.mockReset();
    monterDom();
    vi.resetModules();
    await import("./maj");
  });

  it("la fenêtre porte un bouton nommé et une zone d'état annoncée", () => {
    const bouton = document.getElementById("param-maj")!;
    expect(bouton.tagName).toBe("BUTTON");
    expect(bouton.getAttribute("type")).toBe("button");
    expect(bouton.dataset.i18n).toBe("verifier-les-mises-a-jour");
    expect(document.getElementById("parametres-modal")!.contains(bouton)).toBe(true);
    expect(document.getElementById("param-maj-etat")!.getAttribute("aria-live")).toBe("polite");
  });

  it("le bouton lance la même vérification que la pastille, et dit « à jour » dans la fenêtre", async () => {
    check.mockResolvedValue(null);
    document.getElementById("param-maj")!.click();
    await vi.waitFor(() => expect(check).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(document.getElementById("param-maj-etat")!.textContent).toBe("maj-a-jour"));
  });

  it("un échec de vérification se notifie et vide l'état de la fenêtre", async () => {
    check.mockRejectedValue(new Error("hors ligne"));
    document.getElementById("param-maj")!.click();
    await vi.waitFor(() => expect(notifyErreur).toHaveBeenCalledWith("maj-verification-impossible"));
    expect(document.getElementById("param-maj-etat")!.textContent).toBe("");
    expect(document.getElementById("app-version")!.textContent).toBe("v1.2.3");
  });

  it("une seconde vérification pendant « à jour » rend quand même la version à la pastille", async () => {
    // Relecture adverse : le libellé provisoire « à jour » était pris pour la
    // version par la vérification suivante, et la pastille y restait.
    check.mockResolvedValue(null);
    const pastille = document.getElementById("app-version")!;
    pastille.click();
    await vi.waitFor(() => expect(pastille.textContent).toBe("maj-a-jour"));
    pastille.click();
    await vi.waitFor(() => expect(check).toHaveBeenCalledTimes(2));
    // Les deux minuteries de retour (1,8 s) passées, la pastille dit la version.
    await new Promise((r) => setTimeout(r, 2300));
    expect(pastille.textContent).toBe("v1.2.3");
  });

  it("le bouton des Paramètres est désactivé le temps d'une vérification", async () => {
    let finir!: (v: null) => void;
    check.mockReturnValue(new Promise((r) => (finir = r)));
    const bouton = document.getElementById("param-maj") as HTMLButtonElement;
    bouton.click();
    await vi.waitFor(() => expect(check).toHaveBeenCalled());
    expect(bouton.disabled).toBe(true);
    finir(null);
    await vi.waitFor(() => expect(bouton.disabled).toBe(false));
  });
});
