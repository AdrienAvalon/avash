// L'écran des hôtes : un tableau qui se cherche, se filtre et se trie, tenu
// pour des centaines d'hôtes. Il remplace l'accueil dès qu'un hôte existe, et
// revient par la ligne « Tous » quand des sessions sont ouvertes.

import { $, type RdpHostT, state } from "./etat";
import { calqueOuvert, montrerAccueil } from "./calque";
import { ilYA, type Host } from "./filters";
import { langue, pluriel, t, tTexte } from "./i18n";
import { ic } from "./icons";
import { TRI_INITIAL, adresseSaisie, decouper, filtrer, lignesHotes, meilleure, trier, type Colonne, type Genre, type LigneHote, type Tri } from "./table-hotes";
import { choisis, cibles, cliquer, toutChoisir, viderSelection } from "./selection";
import { teinteDossier } from "./teinte-dossier";
import { majTouches } from "./touches";
import { usages } from "./usages";
import { gardable, garderVue, rendreVues, vueDe, type Vue } from "./vues";

/** Ce que l'écran demande au reste de l'interface. */
type Gestes = {
  ouvrir: (cle: string) => void;
  modifier: (cle: string) => void;
  supprimer: (cle: string) => void;
  deplacer: (cle: string) => void;
  dossier: () => void;
  /** `origine` : la ligne, quand le menu s'ouvre au clavier. */
  menu: (cle: string, e: MouseEvent, origine?: HTMLElement) => void;
  selection: () => void;
  joindre: (cible: { user: string; addr: string; port: number | null }) => void;
  nouveau: (dossier: string) => void;
  verifier: () => void;
};
let gestes: Gestes | null = null;

const filtre = { texte: "", dossier: "", genre: "tous" as Genre };
let tri: Tri = TRI_INITIAL;
const COLONNES: Colonne[] = ["nom", "adresse", "dossier", "proto", "vu"];

const champ = () => $("hotes-q") as HTMLInputElement;
const corps = () => $("hotes-corps");
const rangees = () => [...corps().querySelectorAll<HTMLElement>("tr[data-cle]")];
const ordre = () => rangees().map((r) => r.dataset.cle ?? "");
const injoignable = (cle: string) => state.sante.get(cle)?.etat === "injoignable";

const cellule = (texte: string, classe = ""): HTMLElement => {
  const td = document.createElement("td");
  td.setAttribute("role", "gridcell");
  td.className = classe;
  td.textContent = texte;
  if (texte) td.title = texte;
  return td;
};

/** La case et les trois points s'offrent à la souris ; le clavier a Espace et
 *  Maj+F10, et `aria-selected` dit le choix : ils se taisent donc ailleurs. */
function signe(classe: string, texte: string): HTMLElement {
  const s = document.createElement("span");
  s.className = classe;
  s.textContent = texte;
  s.setAttribute("aria-hidden", "true");
  return s;
}

/** Le dossier et la couleur de sa racine ; le chemin entier en infobulle. */
function celluleDossier(dossier: string): HTMLElement {
  const td = cellule("");
  if (!dossier) return td;
  td.title = dossier;
  const marque = document.createElement("span");
  marque.className = `marque ${teinteDossier(dossier)}`;
  marque.setAttribute("aria-hidden", "true");
  td.append(marque, dossier.split("/").pop() ?? dossier);
  return td;
}

function etatDe(cle: string): string {
  const s = state.sante.get(cle);
  if (!s) return "";
  return s.etat === "joignable" ? `${s.latence_ms} ms` : t(s.etat === "inconnu" ? "hotes-etat-inconnu" : "hotes-etat-injoignable");
}

