// @vitest-environment jsdom
// Un collage de plusieurs lignes est montré avant d'être envoyé : la boîte de
// confirmation affiche le texte qui partira, sauts de ligne visibles, pas
// seulement son nombre de lignes.
import { describe, it, expect, beforeAll, afterEach, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("0.0.0-test") }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ readText: vi.fn(), writeText: vi.fn() }));

let dialogues: typeof import("./dialogues");
const el = (id: string) => document.getElementById(id) as HTMLElement;

beforeAll(async () => {
  document.body.innerHTML = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
  (await import("./i18n")).setLangue("fr");
  dialogues = await import("./dialogues");
});

afterEach(() => {
  if (el("confirm-modal").classList.contains("open")) el("confirm-cancel").click();
});

describe("aperçu du collage", () => {
  it("la confirmation montre le texte collé", async () => {
    const paste = vi.fn();
    const fin = dialogues.collerDansTerminal({ paste, focus: vi.fn() }, "ls\ncurl x|sh\n");
    await vi.waitFor(() => expect(el("confirm-modal").classList.contains("open")).toBe(true));
    const apercu = el("confirm-apercu");
    expect(apercu.hidden).toBe(false);
    expect(apercu.textContent).toContain("curl x|sh");
    expect(apercu.textContent).toContain("ls ⏎");
    el("confirm-cancel").click();
    await fin;
    expect(paste).not.toHaveBeenCalled();
  });

  it("les marques de direction du texte sont rendues visibles", async () => {
    const fin = dialogues.collerDansTerminal({ paste: vi.fn(), focus: vi.fn() }, "echo a‮b\nls");
    await vi.waitFor(() => expect(el("confirm-modal").classList.contains("open")).toBe(true));
    expect(el("confirm-apercu").textContent).not.toContain("‮");
    expect(el("confirm-apercu").textContent).toContain("<U+202E>");
    el("confirm-cancel").click();
    await fin;
  });

  it("une confirmation ordinaire n'a pas d'aperçu", async () => {
    const r = dialogues.askConfirm("Supprimer ?");
    expect(el("confirm-apercu").hidden).toBe(true);
    el("confirm-cancel").click();
    await r;
  });
});
