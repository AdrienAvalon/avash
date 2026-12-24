// Le tableau des hôtes : recherche, filtres, tri. Sans DOM, pour être testé.

import type { RdpHostT } from "./etat";
import type { Host } from "./filters";

export type LigneHote = {
  /** Clé de la ligne (`ssh:alias`, `rdp:id`), commune à la barre latérale. */
  cle: string;
  nom: string;
  adresse: string;
  dossier: string;
  proto: "SSH" | "RDP" | "VNC";
  etiquettes: readonly string[];
  rebond: string;
  /** Dernière session ouverte (ms), `null` si Avash n'en a pas vu. */
  vu: number | null;
};

export type Genre = "tous" | "recents" | "ssh" | "bureaux" | "injoignables";
export type Colonne = "nom" | "adresse" | "dossier" | "proto" | "vu";
export type Tri = { colonne: Colonne; croissant: boolean };
export type Filtre = { texte: string; dossier: string; genre: Genre };

/** Le tri d'ouverture : ce qui a servi en dernier d'abord. */
export const TRI_INITIAL: Tri = { colonne: "vu", croissant: false };

/** Compare sans accents ni casse : « prepro » trouve « Préproduction ». */
const plat = (s: string): string => s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();

const adresseDe = (user: string, hote: string, port: number, defaut: number): string => {
  // Une IPv6 suivie d'un port se lit entre crochets.
  const h = port !== defaut && hote.includes(":") ? `[${hote}]` : hote;
  return `${user ? `${user}@` : ""}${h}${port === defaut ? "" : `:${port}`}`;
};

export function lignesHotes(
  hotes: readonly Host[],
  bureaux: readonly RdpHostT[],
  usages: ReadonlyMap<string, number>,
): LigneHote[] {
  const vu = (cle: string) => usages.get(cle) ?? null;
  return [
    ...hotes.map((h): LigneHote => ({
      cle: `ssh:${h.alias}`, nom: h.alias, adresse: adresseDe(h.user ?? "", h.hostname ?? h.alias, h.port ?? 22, 22),
      dossier: h.folder ?? "", proto: "SSH", etiquettes: h.tags, rebond: h.proxy_jump ?? "", vu: vu(`ssh:${h.alias}`),
    })),
    ...bureaux.map((h): LigneHote => {
      const vnc = h.protocole === "vnc";
      return {
        cle: `rdp:${h.id}`, nom: h.name, adresse: adresseDe(h.user, h.host, h.port, vnc ? 5900 : 3389),
        dossier: h.folder ?? "", proto: vnc ? "VNC" : "RDP", etiquettes: [], rebond: "", vu: vu(`rdp:${h.id}`),
      };
    }),
  ];
}

const motsDe = (texte: string): string[] => plat(texte).split(/\s+/).filter(Boolean);

/** Chaque mot se trouve quelque part dans la ligne : « web prod » donne les
 *  hôtes `web…` du dossier Production, dans un ordre ou l'autre. */
export function correspond(l: LigneHote, texte: string): boolean {
  const mots = motsDe(texte);
  if (mots.length === 0) return true;
  const foin = plat([l.nom, l.adresse, l.dossier, l.proto, l.rebond, ...l.etiquettes].join("\n"));
  return mots.every((m) => foin.includes(m));
}

const dansDossier = (dossier: string, voulu: string): boolean =>
  voulu === "" || dossier === voulu || dossier.startsWith(`${voulu}/`);

export function filtrer(lignes: readonly LigneHote[], f: Filtre, injoignable: (cle: string) => boolean): LigneHote[] {
  return lignes.filter((l) =>
    dansDossier(l.dossier, f.dossier)
    && (f.genre !== "ssh" || l.proto === "SSH")
    && (f.genre !== "bureaux" || l.proto !== "SSH")
    && (f.genre !== "recents" || l.vu !== null)
    && (f.genre !== "injoignables" || injoignable(l.cle))
    && correspond(l, f.texte));
}

