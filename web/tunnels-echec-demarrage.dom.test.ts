// @vitest-environment jsdom
// Quand tunnel_start échoue (hôte injoignable, port local pris) ou que trois
// mots de passe sont refusés, le motif atteint un élément visible HORS du
// <details> « Nouveau tunnel », souvent refermé (le bandeau #toasts et la ligne
// .terr), jamais #t-error.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import type { Host, TunnelDef } from "./filters";
import { state } from "./etat";

const invoke = vi.hoisted(() => vi.fn());
const askPassword = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isMaximized: () => Promise.resolve(false),
    minimize: vi.fn(),
    toggleMaximize: () => Promise.resolve(),
    close: vi.fn(),
    onResized: () => Promise.resolve(() => {}),
    onFocusChanged: () => Promise.resolve(() => {}),
    startResizeDragging: vi.fn(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn(), open: vi.fn() }));
// askPassword ouvre une vraie modale qui, sous jsdom, ne se résout jamais
// seule : on la mocke. Les autres exports de ./dialogues doivent rester définis
// car main.ts et ses dépendances les importent au chargement du module.
vi.mock("./dialogues", () => ({
  askPassword,
  askConfirm: vi.fn(() => Promise.resolve(true)),
  askText: vi.fn(() => Promise.resolve(null)),
  collerDansTerminal: vi.fn(() => Promise.resolve()),
  MODALES_AU_DESSUS: ["confirm-modal", "ask-modal", "pass-modal"],
}));

/** Le corps de index.html, sans le script module (jsdom ne l'exécute pas). */
function corpsIndex(): string {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  return corps.replace(/<script[\s\S]*?<\/script>/g, "");
}

/** jsdom n'a ni matchMedia, ni document.fonts, ni requestIdleCallback. */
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

let renderTunnels: () => void;
let tunnels: { defs: TunnelDef[]; status: Map<string, unknown>; busy: Set<string>; erreurs: Map<string, string> };

function tunnelDef(id: string): TunnelDef {
  return { id, alias: "srv", kind: "local", bind_port: 8080, target_host: "localhost", target_port: 80, name: "" };
}

/** Le bouton « Démarrer » de l'unique ligne. */
function boutonToggle(): HTMLButtonElement {
  return document.querySelector('#tunnel-list .tunnel-row [data-act="toggle"]') as HTMLButtonElement;
}

function texteToasts(): string {
  return $("toasts")!.textContent ?? "";
}

function $(id: string): HTMLElement {
  return document.getElementById(id) as HTMLElement;
}

/** Laisse les microtâches et les setTimeout(0) se vider. */
async function attendre(): Promise<void> {
  for (let i = 0; i < 8; i++) await new Promise((r) => setTimeout(r, 0));
}

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
  const mod = await import("./tunnels");
  renderTunnels = mod.renderTunnels;
  tunnels = mod.tunnels as typeof tunnels;
  const i18n = await import("./i18n");
  i18n.setLangue("fr");
});

beforeEach(() => {
  invoke.mockReset();
  askPassword.mockReset();
  tunnels.defs = [tunnelDef("t1")];
  tunnels.status = new Map();
  tunnels.busy = new Set();
  tunnels.erreurs = new Map();
  $("toasts").innerHTML = "";
  $("t-error").hidden = true;
  $("t-error").textContent = "";
  // La modale ouverte laisse le rafraîchissement final redessiner la ligne.
  $("tunnels-modal").classList.add("open");
  ($("tunnel-block") as HTMLDetailsElement).open = false;
});

