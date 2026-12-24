import { describe, expect, it } from "vitest";
import type { RdpHostT } from "./etat";
import type { Host } from "./filters";
import { TRI_INITIAL, adresseSaisie, correspond, decouper, filtrer, lignesHotes, meilleure, rang, trier, type Filtre } from "./table-hotes";

const hote = (alias: string, h: Partial<Host> = {}): Host =>
  ({ alias, hostname: `${alias}.lan`, user: "ops", port: 22, identity_file: null, proxy_jump: null, tags: [], folder: "", ...h });
const bureau = (id: string, h: Partial<RdpHostT> = {}): RdpHostT =>
  ({ id, name: id, host: "10.0.0.9", port: 3389, user: "u", width: 0, height: 0, folder: "", ...h });

const LIGNES = lignesHotes(
  [
    hote("web-10", { folder: "Production/web" }), hote("web-2", { folder: "Production" }),
    hote("web-1", { folder: "Préproduction", tags: ["nginx"] }), hote("bastion", { port: 2222, proxy_jump: "porte" }),
  ],
  [bureau("compta", { folder: "Agence" }), bureau("ecran", { protocole: "vnc", port: 5901, user: "" })],
  new Map([["ssh:web-2", 200], ["rdp:compta", 300]]),
);
const F: Filtre = { texte: "", dossier: "", genre: "tous" };
const noms = (f: Partial<Filtre>, bas: string[] = []) =>
  filtrer(LIGNES, { ...F, ...f }, (c) => bas.includes(c)).map((l) => l.nom);

describe("lignes du tableau", () => {
  it("n'écrivent le port que s'il sort de l'ordinaire", () => {
    const adresse = (nom: string) => LIGNES.find((l) => l.nom === nom)!.adresse;
    expect(adresse("web-2")).toBe("ops@web-2.lan");
    expect(adresse("bastion")).toBe("ops@bastion.lan:2222");
    expect(adresse("ecran")).toBe("10.0.0.9:5901");
    expect(lignesHotes([hote("v6", { hostname: "2001:db8::1", port: 2200 })], [], new Map())[0].adresse).toBe("ops@[2001:db8::1]:2200");
  });
});

describe("recherche", () => {
  it("prend chaque mot où qu'il soit, sans accents ni casse", () => {
    expect(noms({ texte: "web PROD" })).toEqual(["web-10", "web-2", "web-1"]);
    expect(noms({ texte: "preprod web" })).toEqual(["web-1"]);
    expect(noms({ texte: "nginx" })).toEqual(["web-1"]);
    expect(noms({ texte: "porte" })).toEqual(["bastion"]);
    expect(noms({ texte: "vnc" })).toEqual(["ecran"]);
    expect(noms({ texte: "web agence" })).toEqual([]);
  });

  it("ne trouve pas un mot à cheval sur deux champs", () => {
    expect(correspond(LIGNES[1], "lanproduction")).toBe(false);
  });

  it("un dossier contient ses sous-dossiers, pas ses homonymes", () => {
    expect(noms({ dossier: "Production" })).toEqual(["web-10", "web-2"]);
    expect(noms({ dossier: "Prod" })).toEqual([]);
  });

  it("filtre par genre", () => {
    expect(noms({ genre: "bureaux" })).toEqual(["compta", "ecran"]);
    expect(noms({ genre: "ssh", texte: "bas" })).toEqual(["bastion"]);
    expect(noms({ genre: "recents" })).toEqual(["web-2", "compta"]);
    expect(noms({ genre: "injoignables" }, ["ssh:web-1"])).toEqual(["web-1"]);
  });
});

describe("tri", () => {
  const tries = (colonne: Parameters<typeof trier>[1]["colonne"], croissant: boolean) =>
    trier(LIGNES, { colonne, croissant }).map((l) => l.nom);

  it("s'ouvre sur les derniers utilisés, les autres par nom ensuite", () => {
    expect(trier(LIGNES, TRI_INITIAL).map((l) => l.nom)).toEqual(["compta", "web-2", "bastion", "ecran", "web-1", "web-10"]);
  });

  it("laisse « jamais ouvert » en fin de liste dans les deux sens", () => {
    expect(tries("vu", true)).toEqual(["web-2", "compta", "bastion", "ecran", "web-1", "web-10"]);
  });

  it("range web-2 avant web-10", () => {
    expect(tries("nom", true)).toEqual(["bastion", "compta", "ecran", "web-1", "web-2", "web-10"]);
    expect(tries("nom", false)[0]).toBe("web-10");
  });
});