/** Ce que vaut une ligne pour le texte cherché, du meilleur au moins bon : le nom
 *  écrit en entier, l'adresse écrite en entier (avec ou sans utilisateur et
 *  port), un nom qui commence ainsi, puis le reste. */
export function rang(l: LigneHote, texte: string): number {
  const mots = motsDe(texte);
  if (mots.length === 0) return 3;
  mots.push(plat(texte.trim())); // un nom de bureau peut porter des espaces
  const nom = plat(l.nom);
  if (mots.includes(nom)) return 0;
  const sansUtilisateur = l.adresse.replace(/^.*@/, "");
  const adresses = [l.adresse, sansUtilisateur, adresseSaisie(sansUtilisateur)?.addr ?? sansUtilisateur];
  if (adresses.some((a) => mots.includes(plat(a)))) return 1;
  return mots.some((m) => nom.startsWith(m)) ? 2 : 3;
}

/** La ligne qu'Entrée ouvrira : la meilleure pour ce texte, la plus haute à égalité. */
export function meilleure(lignes: readonly LigneHote[], texte: string): LigneHote | undefined {
  const rangs = lignes.map((l) => rang(l, texte));
  return lignes[rangs.indexOf(Math.min(...rangs))];
}

/** Trié par dernier usage, le tableau met d'abord ce qui répond le mieux au
 *  `texte` cherché ; une autre colonne, choisie exprès, garde son ordre. */
export function trier(lignes: readonly LigneHote[], tri: Tri, texte = ""): LigneHote[] {
  // `numeric` : web-2 avant web-10.
  const ordre = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
  const sens = tri.croissant ? 1 : -1;
  const parNom = (a: LigneHote, b: LigneHote) => ordre.compare(a.nom, b.nom) || ordre.compare(a.cle, b.cle);
  const rangs = new Map(lignes.map((l) => [l, rang(l, texte)]));
  return [...lignes].sort((a, b) => {
    if (tri.colonne === "vu") {
      const ecart = rangs.get(a)! - rangs.get(b)!;
      if (ecart !== 0) return ecart;
      // Jamais ouvert : en fin de liste dans les deux sens.
      if (a.vu === null || b.vu === null) return a.vu === b.vu ? parNom(a, b) : a.vu === null ? 1 : -1;
      return (a.vu - b.vu) * sens || parNom(a, b);
    }
    return ordre.compare(a[tri.colonne], b[tri.colonne]) * sens || parNom(a, b);
  });
}

/** Le nom coupé autour du premier mot cherché qui s'y trouve, pour le marquer. */
export function decouper(nom: string, texte: string): [string, string, string] {
  // Lettre à lettre : `normalize` peut changer la longueur du texte entier.
  const lettres = [...nom];
  const plates = lettres.map((c) => plat(c));
  for (const mot of motsDe(texte)) {
    for (let i = 0; i < lettres.length; i++) {
      let j = i;
      let vu = "";
      while (j < lettres.length && vu.length < mot.length) vu += plates[j++];
      if (vu === mot) return [lettres.slice(0, i).join(""), lettres.slice(i, j).join(""), lettres.slice(j).join("")];
    }
  }
  return [nom, "", ""];
}

/** `ada@10.0.0.5:2222`, `srv.example.org`, `[2001:db8::1]:22` : une adresse à
 *  joindre directement, ou `null` si le texte n'y ressemble pas. */
export function adresseSaisie(texte: string): { user: string; addr: string; port: number | null } | null {
  const m = /^(?:([^\s@]+)@)?(?:\[([0-9a-f:.]+)\]|([a-z0-9_](?:[a-z0-9._-]*[a-z0-9_])?))(?::(\d{1,5}))?$/i.exec(texte.trim());
  if (!m) return null;
  const port = m[4] === undefined ? null : Number(m[4]);
  if (port !== null && (port < 1 || port > 65535)) return null;
  return { user: m[1] ?? "", addr: m[2] ?? m[3], port };
}
