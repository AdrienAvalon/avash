// Une interface homogène tient à une échelle : quelques tailles de texte, trois
// rayons nommés (qu'un habillage peut changer d'un coup), et des menus qui
// disent la même chose de la même façon.
import { describe, expect, it } from "vitest";
import indexHtml from "./index.html?raw";

const css = /<style>([\s\S]*?)<\/style>/.exec(indexHtml)![1].replace(/\/\*[\s\S]*?\*\//g, "");
const valeurs = (propriete: string) =>
  [...new Set([...css.matchAll(new RegExp(`${propriete}:\\s*([^;}]+)`, "g"))].map((m) => m[1].trim()))].sort();

/** Les actions d'un menu, séparateurs compris, avec leurs libellés. */
function menu(id: string): { act: string; texte: string; touche: string }[] {
  const corps = new RegExp(`id="${id}">([\\s\\S]*?)\\n    </div>`).exec(indexHtml)![1];
  return [...corps.matchAll(/data-act="([\w-]+)"[^>]*>([^<]*)(?:<span class="ctx-key"[^>]*>([^<]*))?/g)]
    .map(([, act, texte, touche]) => ({ act, texte, touche: touche ?? "" }));
}

describe("échelle commune", () => {
  it("le texte n'a que quelques tailles", () => {
    // 8,5 et 9 px : marques d'un ou deux signes ; 26 px : aucun texte courant.
    const permises = ["11px", "12px", "13px", "14px", "17px", "8.5px", "9px", "26px", ".92em"];
    expect(valeurs("font-size").filter((v) => !permises.includes(v))).toEqual([]);
  });

  it("un arrondi se nomme : un habillage le change partout", () => {
    // Restent en dur le rond, la pastille et les traits de 1 à 3 px.
    const enDur = valeurs("border-radius").filter((v) => /\d/.test(v.replace(/var\([^)]*\)/g, "")) && !/^(50%|999px|[123]px|0 0 var)/.test(v));
    expect(enDur).toEqual([]);
  });
});

describe("menus", () => {
  it("un bureau et un hôte SSH partagent ordre, mots et touches", () => {
    const hote = menu("host-context");
    const bureau = menu("rdp-context");
    expect(bureau.length).toBeGreaterThan(4);
    expect(hote.filter((h) => bureau.some((b) => b.act === h.act))).toEqual(bureau);
  });

  it("la suppression ferme chaque menu, en rouge", () => {
    for (const id of ["host-context", "rdp-context", "folder-context", "vue-context", "sftp-context"]) {
      const corps = new RegExp(`id="${id}">([\\s\\S]*?)\\n {4,8}</div>`).exec(indexHtml)![1];
      expect(corps.trim().split("\n").at(-1), id).toMatch(/ctx-item danger.*data-act="delete/);
    }
  });
});
