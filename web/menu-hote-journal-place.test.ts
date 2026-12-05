// Trouvé par le relevé de cohérence du 5 décembre 2026 : depuis le 24 novembre
// (73a65bb3), l'entrée « Journaliser les commandes de cette connexion » vivait
// dans le menu des bureaux RDP, qui ne traite pas cette action, et manquait au
// menu des hôtes SSH, le seul à la traiter (`menu-hote.ts`). Sur un bureau elle
// ne faisait rien ; sur un hôte elle était introuvable.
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
    expect(actions("rdp-context").sort()).toEqual(["connect", "delete", "edit", "forget", "move"]);
  });
});
