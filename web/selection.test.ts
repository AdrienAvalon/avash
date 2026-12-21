import { beforeEach, describe, expect, it } from "vitest";
import { choisis, cibles, cliquer, garderExistants, plage, toutChoisir, viderSelection } from "./selection";

const ORDRE = ["dossier:prod", "ssh:a", "ssh:b", "dossier:labo", "rdp:1", "ssh:c"];
const geste = (g: Partial<{ ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }> = {}) =>
  ({ ctrlKey: false, metaKey: false, shiftKey: false, ...g });
const liste = () => [...choisis];

beforeEach(viderSelection);

describe("sélection d'hôtes", () => {
  it("Ctrl+clic ajoute puis retire ; un clic simple vide", () => {
    expect(cliquer("ssh:a", geste({ ctrlKey: true }), ORDRE)).toBe(true);
    cliquer("rdp:1", geste({ metaKey: true }), ORDRE);
    expect(liste()).toEqual(["ssh:a", "rdp:1"]);
    cliquer("ssh:a", geste({ ctrlKey: true }), ORDRE);
    expect(liste()).toEqual(["rdp:1"]);
    expect(cliquer("ssh:b", geste(), ORDRE)).toBe(false);
    expect(liste()).toEqual([]);
  });

  it("Maj+clic étend depuis le dernier hôte cliqué, sans prendre les dossiers", () => {
    cliquer("ssh:a", geste(), ORDRE);
    cliquer("ssh:c", geste({ shiftKey: true }), ORDRE);
    expect(liste()).toEqual(["ssh:a", "ssh:b", "rdp:1", "ssh:c"]);
  });

  it("une plage se lit dans les deux sens, et se réduit à la cible si l'ancre a disparu", () => {
    expect(plage(ORDRE, "rdp:1", "ssh:b")).toEqual(["ssh:b", "rdp:1"]);
    expect(plage(ORDRE, "ssh:parti", "ssh:b")).toEqual(["ssh:b"]);
    expect(plage(ORDRE, "ssh:a", "ssh:parti")).toEqual([]);
  });

  it("une action vise toute la sélection, ou l'hôte seul s'il n'en est pas", () => {
    toutChoisir(ORDRE);
    expect(cibles("ssh:b")).toEqual(["ssh:a", "ssh:b", "rdp:1", "ssh:c"]);
    viderSelection();
    cliquer("ssh:a", geste({ ctrlKey: true }), ORDRE);
    expect(cibles("ssh:b")).toEqual(["ssh:b"]);
  });

  it("oublie les hôtes disparus", () => {
    toutChoisir(ORDRE);
    garderExistants((c) => c !== "ssh:b");
    expect(liste()).not.toContain("ssh:b");
    expect(choisis.size).toBe(3);
  });
});