describe("tunnelStart : rendre visible l'échec de démarrage", () => {
  it("un échec non lié au mot de passe s'affiche hors du <details> refermé, pas dans #t-error", async () => {
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "tunnel_start") return Promise.reject(new Error("ECONNREFUSED: connexion refusée"));
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve([]);
    });

    renderTunnels();
    boutonToggle().click();
    await attendre();

    // Le bandeau (hors du <details>) porte la cause.
    expect(texteToasts()).toContain("Démarrage impossible");
    // La ligne aussi, via .terr : c'est ce que lit la suite bout en bout.
    const terr = document.querySelector("#tunnel-list .tunnel-row .terr") as HTMLElement;
    expect(terr.hidden).toBe(false);
    expect(terr.textContent).toContain("Démarrage impossible");
    // Et le message n'est PAS enfoui dans #t-error (invisible dans le <details>).
    expect($("t-error").hidden).toBe(true);
    // .terr est bien hors du <details> refermé : sinon l'affichage resterait caché.
    expect($("tunnel-block").contains(terr)).toBe(false);
  });

  it("trois mots de passe refusés : un dernier essai n'est plus redemandé et l'échec est annoncé", async () => {
    // Le premier essai part sans saisie : le serveur réclame alors un
    // mot de passe, qui est demandé, puis redemandé après deux refus.
    askPassword.mockResolvedValue({ password: "secret", remember: false });
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "tunnel_start") return Promise.reject(new Error("[AVASH_PASSWORD_REQUIRED] mot de passe requis"));
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve([]);
    });

    renderTunnels();
    boutonToggle().click();
    await attendre();

    const essais = invoke.mock.calls.filter((c) => c[0] === "tunnel_start").length;
    expect(essais).toBe(4); // un essai sans saisie, puis trois mots de passe réellement tentés
    expect(askPassword).toHaveBeenCalledTimes(3); // pas de quatrième saisie jetée
    expect(texteToasts()).toContain("Trois tentatives");
  });
});

// Un mot de passe refusé (saisi, ou mémorisé et périmé) se redemande, comme
// pour un onglet, au lieu d'arrêter le tunnel sur l'échec.
describe("tunnelStart : un mot de passe refusé se redemande", () => {
  const REFUS = "[AVASH_PASSWORD_REFUSED] Authentification échouée pour root. Le serveur propose encore : password.";

  it("un mot de passe mémorisé refusé laisse place à la saisie, qui le remplace au trousseau", async () => {
    state.hosts = [{ alias: "srv", hostname: "10.0.0.9", user: "root", port: 22 } as unknown as Host];
    askPassword.mockResolvedValue({ password: "nouveau", remember: true });
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "tunnel_start") {
        const premier = invoke.mock.calls.filter((c) => c[0] === "tunnel_start").length === 1;
        return premier ? Promise.reject(new Error(REFUS)) : Promise.resolve({ id: "t1" });
      }
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve(undefined);
    });
    renderTunnels();
    boutonToggle().click();
    await attendre();
    expect(askPassword).toHaveBeenCalledTimes(1);
    expect(askPassword.mock.calls[0][1]).toBe("Le mot de passe mémorisé a été refusé : saisissez-le de nouveau.");
    expect(askPassword.mock.calls[0][3]).toEqual({ memoriser: true });
    expect(invoke).toHaveBeenCalledWith("tunnel_start", { id: "t1", password: "nouveau" });
    expect(invoke).toHaveBeenCalledWith("password_save", expect.objectContaining({ addr: "10.0.0.9", password: "nouveau" }));
    expect(texteToasts()).not.toContain("Démarrage impossible");
    state.hosts = [];
  });

  it("trois saisies refusées arrêtent les essais et l'annoncent", async () => {
    askPassword.mockResolvedValue({ password: "faux", remember: false });
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "tunnel_start") {
        const premier = invoke.mock.calls.filter((c) => c[0] === "tunnel_start").length === 1;
        return Promise.reject(new Error(premier ? "[AVASH_PASSWORD_REQUIRED] requis" : REFUS));
      }
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve(undefined);
    });
    renderTunnels();
    boutonToggle().click();
    await attendre();
    expect(invoke.mock.calls.filter((c) => c[0] === "tunnel_start")).toHaveLength(4);
    expect(askPassword).toHaveBeenCalledTimes(3);
    expect(askPassword.mock.calls[1][1]).toBe("Mot de passe refusé, nouvelle tentative.");
    expect(texteToasts()).toContain("Trois tentatives");
  });
});

