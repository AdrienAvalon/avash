// @vitest-environment jsdom
// L'écran des hôtes : cherché, trié, parcouru au clavier, et une adresse
// inconnue qui se joint directement.
import { describe, it, expect, beforeAll, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";
import { state } from "./etat";
import type { Host } from "./filters";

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
    onFocusChanged: () => Promise.resolve(() => {}),
    startResizeDragging: vi.fn(),
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: () => Promise.resolve(() => {}) }),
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

function hote(alias: string, folder: string): Host {
  return { alias, hostname: `${alias}.local`, user: "root", port: 22, identity_file: null, proxy_jump: null, tags: [], folder };
}


const $id = (id: string) => document.getElementById(id)!;
let rendre: () => void;
let usages: typeof import("./usages");

const appels = (nom: string) => invoke.mock.calls.filter((c) => c[0] === nom).map((c) => c[1] as Record<string, unknown>);
const noms = () => [...document.querySelectorAll("#hotes-corps tr th")].map((n) => n.textContent);
const ligne = (cle: string) => document.querySelector<HTMLElement>(`#hotes-corps [data-cle="${cle}"]`)!;
const touche = (el: Element, key: string, g: KeyboardEventInit = {}) =>
  el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...g }));
const chercher = (texte: string) => {
  ($id("hotes-q") as HTMLInputElement).value = texte;
  // Entrée applique la recherche sans attendre ; ici, seul le filtre compte.
  $id("hotes-q").dispatchEvent(new Event("input"));
};
const attendreNoms = (voulus: string[]) => vi.waitFor(() => expect(noms()).toEqual(voulus));

beforeAll(async () => {
  shimsNavigateur();
  document.body.innerHTML = corpsIndex();
  invoke.mockResolvedValue([]);
  await import("./main");
  (await import("./i18n")).setLangue("fr");
  usages = await import("./usages");
  rendre = (await import("./ecran-hotes")).rendreEcranHotes;
});

beforeEach(async () => {
  (await import("./selection")).viderSelection();
  invoke.mockClear();
  usages.usages.clear();
  state.sante.clear();
  state.folders = ["Production", "Labo"];
  state.hosts = [hote("web-10", "Production"), hote("web-2", "Production"), hote("essai", "Labo")];
  state.rdpHosts = [{ id: "r1", name: "bureau", host: "10.0.0.9", port: 3389, user: "u", width: 0, height: 0, folder: "" }];
  chercher("");
  rendre();
  await attendreNoms(["bureau", "essai", "web-2", "web-10"]);
});

describe("écran des hôtes", () => {
  it("prend la place de l'accueil dès qu'un hôte existe", () => {
    expect($id("terminal-empty").classList.contains("avec-hotes")).toBe(true);
    state.hosts = [];
    state.rdpHosts = [];
    rendre();
    expect($id("terminal-empty").classList.contains("avec-hotes")).toBe(false);
  });

  it("cherche plusieurs mots, marque le mot trouvé et compte", async () => {
    chercher("web prod");
    await attendreNoms(["web-2", "web-10"]);
    expect(ligne("ssh:web-2").querySelector("mark")!.textContent).toBe("web");
    expect($id("hotes-compte").textContent).toBe("2 hôtes");
  });

  it("montre d'abord les derniers utilisés, puis trie par colonne", () => {
    usages.noterUsage("ssh:web-10", Date.now());
    rendre();
    expect(noms()[0]).toBe("web-10");
    $id("hotes-th-nom").querySelector("button")!.click();
    expect(noms()).toEqual(["bureau", "essai", "web-2", "web-10"]);
    expect($id("hotes-th-nom").getAttribute("aria-sort")).toBe("ascending");
    $id("hotes-th-nom").querySelector("button")!.click();
    expect(noms()[0]).toBe("web-10");
    $id("hotes-th-vu").querySelector("button")!.click();
  });

  it("dit l'état et filtre les injoignables", () => {
    state.sante.set("ssh:essai", { etat: "injoignable", raison: "refusé" });
    state.sante.set("ssh:web-2", { etat: "joignable", latence_ms: 12 });
    rendre();
    expect(ligne("ssh:web-2").textContent).toContain("12 ms");
    const puce = document.querySelector<HTMLElement>('[data-genre="injoignables"]')!;
    puce.click();
    expect(noms()).toEqual(["essai"]);
    expect(puce.getAttribute("aria-pressed")).toBe("true");
    puce.click();
    expect(noms()).toHaveLength(4);
  });

  it("propose de joindre une adresse inconnue, déjà remplie", async () => {
    chercher("ada@10.0.0.77:2222");
    await vi.waitFor(() => expect($id("hotes-joindre").hidden).toBe(false));
    expect($id("hotes-table").hidden).toBe(true);
    $id("hotes-joindre").click();
    expect($id("manual-modal").classList.contains("open")).toBe(true);
    expect(["m-addr", "m-port", "m-user"].map((i) => ($id(i) as HTMLInputElement).value)).toEqual(["10.0.0.77", "2222", "ada"]);
    $id("manual-modal").classList.remove("open");
  });

  it("n'invite pas à joindre ce qui n'est pas une adresse", async () => {
    chercher("rien de tel");
    await vi.waitFor(() => expect($id("hotes-vide").hidden).toBe(false));
    expect($id("hotes-joindre").hidden).toBe(true);
    expect($id("hotes-vide-texte").textContent).toContain("rien de tel");
  });
});

