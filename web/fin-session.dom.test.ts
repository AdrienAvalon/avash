// @vitest-environment jsdom
// Ce que le terminal écrit à la fin d'une session.
import { describe, it, expect, beforeAll } from "vitest";
import { direCoupure, texteFinSession } from "./fin-session";
import { setLangue } from "./i18n";

const ROUGE = "\x1b[31m";

describe("fin de session dans le terminal", () => {
  // Les gestes sont traduits : sans langue fixée, celle du système décide.
  beforeAll(() => setLangue("fr"));

  it("une fin normale s'écrit atténuée, sans rouge", () => {
    const texte = texteFinSession("Session terminée", [], false);
    expect(texte).not.toContain(ROUGE);
    expect(texte).toContain("\x1b[90mSession terminée");
  });

  it("un échec garde sa raison en rouge, et ses explications atténuées", () => {
    const texte = texteFinSession("Connexion refusée.", ["Vérifie le port."], true);
    expect(texte).toContain(`${ROUGE}Connexion refusée.`);
    expect(texte).toContain("\x1b[90mVérifie le port.");
  });

  it("rappelle les deux gestes, sans filets ni emoji décoratifs", () => {
    const texte = texteFinSession("Session terminée", [], false);
    const lisible = texte.replace(new RegExp(String.fromCharCode(27) + "\\[[0-9;]*m", "g"), "");
    expect(lisible).toContain("Entrée : se reconnecter · Ctrl+W : fermer l'onglet");
    expect(lisible).not.toMatch(/──|⚠/u);
  });

  it("un shell de l'ordinateur se relance, il ne se rejoint pas", () => {
    const texte = texteFinSession("Session terminée", [], false, new Date(), true);
    const lisible = texte.replace(new RegExp(String.fromCharCode(27) + "\\[[0-9;]*m", "g"), "");
    expect(lisible).toContain("Entrée : relancer le shell · Ctrl+W : fermer l'onglet");
  });

  it("commence par la date et l'heure de la fin", () => {
    const texte = texteFinSession("Connexion coupée.", [], true, new Date(2026, 11, 24, 3, 12));
    expect(texte).toMatch(/^\r\n\S+24\/12\/2026 03:12 · /);
  });

  it("dit pourquoi la connexion est tombée, et rien pour un shell quitté", () => {
    expect(direCoupure(undefined, false)).toBeNull();
    expect(direCoupure({ genre: "silence" }, false)!.raison).toContain("ne répond plus");
    expect(direCoupure({ genre: "reseau" }, false)!.raison).toBe("Connexion coupée.");
    expect(direCoupure({ genre: "serveur", message: "maintenance" }, false)!.suite).toEqual(["Son message : maintenance"]);
    expect(direCoupure({ genre: "serveur", message: "" }, false)!.suite).toEqual([]);
    expect(direCoupure(undefined, true)!.raison).toBe("Port série perdu.");
  });

  it("neutralise les séquences de contrôle venues du serveur", () => {
    const texte = texteFinSession("refus\x1b[2J", ["\x1b]0;titre\x07suite"], true);
    expect(texte).not.toContain("\x1b[2J");
    expect(texte).not.toContain("\x1b]0;");
  });
});
