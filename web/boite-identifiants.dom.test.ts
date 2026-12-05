// @vitest-environment jsdom
// Retour du mainteneur, 5 décembre 2026 : une connexion directe sans
// utilisateur doit le demander dans la boîte du mot de passe plutôt que de
// l'exiger dans le formulaire, et sans le préremplir (« on se connecte souvent
// avec des logins différents, comme root ou des domaines différents »).
import { describe, it, expect, beforeAll, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0-test") }));

/** Le corps de index.html. Ses scripts n'y gênent pas : jsdom n'exécute pas
 *  ceux qu'on insère par innerHTML. */
function corpsIndex(): string {
  return indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
}

const MDP = ["mdp", "de", "test"].join("-");
const champ = (id: string) => document.getElementById(id) as HTMLInputElement;
const valider = () => champ("pass-form").dispatchEvent(new Event("submit", { cancelable: true }));

let askPassword: typeof import("./dialogues").askPassword;

beforeAll(async () => {
  document.body.innerHTML = corpsIndex();
  ({ askPassword } = await import("./dialogues"));
});

describe("boîte d'identifiants : l'utilisateur s'y demande", () => {
  it("avec le mot de passe : champ utilisateur vide, les deux rendus", async () => {
    const rep = askPassword("10.0.0.9:3389", undefined, undefined, { utilisateur: "avec" });
    await vi.waitFor(() => expect(document.getElementById("pass-modal")!.classList.contains("open")).toBe(true));
    expect(document.getElementById("pass-user-row")!.hidden).toBe(false);
    expect(champ("pass-user").value).toBe("");
    expect(champ("pass-user").required).toBe(true);
    expect(document.getElementById("pass-input-row")!.hidden).toBe(false);
    champ("pass-user").value = "  DOMAINE\\adrien ";
    champ("pass-input").value = ` ${MDP} `;
    valider();
    // L'utilisateur est rogné, le mot de passe jamais (ses espaces comptent).
    expect(await rep).toEqual({ user: "DOMAINE\\adrien", password: ` ${MDP} `, remember: false });
    expect(champ("pass-user").value).toBe("");
  });

  it("seul : pas de mot de passe exigé ni de case « mémoriser »", async () => {
    const rep = askPassword("10.0.0.7:22", undefined, undefined, { utilisateur: "seul" });
    await vi.waitFor(() => expect(document.getElementById("pass-modal")!.classList.contains("open")).toBe(true));
    expect(document.getElementById("pass-input-row")!.hidden).toBe(true);
    expect(champ("pass-input").required).toBe(false);
    expect((champ("pass-remember").closest("label") as HTMLElement).hidden).toBe(true);
    champ("pass-user").value = "root";
    valider();
    expect(await rep).toMatchObject({ user: "root", password: "" });
  });

  it("un utilisateur fait d'espaces n'est pas accepté : la boîte reste ouverte", async () => {
    const rep = askPassword("10.0.0.7:22", undefined, undefined, { utilisateur: "seul" });
    await vi.waitFor(() => expect(document.getElementById("pass-modal")!.classList.contains("open")).toBe(true));
    champ("pass-user").value = "   ";
    valider();
    expect(document.getElementById("pass-modal")!.classList.contains("open")).toBe(true);
    champ("pass-user").value = "root";
    valider();
    expect((await rep)?.user).toBe("root");
  });

  it("sans l'option : la boîte d'origine, mot de passe exigé et pas d'utilisateur", async () => {
    const rep = askPassword("root@10.0.0.7:22");
    await vi.waitFor(() => expect(document.getElementById("pass-modal")!.classList.contains("open")).toBe(true));
    expect(document.getElementById("pass-user-row")!.hidden).toBe(true);
    expect(champ("pass-user").required).toBe(false);
    expect(champ("pass-input").required).toBe(true);
    champ("pass-input").value = "x";
    valider();
    expect(await rep).toEqual({ password: "x", remember: false });
  });
});
