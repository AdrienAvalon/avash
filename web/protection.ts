// Les dossiers protégés, ceux de la production : on y garde un cadre rouge sous
// les yeux, et une commande qui touche plusieurs serveurs s'y confirme. C'est
// un garde-fou contre la mauvaise fenêtre, pas un contrôle d'accès.

import { type Session, sansHoteDistant, state } from "./etat";

const CLE = "avash.protection";

/** Un dossier de production se reconnaît à son nom ; « produits » n'en est pas un. */
export const PRODUCTION = /^prod(uction)?s?(?!\p{L})/iu;

/** Les choix faits à la main, par chemin de dossier ; ils priment sur le nom. */
const choix = new Map<string, boolean>(lire());

function lire(): [string, boolean][] {
  try {
    const lu: unknown = JSON.parse(localStorage.getItem(CLE) ?? "[]");
    return Array.isArray(lu)
      ? lu.filter((p): p is [string, boolean] => Array.isArray(p) && typeof p[0] === "string" && typeof p[1] === "boolean")
      : [];
  } catch {
    return []; // absent ou illisible : seuls les noms décident
  }
}

function garder(): void {
  try {
    localStorage.setItem(CLE, JSON.stringify([...choix]));
  } catch { /* stockage indisponible : le choix vit le temps de la session */ }
}

const parent = (chemin: string): string => chemin.slice(0, Math.max(0, chemin.lastIndexOf("/")));

/** Du dossier vers la racine, le premier niveau qui se prononce l'emporte. */
export function dossierProtege(dossier: string): boolean {
  for (let d = dossier; d; d = parent(d)) {
    const voulu = choix.get(d);
    if (voulu !== undefined) return voulu;
    if (PRODUCTION.test(d.slice(d.lastIndexOf("/") + 1))) return true;
  }
  return false;
}

export function basculerProtection(dossier: string): void {
  const voulu = !dossierProtege(dossier);
  choix.delete(dossier);
  // Un choix qui redit ce que le nom ou le parent disent déjà ne se garde pas.
  if (dossierProtege(dossier) !== voulu) choix.set(dossier, voulu);
  garder();
}

/** Un dossier renommé ou déplacé garde sa protection, même quand il la tenait
 *  de son ancien nom ou de son ancien parent. `copier` la laisse aussi à l'ancien
 *  chemin, tant qu'on ne sait pas s'il y reste des hôtes. */
export function deplacerProtection(de: string, vers: string, copier = false): void {
  const avant = dossierProtege(de);
  for (const [chemin, voulu] of [...choix]) {
    if (chemin !== de && !chemin.startsWith(`${de}/`)) continue;
    if (!copier) choix.delete(chemin);
    choix.set(vers + chemin.slice(de.length), voulu);
  }
  if (avant && !dossierProtege(vers)) choix.set(vers, true);
  garder();
}

/** Les hôtes et bureaux rangés dans ce dossier ou plus bas. */
export const habitants = (dossier: string): string[] =>
  [...state.hosts.map((h) => [h.alias, h.folder]), ...state.rdpHosts.map((h) => [h.name, h.folder])]
    .filter(([, d]) => d === dossier || d?.startsWith(`${dossier}/`))
    .map(([nom]) => nom ?? "");

/** Un dossier supprimé pour de bon : recréé plus tard, il repart de son nom.
 *  `sauf` : le sous-dossier où il a été renommé, qui garde les siens. */
export function oublierProtection(dossier: string, sauf?: string): void {
  for (const chemin of [...choix.keys()]) {
    if (sauf !== undefined && (chemin === sauf || chemin.startsWith(`${sauf}/`))) continue;
    if (chemin === dossier || chemin.startsWith(`${dossier}/`)) choix.delete(chemin);
  }
  garder();
}

/** Le dossier d'une session : celui de son hôte aujourd'hui, sinon celui de
 *  l'ouverture (hôte renommé ou supprimé entre-temps). */
export const dossierSession = (s: Pick<Session, "alias" | "dossier">): string =>
  state.hosts.find((h) => h.alias === s.alias)?.folder ?? s.dossier ?? "";

/** Une console série ou un terminal local n'est la session d'aucun hôte,
 *  même sous un libellé qu'un hôte porterait : jamais protégée. */
export const sessionProtegee = (s: Pick<Session, "alias" | "dossier" | "serie" | "local">): boolean =>
  !sansHoteDistant(s) && dossierProtege(dossierSession(s));

/** Celui d'un bureau, de même. */
export const dossierBureau = (r: { hostId?: string; dossier?: string }): string =>
  state.rdpHosts.find((h) => h.id === r.hostId)?.folder ?? r.dossier ?? "";
