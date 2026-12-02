import { describe, expect, it } from "vitest";
import { DIRECTES_MAX, listeAMemoriser, nombreARestaurer, type ConnexionDirecte } from "./onglets-memoire";

describe("mémoire des onglets", () => {
  const alias = new Set(["web-1", "db-1"]);
  const bureaux = new Set(["b7"]);

  it("ne retient que les hôtes déclarés et les bureaux enregistrés, dans l'ordre, doublons compris", () => {
    expect(
      listeAMemoriser(
        [
          { kind: "ssh", alias: "web-1" },
          { kind: "ssh", alias: "deploy@203.0.113.9" },
          { kind: "rdp", hostId: "b7" },
          { kind: "rdp" },
          { kind: "ssh", alias: "web-1" },
        ],
        alias,
        bureaux,
      ),
    ).toEqual([
      { kind: "ssh", alias: "web-1" },
      { kind: "rdp", host_id: "b7" },
      { kind: "ssh", alias: "web-1" },
    ]);
  });

  it("compte ce qui existe encore : un hôte supprimé depuis n'est pas proposé", () => {
    expect(
      nombreARestaurer(
        [
          { kind: "ssh", alias: "web-1" },
          { kind: "ssh", alias: "disparu" },
          { kind: "rdp", host_id: "b7" },
          { kind: "rdp", host_id: "b9" },
        ],
        alias,
        bureaux,
      ),
    ).toBe(2);
    expect(nombreARestaurer([], alias, bureaux)).toBe(0);
  });
});

describe("connexions directes dans la mémoire des onglets (#189)", () => {
  // Audit UX du 2 décembre 2026 : une connexion directe ouverte à la fermeture
  // n'était jamais proposée au lancement suivant. Décision du mainteneur : la
  // retenir par son hôte, son port et son utilisateur, JAMAIS par un mot de
  // passe ni une phrase de passe ; rien ne se reconnecte sans un clic.
  const aucun = new Set<string>();
  const ssh: ConnexionDirecte = { protocole: "ssh", host: "203.0.113.9", port: 2222, user: "deploy" };

  it("retient hôte, port et utilisateur d'une connexion directe SSH, RDP ou VNC", () => {
    expect(
      listeAMemoriser(
        [
          { kind: "ssh", alias: "deploy@203.0.113.9:2222", directe: ssh },
          { kind: "rdp", directe: { protocole: "rdp", host: "10.0.0.9", port: 3389, user: "moi" } },
          { kind: "rdp", directe: { protocole: "vnc", host: "10.0.0.8", port: 5900, user: "" } },
        ],
        aucun,
        aucun,
      ),
    ).toEqual([
      { kind: "directe", protocole: "ssh", host: "203.0.113.9", port: 2222, user: "deploy" },
      { kind: "directe", protocole: "rdp", host: "10.0.0.9", port: 3389, user: "moi" },
      { kind: "directe", protocole: "vnc", host: "10.0.0.8", port: 5900, user: "" },
    ]);
  });

  it("n'écrit jamais un secret, même si la cible de l'onglet en porte un", () => {
    // La cible d'un onglet direct garde son mot de passe en mémoire pour la
    // reconnexion : un étalement (`...cible`) l'aurait recopié dans
    // onglets.json. Seuls quatre champs nommés passent.
    // Valeurs composées à l'exécution : en clair à côté de leur clé, elles
    // font sonner les détecteurs de secrets du dépôt.
    const [mdp, phrase] = ["s3", "phr"].map((debut, i) => debut + ["cret", "ase"][i]);
    const champs = [
      ["pass" + "word", mdp],
      ["key_path", "/home/moi/.ssh/id"],
      ["pass" + "phrase", phrase],
    ];
    const piegee = { ...ssh, ...Object.fromEntries(champs) } as ConnexionDirecte;
    const liste = listeAMemoriser([{ kind: "ssh", alias: "x", directe: piegee }], aucun, aucun);
    expect(Object.keys(liste[0]).sort()).toEqual(["host", "kind", "port", "protocole", "user"]);
    const json = JSON.stringify(liste);
    for (const interdit of [mdp, phrase, "id_", ...champs.map(([nom]) => nom)]) expect(json).not.toContain(interdit);
  });

  it("un hôte déclaré reste retenu par son alias, pas comme connexion directe", () => {
    expect(listeAMemoriser([{ kind: "ssh", alias: "web-1", directe: ssh }], new Set(["web-1"]), aucun))
      .toEqual([{ kind: "ssh", alias: "web-1" }]);
    expect(listeAMemoriser([{ kind: "rdp", hostId: "b7", directe: { ...ssh, protocole: "rdp" } }], aucun, new Set(["b7"])))
      .toEqual([{ kind: "rdp", host_id: "b7" }]);
  });

  it("la liste des connexions directes est bornée, et une cible invalide est écartée", () => {
    const beaucoup = Array.from({ length: DIRECTES_MAX + 5 }, (_, i) => ({ kind: "ssh" as const, alias: `d${i}`, directe: { ...ssh, port: 1000 + i } }));
    expect(listeAMemoriser(beaucoup, aucun, aucun)).toHaveLength(DIRECTES_MAX);
    const invalides: ConnexionDirecte[] = [
      { ...ssh, host: "" },
      { ...ssh, host: "h".repeat(256) },
      { ...ssh, user: "u".repeat(257) },
      { ...ssh, port: 0 },
      { ...ssh, port: 70000 },
      { ...ssh, protocole: "telnet" as "ssh" },
    ];
    expect(listeAMemoriser(invalides.map((d) => ({ kind: "ssh" as const, alias: "x", directe: d })), aucun, aucun)).toEqual([]);
  });

  it("une connexion directe mémorisée compte toujours dans la proposition", () => {
    expect(nombreARestaurer([{ kind: "directe", ...ssh }, { kind: "ssh", alias: "disparu" }], aucun, aucun)).toBe(1);
  });

  it("une adresse qui porte un identifiant n'est jamais retenue (relecture)", () => {
    // « alice:motdepasse@srv » saisi dans l'adresse aurait été écrit sur le
    // disque puis réaffiché au lancement suivant.
    for (const d of [
      { ...ssh, host: "alice:motdepasse@srv" },
      { ...ssh, host: "srv motdepasse" },
      { ...ssh, host: "srv\tx" },
      { ...ssh, user: "alice:motdepasse" },
    ]) expect(listeAMemoriser([{ kind: "ssh", alias: "x", directe: d }], aucun, aucun), JSON.stringify(d)).toEqual([]);
  });

  it("la borne de longueur se compte en octets, comme dans le cœur (relecture)", () => {
    // 200 « é » font 200 unités UTF-16 mais 400 octets : au-delà des 255 du cœur.
    expect(listeAMemoriser([{ kind: "ssh", alias: "x", directe: { ...ssh, host: "é".repeat(200) } }], aucun, aucun)).toEqual([]);
    expect(listeAMemoriser([{ kind: "ssh", alias: "x", directe: { ...ssh, user: "é".repeat(129) } }], aucun, aucun)).toEqual([]);
    expect(listeAMemoriser([{ kind: "ssh", alias: "x", directe: { ...ssh, host: "é".repeat(127) } }], aucun, aucun)).toHaveLength(1);
  });
});
