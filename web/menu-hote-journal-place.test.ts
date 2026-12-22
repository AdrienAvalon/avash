// L'entrée « Journaliser les commandes de cette connexion » appartient au menu
// des hôtes SSH, le seul à traiter l'action (`menu-hote.ts`), pas au menu des
// bureaux RDP.
import { describe, it, expect } from "vitest";
import indexHtml from "./index.html?raw";

/** Les actions (`data-act`) du menu contextuel d'identifiant `id`. */
function actions(id: string): string[] {
  const debut = indexHtml.indexOf(`id="${id}"`);
  const bloc = indexHtml.slice(debut, indexHtml.indexOf("</div>\n    <div", debut));
  return [...bloc.matchAll(/data-act="([^"]+)"/g)].map((m) => m[1]);
}

describe("menus contextuels : chaque entrée vit dans le menu qui la traite", () => {
  it("le journal des commandes est proposé sur un hôte SSH, pas sur un bureau", () => {
    expect(actions("host-context")).toContain("journal");
    expect(actions("rdp-context")).not.toContain("journal");
  });

  it("le menu d'un bureau ne propose que ce que rdp.ts sait faire", () => {
    expect(actions("rdp-context").sort()).toEqual(["connect", "delete", "edit", "forget", "move", "pin"]);
  });
});
