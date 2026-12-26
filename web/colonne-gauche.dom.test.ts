// @vitest-environment jsdom
// La colonne de gauche et ce qui l'accompagne : épingles, couleurs de dossier,
// chemin de la session, barre de touches.
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { type RdpHostT, type Session, state } from "./etat";
import type { Host } from "./filters";
import { nomRebond, rendreChemin } from "./chemin";
import { basculerEpingle, brancherEpingles, deplacerEpingle, estEpingle, libelleEpingle, rendreEpingles } from "./epingles";
import { setLangue } from "./i18n";
import { teinteDossier } from "./teinte-dossier";
import { brancherTouches, majTouches } from "./touches";

const $id = (id: string) => document.getElementById(id)!;
const hote = (alias: string, plus: Partial<Host> = {}): Host =>
  ({ alias, hostname: `${alias}.example.org`, user: "ada", port: 22, folder: "", tags: [], ...plus }) as unknown as Host;
const session = (plus: Partial<Session>): Session => ({ alias: "app", etat: "live", closed: false, ...plus }) as unknown as Session;

beforeAll(() => setLangue("fr")); // jsdom annonce en-US

beforeEach(() => {
  document.body.className = "";
  document.body.innerHTML = `
    <section id="panneau-epingles" hidden><div id="epingles"></div></section>
    <div id="chemin"></div><div id="touches"></div><div id="terminal-empty"></div>`;
  state.hosts = [hote("app", { folder: "Production/Web", proxy_jump: "ada@bastion:2222" }), hote("bastion"), hote("nas")];
  state.rdpHosts = [{ id: "r1", name: "bureau", folder: "Labo" } as unknown as RdpHostT];
  state.sessions.clear();
  state.active = null;
  for (const cle of ["ssh:app", "ssh:nas", "ssh:neuf", "rdp:r1"]) if (estEpingle(cle)) basculerEpingle(cle);
});

describe("épingles", () => {
  const noms = () => [...$id("epingles").querySelectorAll(".libelle")].map((e) => e.textContent);

  it("le panneau n'apparaît qu'avec une épingle, et la garde d'un lancement à l'autre", () => {
    rendreEpingles();
    expect($id("panneau-epingles").hidden).toBe(true);
    basculerEpingle("ssh:nas");
    basculerEpingle("rdp:r1");
    expect($id("panneau-epingles").hidden).toBe(false);
    expect(noms()).toEqual(["nas", "bureau"]);
    expect(JSON.parse(localStorage.getItem("avash.epingles")!)).toEqual(["ssh:nas", "rdp:r1"]);
    expect(libelleEpingle("ssh:nas")).toBe("Retirer l'épingle");
    expect(libelleEpingle("ssh:app")).toBe("Épingler");
  });

  it("suit un hôte renommé, oublie un hôte supprimé", () => {
    basculerEpingle("ssh:nas");
    state.hosts = [hote("neuf")];
    deplacerEpingle("ssh:nas", "ssh:neuf");
    rendreEpingles();
    expect(noms()).toEqual(["neuf"]);
    deplacerEpingle("ssh:neuf", null);
    rendreEpingles();
    expect($id("panneau-epingles").hidden).toBe(true);
  });

  it("un hôte absent du fichier se tait sans perdre son épingle", () => {
    basculerEpingle("ssh:nas");
    state.hosts = [];
    rendreEpingles();
    expect(noms()).toEqual([]);
    expect(estEpingle("ssh:nas")).toBe(true);
  });

  it("un clic ouvre l'hôte, un clic droit son menu", () => {
    const gestes = { ouvrir: vi.fn(), menu: vi.fn() };
    brancherEpingles(gestes);
    basculerEpingle("ssh:app");
    const ligne = $id("epingles").querySelector<HTMLElement>("button")!;
    ligne.querySelector<HTMLElement>(".libelle")!.click();
    expect(gestes.ouvrir).toHaveBeenCalledWith("ssh:app");
    ligne.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    expect(gestes.menu).toHaveBeenCalledWith("ssh:app", expect.anything());
  });
});

