// Les vues gardées : une recherche du tableau des hôtes qu'on retrouve d'un
// clic dans la colonne de gauche. Une vue retient des critères, jamais une
// liste d'hôtes : elle reste juste quand les hôtes changent.

import { $ } from "./etat";
import { askText } from "./dialogues";
import { t, tTexte } from "./i18n";
import { closeAllContextMenus, ouvrirMenuAuClavier, placerMenu } from "./menu-hote";
import { notify, notifyErreur } from "./notifications";
import type { Filtre, Genre } from "./table-hotes";

export type Vue = Filtre & { nom: string };

const CLE = "avash.vues";
const GENRES: readonly Genre[] = ["tous", "recents", "ssh", "bureaux", "injoignables"];
const LIBELLES: Record<Genre, () => string> = {
  tous: () => "",
  recents: () => t("hotes-recents"),
  ssh: () => "SSH",
  bureaux: () => t("hotes-bureaux"),
  injoignables: () => t("hotes-injoignables"),
};

let vues: Vue[] = lire();

function lire(): Vue[] {
  try {
    const lu: unknown = JSON.parse(localStorage.getItem(CLE) ?? "[]");
    return Array.isArray(lu) ? lu.flatMap(valider) : [];
  } catch {
    return []; // absent ou illisible : aucune vue
  }
}

/** Une entrée abîmée disparaît seule, sans emporter les autres. */
function valider(lu: unknown): Vue[] {
  if (typeof lu !== "object" || lu === null) return [];
  const { nom, texte, dossier, genre } = lu as Record<string, unknown>;
  if (typeof nom !== "string" || !nom.trim() || typeof texte !== "string" || typeof dossier !== "string") return [];
  return GENRES.includes(genre as Genre) ? [{ nom, texte, dossier, genre: genre as Genre }] : [];
}

function garder(): void {
  try {
    localStorage.setItem(CLE, JSON.stringify(vues));
  } catch { /* stockage indisponible : les vues vivent le temps de la session */ }
}

const pareil = (a: string, b: string): boolean => a.trim().toLowerCase() === b.trim().toLowerCase();

export const listeVues = (): readonly Vue[] => vues;

/** La vue que montre ce filtre, s'il y en a une. */
export const vueDe = (f: Filtre): Vue | undefined =>
  vues.find((v) => pareil(v.texte, f.texte) && v.dossier === f.dossier && v.genre === f.genre);

/** Un dossier seul a déjà sa ligne à gauche : il ne se garde pas. */
export const gardable = (f: Filtre): boolean => (f.texte.trim() !== "" || f.genre !== "tous") && vueDe(f) === undefined;

export const criteres = (f: Filtre): string =>
  [f.texte.trim(), LIBELLES[f.genre](), f.dossier].filter(Boolean).join(" · ");

/** Un dossier renommé ou déplacé emmène les vues qui le citent. */
export function deplacerVues(de: string, vers: string): void {
  vues = vues.map((v) => v.dossier === de || v.dossier.startsWith(`${de}/`)
    ? { ...v, dossier: vers + v.dossier.slice(de.length) }
    : v);
  garder();
}

type Gestes = { ouvrir: (v: Vue) => void; change: () => void };
let gestes: Gestes | null = null;

function changer(suivantes: Vue[]): void {
  vues = suivantes;
  garder();
  gestes?.change();
}

/** Garde ce filtre sous un nom ; une vue du même nom prend ces critères. */
export async function garderVue(f: Filtre): Promise<void> {
  const nom = (await askText(t("vue-garder-titre"), t("vue-nom"), criteres(f), t("vue-garder-ok")))?.trim();
  if (!nom) return;
  const vue: Vue = { nom, texte: f.texte.trim(), dossier: f.dossier, genre: f.genre };
  const avant = vues;
  const i = vues.findIndex((v) => pareil(v.nom, nom));
  changer(i < 0 ? [...vues, vue] : vues.map((v, j) => (j === i ? vue : v)));
  if (i >= 0) annulable(tTexte("vue-remplacee", { nom }), avant);
}

