// Les hôtes épinglés dans la barre latérale : ceux qu'on ouvre sans chercher.

import { $, state } from "./etat";
import { t, tTexte } from "./i18n";
import { teinteDossier } from "./teinte-dossier";

const CLE = "avash.epingles";

const epingles: string[] = lire();

function lire(): string[] {
  try {
    const lu: unknown = JSON.parse(localStorage.getItem(CLE) ?? "[]");
    return Array.isArray(lu) ? [...new Set(lu.filter((c): c is string => typeof c === "string"))] : [];
  } catch {
    return []; // absent ou illisible : rien d'épinglé
  }
}

function garder(): void {
  try {
    localStorage.setItem(CLE, JSON.stringify(epingles));
  } catch { /* stockage indisponible : les épingles vivent le temps de la session */ }
}

export const estEpingle = (cle: string): boolean => epingles.includes(cle);

export function basculerEpingle(cle: string): void {
  const i = epingles.indexOf(cle);
  if (i < 0) epingles.push(cle);
  else epingles.splice(i, 1);
  garder();
  rendreEpingles();
}

/** Un hôte renommé garde son épingle ; supprimé (`null`), il la perd. */
export function deplacerEpingle(ancienne: string, nouvelle: string | null): void {
  const i = epingles.indexOf(ancienne);
  if (i < 0 || nouvelle === ancienne) return;
  if (nouvelle === null) epingles.splice(i, 1);
  else epingles[i] = nouvelle;
  garder();
}

type Gestes = { ouvrir: (cle: string) => void; menu: (cle: string, e: MouseEvent, origine?: HTMLElement) => void };
let gestes: Gestes | null = null;

export function brancherEpingles(g: Gestes): void {
  gestes = g;
  $("epingles").addEventListener("click", (e) => {
    // Le second clic d'un double-clic, le geste du tableau, rouvrirait l'hôte.
    if (e.detail > 1) return;
    const cle = (e.target as HTMLElement).closest<HTMLElement>("[data-epingle]")?.dataset.epingle;
    if (cle) gestes?.ouvrir(cle);
  });
  $("epingles").addEventListener("contextmenu", (e) => {
    const cle = (e.target as HTMLElement).closest<HTMLElement>("[data-epingle]")?.dataset.epingle;
    if (!cle) return;
    e.preventDefault();
    gestes?.menu(cle, e);
  });
  $("epingles").addEventListener("keydown", (e) => {
    if (e.key !== "ContextMenu" && !(e.key === "F10" && e.shiftKey)) return;
    const ligne = (e.target as HTMLElement).closest<HTMLElement>("[data-epingle]");
    if (!ligne) return;
    e.preventDefault();
    const b = ligne.getBoundingClientRect();
    gestes?.menu(ligne.dataset.epingle ?? "", { clientX: b.left + 16, clientY: b.bottom - 4 } as MouseEvent, ligne);
  });
}

/** Le panneau ne se montre qu'avec une épingle ; une clé sans hôte (supprimé à
 *  la main dans le fichier) se tait sans être oubliée : l'hôte peut revenir. */
export function rendreEpingles(): void {
  const lignes = epingles.flatMap((cle) => {
    const id = cle.slice(4);
    const ssh = cle.startsWith("ssh:") ? state.hosts.find((h) => h.alias === id) : undefined;
    const bureau = cle.startsWith("rdp:") ? state.rdpHosts.find((h) => h.id === id) : undefined;
    const nom = ssh?.alias ?? bureau?.name;
    if (nom === undefined) return [];
    const b = document.createElement("button");
    b.type = "button";
    b.className = "ligne-cote";
    b.dataset.epingle = cle;
    b.title = tTexte("epingle-ouvrir", { nom });
    const marque = document.createElement("span");
    marque.className = `marque ${teinteDossier(ssh?.folder ?? bureau?.folder ?? "")}`;
    marque.setAttribute("aria-hidden", "true");
    const libelle = document.createElement("span");
    libelle.className = "libelle";
    libelle.textContent = nom;
    b.append(marque, libelle);
    return [b];
  });
  $("epingles").replaceChildren(...lignes);
  $("panneau-epingles").hidden = lignes.length === 0;
}

/** Le libellé de l'entrée de menu pour cet hôte. */
export const libelleEpingle = (cle: string): string => t(estEpingle(cle) ? "epingle-retirer" : "epingle-poser");
