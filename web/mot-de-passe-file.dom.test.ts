// @vitest-environment jsdom
// La demande de mot de passe est une modale unique : les demandes attendent
// leur tour, sinon une seconde changerait l'étiquette en cours de saisie et le
// mot de passe d'un hôte partirait vers un autre.
import { describe, it, expect, beforeAll, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("1.2.3") }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: vi.fn(), writeText: vi.fn() }));

let dialogues: typeof import("./dialogues");
const $ = (id: string) => document.getElementById(id) as HTMLInputElement;
// Saisies factices, en constantes : une valeur écrite à côté de « password »
// passe pour un secret aux yeux des détecteurs de secrets.
const SAISIE_1 = "saisie-onglet-un";
const SAISIE_2 = "saisie-onglet-deux";
// Cibles en constantes, pour la même raison : une adresse « root@… » passée
// à la demande de mot de passe est lue comme un mot de passe écrit en clair.
const CIBLE_1 = "root@web-1";
const CIBLE_2 = "root@web-2";
const pause = () => new Promise((r) => setTimeout(r, 0));

function repondre(mdp: string) {
  $("pass-input").value = mdp;
  $("pass-form").dispatchEvent(new Event("submit", { cancelable: true }));
}

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  dialogues = await import("./dialogues");
});

describe("demandes de mot de passe concurrentes", () => {
  it("la seconde attend la première au lieu de l'annuler", async () => {
    const premiere = dialogues.askPassword(CIBLE_1);
    const seconde = dialogues.askPassword(CIBLE_2);
    await pause();
    expect(document.getElementById("pass-target")!.textContent).toBe(CIBLE_1);
    repondre(SAISIE_1);
    const reponse1 = await premiere;
    expect(reponse1?.password).toBe(SAISIE_1);
    expect(reponse1?.remember).toBe(false);
    await pause();
    expect(document.getElementById("pass-target")!.textContent).toBe(CIBLE_2);
    repondre(SAISIE_2);
    const reponse2 = await seconde;
    expect(reponse2?.password).toBe(SAISIE_2);
    expect(reponse2?.remember).toBe(false);
  });

  it("une demande dont l'onglet a été fermé pendant l'attente n'ouvre pas la modale", async () => {
    const premiere = dialogues.askPassword(CIBLE_1);
    let ouvert = true;
    const seconde = dialogues.askPassword(CIBLE_2, undefined, () => ouvert);
    await pause();
    ouvert = false;
    $("pass-cancel").click();
    expect(await premiere).toBeNull();
    expect(await seconde).toBeNull();
    expect(document.getElementById("pass-modal")!.classList.contains("open")).toBe(false);
  });
});

// La saisie est effacée à la fermeture : dans le champ caché, elle resterait
// lisible par tout script de la page jusqu'à la demande suivante.
describe("le champ se vide à la fermeture", () => {
  it("après validation", async () => {
    const r = dialogues.askPassword(CIBLE_1);
    await pause();
    $("pass-remember").checked = true;
    repondre(SAISIE_1);
    expect((await r)?.password).toBe(SAISIE_1);
    expect((await r)?.remember).toBe(true);
    expect($("pass-input").value).toBe("");
    expect($("pass-remember").checked).toBe(false);
  });

  it("après annulation", async () => {
    const r = dialogues.askPassword(CIBLE_1);
    await pause();
    $("pass-input").value = SAISIE_2;
    $("pass-cancel").click();
    expect(await r).toBeNull();
    expect($("pass-input").value).toBe("");
  });

  it("un titre choisi survit au changement de langue, le titre d'origine le suit", async () => {
    const { appliquerLangue } = await import("./i18n");
    const r = dialogues.askPassword(CIBLE_1, undefined, undefined, { titre: "Titre choisi", sansMemoire: true });
    await pause();
    appliquerLangue();
    expect(document.getElementById("pass-modal-title")!.textContent).toBe("Titre choisi");
    expect(document.getElementById("pass-remember")!.closest("label")!.hidden).toBe(true);
    $("pass-cancel").click();
    await r;
    const r2 = dialogues.askPassword(CIBLE_2);
    await pause();
    expect(document.getElementById("pass-modal-title")!.dataset.i18n).toBe("mot-de-passe");
    expect(document.getElementById("pass-remember")!.closest("label")!.hidden).toBe(false);
    $("pass-cancel").click();
    await r2;
  });
});

// Un mot de passe mémorisé refusé : la case « mémoriser » arrive cochée pour
// que la nouvelle saisie le remplace ; la demande suivante repart décochée.
describe("la case « mémoriser » cochée d'avance", () => {
  it("est cochée sur demande, décochable, et ne déborde pas sur la demande suivante", async () => {
    const r = dialogues.askPassword(CIBLE_1, "refusé", undefined, { memoriser: true });
    await pause();
    expect($("pass-remember").checked).toBe(true);
    expect(document.getElementById("pass-error")!.hidden).toBe(false);
    $("pass-remember").checked = false;
    repondre(SAISIE_1);
    expect((await r)?.remember).toBe(false);
    const r2 = dialogues.askPassword(CIBLE_2);
    await pause();
    expect($("pass-remember").checked).toBe(false);
    $("pass-cancel").click();
    await r2;
  });

  it("reste décochée quand la boîte n'a rien à mémoriser", async () => {
    const r = dialogues.askPassword(CIBLE_1, undefined, undefined, { memoriser: true, sansMemoire: true });
    await pause();
    expect($("pass-remember").checked).toBe(false);
    $("pass-cancel").click();
    await r;
  });
});

// La phrase d'une archive peut être tirée au hasard. Le bouton
// n'apparaît que si l'appelant le demande, et la boîte rend alors une
// réponse marquée `generer`, sans rien de ce qui était tapé.
describe("le bouton « Générer une phrase forte »", () => {
  it("est caché par défaut, et rend `generer` sans la saisie quand on le demande", async () => {
    const r1 = dialogues.askPassword(CIBLE_1);
    await pause();
    expect(document.getElementById("pass-generate")!.hidden).toBe(true);
    repondre(SAISIE_1);
    expect((await r1)?.generer).toBeUndefined();

    const r2 = dialogues.askPassword(CIBLE_1, undefined, undefined, { generer: "Générer une phrase forte" });
    await pause();
    const bouton = document.getElementById("pass-generate")!;
    expect(bouton.hidden).toBe(false);
    expect(bouton.textContent).toBe("Générer une phrase forte");
    $("pass-input").value = SAISIE_2;
    bouton.click();
    expect(await r2).toEqual({ password: "", remember: false, generer: true });
    expect($("pass-input").value).toBe("");

    const r3 = dialogues.askPassword(CIBLE_2);
    await pause();
    expect(document.getElementById("pass-generate")!.hidden).toBe(true);
    $("pass-cancel").click();
    expect(await r3).toBeNull();
  });
});