function rangee(l: LigneHote, maintenant: number): HTMLElement {
  const tr = document.createElement("tr");
  tr.dataset.cle = l.cle;
  tr.tabIndex = -1;
  tr.draggable = true;
  tr.setAttribute("aria-selected", String(choisis.has(l.cle)));
  const nom = document.createElement("th");
  nom.scope = "row";
  nom.setAttribute("role", "rowheader");
  nom.title = [l.nom, l.rebond && tTexte("hote-passe-par", { rebond: l.rebond }), l.etiquettes.join(", ")].filter(Boolean).join(" · ");
  const [avant, trouve, apres] = decouper(l.nom, filtre.texte);
  nom.append(avant);
  if (trouve) {
    const marque = document.createElement("mark");
    marque.textContent = trouve;
    nom.append(marque, apres);
  }
  const choix = cellule("", "col-choix");
  choix.append(signe("case", ""));
  const plus = cellule("", "col-menu");
  plus.append(signe("plus", "···"));
  tr.append(
    choix,
    nom,
    cellule(l.adresse, "attenue"),
    celluleDossier(l.dossier),
    cellule(l.proto, "attenue"),
    cellule(l.vu === null ? "" : maintenant - l.vu < 60_000 ? t("hotes-instant") : ilYA(maintenant - l.vu, langue()), "attenue"),
    cellule(etatDe(l.cle), injoignable(l.cle) ? "etat injoignable" : "etat"),
    plus,
  );
  return tr;
}

/** Ce que montrait le dernier rendu : tant que ça ne change pas, la vue ne bouge
 *  pas sous les yeux (sonde, suppression). */
let montre = "";

/** Redessine le tableau : liste, filtre, tri, langue ou santé ont changé.
 *  `dossier` le restreint à un dossier. */
export function rendreEcranHotes(dossier?: string): void {
  if (dossier !== undefined) {
    quitterVue();
    filtre.dossier = dossier;
  }
  const toutes = lignesHotes(state.hosts, state.rdpHosts, usages);
  $("terminal-empty").classList.toggle("avec-hotes", toutes.length > 0);
  majTouches();
  // Une vue dont le dossier a disparu reste vide : l'élargir à tous les hôtes
  // la ferait mentir.
  if (filtre.dossier && !vueDe(filtre) && !toutes.some((l) => l.dossier === filtre.dossier || l.dossier.startsWith(`${filtre.dossier}/`))) filtre.dossier = "";
  const lignes = trier(filtrer(toutes, filtre, injoignable), tri, filtre.texte);
  const ligneVisee = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("#hotes-corps tr[data-cle]");
  const rang = ligneVisee ? rangees().indexOf(ligneVisee) : -1;
  const maintenant = Date.now();
  const demande = JSON.stringify([filtre, tri]);
  const memeVue = demande === montre;
  montre = demande;
  // Relevé avant de vider le tableau, qui ramène le défilement à zéro.
  const defile = $("hotes-defile");
  const defilement = memeVue ? defile.scrollTop : 0;
  corps().replaceChildren(...lignes.map((l) => rangee(l, maintenant)));
  const vue = vueDe(filtre);
  $("hotes-titre").textContent = vue?.nom ?? (filtre.dossier || t("hotes-tous"));
  rendreVues((v) => filtrer(toutes, v, injoignable).length, vue);
  marquerDossier();
  $("hotes-hors-dossier").hidden = filtre.dossier === "" && !vue;
  $("hotes-garder").hidden = !gardable(filtre);
  $("hotes-compte").textContent = tTexte(pluriel(lignes.length) ? "hotes-compte-pluriel" : "hotes-compte", { n: lignes.length });
  for (const c of COLONNES) {
    const th = $(`hotes-th-${c}`);
    th.setAttribute("aria-sort", c !== tri.colonne ? "none" : tri.croissant ? "ascending" : "descending");
  }
  for (const b of document.querySelectorAll<HTMLElement>("#hotes-genres [data-genre]")) {
    b.setAttribute("aria-pressed", String(b.dataset.genre === filtre.genre));
  }
  $("hotes-table").hidden = lignes.length === 0;
  rendreVide(lignes.length === 0);
  const nouvelles = rangees();
  const parCle = (cle?: string) => nouvelles.find((r) => r.dataset.cle === cle);
  const retrouvee = parCle(courante);
  // La ligne au clavier a disparu (supprimée) : sa voisine prend la suite.
  const visee = retrouvee ?? (ligneVisee ? nouvelles[Math.min(rang, nouvelles.length - 1)] : undefined);
  arret(visee ?? (filtre.texte.trim() ? parCle(meilleure(lignes, filtre.texte)?.cle) : undefined));
  defile.scrollTop = defilement;
  if (ligneVisee) visee?.focus({ preventScroll: memeVue });
  else if (!memeVue) montrerMarquee(defile);
  direMarquee();
}

