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
    onCloseRequested: () => Promise.resolve(() => {}), onFocusChanged: () => Promise.resolve(() => {}),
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
let rendre: (dossier?: string) => void;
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
  // Hors du dossier, du filtre et de la vue du test d'avant.
  $id("hotes-btn").click();
  document.querySelector<HTMLElement>('#hotes-genres [aria-pressed="true"]')?.click();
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

describe("clavier : parcourir et agir", () => {
  const actif = () => (document.activeElement as HTMLElement | null)?.dataset.cle;
  const ordre = () => [...document.querySelectorAll<HTMLElement>("#hotes-corps tr")].map((r) => r.dataset.cle);
  const choisies = () => [...document.querySelectorAll<HTMLElement>('#hotes-corps tr[aria-selected="true"]')].map((r) => r.dataset.cle);
  const ici = () => document.activeElement!;
  beforeEach(() => {
    // Le menu d'un hôte lit les réglages du journal.
    invoke.mockImplementation((nom: string) => Promise.resolve(nom === "journal_reglages" ? { hotes_non_enregistres: [] } : []));
    state.hosts = Array.from({ length: 12 }, (_, i) => hote(`h${String(i).padStart(2, "0")}`, "Labo"));
    state.rdpHosts = [];
    rendre("");
  });

  it("Fin, Début et les flèches vont où elles disent, sans sortir du tableau", () => {
    const cles = ordre();
    ligne(cles[0]!).focus();
    touche(ici(), "End");
    expect(actif()).toBe(cles[11]);
    touche(ici(), "ArrowDown");
    expect(actif()).toBe(cles[11]);
    touche(ici(), "ArrowUp");
    expect(actif()).toBe(cles[10]);
    touche(ici(), "Home");
    expect(actif()).toBe(cles[0]);
    touche(ici(), "ArrowDown");
    expect(actif()).toBe(cles[1]);
    expect(choisies()).toEqual([]);
  });

  it("Page suivante et précédente sautent d'un écran moins une ligne, bornées", () => {
    const cles = ordre();
    Object.defineProperty($id("hotes-defile"), "clientHeight", { configurable: true, value: 150 });
    const haut = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(30);
    ligne(cles[0]!).focus();
    touche(ici(), "PageDown");
    expect(actif()).toBe(cles[4]);
    touche(ici(), "PageDown");
    touche(ici(), "PageDown");
    expect(actif()).toBe(cles[11]);
    touche(ici(), "PageUp");
    expect(actif()).toBe(cles[7]);
    ligne(cles[2]!).focus();
    touche(ici(), "PageUp");
    expect(actif()).toBe(cles[0]);
    haut.mockRestore();
  });

  it("Maj étend la sélection à la ligne visée, une flèche seule n'y touche pas", () => {
    const cles = ordre();
    ligne(cles[3]!).focus();
    touche(ici(), "ArrowDown", { shiftKey: true });
    touche(ici(), "ArrowDown", { shiftKey: true });
    expect(choisies()).toEqual(cles.slice(3, 6));
    touche(ici(), "ArrowDown");
    expect(choisies()).toEqual(cles.slice(3, 6));
    expect(actif()).toBe(cles[6]);
  });

  it("une touche d'action avec Ctrl, Alt ou Meta n'agit pas", () => {
    const cles = ordre();
    ligne(cles[0]!).focus();
    for (const g of [{ ctrlKey: true }, { altKey: true }, { metaKey: true }]) {
      expect(touche(ici(), " ", g), JSON.stringify(g)).toBe(true);
      touche(ici(), "Delete", g);
    }
    expect(choisies()).toEqual([]);
    expect($id("confirm-modal").classList.contains("open")).toBe(false);
    expect(touche(ici(), " "), "seule, elle agit et se consomme").toBe(false);
    expect(choisies()).toEqual([cles[0]]);
  });

  it("« / » rend le clavier à la recherche, F5 vérifie les hôtes", () => {
    ligne(ordre()[2]!).focus();
    touche(ici(), "F5");
    expect(appels("hosts_health")).toHaveLength(1);
    touche(ici(), "/");
    expect(ici()).toBe($id("hotes-q"));
  });

  it("le menu s'ouvre par la touche Menu ou Maj+F10, pas par F10 seule", () => {
    const cles = ordre();
    const ouvert = () => $id("host-context").classList.contains("open");
    ligne(cles[1]!).focus();
    expect(touche(ici(), "F10")).toBe(true);
    expect(ouvert()).toBe(false);
    expect(touche(ici(), "F10", { shiftKey: true })).toBe(false);
    expect(ouvert()).toBe(true);
  });
});

