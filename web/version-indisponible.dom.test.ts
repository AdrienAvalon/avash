// @vitest-environment jsdom
// #186, relecture adverse : quand getVersion() échoue, la pastille disait
// « v? » mais la ligne « Version » des Paramètres restait sur « … ».
import { describe, it, expect, vi } from "vitest";
import indexHtml from "./index.html?raw";

vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.reject(new Error("indisponible")) }));

describe("version introuvable", () => {
  it("la pastille et la ligne des Paramètres disent « v? »", async () => {
    const corps = indexHtml.slice(indexHtml.indexOf("<body>") + 6, indexHtml.indexOf("</body>"));
    document.body.innerHTML = corps.replace(/<script[\s\S]*?<\/script>/g, "");
    await import("./dialogues");
    await vi.waitFor(() => expect(document.getElementById("app-version")!.textContent).toBe("v?"));
    expect(document.getElementById("param-version")!.textContent).toBe("v?");
  });
});
