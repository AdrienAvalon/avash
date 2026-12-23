// @vitest-environment jsdom
// Les vues relues au lancement. Leur usage se teste sur la vraie page, dans
// ecran-hotes.dom.test.ts.
import { beforeEach, expect, it, vi } from "vitest";

vi.mock("./menu-hote", () => ({}));
vi.mock("./dialogues", () => ({}));
vi.mock("./notifications", () => ({}));

const relire = async (stocke: string) => {
  localStorage.setItem("avash.vues", stocke);
  return (await import("./vues")).listeVues().map((v) => v.nom);
};

beforeEach(() => vi.resetModules());

it("une entrée abîmée se perd seule", async () => {
  expect(await relire(JSON.stringify([
    { nom: "Bonne", texte: "web", dossier: "", genre: "ssh" },
    { nom: "x", texte: 3, dossier: "", genre: "ssh" },
    { nom: "y", texte: "", dossier: "", genre: "inconnu" },
    { nom: " ", texte: "web", dossier: "", genre: "ssh" },
    null,
  ]))).toEqual(["Bonne"]);
});

it("un stockage illisible ne laisse aucune vue", async () => {
  expect(await relire("{")).toEqual([]);
  vi.resetModules();
  expect(await relire('"web"')).toEqual([]);
});
