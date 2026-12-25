// @vitest-environment jsdom
// Sous Windows, le greffon lance l'installeur NSIS puis termine Avash d'office.
// Si des sessions sont ouvertes, Avash demande : installer maintenant (onglets
// fermés d'abord), ou au prochain lancement ; Échap ne reporte rien. Au
// lancement, une mise à jour reportée se redemande.
import { describe, it, expect, beforeEach, vi } from "vitest";

const check = vi.hoisted(() => vi.fn());
const invoke = vi.hoisted(() => vi.fn());
const askConfirm = vi.hoisted(() => vi.fn());
const askChoix = vi.hoisted(() => vi.fn());
const notify = vi.hoisted(() => vi.fn());
const notifyErreur = vi.hoisted(() => vi.fn());
const estWindows = vi.hoisted(() => vi.fn(() => true));

vi.mock("@tauri-apps/plugin-updater", () => ({ check }));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("./dialogues", () => ({ askConfirm, askChoix }));
vi.mock("./notifications", () => ({ notify, notifyErreur }));
vi.mock("./vnc-clavier", () => ({ estWindows }));
const traduction = vi.hoisted(() => (cle: string, v?: Record<string, unknown>) => (v ? `${cle} ${JSON.stringify(v)}` : cle));
vi.mock("./i18n", () => ({ t: traduction, tTexte: traduction, pluriel: (n: number) => n > 1, langue: () => "fr" }));

type Maj = typeof import("./maj");

function miseAJour() {
  return {
    version: "9.9.9",
    currentVersion: "1.2.3",
    body: "",
    download: vi.fn().mockResolvedValue(undefined),
    install: vi.fn().mockResolvedValue(undefined),
    downloadAndInstall: vi.fn().mockResolvedValue(undefined),
  };
}

async function charger(): Promise<Maj> {
  vi.resetModules();
  return import("./maj");
}

