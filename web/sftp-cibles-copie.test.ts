// La modale « Copier vers un autre hôte » ne propose que des sessions SSH
// vivantes : ni port série ni terminal local (sans SFTP), ni onglet mort (`closed`, encore dans
// le magasin), où la copie n'échouerait qu'après lancement.
import { describe, it, expect } from "vitest";
import { ciblesDeCopie, sansHoteDistant, type Session } from "./etat";

/** Session minimale : seuls id/serie/local/closed comptent pour le filtre. */
function faireSession(id: number, opts: { serie?: boolean; local?: boolean; closed?: boolean } = {}): Session {
  return { id, serie: opts.serie, local: opts.local, closed: opts.closed ?? false } as unknown as Session;
}

describe("ciblesDeCopie", () => {
  it("ne garde qu'un onglet SSH vivant parmi une série et un onglet mort", () => {
    const source = faireSession(1);
    const vivante = faireSession(2);
    const serie = faireSession(3, { serie: true });
    const morte = faireSession(4, { closed: true });
    const sessions = new Map<number, Session>([
      [1, source],
      [2, vivante],
      [3, serie],
      [4, morte],
    ]);
    const cibles = ciblesDeCopie(source, sessions);
    expect(cibles).toEqual([vivante]);
  });

  it("ne propose pas un terminal local, qui n'a pas de SFTP", () => {
    const source = faireSession(1);
    const vivante = faireSession(2);
    const sessions = new Map<number, Session>([
      [1, source],
      [2, vivante],
      [3, faireSession(3, { local: true })],
    ]);
    expect(ciblesDeCopie(source, sessions)).toEqual([vivante]);
  });

  it("exclut la session source elle-même", () => {
    const source = faireSession(1);
    const sessions = new Map<number, Session>([[1, source]]);
    expect(ciblesDeCopie(source, sessions)).toEqual([]);
  });

  it("renvoie une liste vide quand toutes les autres sont série ou mortes", () => {
    // La modale bascule alors sur le message sftp-aucune-autre-session.
    const source = faireSession(1);
    const sessions = new Map<number, Session>([
      [1, source],
      [2, faireSession(2, { serie: true })],
      [3, faireSession(3, { closed: true })],
    ]);
    expect(ciblesDeCopie(source, sessions)).toEqual([]);
  });
});

describe("sansHoteDistant", () => {
  it("vaut pour un port série et pour un terminal local, pas pour une session SSH", () => {
    expect(sansHoteDistant(faireSession(1, { serie: true }))).toBe(true);
    expect(sansHoteDistant(faireSession(2, { local: true }))).toBe(true);
    expect(sansHoteDistant(faireSession(3))).toBe(false);
    expect(sansHoteDistant(faireSession(4, { serie: false, local: false }))).toBe(false);
  });
});
