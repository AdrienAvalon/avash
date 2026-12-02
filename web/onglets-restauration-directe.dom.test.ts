// @vitest-environment jsdom
// #189 : la réouverture d'une connexion directe. Rien ne part sans un geste :
// « Rouvrir » sur l'accueil, puis le mot de passe saisi dans la boîte qui dit
// la cible entière, port compris (#185). Une boîte annulée passe à la suite.
import { describe, it, expect, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
const dialogues = vi.hoisted(() => ({ askPassword: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("./dialogues", () => dialogues);
vi.mock("./rdp", () => ({ rdpSessions: new Map() }));
vi.mock("./raccourcis", () => ({ orderedTabs: () => [] }));

type Restauration = typeof import("./onglets-restauration");
let r: Restauration;

beforeEach(async () => {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
  invoke.mockReset();
  dialogues.askPassword.mockReset();
  vi.resetModules();
  (await import("./i18n")).setLangue("fr");
  r = await import("./onglets-restauration");
});

describe("réouverture d'une connexion directe (#189)", () => {
  it("demande le mot de passe pour la cible entière, sans proposer de le mémoriser, puis ouvre", async () => {
    dialogues.askPassword.mockResolvedValue({ password: "pw", remember: false });
    const ssh = vi.fn(() => Promise.resolve());
    const bureau = vi.fn(() => Promise.resolve());
    await r.rouvrirConnexionDirecte({ kind: "directe", protocole: "ssh", host: "203.0.113.9", port: 22, user: "deploy" }, { ssh, bureau });
    expect(dialogues.askPassword).toHaveBeenCalledWith("deploy@203.0.113.9:22", undefined, expect.any(Function), { sansMemoire: true });
    expect(ssh).toHaveBeenCalledWith({ addr: "203.0.113.9", port: 22, user: "deploy", password: "pw", key_path: null });
    expect(bureau).not.toHaveBeenCalled();

    await r.rouvrirConnexionDirecte({ kind: "directe", protocole: "vnc", host: "10.0.0.8", port: 5900, user: "" }, { ssh, bureau });
    expect(dialogues.askPassword.mock.calls[1][0]).toBe("10.0.0.8:5900");
    expect(bureau).toHaveBeenCalledWith({ host: "10.0.0.8", port: 5900, user: "", password: "pw", vnc: true });
  });

  it("une boîte annulée n'ouvre rien", async () => {
    dialogues.askPassword.mockResolvedValue(null);
    const ssh = vi.fn(() => Promise.resolve());
    const bureau = vi.fn(() => Promise.resolve());
    await r.rouvrirConnexionDirecte({ kind: "directe", protocole: "rdp", host: "10.0.0.9", port: 3389, user: "moi" }, { ssh, bureau });
    expect(ssh).not.toHaveBeenCalled();
    expect(bureau).not.toHaveBeenCalled();
  });

  it("l'accueil compte la connexion directe, et rien ne s'ouvre avant « Rouvrir »", async () => {
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "onglets_memorises" ? [{ kind: "directe", protocole: "ssh", host: "203.0.113.9", port: 22, user: "deploy" }] : undefined));
    const rouvrir = vi.fn(() => Promise.resolve());
    await r.proposerRestauration(rouvrir);
    expect(document.getElementById("restaurer")!.hidden).toBe(false);
    expect(document.getElementById("restaurer-texte")!.textContent).toContain("1 onglet");
    expect(rouvrir).not.toHaveBeenCalled();
    document.getElementById("restaurer-ok")!.click();
    await vi.waitFor(() => expect(rouvrir).toHaveBeenCalledTimes(1));
  });

  it("les écritures de la mémoire partent l'une après l'autre (relecture)", async () => {
    // Deux `majMemoireOnglets` non attendus pouvaient se croiser : la liste la
    // plus ancienne, arrivée la dernière, écrasait la plus récente.
    const fins: (() => void)[] = [];
    invoke.mockImplementation((cmd: string) =>
      cmd === "onglets_memoriser" ? new Promise<void>((r) => fins.push(r)) : Promise.resolve([]));
    r.majMemoireOnglets();
    r.majMemoireOnglets();
    await vi.waitFor(() => expect(invoke.mock.calls.filter((c) => c[0] === "onglets_memoriser")).toHaveLength(1));
    await new Promise((res) => setTimeout(res, 20));
    expect(invoke.mock.calls.filter((c) => c[0] === "onglets_memoriser")).toHaveLength(1);
    fins[0]();
    await vi.waitFor(() => expect(invoke.mock.calls.filter((c) => c[0] === "onglets_memoriser")).toHaveLength(2));
    fins[1]();
  });
});