describe("ce que dit une ligne", () => {
  it("son nom entier, son rebond et ses étiquettes en infobulle", () => {
    state.hosts = [{ ...hote("web", "Labo"), proxy_jump: "bastion", tags: ["prod", "eu"] }];
    rendre("");
    expect(ligne("ssh:web").querySelector("th")!.title).toBe("web · Passe par bastion · prod, eu");
  });

  it("à l'instant sous une minute, une durée ensuite, rien pour un hôte jamais ouvert", () => {
    const vu = (il_y_a: number | null) => {
      usages.usages.clear();
      if (il_y_a !== null) usages.usages.set("ssh:web-2", Date.now() - il_y_a);
      rendre("");
      return ligne("ssh:web-2").children[5]!.textContent;
    };
    expect(vu(null)).toBe("");
    expect(vu(30_000)).toBe("à l'instant");
    expect(vu(5 * 60_000)).toMatch(/5/);
  });
});

describe("vues gardées", () => {
  const vues = () => [...document.querySelectorAll<HTMLElement>("#vues [data-vue]")];
  const texteVues = () => vues().map((v) => [...v.children].map((e) => e.textContent).join(" "));
  const titre = () => $id("hotes-titre").textContent;
  const dernierAvis = () => [...document.querySelectorAll("#toasts .toast")].at(-1)!;
  const genre = (g: string) => document.querySelector<HTMLElement>(`#hotes-genres [data-genre="${g}"]`)!.click();
  const repondre = async (nom: string) => {
    await vi.waitFor(() => expect($id("ask-modal").classList.contains("open")).toBe(true));
    ($id("ask-input") as HTMLInputElement).value = nom;
    $id("ask-form").dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect($id("ask-modal").classList.contains("open")).toBe(false));
  };
  const garder = async (texte: string, nom: string) => {
    chercher(texte);
    await vi.waitFor(() => expect($id("hotes-garder").hidden).toBe(false));
    $id("hotes-garder").click();
    await repondre(nom);
    await vi.waitFor(() => expect(titre()).toBe(nom));
  };

  beforeEach(() => {
    for (let n = vues().length; n > 0; n--) touche(vues()[0], "Delete");
    expect($id("panneau-vues").hidden).toBe(true);
  });

  it("ne propose de garder qu'une recherche, pas la liste entière ni un dossier seul", () => {
    expect($id("hotes-garder").hidden).toBe(true);
    rendre("Production");
    expect($id("hotes-garder").hidden).toBe(true);
    genre("ssh");
    expect($id("hotes-garder").hidden).toBe(false);
    genre("ssh");
    expect($id("hotes-garder").hidden).toBe(true);
  });

  it("garde texte, filtre et dossier, sous un nom proposé, d'un lancement à l'autre", async () => {
    state.sante.set("ssh:web-2", { etat: "injoignable", raison: "x" } as never);
    rendre("Production");
    genre("injoignables");
    chercher("web");
    await attendreNoms(["web-2"]);
    $id("hotes-garder").click();
    await vi.waitFor(() => expect(($id("ask-input") as HTMLInputElement).value).toBe("web · Injoignables · Production"));
    await repondre("  Web en panne ");
    await vi.waitFor(() => expect(texteVues()).toEqual(["Web en panne 1"]));
    expect(document.querySelector("#vues .alerte")).not.toBeNull();
    expect(titre()).toBe("Web en panne");
    expect($id("hotes-garder").hidden).toBe(true);
    expect(JSON.parse(localStorage.getItem("avash.vues")!))
      .toEqual([{ nom: "Web en panne", texte: "web", dossier: "Production", genre: "injoignables" }]);
  });

  it("se retrouve d'un clic, compte les hôtes du moment, et « Tous » en sort entièrement", async () => {
    await garder("web", "Les web");
    expect(vues()[0].getAttribute("aria-current")).toBe("true");
    expect($id("hotes-btn").getAttribute("aria-current")).toBe("false");
    $id("hotes-btn").click();
    expect(($id("hotes-q") as HTMLInputElement).value).toBe("");
    expect(noms()).toHaveLength(4);
    expect(vues()[0].getAttribute("aria-current")).toBe("false");
    state.hosts = [...state.hosts, hote("web-30", "Labo")];
    rendre();
    expect(texteVues()).toEqual(["Les web 3"]);
    vues()[0].click();
    expect(noms()).toEqual(["web-2", "web-10", "web-30"]);
    expect(($id("hotes-q") as HTMLInputElement).value).toBe("web");
    // Un dossier choisi ensuite montre tout ce qu'il contient.
    rendre("Labo");
    expect(noms()).toEqual(["essai", "web-30"]);
  });

  it("suit un dossier renommé, et reste vide si son dossier disparaît", async () => {
    rendre("Production");
    await garder("web", "Prod web");
    (await import("./vues")).deplacerVues("Production", "Prod");
    state.hosts = [hote("web-2", "Prod"), hote("web-9", "Labo")];
    rendre("");
    expect(texteVues()).toEqual(["Prod web 1"]);
    state.hosts = [hote("web-9", "Labo")];
    vues()[0].click();
    expect(noms()).toEqual([]);
    expect(texteVues()).toEqual(["Prod web 0"]);
  });

  it("se supprime et se rétablit ; un même nom remplace, et s'annule", async () => {
    await garder("web", "A");
    touche(vues()[0], "Delete");
    expect(vues()).toHaveLength(0);
    dernierAvis().querySelector("button")!.click();
    expect(texteVues()).toEqual(["A 2"]);
    chercher("essai");
    await attendreNoms(["essai"]);
    $id("hotes-garder").click();
    await repondre("a");
    await vi.waitFor(() => expect(texteVues()).toEqual(["a 1"]));
    dernierAvis().querySelector("button")!.click();
    expect(texteVues()).toEqual(["A 2"]);
  });

  it("n'annule pas par-dessus un changement plus récent", async () => {
    await garder("web", "A");
    touche(vues()[0], "Delete");
    const annuler = dernierAvis().querySelector("button")!;
    chercher("essai");
    await attendreNoms(["essai"]);
    $id("hotes-garder").click();
    await repondre("B");
    await vi.waitFor(() => expect(texteVues()).toEqual(["B 1"]));
    annuler.click();
    expect(texteVues()).toEqual(["B 1"]);
    expect(dernierAvis().textContent).toContain("Trop tard");
  });

  it("se renomme au clavier, sans prendre le nom d'une autre", async () => {
    await garder("web", "A");
    await garder("essai", "B");
    touche(vues()[1], "F2");
    await repondre("A");
    await vi.waitFor(() => expect(dernierAvis().textContent).toContain("s'appelle déjà"));
    vues()[1].focus();
    touche(vues()[1], "F10", { shiftKey: true });
    expect($id("vue-context").classList.contains("open")).toBe(true);
    expect((document.activeElement as HTMLElement).dataset.act).toBe("rename");
    touche(document.activeElement!, "Enter");
    await repondre("C");
    await vi.waitFor(() => expect(texteVues()).toEqual(["A 2", "C 1"]));
  });

  it("s'ouvre depuis la palette", async () => {
    await garder("web", "Les web");
    $id("hotes-btn").click();
    $id("palette-btn").click();
    ($id("palette-input") as HTMLInputElement).value = "les w";
    $id("palette-input").dispatchEvent(new Event("input"));
    await vi.waitFor(() => expect(document.querySelector("#palette-results .name")?.textContent).toBe("Les web"));
    document.querySelector<HTMLElement>("#palette-results .item")!.click();
    expect(noms()).toEqual(["web-2", "web-10"]);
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

describe("souris", () => {
  // Le menu d'un hôte lit les réglages du journal.
  beforeEach(() => {
    invoke.mockImplementation((nom: string) => Promise.resolve(nom === "journal_reglages" ? { hotes_non_enregistres: [] } : []));
  });
  const cellule = (cle: string, sel: string) => ligne(cle).querySelector<HTMLElement>(sel)!;
  const envoyer = (el: Element, type: string, g: MouseEventInit = {}) => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, ...g });
    el.dispatchEvent(e);
    return e.defaultPrevented;
  };
  const choisies = () => [...document.querySelectorAll<HTMLElement>('#hotes-corps [aria-selected="true"]')].map((r) => r.dataset.cle);
  const menuOuvert = (id: string) => $id(id).classList.contains("open");

  it("la case ajoute à la sélection, le nom n'en garde qu'un", () => {
    envoyer(cellule("ssh:web-2", ".col-choix"), "click");
    envoyer(cellule("ssh:essai", ".col-choix"), "click");
    expect(choisies()).toEqual(["ssh:essai", "ssh:web-2"]);
    envoyer(cellule("ssh:essai", ".col-choix"), "click");
    expect(choisies()).toEqual(["ssh:web-2"]);
    envoyer(cellule("ssh:essai", "th"), "click");
    expect(choisies()).not.toContain("ssh:web-2");
    expect(document.activeElement).toBe(ligne("ssh:essai"));
  });

  it("Maj+clic prend les lignes affichées entre les deux", () => {
    envoyer(cellule("ssh:essai", ".col-choix"), "click");
    envoyer(cellule("ssh:web-10", ".col-choix"), "click", { shiftKey: true });
    expect(choisies()).toEqual(["ssh:essai", "ssh:web-2", "ssh:web-10"]);
  });

  it("un double-clic ouvre l'hôte, sauf sur la case et le menu", async () => {
    envoyer(cellule("ssh:web-2", ".col-choix"), "dblclick");
    envoyer(cellule("ssh:web-2", ".plus"), "dblclick");
    await new Promise((r) => setTimeout(r, 20));
    expect(appels("pty_open")).toEqual([]);
    envoyer(cellule("ssh:web-2", "th"), "dblclick");
    await vi.waitFor(() => expect(appels("pty_open").map((a) => a.alias)).toEqual(["web-2"]));
  });

  it("clic droit et « ··· » ouvrent le menu de la ligne visée", () => {
    expect(envoyer(cellule("ssh:web-2", "th"), "contextmenu")).toBe(true);
    expect([menuOuvert("host-context"), $id("host-context").dataset.alias]).toEqual([true, "web-2"]);
    envoyer(cellule("ssh:essai", ".plus"), "click");
    expect([menuOuvert("host-context"), $id("host-context").dataset.alias]).toEqual([true, "essai"]);
    expect(choisies()).toEqual([]);
    envoyer(cellule("rdp:r1", "th"), "contextmenu");
    expect([menuOuvert("host-context"), menuOuvert("rdp-context")]).toEqual([false, true]);
  });

  it("glisser une ligne emporte la sélection dont elle fait partie, sinon elle seule", () => {
    const glisser = (cle: string) => {
      const e = new Event("dragstart", { bubbles: true }) as Event & { dataTransfer: unknown };
      const setData = vi.fn();
      e.dataTransfer = { setData, effectAllowed: "" };
      cellule(cle, "th").dispatchEvent(e);
      return setData.mock.calls;
    };
    envoyer(cellule("ssh:web-2", ".col-choix"), "click");
    envoyer(cellule("ssh:essai", ".col-choix"), "click");
    expect(glisser("ssh:essai")).toEqual([["text/avash-host", expect.stringMatching(/^\[(?=.*ssh:web-2)(?=.*ssh:essai).*\]$/)]]);
    expect(glisser("ssh:web-10")).toEqual([["text/avash-host", '["ssh:web-10"]']]);
  });
});