// Face à un hôte muet (pare-feu en DROP, tarpit), l'ouverture d'un tunnel
// s'annule : `tunnel_stop` fonctionne pendant l'ouverture (le cœur note l'arrêt
// et referme à l'arrivée), la ligne propose donc « Annuler ».
describe("tunnelStart : une ouverture en cours peut être annulée", () => {
  it("la ligne en ouverture propose « Annuler », qui appelle tunnel_stop et libère la ligne", async () => {
    let echouer: (e: Error) => void = () => {};
    invoke.mockImplementation((cmd: string) => {
      // Hôte muet : l'ouverture ne rend la main qu'à la fin du test.
      if (cmd === "tunnel_start") return new Promise((_, ko) => { echouer = ko; });
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve(undefined);
    });

    renderTunnels();
    boutonToggle().click();
    await attendre();

    const annuler = document.querySelector('#tunnel-list .tunnel-row [data-act="annuler"]') as HTMLButtonElement | null;
    expect(annuler).not.toBeNull();
    expect(annuler!.disabled).toBe(false);
    expect(annuler!.textContent).toContain("Annuler");
    annuler!.click();
    await attendre();

    expect(invoke).toHaveBeenCalledWith("tunnel_stop", { id: "t1" });
    // La ligne n'est plus gelée : « Démarrer » est de nouveau offert.
    expect(tunnels.busy.has("t1")).toBe(false);
    expect(boutonToggle().disabled).toBe(false);

    // Le cœur finit par rendre l'échec de l'ouverture annulée : ce n'est pas une
    // erreur à montrer, l'utilisateur a demandé l'arrêt.
    echouer(new Error("Tunnel arrêté pendant l'ouverture."));
    await attendre();
    expect(texteToasts()).not.toContain("Démarrage impossible");
    expect(tunnels.erreurs.has("t1")).toBe(false);
    expect(tunnels.busy.has("t1")).toBe(false);
  });
});

// L'échec de `password_save` après un démarrage réussi (Secret Service absent,
// portefeuille verrouillé) se signale, comme sur le chemin SSH et la fiche
// RDP : le mot de passe serait sinon redemandé sans raison apparente.
describe("tunnelStart : un échec de mémorisation du mot de passe est signalé", () => {
  it("un_echec_de_memorisation_du_mot_de_passe_du_tunnel_est_notifie", async () => {
    state.hosts = [{ alias: "srv", hostname: "10.0.0.9", user: "root", port: 22 } as unknown as Host];
    askPassword.mockResolvedValue({ password: "secret", remember: true });
    invoke.mockImplementation((cmd: string) => {
      // Le serveur réclame le mot de passe au premier essai.
      if (cmd === "tunnel_start") {
        const premier = invoke.mock.calls.filter((c) => c[0] === "tunnel_start").length === 1;
        return premier ? Promise.reject(new Error("[AVASH_PASSWORD_REQUIRED] mot de passe requis")) : Promise.resolve({ id: "t1" });
      }
      if (cmd === "password_save") return Promise.reject(new Error("Secret Service indisponible"));
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve(undefined);
    });

    renderTunnels();
    boutonToggle().click();
    await attendre();

    expect(invoke).toHaveBeenCalledWith("password_save", expect.objectContaining({ addr: "10.0.0.9", password: "secret" }));
    expect(texteToasts()).toContain("Mémorisation impossible");
    expect(texteToasts()).toContain("Secret Service indisponible");
    state.hosts = [];
  });

  it("un tunnel dont l'hôte n'est plus déclaré demande le mot de passe en disant le port", async () => {
    // Le repli sur l'alias garde le port : dans une boîte de mot de passe, il
    // doit toujours se lire.
    state.hosts = [];
    askPassword.mockResolvedValue(null);
    invoke.mockImplementation((cmd: string) => {
      if (cmd === "tunnel_start") return Promise.reject(new Error("[AVASH_PASSWORD_REQUIRED] mot de passe requis"));
      if (cmd === "tunnel_defs") return Promise.resolve(tunnels.defs);
      if (cmd === "tunnel_status") return Promise.resolve([]);
      return Promise.resolve(undefined);
    });
    renderTunnels();
    boutonToggle().click();
    await attendre();
    expect(askPassword.mock.calls[0][0]).toBe("?@srv:22");
  });
});