/** La ligne marquée : celle que Tab atteint, que les touches de la recherche et la
 *  barre du bas visent. */
const marquee = () => rangees().find((r) => r.tabIndex === 0);

/** Amène la ligne marquée dans la partie visible du tableau, sans toucher au
 *  défilement de ce qui l'entoure. */
function montrerMarquee(defile: HTMLElement): void {
  const sous = (marquee()?.getBoundingClientRect().bottom ?? 0) - defile.getBoundingClientRect().bottom;
  if (sous > 0) defile.scrollTop += sous;
}

/** Dit au lecteur d'écran ce qu'Entrée ouvrira depuis la recherche. */
function direMarquee(): void {
  const nom = filtre.texte.trim() && !corps().contains(document.activeElement) ? marquee()?.querySelector("th")?.textContent : null;
  const texte = nom ? tTexte("hotes-entree-ouvre", { nom }) : "";
  if ($("hotes-marquee").textContent !== texte) $("hotes-marquee").textContent = texte;
}

/** La ligne de la colonne de gauche que montre le tableau. */
export function marquerDossier(): void {
  const parVue = vueDe(filtre) !== undefined;
  $("hotes-btn").setAttribute("aria-current", String(!parVue && filtre.dossier === ""));
  for (const r of document.querySelectorAll<HTMLElement>("#host-list .folder-row")) {
    r.setAttribute("aria-current", String(!parVue && r.dataset.cle === `dossier:${filtre.dossier}`));
  }
}

/** Rien ne correspond : une adresse se joint directement, le reste se dit. */
function rendreVide(vide: boolean): void {
  $("hotes-vide").hidden = !vide;
  if (!vide) return;
  const cible = adresseSaisie(filtre.texte);
  $("hotes-vide-texte").textContent = filtre.texte.trim()
    ? tTexte("hotes-aucun-correspond", { critere: filtre.texte.trim() })
    : t("hotes-aucun-ici");
  $("hotes-joindre").hidden = cible === null;
  if (cible) $("hotes-joindre").textContent = tTexte("hotes-joindre", { adresse: filtre.texte.trim() });
}

/** La dernière ligne visée, au clic ou au clavier : elle le reste quand un tri
 *  ou un filtre redessine le tableau. */
let courante: string | undefined;

/** Un seul arrêt de tabulation pour tout le tableau. */
function arret(visee?: HTMLElement): void {
  const toutes = rangees();
  const cible = visee ?? toutes[0];
  if (visee) courante = visee.dataset.cle;
  for (const r of toutes) {
    r.tabIndex = r === cible ? 0 : -1;
    if (r === cible) r.setAttribute("aria-current", "true");
    else r.removeAttribute("aria-current");
  }
}

/** Un dossier renommé ou déplacé reste celui que montre le tableau. */
export function deplacerFiltre(de: string, vers: string): void {
  if (filtre.dossier === de || filtre.dossier.startsWith(`${de}/`)) filtre.dossier = vers + filtre.dossier.slice(de.length);
}

function chercher(texte: string): void {
  // Une autre recherche vise sa meilleure ligne, pas celle d'avant.
  if (texte !== filtre.texte) courante = undefined;
  filtre.texte = texte;
  rendreEcranHotes();
}

/** En sortant d'une vue, ses critères s'en vont avec elle ; une recherche
 *  tapée à la main, elle, suit d'un dossier à l'autre. */
function quitterVue(): void {
  if (!vueDe(filtre)) return;
  filtre.texte = "";
  filtre.genre = "tous";
  champ().value = "";
}

export function montrerVue(v: Vue): void {
  filtre.texte = v.texte;
  filtre.dossier = v.dossier;
  filtre.genre = v.genre;
  champ().value = v.texte;
  montrerHotes();
}

