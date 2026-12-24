// @vitest-environment jsdom
// Dans la fiche d'édition d'un bureau RDP, un rejet du trousseau
// (`rdp_password_save`, `_forget`, ou le déplacement que fait
// `rdp_host_save`) émet une notification d'erreur,
// tout en gardant le bureau sauvé (`loadHosts` appelé, donc `rdp_hosts` relu) :
// le mot de passe serait sinon redemandé sans explication.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
const notifyErreur = vi.hoisted(() => vi.fn());
const notify = vi.hoisted(() => vi.fn());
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
    setFullscreen: () => Promise.resolve(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
}));
vi.mock("./notifications", () => ({ notifyErreur, notify }));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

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
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { load: () => Promise.resolve([]), ready: Promise.resolve(), add: () => {} },
  });
  window.requestIdleCallback = ((cb: () => void) => setTimeout(cb, 0)) as typeof window.requestIdleCallback;
}

function form(): HTMLFormElement {
  return document.getElementById("rdp-edit-form") as HTMLFormElement;
}
function champ(id: string): HTMLInputElement {
  return document.getElementById(id) as HTMLInputElement;
}

/** Renseigne la fiche puis soumet. `ancien` porte le compte d'origine
 *  (dataset) : l'égalité avec le compte courant décide de la migration. */
async function soumettre(opts: {
  host: string; port: string; user: string; motDePasse: string;
  ancien: { host: string; port: string; user: string; proto: string };
}): Promise<void> {
  champ("re-id").value = "bureau-1";
  champ("re-name").value = "Bureau";
  champ("re-addr").value = opts.host;
  champ("re-user").value = opts.user;
  champ("re-port").value = opts.port;
  champ("re-password").value = opts.motDePasse;
  (document.getElementById("re-proto") as HTMLSelectElement).value = "rdp";
  const f = form();
  f.dataset.oldHost = opts.ancien.host;
  f.dataset.oldPort = opts.ancien.port;
  f.dataset.oldUser = opts.ancien.user;
  f.dataset.oldProto = opts.ancien.proto;
  f.dispatchEvent(new Event("submit", { cancelable: true }));
  // Laisser filer la chaîne de promesses du gestionnaire (invoke moqués).
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("rdp_hosts"));
}

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
  const i18n = await import("./i18n");
  i18n.setLangue("fr");
});

beforeEach(() => {
  invoke.mockReset();
  notifyErreur.mockReset();
  notify.mockReset();
  // Tout réussit par défaut, sauf le rejet posé par chaque test.
  invoke.mockResolvedValue([]);
});

describe("Fiche RDP : l'échec du trousseau ne doit plus être avalé", () => {
  it("notifie quand rdp_password_save échoue, et enregistre quand même le bureau", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_password_save") return Promise.reject(new Error("Écriture dans le trousseau impossible"));
      return Promise.resolve([]);
    });

    // Compte inchangé : seule la sauvegarde du mot de passe est tentée.
    await soumettre({
      host: "10.0.0.5", port: "3389", user: "alice", motDePasse: "secret",
      ancien: { host: "10.0.0.5", port: "3389", user: "alice", proto: "rdp" },
    });

    // L'échec est signalé (message de mémorisation).
    expect(notifyErreur).toHaveBeenCalledTimes(1);
    expect(notifyErreur.mock.calls[0][0]).toContain("Mémorisation impossible");
    // Le bureau reste enregistré : rdp_host_save émis et la liste rechargée.
    expect(invoke).toHaveBeenCalledWith("rdp_host_save", expect.anything());
    expect(invoke).toHaveBeenCalledWith("rdp_hosts");
  });

  it("ne déplace plus le mot de passe elle-même : le natif le fait dans rdp_host_save, et son avertissement est notifié", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "rdp_host_save") {
        return Promise.resolve({ id: "bureau-1", avertissement: "Bureau enregistré, mais le mot de passe mémorisé n'a pas pu être déplacé : trousseau verrouillé" });
      }
      return Promise.resolve([]);
    });

    // Changement de port sans nouveau mot de passe : le natif fait suivre.
    await soumettre({
      host: "10.0.0.5", port: "3390", user: "alice", motDePasse: "",
      ancien: { host: "10.0.0.5", port: "3389", user: "alice", proto: "rdp" },
    });

    const appel = invoke.mock.calls.find(([cmd]) => cmd === "rdp_host_save");
    expect(appel?.[1]).toMatchObject({ reprendreMotDePasse: true, port: 3390 });
    // Aucun déplacement aux comptes choisis par la page.
    expect(invoke.mock.calls.map(([cmd]) => cmd)).not.toContain("rdp_password_move");
    expect(notifyErreur).toHaveBeenCalledTimes(1);
    expect(notifyErreur.mock.calls[0][0]).toContain("n'a pas pu être déplacé");
    expect(invoke).toHaveBeenCalledWith("rdp_hosts");
  });

  it("un mot de passe saisi demande au natif de ne pas reprendre l'ancien", async () => {
    await soumettre({
      host: "10.0.0.9", port: "3389", user: "alice", motDePasse: "secret",
      ancien: { host: "10.0.0.5", port: "3389", user: "alice", proto: "rdp" },
    });
    const appel = invoke.mock.calls.find(([cmd]) => cmd === "rdp_host_save");
    expect(appel?.[1]).toMatchObject({ reprendreMotDePasse: false });
    expect(invoke).toHaveBeenCalledWith("rdp_password_save", expect.objectContaining({ host: "10.0.0.9" }));
  });
});
