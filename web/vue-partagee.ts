// Vue partagée : deux onglets côte à côte dans la zone centrale, un par volet.
//
// La zone centrale (`#terminal`) tient tous les conteneurs de session, un seul
// affiché à la fois. En vue partagée, deux volets la coupent en deux et
// reçoivent chacun le conteneur d'un onglet ; les autres restent cachés à la
// racine. L'onglet actif (`state.active`) est celui des deux qui a le clavier :
// cliquer un onglet qui n'est dans aucun volet le met à la place de l'actif,
// fermer l'un des deux met fin au partage. Donner le focus à un volet (clic,
// Tab) le rend actif : le clavier et les actions qui lisent `state.active`
// (menu, collage, Ctrl+W, barre de sécurité, presse-papiers d'un bureau) visent
// toujours la même session. Rien ici ne connaît le protocole :
// un terminal SSH et un bureau RDP se partagent l'écran de la même façon.

import { $, state } from "./etat";
import { marquerVisibilite, rdpSessions } from "./rdp";
import { montrerAccueil } from "./calque";
import { focusTab, orderedTabs } from "./raccourcis";
import { setTitlebar } from "./titre";
import { estWindows } from "./vnc-clavier";

export type Onglet = { kind: "ssh" | "rdp"; id: number };

let volets: { gauche: Onglet; droit: Onglet } | null = null;

const meme = (a: Onglet | null | undefined, b: Onglet | null | undefined): boolean =>
  !!a && !!b && a.kind === b.kind && a.id === b.id;

export function vuePartagee(): boolean {
  return volets !== null;
}

/** L'onglet actif, sous la forme que la vue manipule. */
function actif(): Onglet | null {
  if (state.active === null) return null;
  return rdpSessions.has(state.active) ? { kind: "rdp", id: state.active } : { kind: "ssh", id: state.active };
}

/** Les onglets affichés : les deux volets, ou le seul actif. */
function ongletsAffiches(): Onglet[] {
  if (volets) return [volets.gauche, volets.droit];
  const a = actif();
  return a ? [a] : [];
}

export function estAffiche(o: Onglet): boolean {
  return ongletsAffiches().some((x) => meme(x, o));
}

/** L'onglet auquel vont des fichiers déposés en `position` : l'actif, ou en vue
 *  partagée celui du volet sous le pointeur. `null` quand la position ne désigne
 *  aucun volet : mieux vaut ne rien envoyer qu'envoyer à la mauvaise machine.
 *
 *  Tauri dit `position` en pixels physiques, mais relaie telles quelles les
 *  coordonnées de wry : physiques sous Windows seulement (`ScreenToClient`),
 *  déjà celles de la page sous GTK et macOS. */
export function ongletDuDepot(position: { x: number; y: number } | undefined): Onglet | null {
  if (!volets) return actif();
  if (!position) return null;
  const echelle = estWindows() ? window.devicePixelRatio || 1 : 1;
  const [x, y] = [position.x / echelle, position.y / echelle];
  const sous = (el: Element | null): boolean => {
    const r = el?.getBoundingClientRect();
    return !!r && x >= r.left && x < r.right && y >= r.top && y < r.bottom;
  };
  for (const nom of ["gauche", "droit"] as const) {
    if (sous(document.querySelector(`#terminal > .volet.${nom}`))) return volets[nom];
  }
  // Le panneau SFTP, à côté des volets, montre les fichiers de la session active.
  return sous(document.querySelector("#sftp-panel.open")) ? actif() : null;
}

function conteneur(o: Onglet): HTMLElement | null {
  if (o.kind === "ssh") return (state.sessions.get(o.id)?.term.element?.parentElement as HTMLElement | null) ?? null;
  return (rdpSessions.get(o.id)?.canvas.parentElement as HTMLElement | null) ?? null;
}

/** Partage l'écran : l'actif à gauche, `droit` à droite. Sans effet si `droit` est l'actif. */
function partager(droit: Onglet): void {
  const a = actif();
  if (!a || meme(a, droit)) return;
  volets = { gauche: a, droit };
  appliquerVue();
}

function fermerPartage(): void {
  if (!volets) return;
  volets = null;
  appliquerVue();
}

/** Ctrl+\ et la palette : partager avec l'onglet suivant, ou refermer. */
export function basculerPartage(): void {
  if (volets) {
    fermerPartage();
    return;
  }
  const tabs = orderedTabs();
  if (tabs.length < 2 || state.active === null) return;
  const i = tabs.findIndex((t) => t.id === state.active);
  partager(tabs[(Math.max(0, i) + 1) % tabs.length]);
}

/** Un onglet prend le focus : s'il n'est dans aucun volet, il remplace l'actif. */
export function surFocus(o: Onglet, precedent: Onglet | null): void {
  if (!volets || estAffiche(o)) return;
  if (meme(volets.gauche, precedent)) volets = { ...volets, gauche: o };
  else if (meme(volets.droit, precedent)) volets = { ...volets, droit: o };
  else volets = { ...volets, gauche: o };
}

/** Le volet `nom` reçoit le focus ou un appui : son onglet devient l'actif. */
function activerVolet(nom: "gauche" | "droit"): void {
  const o = volets?.[nom];
  if (!o || meme(o, actif())) return;
  focusTab(o);
}