/** Montre l'écran par-dessus les sessions ; un onglet cliqué le referme. */
function montrerHotes(): void {
  montrerAccueil(true);
  rendreEcranHotes();
  champ().focus();
}

function toucheRangee(e: KeyboardEvent, r: HTMLElement): void {
  const cle = r.dataset.cle ?? "";
  const toutes = rangees();
  const i = toutes.indexOf(r);
  const page = Math.max(1, Math.floor($("hotes-defile").clientHeight / Math.max(1, r.offsetHeight)) - 1);
  const pas: Record<string, number> = {
    ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: toutes.length - 1, PageDown: i + page, PageUp: i - page,
  };
  if (e.key in pas) {
    e.preventDefault();
    if (e.key === "ArrowUp" && i === 0) {
      champ().focus();
      return;
    }
    const vise = toutes[Math.max(0, Math.min(pas[e.key], toutes.length - 1))];
    if (e.shiftKey) {
      choisis.add(cle);
      choisis.add(vise.dataset.cle ?? cle);
      gestes?.selection();
    }
    vise.focus();
    return;
  }
  // Déplacer et supprimer portent sur la sélection s'il y en a une, au clavier
  // comme par la barre du bas ; `cibles` la rend entière depuis un des siens.
  const visee = choisis.size > 0 ? [...choisis][0] : cle;
  const actions: Record<string, () => void> = {
    Enter: () => gestes?.ouvrir(cle),
    " ": () => {
      cliquer(cle, { ctrlKey: true, metaKey: false, shiftKey: false }, []);
      gestes?.selection();
    },
    F2: () => gestes?.modifier(cle),
    Delete: () => gestes?.supprimer(visee),
    F5: () => gestes?.verifier(),
    F6: () => gestes?.deplacer(visee),
    F7: () => gestes?.dossier(),
    F8: () => gestes?.supprimer(visee),
    "/": () => champ().focus(),
    Escape: () => {
      viderSelection();
      gestes?.selection();
    },
  };
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
    e.preventDefault();
    toutChoisir(ordre());
    gestes?.selection();
  } else if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
    e.preventDefault();
    const b = r.getBoundingClientRect();
    gestes?.menu(cle, { clientX: b.left + 24, clientY: b.bottom - 4 } as MouseEvent, r);
  } else if (e.key in actions && !e.ctrlKey && !e.altKey && !e.metaKey) {
    e.preventDefault();
    actions[e.key]();
  }
}

/** Applique la frappe encore en attente : une touche agit sur ce qu'on vient
 *  d'écrire, pas sur le résultat d'avant. */
function rattraper(): void {
  if (champ().value !== filtre.texte) chercher(champ().value);
}

/** Une touche de la barre du bas vaut la même touche sur la ligne courante, celle
 *  que Tab atteindrait. */
export function agirSurCourante(touche: string): void {
  if (touche === "F5") gestes?.verifier();
  else if (touche === "F7") gestes?.dossier();
  else {
    marquee()?.dispatchEvent(new KeyboardEvent("keydown", { key: touche, bubbles: true, cancelable: true }));
  }
}

