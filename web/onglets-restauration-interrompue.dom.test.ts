// @vitest-environment jsdom
// Une restauration attend chaque connexion : la mémoire réécrite pendant
// l'attente garde les onglets qui restent à rouvrir, pour qu'Avash fermé à ce
// moment ne les oublie pas.
import { describe, it, expect, beforeEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

const invoke = vi.hoisted(() => vi.fn());
const onglets = vi.hoisted(() => ({ liste: [] as { kind: "ssh"; id: number }[] }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("./dialogues", () => ({ askPassword: vi.fn() }));
vi.mock("./rdp", () => ({ rdpSessions: new Map() }));
vi.mock("./raccourcis", () => ({ orderedTabs: () => onglets.liste }));

type Restauration = typeof import("./onglets-restauration");
let r: Restauration;
let etat: typeof import("./etat");

beforeEach(async () => {
  const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
  invoke.mockReset();
  onglets.liste = [];
  vi.resetModules();
  (await import("./i18n")).setLangue("fr");
  r = await import("./onglets-restauration");
  etat = await import("./etat");
  etat.state.sessions.clear();
  etat.state.hosts = ["a", "b", "c"].map((alias) => ({ alias, hostname: "10.0.0.5", user: "u", port: 22, folder: "" })) as never;
  etat.state.rdpHosts = [];
});

const memorisees = () =>
  invoke.mock.calls.filter((c) => c[0] === "onglets_memoriser").map((c) => (c[1] as { onglets: { alias?: string }[] }).onglets.map((o) => o.alias));

describe("restauration interrompue", () => {
  it("la mémoire garde les onglets pas encore rouverts", async () => {
    invoke.mockImplementation((cmd: string) =>
      Promise.resolve(cmd === "onglets_memorises" ? ["a", "b", "c"].map((alias) => ({ kind: "ssh", alias })) : undefined));
    let id = 0;
    const rouvrir = vi.fn((o: { alias: string }) => {
      // Un onglet s'ouvre, la mémoire suit ; le deuxième hôte ne répond pas.
      onglets.liste.push({ kind: "ssh", id: ++id });
      etat.state.sessions.set(id, { alias: o.alias } as never);
      r.majMemoireOnglets();
      return o.alias === "b" ? new Promise<void>(() => {}) : Promise.resolve();
    });
    await r.proposerRestauration(rouvrir as never);
    document.getElementById("restaurer-ok")!.click();
    await vi.waitFor(() => expect(rouvrir).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(memorisees()).toHaveLength(2));
    expect(memorisees().at(-1)).toEqual(["a", "b", "c"]);
  });
});