describe("clavier", () => {
  it("descend de la recherche au tableau, et y remonte", () => {
    $id("hotes-q").focus();
    touche($id("hotes-q"), "ArrowDown");
    expect(document.activeElement).toBe(ligne("rdp:r1"));
    touche(document.activeElement!, "End");
    expect(document.activeElement).toBe(ligne("ssh:web-10"));
    touche(document.activeElement!, "Home");
    touche(document.activeElement!, "ArrowUp");
    expect(document.activeElement).toBe($id("hotes-q"));
    // Un seul arrêt de tabulation pour tout le tableau.
    expect(document.querySelectorAll('#hotes-corps tr[tabindex="0"]')).toHaveLength(1);
  });

  it("Espace choisit, Ctrl+A choisit tout l'affiché, Échap relâche", async () => {
    chercher("web");
    await attendreNoms(["web-2", "web-10"]);
    touche(ligne("ssh:web-2"), " ");
    expect(ligne("ssh:web-2").getAttribute("aria-selected")).toBe("true");
    expect($id("selection-compte").textContent).toBe("1 choisi");
    touche(ligne("ssh:web-2"), "a", { ctrlKey: true });
    expect($id("selection-compte").textContent).toBe("2 choisis");
    touche(ligne("ssh:web-2"), "Escape");
    expect($id("selection-barre").hidden).toBe(true);
  });

  it("F2 ouvre la fiche, Suppr demande confirmation", async () => {
    touche(ligne("rdp:r1"), "F2");
    expect($id("rdp-edit-modal").classList.contains("open")).toBe(true);
    $id("re-cancel").click();
    touche(ligne("ssh:essai"), "Delete");
    await vi.waitFor(() => expect($id("confirm-modal").classList.contains("open")).toBe(true));
    $id("confirm-cancel").click();
    expect(appels("hotes_supprimer")).toEqual([]);
  });

  it("garde le focus sur la même ligne quand le tableau se redessine", () => {
    ligne("ssh:essai").focus();
    rendre();
    expect(document.activeElement).toBe(ligne("ssh:essai"));
  });
});

describe("dates d'usage", () => {
  it("suivent un renommage et partent avec l'hôte", () => {
    usages.noterUsage("ssh:a", 5);
    usages.deplacerUsage("ssh:a", "ssh:b");
    expect([...usages.usages]).toEqual([["ssh:b", 5]]);
    usages.deplacerUsage("ssh:b", null);
    expect(usages.usages.size).toBe(0);
    expect(localStorage.getItem("avash.usages")).toBe("[]");
  });
});

// En dernier : la session ouverte garde le focus de son terminal.
describe("ouvrir depuis la recherche", () => {
  it("Entrée ouvre le premier trouvé et vide la recherche", async () => {
    ($id("hotes-q") as HTMLInputElement).value = "essai";
    touche($id("hotes-q"), "Enter");
    expect(($id("hotes-q") as HTMLInputElement).value).toBe("");
    expect(noms()).toHaveLength(4);
    await vi.waitFor(() => expect(document.querySelector(".tab .label")?.textContent).toBe("essai"));
  });
});