describe("mise à jour sous Windows avec des sessions ouvertes", () => {
  beforeEach(() => {
    for (const f of [check, invoke, askConfirm, askChoix, notify, notifyErreur]) f.mockReset();
    estWindows.mockReturnValue(true);
    invoke.mockResolvedValue("greffon");
    localStorage.clear();
    document.body.innerHTML = `<span id="app-version">1.2.3</span>`;
  });

  it("demande avant de fermer les sessions, et les ferme avant d'installer maintenant", async () => {
    const maj = await charger();
    const ordre: string[] = [];
    const u = miseAJour();
    u.install.mockImplementation(() => { ordre.push("installer"); return Promise.resolve(); });
    maj.brancherSessionsPourMaj({ nombre: () => 3, fermerTout: () => { ordre.push("fermer"); return Promise.resolve(); } });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true); // installer ?
    askChoix.mockResolvedValueOnce("ok"); // maintenant

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(u.install).toHaveBeenCalled());

    expect(askConfirm).toHaveBeenCalledTimes(1);
    expect(askChoix).toHaveBeenCalledTimes(1);
    const [question, options] = askChoix.mock.calls[0];
    expect(question).toContain("maj-sessions-fermees-pluriel");
    expect(question).toContain('"n":3');
    expect(options).toMatchObject({ ok: "maj-installer-maintenant", annuler: "maj-au-prochain-lancement" });
    expect(ordre).toEqual(["fermer", "installer"]);
    expect(u.downloadAndInstall).not.toHaveBeenCalled();
  });

  it("une autre fenêtre d'Avash se dit, et un refus n'installe rien", async () => {
    const maj = await charger();
    const u = miseAJour();
    maj.brancherSessionsPourMaj({ nombre: () => 0, fermerTout: () => Promise.resolve() });
    check.mockResolvedValue(u);
    invoke.mockImplementation((cmd: string) => Promise.resolve(cmd === "maj_autre_fenetre" ? true : "greffon"));
    askConfirm.mockResolvedValueOnce(true).mockResolvedValueOnce(false);

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(askConfirm).toHaveBeenCalledTimes(2));

    expect(askConfirm.mock.calls[1][0]).toBe("maj-autre-fenetre");
    expect(u.install).not.toHaveBeenCalled();
  });

  // L'installeur quitte Avash
  // par `std::process::exit`, sans la sortie normale où le cœur clôt les
  // journaux de session et l'index. Le front le demande donc lui-même, après
  // avoir fermé les onglets et avant d'installer.
  it("clôt le journal des sessions après les onglets et avant l'installeur", async () => {
    const maj = await charger();
    const ordre: string[] = [];
    const u = miseAJour();
    u.install.mockImplementation(() => { ordre.push("installer"); return Promise.resolve(); });
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "journal_arreter") ordre.push("journal");
      return Promise.resolve("greffon");
    });
    maj.brancherSessionsPourMaj({ nombre: () => 1, fermerTout: () => { ordre.push("fermer"); return Promise.resolve(); } });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true);
    askChoix.mockResolvedValueOnce("ok");

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(u.install).toHaveBeenCalled());
    expect(ordre).toEqual(["fermer", "journal", "installer"]);
  });

  it("un journal qui ne se clôt pas n'empêche pas l'installation", async () => {
    const maj = await charger();
    const u = miseAJour();
    invoke.mockImplementation((cmd: string) =>
      cmd === "journal_arreter" ? Promise.reject(new Error("fil arrêté")) : Promise.resolve("greffon"));
    maj.brancherSessionsPourMaj({ nombre: () => 0, fermerTout: async () => {} });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true);

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(u.install).toHaveBeenCalled());
    expect(notifyErreur).not.toHaveBeenCalled();
  });

  it("au prochain lancement : rien n'est fermé ni installé, et la version est retenue", async () => {
    const maj = await charger();
    const fermerTout = vi.fn().mockResolvedValue(undefined);
    const u = miseAJour();
    maj.brancherSessionsPourMaj({ nombre: () => 1, fermerTout });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true);
    askChoix.mockResolvedValueOnce("second");

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(notify).toHaveBeenCalled());

    expect(askChoix.mock.calls[0][0]).toContain("maj-sessions-fermees ");
    expect(fermerTout).not.toHaveBeenCalled();
    expect(u.install).not.toHaveBeenCalled();
    expect(localStorage.getItem("avash.maj.au-prochain-lancement")).toBe("9.9.9");
  });

  it("Échap sur la question des sessions ne reporte rien et n'installe rien", async () => {
    const maj = await charger();
    const fermerTout = vi.fn().mockResolvedValue(undefined);
    const u = miseAJour();
    maj.brancherSessionsPourMaj({ nombre: () => 1, fermerTout });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true);
    askChoix.mockResolvedValueOnce(null);

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(askChoix).toHaveBeenCalledTimes(1));
    await new Promise((r) => setTimeout(r, 10));
    expect(fermerTout).not.toHaveBeenCalled();
    expect(u.install).not.toHaveBeenCalled();
    expect(localStorage.getItem("avash.maj.au-prochain-lancement")).toBeNull();
  });

  it("au lancement suivant, la mise à jour reportée se redemande, puis s'installe si l'on accepte", async () => {
    localStorage.setItem("avash.maj.au-prochain-lancement", "9.9.9");
    const u = miseAJour();
    check.mockResolvedValue(u);
    askChoix.mockResolvedValueOnce("ok");
    await charger(); // le chargement de la page lance l'installation reportée
    await vi.waitFor(() => expect(u.install).toHaveBeenCalled());
    expect(askChoix.mock.calls[0][0]).toContain("maj-reportee-question");
    expect(localStorage.getItem("avash.maj.au-prochain-lancement")).toBeNull();
  });

  it("au lancement suivant, « Plus tard » garde le report et Échap l'oublie, sans rien installer", async () => {
    localStorage.setItem("avash.maj.au-prochain-lancement", "9.9.9");
    let u = miseAJour();
    check.mockResolvedValue(u);
    askChoix.mockResolvedValueOnce("second");
    await charger();
    await vi.waitFor(() => expect(askChoix).toHaveBeenCalledTimes(1));
    await new Promise((r) => setTimeout(r, 10));
    expect(u.install).not.toHaveBeenCalled();
    expect(localStorage.getItem("avash.maj.au-prochain-lancement")).toBe("9.9.9");

    u = miseAJour();
    check.mockResolvedValue(u);
    askChoix.mockResolvedValueOnce(null);
    await charger();
    await vi.waitFor(() => expect(askChoix).toHaveBeenCalledTimes(2));
    await new Promise((r) => setTimeout(r, 10));
    expect(u.install).not.toHaveBeenCalled();
    expect(localStorage.getItem("avash.maj.au-prochain-lancement")).toBeNull();
  });

  it("sans session ouverte, l'installation part sans seconde question", async () => {
    const maj = await charger();
    const u = miseAJour();
    maj.brancherSessionsPourMaj({ nombre: () => 0, fermerTout: async () => {} });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true);

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(u.install).toHaveBeenCalled());
    expect(askConfirm).toHaveBeenCalledTimes(1);
  });

  it("un téléchargement en échec ne ferme aucune session", async () => {
    const maj = await charger();
    const fermerTout = vi.fn();
    const u = miseAJour();
    u.download.mockRejectedValue(new Error("réseau coupé"));
    maj.brancherSessionsPourMaj({ nombre: () => 2, fermerTout });
    check.mockResolvedValue(u);
    askConfirm.mockResolvedValueOnce(true);

    document.getElementById("app-version")!.dispatchEvent(new Event("click"));
    await vi.waitFor(() => expect(notifyErreur).toHaveBeenCalled());
    expect(fermerTout).not.toHaveBeenCalled();
    expect(u.install).not.toHaveBeenCalled();
  });

  const REPORT = "avash.maj.au-prochain-lancement";
  const pause = () => new Promise((r) => setTimeout(r, 0));

  it("sans report, le lancement ne vérifie rien", async () => {
    await charger();
    await pause();
    expect(check).not.toHaveBeenCalled();
  });

  it("un report d'une autre installation (portable, autre système) s'oublie sans rien demander", async () => {
    for (const [canal, windows] of [["archive", true], ["greffon", false]] as const) {
      localStorage.setItem(REPORT, "9.9.9");
      invoke.mockResolvedValue(canal);
      estWindows.mockReturnValue(windows);
      await charger();
      await vi.waitFor(() => expect(localStorage.getItem(REPORT)).toBeNull());
    }
    expect([check.mock.calls.length, askChoix.mock.calls.length]).toEqual([0, 0]);
  });

  it("hors ligne au lancement, le report tient ; déjà à jour, il s'oublie", async () => {
    localStorage.setItem(REPORT, "9.9.9");
    check.mockRejectedValueOnce(new Error("hors ligne"));
    await charger();
    await vi.waitFor(() => expect(check).toHaveBeenCalledTimes(1));
    await pause();
    expect(localStorage.getItem(REPORT)).toBe("9.9.9");
    check.mockResolvedValueOnce(null);
    await charger();
    await vi.waitFor(() => expect(localStorage.getItem(REPORT)).toBeNull());
    expect(askChoix).not.toHaveBeenCalled();
  });
});