export function brancherEcranHotes(g: Gestes): void {
  gestes = g;
  $("hotes-btn").insertAdjacentHTML("afterbegin", ic("monitor"));
  let attente = 0;
  champ().addEventListener("input", () => {
    window.clearTimeout(attente);
    attente = window.setTimeout(rattraper, 40);
  });
  champ().addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      rattraper();
      (marquee() ?? rangees()[0])?.focus();
    } else if (e.key === "Escape" && champ().value) {
      e.stopPropagation();
      champ().value = "";
      chercher("");
    } else if (/^F[25678]$/.test(e.key)) {
      e.preventDefault();
      rattraper();
      agirSurCourante(e.key);
    } else if (e.key === "Enter") {
      rattraper();
      const visee = marquee()?.dataset.cle;
      const cible = adresseSaisie(champ().value);
      if (visee !== undefined && champ().value.trim()) {
        // La recherche a servi : au retour, le tableau est entier.
        champ().value = "";
        chercher("");
        g.ouvrir(visee);
      } else if (cible) g.joindre(cible);
    }
  });
  champ().addEventListener("focus", direMarquee);
  $("hotes-joindre").addEventListener("click", () => {
    const cible = adresseSaisie(filtre.texte);
    if (cible) g.joindre(cible);
  });
  $("hotes-hors-dossier").addEventListener("click", () => rendreEcranHotes(""));
  $("hotes-garder").addEventListener("click", () => {
    // Ce qui est écrit, pas la recherche d'avant la dernière frappe.
    window.clearTimeout(attente);
    chercher(champ().value);
    void garderVue({ ...filtre });
  });
  $("hotes-nouveau").addEventListener("click", () => g.nouveau(filtre.dossier));
  $("hotes-verifier").addEventListener("click", () => g.verifier());
  $("hotes-btn").addEventListener("click", () => {
    quitterVue();
    filtre.dossier = "";
    montrerHotes();
  });
  $("hotes-genres").addEventListener("click", (e) => {
    const genre = (e.target as HTMLElement).closest<HTMLElement>("[data-genre]")?.dataset.genre as Genre | undefined;
    if (!genre) return;
    filtre.genre = filtre.genre === genre ? "tous" : genre;
    rendreEcranHotes();
  });
  for (const c of COLONNES) {
    $(`hotes-th-${c}`).querySelector("button")!.addEventListener("click", () => {
      // « Utilisé » s'ouvre sur le plus récent, les autres de A à Z.
      tri = { colonne: c, croissant: tri.colonne === c ? !tri.croissant : c !== "vu" };
      rendreEcranHotes();
    });
  }
  const table = corps();
  const visee = (e: Event) => (e.target as HTMLElement).closest<HTMLElement>("tr[data-cle]");
  table.addEventListener("click", (e) => {
    const r = visee(e);
    if (!r) return;
    const cle = r.dataset.cle ?? "";
    if ((e.target as HTMLElement).closest(".plus")) {
      // Le même clic, remonté à la fenêtre, refermerait le menu qu'il ouvre.
      e.stopPropagation();
      g.menu(cle, e);
      return;
    }
    // La cellule entière vaut la case : on ne vise pas quinze pixels.
    const parCase = (e.target as HTMLElement).closest(".col-choix") !== null && !e.shiftKey;
    cliquer(cle, parCase ? { ctrlKey: true, metaKey: false, shiftKey: false } : e, ordre());
    g.selection();
    r.focus();
  });
  table.addEventListener("dblclick", (e) => {
    const cle = visee(e)?.dataset.cle;
    if (cle && !(e.target as HTMLElement).closest(".col-choix, .plus")) g.ouvrir(cle);
  });
  table.addEventListener("contextmenu", (e) => {
    const cle = visee(e)?.dataset.cle;
    if (!cle) return;
    e.preventDefault();
    g.menu(cle, e);
  });
  table.addEventListener("focusin", (e) => arret(visee(e) ?? undefined));
  table.addEventListener("keydown", (e) => {
    const r = visee(e);
    // Sous une boîte, le clavier est à elle.
    if (r && !calqueOuvert()) toucheRangee(e, r);
  });
  table.addEventListener("dragstart", (e) => {
    const cle = visee(e)?.dataset.cle;
    if (!cle || !e.dataTransfer) return;
    e.dataTransfer.setData("text/avash-host", JSON.stringify(cibles(cle)));
    e.dataTransfer.effectAllowed = "move";
  });
}

/** L'hôte ou le bureau d'une clé de ligne. */
export function trouver(cle: string): { ssh: Host } | { bureau: RdpHostT } | null {
  const id = cle.slice(4);
  if (cle.startsWith("rdp:")) {
    const bureau = state.rdpHosts.find((h) => h.id === id);
    return bureau ? { bureau } : null;
  }
  const ssh = state.hosts.find((h) => h.alias === id);
  return ssh ? { ssh } : null;
}
