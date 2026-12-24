// @vitest-environment jsdom
// Le bilan d'un téléchargement ou d'un envoi : composé par la page, dans sa
// langue, à partir des champs que rend le cœur.
import { beforeEach, describe, expect, it } from "vitest";
import { setLangue, t } from "./i18n";
import { conclure, detailTransfert, messageTransfert, nouveauTransfert, type TransfertFait } from "./sftp-transferts";

beforeEach(() => setLangue("fr"));

const AUCUN = { n: 0, premiers: [] };
const COMPLET: TransfertFait = {
  chemin: "/home/a/conf", octets: 12,
  transcrits: AUCUN, ecartes: AUCUN, differents: AUCUN, liens: AUCUN, refuses: AUCUN, non_utf8: AUCUN, restes: AUCUN,
};
const un = (nom: string) => ({ n: 1, premiers: [nom] });

describe("bilan d'un téléchargement ou d'un envoi", () => {
  it("ne lit rien dans les noms : un fichier « lot ; 3 mai.txt » arrivé est complet", () => {
    const x = nouveauTransfert(1, "download", "conf", null, () => Promise.resolve({ message: "", incomplet: false }));
    conclure(x, { ok: true, fait: messageTransfert({ ...COMPLET, chemin: "/home/a/lot ; 3 mai.txt" }) });
    expect(x.incomplet).toBe(false);
    expect(detailTransfert(x)).toBe(t("sftp-transfert-fini"));
  });

  it("dit sur sa ligne qu'il manque des éléments, au lieu de « terminé »", () => {
    const x = nouveauTransfert(1, "download", "conf", null, () => Promise.resolve({ message: "", incomplet: false }));
    conclure(x, { ok: true, fait: messageTransfert({ ...COMPLET, liens: { n: 7, premiers: ["a", "b", "c", "d", "e\u202e"] } }) });
    expect(x.incomplet).toBe(true);
    expect(detailTransfert(x)).toBe("incomplet · /home/a/conf (12 octets) ; 7 liens ou fichiers spéciaux non copiés : a, b, c, d, e, …");
  });

  it("un nom transcrit ou un provisoire resté là-bas se disent sans rien marquer d'incomplet", () => {
    for (const volet of [{ transcrits: un("a:b → a%3Ab") }, { restes: un("/srv/x.avash-part") }]) {
      const { message, incomplet } = messageTransfert({ ...COMPLET, octets: null, ...volet });
      expect(incomplet).toBe(false);
      expect(message).toMatch(/^\/home\/a\/conf ; 1 /);
    }
    for (const volet of [{ ecartes: un("a") }, { differents: un("a") }, { refuses: un("a") }, { non_utf8: un("a") }]) {
      expect(messageTransfert({ ...COMPLET, ...volet }).incomplet).toBe(true);
    }
  });

  it("se dit tout entier en anglais", () => {
    setLangue("en");
    const tout = { ...COMPLET, transcrits: un("a:b → a%3Ab"), ecartes: un("n1"), differents: un("n2"), liens: un("n3"), refuses: un("n4"), non_utf8: un("n5"), restes: un("n6") };
    expect(messageTransfert(tout).message).toBe("/home/a/conf (12 bytes); 1 name transcribed for Windows: a:b → a%3Ab; "
      + "1 item not downloaded, whose name this disk cannot create or confuses with another: n1; "
      + "1 file already there and different from the server's, kept: n2; 1 link or special file not copied: n3; "
      + "1 item skipped, access denied or gone: n4; 1 item with a non UTF-8 name, not uploaded: n5; "
      + "1 temporary file the server refuses to remove: n6");
  });
});
