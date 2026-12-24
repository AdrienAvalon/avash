// @vitest-environment jsdom
// Le manifeste latest.json ne sert que l'AppImage (Linux), le setup NSIS
// (Windows) et l'app (macOS) : ailleurs, le greffon updater téléchargerait une
// AppImage que l'installeur refuse. Deux cas distincts :
//  - Flatpak, AUR, Flathub : c'est le gestionnaire de paquets qui met à jour
//    (canal « gestionnaire ») ;
//  - .deb/.rpm installé à la main : aucun dépôt ne le met à jour ; le
//    manifeste est lu et l'on renvoie vers la page de release (canal « paquet ») ;
//  - archive portable Windows (avash-ui.exe brut, non estampillé) : le greffon
//    installerait le setup NSIS ailleurs (%LOCALAPPDATA%\Programs) en laissant le
//    dossier portable en arrière, qui reproposerait la mise à jour à chaque
//    lancement (canal « archive ») : on renvoie vers la page de release.
// Le front interroge la commande canal_de_mise_a_jour et, hors du canal
// « greffon », n'appelle jamais downloadAndInstall (ni checkUpdate pour le
// gestionnaire de paquets ; l'archive lit le manifeste). Chaque canal affiche
// son message ; le chemin greffon (AppImage, Windows installé) reste intact.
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

describe("la vérification des mises à jour respecte l'emballage", () => {
  beforeEach(() => {
    check.mockReset();
    relaunch.mockReset();
    invoke.mockReset();
    askConfirm.mockReset();
    notify.mockReset();
    notifyErreur.mockReset();
    monterDom();
  });

  it("canal « gestionnaire » (Flatpak/AUR/Flathub) : ni checkUpdate ni téléchargement, on renvoie au gestionnaire de paquets", async () => {
    invoke.mockResolvedValue("gestionnaire"); // canal_de_mise_a_jour
    await chargerEtCliquer();
    await vi.waitFor(() => expect(notify).toHaveBeenCalled());

    expect(invoke).toHaveBeenCalledWith("canal_de_mise_a_jour");
    expect(check).not.toHaveBeenCalled();
    expect(notify).toHaveBeenCalledWith("maj-gere-par-paquet", "info");
    expect(notifyErreur).not.toHaveBeenCalled();
  });

  // Sur l'archive portable, le manifeste est lu avant d'annoncer une version ;
  // rien n'est jamais téléchargé sur ce canal.
  it("canal « archive » (portable Windows) : la version disponible est nommée, sans téléchargement", async () => {
    invoke.mockResolvedValue("archive"); // canal_de_mise_a_jour
    const downloadAndInstall = vi.fn();
    const download = vi.fn();
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", downloadAndInstall, download });
    await chargerEtCliquer();
    await vi.waitFor(() => expect(notify).toHaveBeenCalled());

    expect(invoke).toHaveBeenCalledWith("canal_de_mise_a_jour");
    expect(check).toHaveBeenCalledTimes(1);
    // Message distinct : surtout pas « gestionnaire de paquets » sur Windows.
    expect(notify).toHaveBeenCalledWith("maj-archive-portable", "info");
    expect(notify).not.toHaveBeenCalledWith("maj-gere-par-paquet", "info");
    expect(downloadAndInstall).not.toHaveBeenCalled();
    expect(download).not.toHaveBeenCalled();
    expect(askConfirm).not.toHaveBeenCalled();
    expect(notifyErreur).not.toHaveBeenCalled();
  });

  it("canal « paquet » (.deb/.rpm) : la version disponible est nommée, sans téléchargement", async () => {
    invoke.mockResolvedValue("paquet"); // canal_de_mise_a_jour
    const downloadAndInstall = vi.fn();
    const download = vi.fn();
    check.mockResolvedValue({ version: "9.9.9", currentVersion: "1.2.3", downloadAndInstall, download });
    await chargerEtCliquer();
    await vi.waitFor(() => expect(notify).toHaveBeenCalled());

    expect(check).toHaveBeenCalledTimes(1);
    expect(notify).toHaveBeenCalledWith("maj-paquet-deb-rpm", "info");
    expect(notify).not.toHaveBeenCalledWith("maj-gere-par-paquet", "info");
    expect(downloadAndInstall).not.toHaveBeenCalled();
    expect(download).not.toHaveBeenCalled();
    expect(askConfirm).not.toHaveBeenCalled();
    expect(notifyErreur).not.toHaveBeenCalled();
  });

  it("canal « paquet » à jour : la pastille dit « à jour »", async () => {
    invoke.mockResolvedValue("paquet");
    check.mockResolvedValue(null);
    await chargerEtCliquer();
    await vi.waitFor(() => expect(document.getElementById("app-version")!.textContent).toBe("maj-a-jour"));
    expect(notify).not.toHaveBeenCalled();
  });

  it("canal « archive » à jour : la pastille dit « à jour » et ne prétend pas qu'une version existe", async () => {
    invoke.mockResolvedValue("archive");
    check.mockResolvedValue(null);
    await chargerEtCliquer();
    await vi.waitFor(() => expect(document.getElementById("app-version")!.textContent).toBe("maj-a-jour"));
    expect(notify).not.toHaveBeenCalled();
  });

  it("canal « greffon » (AppImage/Windows installé) : checkUpdate est appelée et l'installation intégrée reste possible", async () => {
    invoke.mockResolvedValue("greffon"); // canal_de_mise_a_jour
    const downloadAndInstall = vi.fn().mockResolvedValue(undefined);
    check.mockResolvedValue({
      version: "9.9.9",
      currentVersion: "1.2.3",
      body: "notes",
      downloadAndInstall,
    });
    askConfirm.mockResolvedValue(true); // installer, puis redémarrer
    relaunch.mockResolvedValue(undefined);

    await chargerEtCliquer();
    await vi.waitFor(() => expect(downloadAndInstall).toHaveBeenCalled());

    expect(check).toHaveBeenCalledTimes(1);
    expect(relaunch).toHaveBeenCalled();
  });
});
