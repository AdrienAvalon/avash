// Quand chaque hôte a servi pour la dernière fois, pour les proposer en
// premier. Rien d'autre que la clé de la ligne et une date, dans le stockage
// de l'interface.

const CLE = "avash.usages";

export const usages = new Map<string, number>(lire());

function lire(): [string, number][] {
  try {
    const lu: unknown = JSON.parse(localStorage.getItem(CLE) ?? "[]");
    if (!Array.isArray(lu)) return [];
    return lu.filter((e): e is [string, number] =>
      Array.isArray(e) && e.length === 2 && typeof e[0] === "string" && Number.isFinite(e[1]));
  } catch {
    return []; // absent ou illisible : aucun hôte n'a encore servi
  }
}

function garder(): void {
  try {
    localStorage.setItem(CLE, JSON.stringify([...usages]));
  } catch { /* stockage indisponible : les dates vivent le temps de la session */ }
}

export function noterUsage(cle: string, quand = Date.now()): void {
  usages.set(cle, quand);
  garder();
}

/** Un hôte renommé garde sa date ; supprimé (`null`), il la perd. */
export function deplacerUsage(ancienne: string, nouvelle: string | null): void {
  const quand = usages.get(ancienne);
  if (quand === undefined || nouvelle === ancienne) return;
  usages.delete(ancienne);
  if (nouvelle !== null) usages.set(nouvelle, quand);
  garder();
}