describe("couleur d'un dossier", () => {
  it("un sous-dossier prend celle de sa racine, sans dossier rien", () => {
    expect(teinteDossier("Réseau/Sud")).toBe(teinteDossier("réseau"));
    expect(teinteDossier("")).toBe("teinte-0");
  });

  it("la production et sa préproduction ne se confondent pas", () => {
    expect(teinteDossier("Production")).toBe("teinte-1");
    expect(teinteDossier("Préproduction")).toBe("teinte-2");
    expect(teinteDossier("preprod")).toBe("teinte-2");
    expect(teinteDossier("Labo")).toBe("teinte-4");
    expect(teinteDossier("Agence")).not.toBe("teinte-1");
  });
});

describe("chemin de la session", () => {
  const texte = () => [...$id("chemin").children].map((e) => e.textContent);

  it("nomme un rebond quelle que soit son écriture", () => {
    expect(nomRebond("ada@porte:2222")).toBe("porte");
    expect(nomRebond("ada@domaine@porte")).toBe("porte");
    expect(nomRebond("porte")).toBe("porte");
    expect(nomRebond("ada@[2001:db8::1]:22")).toBe("2001:db8::1");
    expect(nomRebond("2001:db8::1")).toBe("2001:db8::1");
  });

  it("va du poste à la cible, avec le verdict de chaque clé et le dossier", () => {
    state.sessions.set(1, session({ securite: { cle_hote: "connue", rebonds_premier_contact: ["bastion:2222"] } as Session["securite"] }));
    state.active = 1;
    rendreChemin();
    expect(texte()).toEqual(["poste", "──>", "bastion", "[première connexion]", "──>", "app", "[clé connue]", "Production", "protégé"]);
  });

  it("n'annonce aucune clé que la poignée de main n'a pas établie", () => {
    state.sessions.set(1, session({ etat: "connecting", securite: undefined }));
    state.active = 1;
    rendreChemin();
    expect(texte()).toEqual(["poste", "──>", "bastion", "──>", "app", "[en cours]", "Production", "protégé"]);
  });

  it("se vide sans session, ou pour une session terminée", () => {
    state.sessions.set(1, session({ closed: true }));
    state.active = 1;
    rendreChemin();
    expect(texte()).toEqual([]);
  });

  it("se vide pour un port série et pour un terminal local : aucun trajet à montrer", () => {
    for (const genre of [{ serie: true }, { local: true }]) {
      state.sessions.set(1, session(genre));
      state.active = 1;
      rendreChemin();
      expect(texte()).toEqual([]);
    }
  });
});

describe("barre de touches", () => {
  it("suit l'écran, et garde le focus où il est", () => {
    const ouvrir = vi.fn();
    const fichiers = vi.fn();
    brancherTouches({
      hotes: [{ touche: "F2", libelle: "touche-modifier", agir: ouvrir }],
      bureau: [{ touche: "F11", libelle: "touche-plein-ecran", agir: vi.fn() }],
      session: [{ touche: "touche-fichiers", libelle: "fichiers", agir: fichiers }],
    });
    expect($id("touches").children).toHaveLength(0);
    $id("terminal-empty").className = "avec-hotes";
    majTouches();
    expect(document.body.classList.contains("sur-hotes")).toBe(true);
    const touche = $id("touches").querySelector("button")!;
    expect(touche.textContent).toBe("F2Modifier");
    const appui = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    touche.dispatchEvent(appui);
    expect(appui.defaultPrevented).toBe(true);
    touche.click();
    expect(ouvrir).toHaveBeenCalledOnce();

    $id("terminal-empty").style.display = "none";
    state.active = 1;
    majTouches();
    expect($id("touches").textContent).toBe("F11Plein écran");
    state.sessions.set(1, session({}));
    majTouches();
    expect(document.body.classList.contains("sur-hotes")).toBe(false);
    $id("touches").querySelector("button")!.click();
    expect(fichiers).toHaveBeenCalledOnce();
  });
});