async function renommer(v: Vue): Promise<void> {
  const nom = (await askText(t("vue-renommer"), t("vue-nom"), v.nom, t("renommer-action")))?.trim();
  if (!nom || nom === v.nom) return;
  if (vues.some((x) => x !== v && pareil(x.nom, nom))) {
    notifyErreur(tTexte("vue-existe-deja", { nom }));
    return;
  }
  changer(vues.map((x) => (x === v ? { ...v, nom } : x)));
}

function supprimer(v: Vue): void {
  const avant = vues;
  changer(vues.filter((x) => x !== v));
  annulable(tTexte("avis-supprime", { quoi: v.nom }), avant);
}

/** `avant` revient tel quel, sauf si autre chose a changé les vues depuis. */
function annulable(message: string, avant: Vue[]): void {
  const apres = vues;
  notify(message, "succes", {
    duree: 15000,
    action: {
      libelle: t("annuler"),
      agir: () => {
        if (vues === apres) changer(avant);
        else notifyErreur(t("vue-annuler-trop-tard"));
      },
    },
  });
}

const visee = (e: Event): Vue | undefined => {
  const i = (e.target as HTMLElement).closest<HTMLElement>("[data-vue]")?.dataset.vue;
  return i === undefined ? undefined : vues[Number(i)];
};

export function brancherVues(g: Gestes): void {
  gestes = g;
  const panneau = $("vues");
  const menu = $("vue-context");
  let choisie: Vue | undefined;
  const ouvrirMenu = (v: Vue, e: MouseEvent): void => {
    closeAllContextMenus();
    choisie = v;
    placerMenu(menu, e);
  };
  panneau.addEventListener("click", (e) => {
    const v = visee(e);
    if (v) g.ouvrir(v);
  });
  panneau.addEventListener("contextmenu", (e) => {
    const v = visee(e);
    if (!v) return;
    e.preventDefault();
    ouvrirMenu(v, e);
  });
  panneau.addEventListener("keydown", (e) => {
    const v = visee(e);
    if (!v) return;
    if (e.key === "F2") void renommer(v);
    else if (e.key === "Delete") supprimer(v);
    else if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      const ligne = e.target as HTMLElement;
      const b = ligne.getBoundingClientRect();
      ouvrirMenu(v, { clientX: b.left + 24, clientY: b.bottom - 4 } as MouseEvent);
      ouvrirMenuAuClavier(menu, ligne);
    } else return;
    e.preventDefault();
  });
  window.addEventListener("click", () => menu.classList.remove("open"));
  menu.addEventListener("click", (e) => {
    const act = (e.target as HTMLElement).closest<HTMLElement>("[data-act]")?.dataset.act;
    const v = choisie;
    if (!act || !v || !vues.includes(v)) return;
    if (act === "rename") void renommer(v);
    else supprimer(v);
  });
}

/** Redessine le panneau ; il ne se montre qu'avec une vue. */
export function rendreVues(compter: (v: Vue) => number, courante: Vue | undefined): void {
  const panneau = $("vues");
  const focalisee = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("#vues [data-vue]")?.dataset.vue;
  panneau.replaceChildren(...vues.map((v, i) => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "ligne-cote";
    b.dataset.vue = String(i);
    b.title = criteres(v);
    b.setAttribute("aria-current", String(v === courante));
    const nom = document.createElement("span");
    nom.className = "libelle";
    nom.textContent = v.nom;
    const n = compter(v);
    const compte = document.createElement("span");
    compte.className = v.genre === "injoignables" && n > 0 ? "compte alerte" : "compte";
    compte.textContent = String(n);
    b.append(nom, compte);
    return b;
  }));
  $("panneau-vues").hidden = vues.length === 0;
  if (focalisee !== undefined) {
    const lignes = panneau.querySelectorAll<HTMLElement>("[data-vue]");
    lignes[Math.min(Number(focalisee), lignes.length - 1)]?.focus();
  }
}
