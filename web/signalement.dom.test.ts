// @vitest-environment jsdom
// « Signaler un problème » : l'utilisateur voit et corrige ce qu'il partage, et
// rien ne quitte Avash sans lui.
import { beforeEach, describe, expect, it, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
const writeText = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText, readText: vi.fn() }));

const $id = (id: string) => document.getElementById(id)!;
const champ = (id: string) => $id(id) as HTMLTextAreaElement;
const ouverte = () => $id("signaler-modal").classList.contains("open");
const copie = () => writeText.mock.calls.at(-1)?.[0] as string;
const boutons = () => ["signaler-copier", "signaler-page"].map((id) => ($id(id) as HTMLButtonElement).disabled);
let ouvrir: () => Promise<void>;

// Le module garde ce que l'utilisateur a relu : chaque essai part d'un module neuf.
beforeEach(async () => {
  vi.resetModules();
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>")).replace(/<script[\s\S]*?<\/script>/g, "");
  ({ ouvrirSignalement: ouvrir } = await import("./signalement"));
  (await import("./i18n")).setLangue("fr");
});

beforeEach(() => {
  invoke.mockReset().mockImplementation((nom: string) => Promise.resolve(nom === "signalement_apercu" ? "## Application\n- version : 9.9.9\n" : null));
  writeText.mockReset().mockResolvedValue(undefined);
});

describe("signaler un problème", () => {
  it("montre les détails, et ouvrir la fenêtre n'envoie ni ne copie rien", async () => {
    await ouvrir();
    expect(ouverte()).toBe(true);
    expect(champ("signaler-technique").value).toContain("9.9.9");
    expect(invoke.mock.calls.map((c) => c[0])).toEqual(["signalement_apercu"]);
    expect(writeText).not.toHaveBeenCalled();
  });

  it("copie ce que montrent les champs, corrections comprises", async () => {
    await ouvrir();
    champ("signaler-fait").value = " J'ouvre un onglet ";
    champ("signaler-technique").value = "- version : 9.9.9 (relu)";
    $id("signaler-copier").click();
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("Rapport copié"));
    expect(copie()).toBe("**Ce que vous faisiez**\nJ'ouvre un onglet\n\n```text\n- version : 9.9.9 (relu)\n```\n");
    expect(invoke).not.toHaveBeenCalledWith("open_external", expect.anything());
  });

  it("des détails effacés ne partent pas, et des accents graves ne referment pas le bloc", async () => {
    await ouvrir();
    champ("signaler-technique").value = "  ";
    champ("signaler-vu").value = "rien";
    $id("signaler-copier").click();
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    expect(copie()).toBe("**Ce qui s'est passé, et ce que vous attendiez**\nrien\n\n");
    champ("signaler-vu").value = "";
    champ("signaler-technique").value = "a ``` b";
    $id("signaler-copier").click();
    await vi.waitFor(() => expect(writeText).toHaveBeenCalledTimes(2));
    expect(copie()).toBe("````text\na ``` b\n````\n");
  });

  it("la page ouverte est toujours la même, sans un mot du rapport", async () => {
    await ouvrir();
    champ("signaler-fait").value = "secret de fabrication";
    $id("signaler-page").click();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("open_external", { url: "https://github.com/AdrienAvalon/avash/issues/new?template=signalement.yml" }));
    expect(copie()).toContain("secret de fabrication");
  });

  it("sans presse-papiers, l'échec se dit et la page ne s'ouvre pas", async () => {
    writeText.mockRejectedValue(new Error("refusé"));
    await ouvrir();
    $id("signaler-page").click();
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("Copie impossible"));
    expect(invoke).not.toHaveBeenCalledWith("open_external", expect.anything());
  });

  it("tant que les détails se préparent, rien ne se copie ; refermée, la fenêtre ne les reçoit plus", async () => {
    let repondre: (t: string) => void = () => {};
    invoke.mockReturnValue(new Promise((r) => { repondre = r; }));
    const attente = ouvrir();
    expect([champ("signaler-technique").disabled, ...boutons()]).toEqual([true, true, true]);
    $id("signaler-fermer").click();
    expect(ouverte()).toBe(false);
    repondre("tardif");
    await attente;
    expect(champ("signaler-technique").value).not.toContain("tardif");
    invoke.mockResolvedValue("neuf");
    await ouvrir();
    expect([champ("signaler-technique").value, ...boutons()]).toEqual(["neuf", false, false]);
  });

  // Un nom retiré à la main qui reviendrait partirait sans être relu.
  it("ce qui a été corrigé reste à la réouverture", async () => {
    await ouvrir();
    champ("signaler-technique").value = "relu";
    champ("signaler-fait").value = "décrit";
    $id("signaler-fermer").click();
    await ouvrir();
    expect([champ("signaler-technique").value, champ("signaler-fait").value]).toEqual(["relu", "décrit"]);
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it("des détails illisibles se disent, et le reste se signale quand même", async () => {
    invoke.mockRejectedValue(new Error("panne"));
    await ouvrir();
    expect(champ("signaler-technique").value).toBe("Détails techniques indisponibles.");
    expect(champ("signaler-technique").disabled).toBe(false);
    invoke.mockResolvedValue("neuf");
    await ouvrir();
    expect(champ("signaler-technique").value).toBe("neuf");
  });

  it("un rapport vide ne vide pas le presse-papiers et n'ouvre pas la page", async () => {
    await ouvrir();
    champ("signaler-technique").value = " ";
    $id("signaler-page").click();
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("Rien à copier"));
    expect(writeText).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith("open_external", expect.anything());
  });

  // Préparés une fois pour toutes, les détails dateraient d'avant le défaut.
  it("des détails non corrigés se préparent de nouveau à chaque ouverture", async () => {
    invoke.mockResolvedValueOnce("à 10 h\r\nfin").mockResolvedValueOnce("à 11 h");
    await ouvrir();
    champ("signaler-fait").value = "décrit";
    $id("signaler-fermer").click();
    await ouvrir();
    expect([champ("signaler-technique").value, champ("signaler-fait").value]).toEqual(["à 11 h", "décrit"]);
  });

  it("un rapport copié laisse la place au suivant", async () => {
    await ouvrir();
    champ("signaler-fait").value = "premier";
    champ("signaler-technique").value = "relu";
    $id("signaler-copier").click();
    await vi.waitFor(() => expect($id("toasts").textContent).toContain("Rapport copié"));
    expect(champ("signaler-fait").value).toBe("premier");
    $id("signaler-fermer").click();
    invoke.mockResolvedValue("neuf");
    await ouvrir();
    expect([champ("signaler-technique").value, champ("signaler-fait").value]).toEqual(["neuf", ""]);
  });

  it("se referme à Échap", async () => {
    await ouvrir();
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(ouverte()).toBe(false);
  });

  it("s'ouvre depuis les Réglages, qui se referment", async () => {
    $id("parametres-modal").classList.add("open");
    $id("param-signaler").click();
    await vi.waitFor(() => expect(ouverte()).toBe(true));
    expect($id("parametres-modal").classList.contains("open")).toBe(false);
  });
});