/** Un onglet se ferme : s'il tenait un volet, le partage s'arrête. */
export function surFermeture(o: Onglet): void {
  if (volets && (meme(volets.gauche, o) || meme(volets.droit, o))) {
    volets = null;
    // Réappliquée ici : les appelants (`closeRdp`, `closeSession`) ne
    // rappellent `appliquerVue` que si l'onglet fermé était l'actif, et fermer
    // le volet INACTIF laisserait la vue coupée en deux. `surFermeture` précède
    // le `dispose()`/`remove()` du conteneur, que `appliquerVue` rapatrie à la
    // racine avant qu'il ne soit retiré.
    appliquerVue();
  }
}

/** Un bureau qui se reconnecte ferme son onglet pour en rouvrir un autre : son
 *  volet l'attend, l'autre onglet garde le sien. */
let place: { nom: "gauche" | "droit"; autre: Onglet } | null = null;

export function retenirVolet(o: Onglet): void {
  place = null;
  if (volets && meme(volets.gauche, o)) place = { nom: "gauche", autre: volets.droit };
  else if (volets && meme(volets.droit, o)) place = { nom: "droit", autre: volets.gauche };
}

export function oublierVolet(): void {
  place = null;
}

/** `o`, qui s'ouvre, prend la place retenue, si l'autre onglet est toujours là.
 *  À appeler avant de lui donner le focus, qui applique la vue. */
export function reprendreVolet(o: Onglet): void {
  const p = place;
  place = null;
  if (!p || volets || !orderedTabs().some((x) => meme(x, p.autre))) return;
  volets = p.nom === "gauche" ? { gauche: o, droit: p.autre } : { gauche: p.autre, droit: o };
}

/** Un conteneur ne doit vivre que dans un volet qui existe encore : tout
 *  revient à la racine avant de replacer. */
function ramenerALaRacine(zone: HTMLElement): void {
  for (const v of Array.from(zone.querySelectorAll<HTMLElement>(":scope > .volet"))) {
    while (v.firstChild) zone.appendChild(v.firstChild);
    v.remove();
  }
}

/**
 * Applique la vue au DOM : volets créés ou retirés, conteneurs déplacés, les
 * affichés montrés, les autres cachés, puis les terminaux réajustés et les
 * bureaux prévenus de leur visibilité (un bureau caché ne reçoit plus d'images).
 */
export function appliquerVue(): void {
  const zone = $("terminal");
  const affiches = ongletsAffiches();
  zone.classList.toggle("partage", volets !== null);
  if (volets) {
    // Les volets existants sont gardés s'ils tiennent déjà les bons
    // conteneurs : rendre un volet actif d'un clic ne déplace rien sous le
    // pointeur (un nœud déplacé perd son focus et le clic en cours).
    const garder = (["gauche", "droit"] as const).every((nom) => {
      const v = zone.querySelector<HTMLElement>(`:scope > .volet.${nom}`);
      const c = conteneur(volets![nom]);
      return !!v && !!c && v.childElementCount === 1 && v.firstElementChild === c;
    });
    if (!garder) {
      ramenerALaRacine(zone);
      for (const [nom, o] of [["gauche", volets.gauche], ["droit", volets.droit]] as const) {
        const volet = document.createElement("div");
        volet.className = `volet ${nom}`;
        volet.dataset.volet = nom;
        const c = conteneur(o);
        if (c) volet.appendChild(c);
        // Le volet qui reçoit le focus ou un appui devient l'actif. `mousedown`
        // en capture passe avant le canevas d'un bureau et avant le menu du
        // clic droit, qui lisent l'actif.
        volet.addEventListener("focusin", () => activerVolet(nom));
        volet.addEventListener("mousedown", () => activerVolet(nom), true);
        zone.appendChild(volet);
      }
    }
    const a = actif();
    for (const v of Array.from(zone.querySelectorAll<HTMLElement>(":scope > .volet"))) {
      const nom = v.dataset.volet as "gauche" | "droit";
      v.classList.toggle("actif", meme(volets[nom], a));
    }
  } else {
    ramenerALaRacine(zone);
  }
  state.sessions.forEach((s, id) => {
    const visible = affiches.some((x) => x.kind === "ssh" && x.id === id);
    const c = s.term.element?.parentElement as HTMLElement | undefined;
    if (c) c.style.display = visible ? "block" : "none";
  });
  for (const [id, r] of rdpSessions) {
    const visible = affiches.some((x) => x.kind === "rdp" && x.id === id);
    (r.canvas.parentElement as HTMLElement).style.display = visible ? "flex" : "none";
    marquerVisibilite(r, visible);
    if (visible) r.syncSize?.();
  }
  if (affiches.length > 0) montrerAccueil(false);
  // Tout changement d'onglet (`focusSession`, `focusRdp`, partage) passe par
  // ici sans être une transition d'état : le titre se repeint donc ici.
  setTitlebar();
  suivreTaille(zone);
  requestAnimationFrame(ajusterTerminaux);
}

/** Ajuste chaque terminal affiché à la place qu'il a, l'autre volet compris. */
export function ajusterTerminaux(): void {
  for (const o of ongletsAffiches()) if (o.kind === "ssh") state.sessions.get(o.id)?.fit.fit();
}

/** Tout ce qui prend ou rend de la place sans redimensionner la fenêtre (panneau
 *  des fichiers, colonne repliée, barre de sécurité dépliée) passe par la taille
 *  de la zone. Une seule fois, quand elle se pose : pendant une animation, chaque
 *  image remettrait en page tout l'historique et le dirait au serveur. */
let observateur: ResizeObserver | null = null;
function suivreTaille(zone: HTMLElement): void {
  if (observateur || typeof ResizeObserver === "undefined") return;
  let pose = 0;
  observateur = new ResizeObserver(() => {
    window.clearTimeout(pose);
    pose = window.setTimeout(ajusterTerminaux, 50);
  });
  observateur.observe(zone);
}