describe("ce qui répond le mieux", () => {
  const TOUTES = lignesHotes(
    [
      hote("web-10", { hostname: "10.0.0.10" }), hote("web-1", { hostname: "10.0.0.1", folder: "prod" }), hote("miroir", { hostname: "10.0.0.1", port: 2222 }),
      hote("v6", { hostname: "2001:db8::1" }), hote("v6-port", { hostname: "2001:db8::1", port: 2200 }), hote("mon-web", {}),
    ],
    [bureau("Bureau compta", { host: "10.0.0.1" })],
    new Map([["ssh:web-10", 900], ["ssh:mon-web", 800], ["ssh:miroir", 100]]),
  );
  const rangDe = (nom: string, texte: string) => rang(TOUTES.find((l) => l.nom === nom)!, texte);
  const tries = (texte: string) => trier(TOUTES.filter((l) => correspond(l, texte)), TRI_INITIAL, texte).map((l) => l.nom);

  it("le nom entier, l'adresse entière, un nom qui commence ainsi, puis le reste", () => {
    expect(["web-1", "miroir", "web-10", "mon-web"].map((n) => rangDe(n, "WEB-1"))).toEqual([0, 3, 2, 3]);
    for (const texte of ["10.0.0.1", "ops@10.0.0.1", "10.0.0.1 prod"]) expect(rangDe("web-1", texte), texte).toBe(1);
    expect(["10.0.0.1", "10.0.0.1:2222", "ops@10.0.0.1:2222"].map((x) => rangDe("miroir", x))).toEqual([1, 1, 1]);
    expect(["v6", "v6-port"].map((n) => rangDe(n, "2001:db8::1"))).toEqual([1, 1]);
    expect(rangDe("Bureau compta", "bureau COMPTA")).toBe(0);
    expect(rangDe("web-10", "10.0.0.1")).toBe(3);
  });

  it("passe avant l'usage récent, qui départage à égalité", () => {
    expect(tries("web-1")).toEqual(["web-1", "web-10"]);
    expect(tries("10.0.0.1")).toEqual(["miroir", "Bureau compta", "web-1", "web-10"]);
    expect(tries("web")).toEqual(["web-10", "web-1", "mon-web"]);
  });

  it("une colonne choisie garde son ordre ; la meilleure ligne se désigne à part", () => {
    const parNom = trier(TOUTES, { colonne: "nom", croissant: false }, "web-1");
    expect(parNom[0].nom).toBe("web-10");
    expect(meilleure(parNom, "web-1")!.nom).toBe("web-1");
    expect(meilleure(parNom, "")).toBe(parNom[0]);
    expect(meilleure([], "web-1")).toBeUndefined();
  });
});

describe("mot trouvé dans le nom", () => {
  it("se découpe sans perdre d'accent ni décaler", () => {
    expect(decouper("sauvegarde-nuit", "nuit")).toEqual(["sauvegarde-", "nuit", ""]);
    expect(decouper("Été-préprod", "prepro")).toEqual(["Été-", "prépro", "d"]);
    expect(decouper("web-1", "prod web")).toEqual(["", "web", "-1"]);
    expect(decouper("web-1", "")).toEqual(["web-1", "", ""]);
  });
});

describe("adresse saisie", () => {
  it("se lit avec ou sans utilisateur et port", () => {
    expect(adresseSaisie("10.0.0.5")).toEqual({ user: "", addr: "10.0.0.5", port: null });
    expect(adresseSaisie(" ada@srv.example.org:2222 ")).toEqual({ user: "ada", addr: "srv.example.org", port: 2222 });
    expect(adresseSaisie("LAB\\ada@srv")).toEqual({ user: "LAB\\ada", addr: "srv", port: null });
    expect(adresseSaisie("[2001:db8::1]:22")).toEqual({ user: "", addr: "2001:db8::1", port: 22 });
  });

  it("refuse ce qui n'en est pas une", () => {
    for (const t of ["", "web prod", "-oProxyCommand=x", "a@b@c", "srv:99999", "srv:0", "srv;id", "srv-"]) {
      expect(adresseSaisie(t), t).toBeNull();
    }
  });
});
