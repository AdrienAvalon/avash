// @vitest-environment jsdom
// checkUpdate(), downloadAndInstall() et relaunch() ont chacun leur message
// d'échec : une signature invalide, un réseau coupé pendant le téléchargement
// ou un AppImage non inscriptible ne passent pas pour un échec de vérification.
import { describe, it, expect, beforeEach, vi } from "vitest";

const check = vi.hoisted(() => vi.fn());
const relaunch = vi.hoisted(() => vi.fn());
const invoke = vi.hoisted(() => vi.fn());
const askConfirm = vi.hoisted(() => vi.fn());
const notify = vi.hoisted(() => vi.fn());
const notifyErreur = vi.hoisted(() => vi.fn());

vi.mock("@tauri-apps/plugin-updater", () => ({ check }));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("./dialogues", () => ({ askConfirm }));
vi.mock("./notifications", () => ({ notify, notifyErreur }));
// t renvoie sa clé : on vérifie le contrôle de flux, pas la traduction (déjà
// couverte par i18n.test.ts), et on évite les écouteurs câblés par i18n.
vi.mock("./i18n", () => ({ t: (cle: string) => cle, tTexte: (cle: string) => cle, langue: () => "fr" }));

/** Le seul élément lu par maj.ts : la pastille de version qui porte le clic. */
function monterDom() {
  document.body.innerHTML = `<span id="app-version">1.2.3</span>`;
}

/** (Re)charge maj.ts sur le DOM courant puis déclenche le clic de vérification. */
async function chargerEtCliquer() {
  vi.resetModules();
  await import("./maj");
  document.getElementById("app-version")!.dispatchEvent(new Event("click"));
}

describe("un échec d'installation ou de redémarrage n'est pas annoncé comme un échec de vérification", () => {
  beforeEach(() => {
    check.mockReset();
    relaunch.mockReset();
    invoke.mockReset();
    askConfirm.mockReset();
    notify.mockReset();
    notifyErreur.mockReset();
    monterDom();
    invoke.mockResolvedValue("greffon"); // canal_de_mise_a_jour : chemin installable
  });

  it("le téléchargement/installation qui échoue affiche le message d'installation, pas celui de vérification", async () => {
    const downloadAndInstall = vi.fn().mockRejectedValue(new Error("réseau coupé"));
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", body: "notes", downloadAndInstall });
    askConfirm.mockResolvedValue(true); // « Installer » confirmé

    await chargerEtCliquer();
    await vi.waitFor(() => expect(notifyErreur).toHaveBeenCalled());

    expect(downloadAndInstall).toHaveBeenCalled();
    expect(notifyErreur).toHaveBeenCalledWith("maj-installation-impossible");
    expect(notifyErreur).not.toHaveBeenCalledWith("maj-verification-impossible");
    expect(relaunch).not.toHaveBeenCalled();
  });

  it("le redémarrage qui échoue affiche le message de redémarrage (mise à jour déjà installée), pas celui de vérification", async () => {
    const downloadAndInstall = vi.fn().mockResolvedValue(undefined);
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", body: "notes", downloadAndInstall });
    askConfirm.mockResolvedValue(true); // « Installer » puis « Redémarrer » confirmés
    relaunch.mockRejectedValue(new Error("processus refusé"));

    await chargerEtCliquer();
    await vi.waitFor(() => expect(notifyErreur).toHaveBeenCalled());

    expect(downloadAndInstall).toHaveBeenCalled();
    expect(notifyErreur).toHaveBeenCalledWith("maj-redemarrage-impossible");
    expect(notifyErreur).not.toHaveBeenCalledWith("maj-verification-impossible");
  });

  // `relaunch()` quitte sans
  // la sortie normale où le cœur clôt les journaux de session et l'index.
  it("le journal des sessions est clos avant le redémarrage", async () => {
    const ordre: string[] = [];
    const downloadAndInstall = vi.fn().mockResolvedValue(undefined);
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", body: "notes", downloadAndInstall });
    askConfirm.mockResolvedValue(true);
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "journal_arreter") ordre.push("journal");
      return Promise.resolve("greffon");
    });
    relaunch.mockImplementation(() => { ordre.push("redemarrer"); return Promise.resolve(); });

    await chargerEtCliquer();
    await vi.waitFor(() => expect(relaunch).toHaveBeenCalled());
    expect(ordre).toEqual(["journal", "redemarrer"]);
  });

  it("la vérification qui échoue garde le message de vérification (non-régression)", async () => {
    check.mockRejectedValue(new Error("hors ligne"));

    await chargerEtCliquer();
    await vi.waitFor(() => expect(notifyErreur).toHaveBeenCalled());

    expect(notifyErreur).toHaveBeenCalledWith("maj-verification-impossible");
    expect(notifyErreur).not.toHaveBeenCalledWith("maj-installation-impossible");
  });

  it("« Annuler » n'installe rien", async () => {
    const downloadAndInstall = vi.fn().mockResolvedValue(undefined);
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", body: "notes", downloadAndInstall });
    askConfirm.mockResolvedValue(false);
    await chargerEtCliquer();
    await vi.waitFor(() => expect(askConfirm).toHaveBeenCalledTimes(1));
    await new Promise((r) => setTimeout(r, 0));
    expect(downloadAndInstall).not.toHaveBeenCalled();
    expect(relaunch).not.toHaveBeenCalled();
    expect(document.getElementById("app-version")!.textContent).toBe("1.2.3");
  });

  // Redémarrer couperait les sessions ouvertes.
  it("refuser le redémarrage laisse Avash tourner, journal ouvert", async () => {
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", body: "notes", downloadAndInstall: vi.fn().mockResolvedValue(undefined) });
    askConfirm.mockResolvedValueOnce(true).mockResolvedValueOnce(false);
    await chargerEtCliquer();
    await vi.waitFor(() => expect(askConfirm).toHaveBeenCalledTimes(2));
    await new Promise((r) => setTimeout(r, 0));
    expect(relaunch).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith("journal_arreter");
  });

  it("un second clic pendant la vérification n'en lance pas une autre", async () => {
    let repondre: (u: null) => void = () => {};
    check.mockReturnValue(new Promise((r) => { repondre = r; }));
    await chargerEtCliquer();
    await vi.waitFor(() => expect(check).toHaveBeenCalledTimes(1));
    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await new Promise((r) => setTimeout(r, 0));
    expect(check).toHaveBeenCalledTimes(1);
    repondre(null);
    await vi.waitFor(() => expect(document.getElementById("app-version")!.textContent).toBe("maj-a-jour"));
  });
});
