// Panneau SFTP : liste, transferts, menu contextuel, glisser-déposer.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { causeSftp, messageSftp } from "./erreurs-connexion";
import { ic, fileIconName } from "./icons";
import { humanSize, remoteJoin, parentDir, sortSftpEntries, shortDate, dateLs, droitsLs, tailleLs, commandeCd, libelleSur, validFileName, type SftpEntry } from "./filters";
import { $, type Session, state, ciblesDeCopie, osByHost, sansHoteDistant } from "./etat";
import { askConfirm, askText } from "./dialogues";
import { placerMenu, ouvrirMenuAuClavier } from "./menu-hote";
import { langue, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { accueilVisible, sessionCouverte } from "./calque";
import { notifyErreur } from "./notifications";
import { focusTab } from "./raccourcis";
import { offrirFichiers } from "./rdp";
import { ongletDuDepot, vuePartagee } from "./vue-partagee";
import {
  aLancer, appliquerProgression, boutonAnnulerVisible, cleElements, conclure, detailTransfert, effacableAuClic,
  messageCopie, messageTransfert, nomAffichable, nouveauTransfert, pourcentage, type CopieFaite, type Issue, type Progression,
  type SorteTransfert, type TransfertFait,
  type Transfert as TransfertDe,
} from "./sftp-transferts";

// ===== SFTP =====

export const sftp = {
  open: false,
  /** Entree visee par le menu contextuel. */
  ctx: null as { entry: SftpEntry | null; path: string; session: Session | null } | null,
};

// ===== File des transferts =====
//
// Plusieurs transferts à la fois (trois par session et six en tout, les
// autres attendent),
// chacun avec sa ligne : nom, progression, vitesse, bouton d'annulation.
// L'identifiant est choisi ici et suit le transfert jusque dans le cœur, qui
// le rappelle dans chaque événement de progression et le retrouve pour
// l'annuler.
// Les états et les décisions de la file vivent dans sftp-transferts.ts, testés
// sans DOM ; ici, le câblage (lancer, conclure, annuler) et le rendu.
type Transfert = TransfertDe<Session>;

const file: Transfert[] = [];
let prochainTransfert = 1;

// L'échec de l'écoute de la progression laisserait les lignes à « … » sans un
// mot : on retient le motif et on le dit au premier transfert, ou dès le refus
// si un transfert tourne déjà.
let ecouteIndisponible: string | null = null;
let ecouteSignalee = false;
function signalerEcouteIndisponible(): void {
  if (ecouteIndisponible === null || ecouteSignalee || file.length === 0) return;
  ecouteSignalee = true;
  sftpStatus(`⚠️ ${tTexte("sftp-progression-indisponible", { e: ecouteIndisponible })}`, "err");
}

/** Ajoute un transfert à la file et lance ce qui peut l'être. */
function ajouterTransfert(kind: SorteTransfert, nom: string, session: Session, lancer: (id: number) => Promise<Issue>, direct = false): void {
  file.push(nouveauTransfert(prochainTransfert++, kind, nom, session, lancer, direct));
  rendreTransferts();
  planifier();
  signalerEcouteIndisponible();
}

function planifier(): void {
  for (const x of aLancer(file)) {
    x.etat = "en-cours";
    x.dernierT = performance.now();
    void x.lancer().then(
      (fait) => { conclure(x, { ok: true, fait }); terminer(x); },
      (err) => { conclure(x, { ok: false, erreur: String(err) }); terminer(x); },
    );
  }
  rendreTransferts();
}

function terminer(x: Transfert): void {
  rendreTransferts();
  // La liste du panneau reflète ce qui vient d'arriver ou de partir.
  if (sftpSession() === x.session && (x.kind === "upload" || x.kind === "copie") && x.etat === "fini") void sftpNavigate(x.session.sftpPath || ".", true);
  if (x.etat === "fini") {
    const manque = x.incomplet;
    sftpStatus(`${manque ? "⚠️" : "✅"} ${nomAffichable(x.nom)} : ${x.message}`, manque ? "err" : "ok");
    if (!manque) window.setTimeout(() => { if (x.etat === "fini") retirerTransfert(x); }, 8000);
  } else if (x.etat === "annule") {
    sftpStatus(`${nomAffichable(x.nom)} : ${detailTransfert(x)}`, "");
  } else {
    sftpStatus(`⚠️ ${nomAffichable(x.nom)} : ${x.message}`, "err");
  }
  planifier();
}

function retirerTransfert(x: Transfert): void {
  const i = file.indexOf(x);
  if (i < 0) return;
  file.splice(i, 1);
  rendreTransferts();
}

// ----- Rendu de la file -----
//
// Les événements de progression arrivent toutes les 80 ms : recréer les lignes
// détruirait le bouton « Annuler » sous le focus ou sous la souris. Les
// lignes sont indexées par transfert : créées une fois, mises à jour
// en place, retirées quand le transfert quitte la file ; la progression ne
// touche que le texte de détail et la largeur de la barre de SA ligne.

type Ligne = { el: HTMLElement; det: HTMLElement; barre: HTMLElement; bouton: HTMLButtonElement };
const lignes = new Map<number, Ligne>();

function creerLigne(x: Transfert): Ligne {
  const el = document.createElement("div");
  el.setAttribute("role", "listitem");
  el.innerHTML = `<span class="nm"></span><button type="button" class="btn-mini" hidden></button><span class="det"></span><span class="barre"><span></span></span>`;
  const fleche = x.kind === "download" ? "⬇︎" : x.kind === "upload" ? "⬆︎" : "⇄";
  el.querySelector(".nm")!.textContent = `${fleche} ${nomAffichable(x.nom)}`;
  const bouton = el.querySelector("button") as HTMLButtonElement;
  bouton.addEventListener("click", (ev) => {
    // Le clic ne remonte pas à la ligne : une ligne en attente, passée
    // « annulée » à l'instant par annulerTransfert, deviendrait effaçable et
    // disparaîtrait dans la foulée, sans que l'utilisateur voie l'annulation.
    ev.stopPropagation();
    void annulerTransfert(x);
  });
  // Une ligne terminée s'efface d'un clic ; l'état est lu au moment du clic,
  // l'écouteur étant posé une fois pour toute la vie de la ligne.
  el.addEventListener("click", () => { if (effacableAuClic(x.etat)) retirerTransfert(x); });
  return { el, det: el.querySelector(".det") as HTMLElement, barre: el.querySelector(".barre > span") as HTMLElement, bouton };
}

/** Met une ligne à l'image de son transfert sans rien recréer ; chaque
 *  propriété n'est écrite que si elle change. */
function majLigne(l: Ligne, x: Transfert): void {
  const classe = `sftp-transfert ${x.etat}`;
  if (l.el.className !== classe) l.el.className = classe;
  const det = detailTransfert(x);
  if (l.det.textContent !== det) l.det.textContent = det;
  const largeur = `${pourcentage(x)}%`;
  if (l.barre.style.width !== largeur) l.barre.style.width = largeur;
  // Pas de bouton sur une copie directe en cours : l'hôte source mène le scp,
  // rien ici ne peut l'interrompre (ni l'effacer d'un clic : il tourne).
  const visible = boutonAnnulerVisible(x.etat);
  if (l.bouton.hidden === visible) l.bouton.hidden = !visible;
  const libelle = t("sftp-annuler");
  if (visible && l.bouton.textContent !== libelle) {
    l.bouton.textContent = libelle;
    l.bouton.title = libelle;
  }
  const curseur = effacableAuClic(x.etat) ? "pointer" : "";
  if (l.el.style.cursor !== curseur) l.el.style.cursor = curseur;
}

/** Dessine la file ; les lignes finies s'effacent d'elles-mêmes, les erreurs
 *  et les annulations restent jusqu'à un clic. */
function rendreTransferts(): void {
  const zone = $("sftp-transferts");
  const presents = new Set(file.map((x) => x.id));
  for (const [id, l] of lignes) {
    if (presents.has(id)) continue;
    l.el.remove();
    lignes.delete(id);
  }
  let precedent: Element | null = null;
  for (const x of file) {
    let l = lignes.get(x.id);
    if (!l) {
      l = creerLigne(x);
      lignes.set(x.id, l);
    }
    majLigne(l, x);
    // Ne déplacer que ce qui n'est pas à sa place : un nœud réinséré perd le
    // focus. La file n'ajoute qu'en fin et ne fait que retirer, donc seules les
    // lignes neuves s'insèrent.
    const place: Element | null = precedent ? precedent.nextElementSibling : zone.firstElementChild;
    if (place !== l.el) zone.insertBefore(l.el, place);
    precedent = l.el;
  }
}

export async function annulerTransfert(x: Transfert): Promise<void> {
  if (x.etat === "attente") {
    x.etat = "annule";
    x.message = t("sftp-transfert-annule");
    rendreTransferts();
    return;
  }
  // sftp_annuler rend false quand aucun transfert n'est inscrit sous cet id
  // (fenêtre avant inscrire(), canal en attente du verrou de session, copie
  // directe non interruptible) : on le dit plutôt que de laisser croire à une
  // annulation.
  let ok: boolean;
  try { ok = await invoke<boolean>("sftp_annuler", { transfert: x.id }); }
  catch { ok = false; }
  if (!ok) sftpStatus(tTexte("sftp-annulation-impossible", { nom: nomAffichable(x.nom) }), "err");
}

/** Un événement de progression du cœur, rapporté à sa ligne et à elle seule. */
function progressionTransfert(p: Progression): void {
  const x = file.find((y) => y.id === p.transfert);
  if (!x) return;
  appliquerProgression(x, p, performance.now());
  const l = lignes.get(x.id);
  if (l) majLigne(l, x);
}

function sftpSession(): Session | null {
  if (state.active === null) return null;
  const s = state.sessions.get(state.active) ?? null;
  // Un port série n'a pas de système de fichiers à montrer, et celui d'un
  // terminal local est celui du poste.
  return s && sansHoteDistant(s) ? null : s;
}

function sftpStatus(msg: string, kind: "" | "ok" | "err" = "") {
  const el = $("sftp-status");
  // Le conseil d'accueil suit la langue de lui-même ; ce qui le remplace, non.
  el.removeAttribute("data-i18n");
  el.textContent = msg;
  el.className = "sftp-status" + (kind ? ` ${kind}` : "");
}

const focusPerdu = (): boolean => !document.activeElement || document.activeElement === document.body;

/** Montre un dossier distant. `relecture` : le même, relu parce qu'un transfert
 *  s'est fini ; le chemin en cours de saisie et la ligne visée restent. */
async function sftpNavigate(path: string, relecture = false) {
  const s = sftpSession();
  if (!s) return;
  s.sftpPath = path;
  const champ = $("sftp-path") as HTMLInputElement;
  if (!relecture || document.activeElement !== champ) champ.value = path;
  const list = $("sftp-list");
  // Relevé avant le vidage, qui rend le focus à la page et le défilement à zéro.
  const auClavier = !relecture && list.contains(document.activeElement);
  const defilement = relecture ? list.scrollTop : 0;
  if (!relecture) list.innerHTML = `<div class="sftp-status">${t("chargement")}</div>`;
  try {
    const entries = await invoke<SftpEntry[]>("sftp_list", { id: s.id, path });
    // La reponse peut arriver apres un changement d'onglet.
    if (sftpSession() !== s || s.sftpPath !== path) return;
    const visee = list.contains(document.activeElement) ? document.activeElement!.getAttribute("aria-label") : null;
    list.innerHTML = "";
    const sorted = sortSftpEntries(entries);
    if (path !== "/") {
      const up = document.createElement("div");
      up.className = "sftp-entry dir up";
      // Focalisable et annoncée, pour que la liste soit atteignable au clavier.
      up.tabIndex = -1; // le tabindex glissant en désignera une seule à 0
      up.setAttribute("role", "button");
      up.setAttribute("aria-label", t("dossier-parent"));
      up.title = `.. — ${t("gestes-ligne")}`;
      up.innerHTML = `<span class="ic">${ic("cornerUpLeft")}</span><span class="nm">..</span><span class="sz"></span>`;
      up.addEventListener("dblclick", () => sftpNavigate(parentDir(path)));
      list.appendChild(up);
    }
    // Sur /usr/bin (≈ 4000 entrées), analyser le HTML de chaque entrée et de
    // son icône figerait le fil principal : on clone un gabarit et des icônes
    // préparées, on assemble hors document, et les écouteurs sont délégués au
    // conteneur.
    const gabarit = document.createElement("div");
    gabarit.innerHTML = `<span class="ic"></span><span class="dr"></span><span class="nm"></span><span class="sz"></span><span class="tl"></span><span class="da"></span>`;
    const icones = new Map<string, Node>();
    const icone = (nom: string): Node => {
      let n = icones.get(nom);
      if (!n) {
        const porteur = document.createElement("span");
        porteur.innerHTML = ic(nom);
        n = porteur.firstChild!;
        icones.set(nom, n);
      }
      return n.cloneNode(true);
    };
    const lot = document.createDocumentFragment();
    // Un seul `Date`, une seule lecture de la langue et du rappel des gestes
    // pour tout le lot, pas par entrée.
    const maintenant = new Date();
    const lang = langue();
    const jourMois = new Intl.DateTimeFormat(lang, { day: "numeric", month: "short" });
    const gestes = ` — ${t("gestes-ligne")}`;
    sorted.forEach((e, i) => {
      const el = gabarit.cloneNode(true) as HTMLElement;
      const executable = !e.is_dir && ((e.mode ?? 0) & 0o111) !== 0;
      el.className = "sftp-entry" + (e.is_dir ? " dir" : executable ? " exe" : "");
      el.dataset.i = String(i); // retrouve l'entrée depuis le conteneur
      // Chaque entrée est un bouton focalisable (tabindex glissant plus bas) et
      // annoncé par son nom, pour que le clavier atteigne dossiers et fichiers.
      el.tabIndex = -1;
      el.setAttribute("role", "button");
      // Le nom vient du serveur : montré neutralisé (`nomAffichable`).
      const nom = nomAffichable(e.name);
      el.setAttribute("aria-label", nom);
      el.firstChild!.appendChild(icone(fileIconName(e.name, e.is_dir)));
      el.querySelector(".nm")!.textContent = nom;
      const date = shortDate(e.modified, maintenant, lang);
      const taille = e.is_dir ? "" : humanSize(e.size, lang);
      el.querySelector(".sz")!.textContent = e.is_dir ? date : taille;
      // Les colonnes de `ls -l`, que seul l'habillage Console montre.
      el.querySelector(".dr")!.textContent = droitsLs(e.mode);
      el.querySelector(".tl")!.textContent = e.is_dir ? "" : tailleLs(e.size, lang);
      el.querySelector(".da")!.textContent = dateLs(e.modified, maintenant, jourMois);
      // Les gestes clavier sont rappelés dans l'infobulle, seul endroit où les découvrir.
      el.title = (e.is_dir
        ? tTexte("sftp-titre-dossier", { nom, date: date || "?" })
        : tTexte("sftp-titre-fichier", { nom, taille, date: date || "?" }))
        + gestes;
      lot.appendChild(el);
    });
    list.appendChild(lot);

    // Délégation : quatre écouteurs pour toute la liste, au lieu d'autant par
    // entrée. `sftpDelegue` est réarmé à chaque navigation avec le lot courant.
    sftpDelegue(list, sorted, path);
    // Tabindex glissant : une seule entrée reçoit l'arrêt de tabulation, on
    // entre dans la liste d'un Tab puis on s'y déplace aux flèches. Poser
    // tabindex=0 partout aurait exigé des milliers de Tab sur /usr/bin.
    const retrouvee = visee === null ? undefined
      : [...list.querySelectorAll<HTMLElement>(".sftp-entry")].find((el) => el.getAttribute("aria-label") === visee);
    const premier = retrouvee ?? list.querySelector<HTMLElement>(".sftp-entry");
    if (premier) premier.tabIndex = 0;
    list.scrollTop = defilement;
    // Parti ailleurs pendant la lecture, le focus y reste.
    if (visee !== null || (auClavier && focusPerdu())) premier?.focus({ preventScroll: relecture });
    navClavier.focalisable = premier;
    navClavier.surlignee = null;
    sftpStatus(tTexte(cleElements(entries.length), { n: entries.length }));
  } catch (e) {
    // Même garde anti-course que le succès (plus haut) : un listage périmé qui
    // rejette ne doit pas vider la liste courante ni y afficher son erreur.
    if (sftpSession() !== s || s.sftpPath !== path) return;
    list.innerHTML = "";
    if (auClavier && focusPerdu()) champ.focus();
    sftpStatus(`⚠️ ${messageSftp(String(e))}`, "err");
  }
}

/** Branche les trois gestes du panneau SFTP sur le conteneur, une fois.
 *
 *  Les entrées sont retrouvées par leur `data-i` : le lot courant et le chemin
 *  courant sont gardés à part, si bien qu'une navigation n'a pas à rebrancher
 *  quoi que ce soit.
 */
let sftpLot: { entries: SftpEntry[]; path: string } = { entries: [], path: "" };
let sftpDelegueBranche = false;
/** L'entrée qui porte l'unique arrêt de tabulation et celle qui est surlignée :
 *  retenues pour que la navigation ne touche que l'ancienne et la nouvelle. */
const navClavier = { focalisable: null as HTMLElement | null, surlignee: null as HTMLElement | null };
function sftpDelegue(list: HTMLElement, entries: SftpEntry[], path: string): void {
  sftpLot = { entries, path };
  if (sftpDelegueBranche) return;
  sftpDelegueBranche = true;
  // Le simple clic sélectionne, y compris « .. » : c'est un repère visuel.
  list.addEventListener("click", (ev) => {
    const el = (ev.target as HTMLElement).closest<HTMLElement>(".sftp-entry.up");
    if (!el) return;
    for (const n of list.querySelectorAll(".sftp-entry.sel")) n.classList.remove("sel");
    el.classList.add("sel");
  });
  const viser = (ev: Event): { el: HTMLElement; e: SftpEntry } | null => {
    const el = (ev.target as HTMLElement).closest<HTMLElement>(".sftp-entry");
    if (!el || el.classList.contains("up")) return null;
    const e = sftpLot.entries[Number(el.dataset.i)];
    return e ? { el, e } : null;
  };
  list.addEventListener("click", (ev) => {
    const cible = viser(ev);
    if (!cible) return;
    for (const n of list.querySelectorAll(".sftp-entry.sel")) n.classList.remove("sel");
    cible.el.classList.add("sel");
  });
  list.addEventListener("dblclick", (ev) => {
    const cible = viser(ev);
    if (!cible) return;
    const { e } = cible;
    if (e.is_dir) void sftpNavigate(remoteJoin(sftpLot.path, e.name));
    else sftpDownload(remoteJoin(sftpLot.path, e.name), e.name);
  });
  list.addEventListener("contextmenu", (ev) => {
    const cible = viser(ev);
    if (!cible) return;
    ev.preventDefault();
    sftpOpenMenu(cible.e, sftpLot.path, ev as MouseEvent);
  });

  // Navigation au clavier (comme la barre latérale, voir
  // rendreAtteignableAuClavier dans main.ts). Un seul écouteur délégué plutôt
  // qu'un par ligne : /usr/bin (~4000 entrées) en poserait autant.
  //
  // Le focus surligne l'entrée (`.hl`, distincte de la sélection `.sel`) et lui
  // donne l'unique arrêt de tabulation. On ne touche que l'ancienne entrée et la
  // nouvelle : réécrire toute la liste coûterait 10 000 écritures par flèche.
  list.addEventListener("focusin", (ev) => {
    const el = (ev.target as HTMLElement).closest<HTMLElement>(".sftp-entry");
    if (!el) return;
    if (navClavier.surlignee !== el) {
      navClavier.surlignee?.classList.remove("hl");
      el.classList.add("hl");
      navClavier.surlignee = el;
    }
    if (navClavier.focalisable !== el) {
      if (navClavier.focalisable) navClavier.focalisable.tabIndex = -1;
      el.tabIndex = 0;
      navClavier.focalisable = el;
    }
  });
  // Enter = double-clic (naviguer ou télécharger) ; Maj+F10 et la touche Menu
  // ouvrent le menu au bord de l'entrée ; les flèches, Origine et Fin déplacent.
  const activer = (el: HTMLElement): void => {
    if (el.classList.contains("up")) { void sftpNavigate(parentDir(sftpLot.path)); return; }
    const e = sftpLot.entries[Number(el.dataset.i)];
    if (!e) return;
    if (e.is_dir) void sftpNavigate(remoteJoin(sftpLot.path, e.name));
    else sftpDownload(remoteJoin(sftpLot.path, e.name), e.name);
  };
  const ouvrirMenu = (el: HTMLElement): void => {
    const r = el.getBoundingClientRect();
    // Au bord de l'entrée ; `placerMenu` recadre si le menu dépasse la fenêtre.
    const pos = { clientX: r.left + 16, clientY: r.bottom - 4 } as MouseEvent;
    if (el.classList.contains("up")) sftpOpenMenu(null, sftpLot.path, pos);
    else {
      const e = sftpLot.entries[Number(el.dataset.i)];
      if (!e) return;
      sftpOpenMenu(e, sftpLot.path, pos);
    }
    ouvrirMenuAuClavier($("sftp-context"), el);
  };
  list.addEventListener("keydown", (ev) => {
    const el = (ev.target as HTMLElement).closest<HTMLElement>(".sftp-entry");
    if (!el) return;
    if (ev.key === "Enter" || ev.key === " ") { ev.preventDefault(); activer(el); return; }
    if (ev.key === "ContextMenu" || (ev.key === "F10" && ev.shiftKey)) { ev.preventDefault(); ouvrirMenu(el); return; }
    // Voisins directs plutôt que la liste entière reparcourue à chaque flèche :
    // la liste ne contient que des entrées, dans l'ordre affiché.
    const vise =
      ev.key === "ArrowDown" ? el.nextElementSibling
      : ev.key === "ArrowUp" ? el.previousElementSibling
      : ev.key === "Home" ? list.firstElementChild
      : ev.key === "End" ? list.lastElementChild
      : undefined;
    if (vise === undefined) return;
    ev.preventDefault();
    // Au bord de la liste, pas de voisin : le focus reste où il est.
    if (vise instanceof HTMLElement && vise.classList.contains("sftp-entry")) vise.focus();
  });
}

function sftpRefresh() {
  const s = sftpSession();
  if (s) void sftpNavigate(s.sftpPath || ".");
}

function sftpToggle(force?: boolean) {
  const s = sftpSession();
  if (!s) return;
  sftp.open = force ?? !sftp.open;
  $("sftp-panel").classList.toggle("open", sftp.open);
  $("sftp-toggle").classList.toggle("active", sftp.open);
  if (sftp.open) void sftpOpenAt(s, s.sftpPath);
}

/** La langue a changé : la liste, ses infobulles et son compte se redisent. Une
 *  session close garde sa liste, que le serveur ne redonnerait pas. */
export function sftpRetraduire(): void {
  const s = sftpSession();
  if (sftp.open && s?.etat === "live") void sftpNavigate(s.sftpPath || ".", true);
}

/** Reflete l'etat du bouton SFTP selon l'onglet courant. */
export function sftpSyncButton() {
  const has = sftpSession() !== null;
  ($("sftp-toggle") as HTMLButtonElement).disabled = !has;
  $("sftp-toggle").classList.toggle("active", has && sftp.open);
}

/** Reflète l'état COMPLET du panneau SFTP selon l'onglet courant : le bouton
 *  (via `sftpSyncButton`) et la visibilité du panneau lui-même.
 *
 *  Un bureau distant n'a pas de système de fichiers (`sftpSession()===null`) :
 *  sans cela, le panneau resterait ouvert à côté du bureau avec les fichiers de
 *  la session SSH précédente.
 *
 *  La classe « open » se pose à partir de `has && sftp.open`, ce qui masque
 *  le panneau sur un onglet sans SFTP sans toucher à `sftp.open` : cette
 *  préférence de l'utilisateur reste vraie et le panneau reparaît tel quel au
 *  retour sur l'onglet SSH (sinon retirer la classe seule désynchroniserait
 *  l'état et il faudrait deux Ctrl+B pour le revoir). À appeler à chaque bascule
 *  ou fermeture d'onglet (`focusSession`, `focusRdp`, `closeSession`,
 *  `closeRdp`). */
export function sftpAppliquerVue() {
  sftpSyncButton();
  $("sftp-panel").classList.toggle("open", sftpSession() !== null && sftp.open);
}

/**
 * Ouvre le panneau sur un dossier de depart : on resout d'abord "." en
 * chemin absolu (certains serveurs refusent read_dir(".")), puis on liste.
 */
export async function sftpOpenAt(s: Session, path: string) {
  const start = path && path !== "." ? path : "";
  if (start) { void sftpNavigate(start); return; }
  // La liste de l'onglet précédent part tout de suite : le temps d'une réponse,
  // un double-clic y viserait un de ses chemins sur ce serveur-ci.
  if (sftpSession() === s) {
    $("sftp-list").innerHTML = `<div class="sftp-status">${t("chargement")}</div>`;
    ($("sftp-path") as HTMLInputElement).value = "";
  }
  try {
    const home = await invoke<string>("sftp_realpath", { id: s.id, path: "." });
    if (sftpSession() === s) void sftpNavigate(home || ".");
  } catch {
    // Même garde que la branche de succès : un sftp_realpath lent qui échoue
    // sur l'ancien onglet ne doit pas écraser le sftpPath de l'onglet courant.
    if (sftpSession() === s) void sftpNavigate(".");
  }
}
/** Télécharge un fichier ou un dossier distant, dans la file. */
function sftpDownload(remote: string, name: string, isDir = false) {
  const s = sftpSession();
  if (!s) return;
  ajouterTransfert("download", name, s, async (transfert) => messageTransfert(await invoke<TransfertFait>("sftp_download", { id: s.id, transfert, remote, isDir })));
}

/** Des dossiers `noms` déjà là dans `dir`, fusionner demande l'accord. Un lien
 *  compte aussi : il peut mener à un dossier. Un dossier d'arrivée qui ne se lit
 *  pas peut les contenir : la question se pose, sauf s'il n'existe pas. */
async function accordDeFusion(s: Session, dir: string, noms: string[]): Promise<boolean> {
  let presents: SftpEntry[];
  try {
    presents = await invoke<SftpEntry[]>("sftp_list", { id: s.id, path: dir });
  } catch (e) {
    if (causeSftp(String(e)) === "sftp-echec-introuvable") return true;
    return askConfirm(
      tTexte("sftp-fusion-incertaine", { dossier: nomAffichable(dir), hote: libelleSur(s.alias), noms: noms.map(nomAffichable).join(", "), e: messageSftp(String(e)) }),
      { ok: t("sftp-fusionner") },
    );
  }
  const lien = (e: SftpEntry) => e.mode != null && (e.mode >> 12) === 0o12;
  const dossiers = new Set(presents.filter((e) => e.is_dir || lien(e)).map((e) => e.name));
  const repris = noms.filter((n) => dossiers.has(n));
  return repris.length === 0 || askConfirm(
    tTexte("sftp-fusion-question", { noms: repris.map(nomAffichable).join(", "), hote: libelleSur(s.alias) }),
    { ok: t("sftp-fusionner") },
  );
}

/** Envoie des fichiers ou dossiers locaux (chemins absolus) dans le dossier
 *  courant, chacun sur sa ligne de la file. */
async function sftpUploadPaths(paths: string[], s = sftpSession(), dir = s?.sftpPath || ".") {
  if (!s || paths.length === 0) return;
  // Un dossier déjà là fusionne, en remplaçant les fichiers du même nom : ça se
  // demande. (Un fichier déjà là, lui, est refusé par le cœur.)
  const dossiers = await invoke<string[]>("dossiers_designes", { chemins: paths }).catch(() => []);
  if (dossiers.length > 0 && !(await accordDeFusion(s, dir, dossiers.map((p) => p.split(/[\\/]/).pop() ?? p)))) return;
  for (const local of paths) {
    const name = local.split(/[\\/]/).pop() ?? local;
    ajouterTransfert("upload", name, s, async (transfert) => messageTransfert(await invoke<TransfertFait>("sftp_upload", { id: s.id, transfert, local, remoteDir: dir })));
  }
}

// ----- Copier vers un autre hôte -----

let copieVisee: { entry: SftpEntry; path: string } | null = null;

/** Ouvre la modale de copie vers un autre onglet SSH. */
function sftpOuvrirCopie(entry: SftpEntry, path: string): void {
  const s = sftpSession();
  if (!s) return;
  const autres = ciblesDeCopie(s, state.sessions);
  if (autres.length === 0) {
    sftpStatus(t("sftp-aucune-autre-session"), "err");
    return;
  }
  copieVisee = { entry, path };
  const select = $("sc-cible") as HTMLSelectElement;
  select.innerHTML = "";
  for (const x of autres) {
    const o = document.createElement("option");
    o.value = String(x.id);
    o.textContent = x.tab.querySelector(".label")?.textContent ?? `#${x.id}`;
    select.appendChild(o);
  }
  ($("sc-dossier") as HTMLInputElement).value = "";
  ($("sc-direct") as HTMLInputElement).checked = false;
  $("sc-error").hidden = true;
  $("sftp-copier-quoi").textContent = tTexte("sftp-copier-quoi", { quoi: nomAffichable(entry.name), source: s.tab.querySelector(".label")?.textContent ?? "" });
  $("sftp-copier-modal").classList.add("open");
  setTimeout(() => select.focus(), 30);
}

function sftpFermerCopie(): void {
  $("sftp-copier-modal").classList.remove("open");
  copieVisee = null;
}

$("sc-cancel").addEventListener("click", sftpFermerCopie);
$("sftp-copier-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const s = sftpSession();
  const visee = copieVisee;
  if (!s || !visee) return;
  const idCible = Number(($("sc-cible") as HTMLSelectElement).value);
  const cible = state.sessions.get(idCible);
  // La cible peut mourir pendant que la modale est ouverte (pty-closed marque
  // `closed`, une fermeture d'onglet la retire du magasin) : on re-teste au
  // moment de la soumission plutôt que de créer une ligne de transfert vouée à
  // l'échec.
  if (!cible || sansHoteDistant(cible) || cible.closed) { $("sc-error").textContent = t("sftp-aucune-autre-session"); $("sc-error").hidden = false; return; }
  const dossier = ($("sc-dossier") as HTMLInputElement).value.trim() || ".";
  const direct = ($("sc-direct") as HTMLInputElement).checked;
  const remote = remoteJoin(visee.path, visee.entry.name);
  const libelle = cible.tab.querySelector(".label")?.textContent ?? String(idCible);
  sftpFermerCopie();
  if (visee.entry.is_dir && !(await accordDeFusion(cible, dossier, [visee.entry.name]))) return;
  ajouterTransfert("copie", `${visee.entry.name} → ${libelle}`, cible, async (transfert) => {
    // Le prêt de l'agent du poste à l'hôte source s'accorde dans une boîte
    // native : sans cet accord, le natif refuse la copie directe.
    if (direct && !(await invoke<boolean>("ssh_accord_pret_agent", { id: s.id, idCible, anglais: langue() === "en" }))) {
      throw new Error(t("sftp-pret-agent-refuse"));
    }
    const faite = await invoke<CopieFaite>("sftp_copier_vers", { id: s.id, transfert, remote, isDir: visee.entry.is_dir, idCible, remoteDirCible: dossier, direct });
    return messageCopie(faite, direct, libelle);
  }, direct);
});
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && $("sftp-copier-modal").classList.contains("open")) {
    // Même garde que le flux d'envoi des snippets : sans stopImmediatePropagation,
    // le gestionnaire d'Échap de menu-hote fermerait aussi la surface du
    // dessous (cette modale s'ouvre toujours par-dessus une autre).
    e.stopImmediatePropagation();
    sftpFermerCopie();
  }
});

async function sftpPickAndUpload() {
  // Retenus au clic : l'onglet peut changer pendant que la boîte est ouverte.
  const s = sftpSession();
  if (!s) return;
  const dir = s.sftpPath || ".";
  // La boîte de sélection est ouverte par le natif, qui retient les chemins
  // choisis : seuls ceux-là sont ensuite acceptés à l'envoi (voir
  // `commands::choix_locaux`).
  let picked: string[];
  try {
    picked = await invoke<string[]>("choisir_fichiers_locaux", { titre: t("sftp-fichiers-a-envoyer"), dossiers: false });
  } catch (e) {
    sftpStatus("⚠️ " + tTexte("selecteur-indisponible", { e: messageCoeur(e) }), "err");
    return;
  }
  if (picked.length === 0) return;
  void sftpUploadPaths(picked, s, dir);
}

async function sftpMkdir(dir: string) {
  const s = sftpSession();
  if (!s) return;
  const name = await askText(t("nouveau-dossier-2"), t("dossiers-nom"), "", t("creer"));
  if (name === null) return;
  if (!validFileName(name)) {
    sftpStatus(t("sftp-nom-dossier-invalide"), "err");
    return;
  }
  try {
    await invoke("sftp_mkdir", { id: s.id, path: remoteJoin(dir, name) });
    // L'onglet a pu changer pendant l'appel : on ne recharge que le sien.
    if (sftpSession() === s) void sftpNavigate(dir);
  } catch (e) {
    sftpStatus(`⚠️ ${messageSftp(String(e))}`, "err");
  }
}

async function sftpRename(entry: SftpEntry, dir: string) {
  const s = sftpSession();
  if (!s) return;
  const name = await askText(t("sftp-renommer"), t("sftp-nouveau-nom"), entry.name, t("renommer-action"));
  if (name === null || name === entry.name) return;
  if (!validFileName(name)) {
    sftpStatus(t("sftp-nom-invalide"), "err");
    return;
  }
  try {
    await invoke("sftp_rename", { id: s.id, from: remoteJoin(dir, entry.name), to: remoteJoin(dir, name) });
    if (sftpSession() === s) void sftpNavigate(dir);
  } catch (e) {
    sftpStatus(`⚠️ ${messageSftp(String(e))}`, "err");
  }
}

async function sftpDelete(entry: SftpEntry, dir: string) {
  const s = sftpSession();
  if (!s) return;
  const nom = nomAffichable(entry.name);
  const what = entry.is_dir ? tTexte("sftp-le-dossier-vide", { nom }) : `« ${nom} »`;
  if (!(await askConfirm(tTexte("sftp-supprimer-question", { quoi: what }), { ok: t("supprimer") }))) return;
  try {
    await invoke("sftp_remove", { id: s.id, path: remoteJoin(dir, entry.name), isDir: entry.is_dir });
    if (sftpSession() === s) void sftpNavigate(dir);
  } catch (e) {
    sftpStatus(`⚠️ ${messageSftp(String(e))}`, "err");
  }
}

// ----- Menu contextuel du panneau -----

function sftpOpenMenu(entry: SftpEntry | null, path: string, e: MouseEvent) {
  const m = $("sftp-context");
  sftp.ctx = { entry, path, session: sftpSession() ?? null };
  // Sans entree (clic dans le vide) : seules les actions de dossier.
  for (const item of m.querySelectorAll<HTMLElement>("[data-act]")) {
    const act = item.dataset.act!;
    const needsEntry = ["download", "copy-to", "rename", "delete", "copy"].includes(act);
    const dirOnly = act === "cd";
    item.hidden = (needsEntry && !entry) || (dirOnly && !!entry && !entry.is_dir);
  }
  placerMenu(m, e);
  m.classList.add("open");
}
function sftpHideMenu() { $("sftp-context").classList.remove("open"); }
window.addEventListener("click", sftpHideMenu);
window.addEventListener("blur", sftpHideMenu);

$("sftp-context").addEventListener("click", (e) => {
  const act = (e.target as HTMLElement).closest("[data-act]")?.getAttribute("data-act");
  const ctx = sftp.ctx;
  sftpHideMenu();
  if (!act || !ctx) return;
  const s = sftpSession();
  // Le menu vaut pour la session où il s'est ouvert : Ctrl+Tab a pu en changer.
  if (!s || s !== ctx.session) return;
  const { entry, path } = ctx;
  const full = entry ? remoteJoin(path, entry.name) : path;
  if (act === "download" && entry) sftpDownload(full, entry.name, entry.is_dir);
  else if (act === "copy-to" && entry) sftpOuvrirCopie(entry, path);
  else if (act === "cd") {
    const target = entry?.is_dir ? full : path;
    const ligne = commandeCd(target, osByHost.get(s.alias)?.id === "windows");
    if (ligne === null) {
      sftpStatus(t("sftp-cd-refuse"), "err");
      return;
    }
    s.ecrire(ligne);
    s.term.focus();
  } else if (act === "copy") {
    // Le rejet de writeText (WebKitGTK : permission, contexte) se signale,
    // comme pour la copie de cle publique.
    navigator.clipboard.writeText(full).then(
      () => sftpStatus(tTexte("sftp-chemin-copie", { chemin: full }), "ok"),
      () => sftpStatus(t("enregistrements-copie-impossible"), "err"),
    );
  } else if (act === "rename" && entry) void sftpRename(entry, path);
  else if (act === "mkdir") void sftpMkdir(path);
  else if (act === "delete" && entry) void sftpDelete(entry, path);
});

$("sftp-list").addEventListener("contextmenu", (e) => {
  // `:not(.up)` : la délégation écarte « .. », qui reçoit donc ici le menu du
  // répertoire courant (sinon le menu natif de WebKitGTK apparaîtrait).
  if ((e.target as HTMLElement).closest(".sftp-entry:not(.up)")) return;
  e.preventDefault();
  const s = sftpSession();
  if (s) sftpOpenMenu(null, s.sftpPath || ".", e as MouseEvent);
});

// ----- Barre du panneau -----

$("sftp-toggle").addEventListener("click", () => sftpToggle());
$("sftp-refresh-btn").addEventListener("click", sftpRefresh);
$("sftp-up").addEventListener("click", () => {
  const s = sftpSession();
  if (s && s.sftpPath !== "/") void sftpNavigate(parentDir(s.sftpPath || "."));
});
$("sftp-up-btn").addEventListener("click", sftpPickAndUpload);
$("sftp-mkdir-btn").addEventListener("click", () => {
  const s = sftpSession();
  if (s) void sftpMkdir(s.sftpPath || ".");
});
$("sftp-path").addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    const v = ($("sftp-path") as HTMLInputElement).value.trim();
    if (v) void sftpNavigate(v);
  } else if (e.key === "Escape") {
    ($("sftp-path") as HTMLInputElement).value = sftpSession()?.sftpPath ?? "";
    ($("sftp-path") as HTMLInputElement).blur();
  }
});
// Ctrl+B est le préfixe de tmux : quand un terminal a le focus, la touche
// appartient au distant (politique commune avec les raccourcis de main.ts). Ctrl+Maj+B ouvre le panneau partout ; hors terminal,
// Ctrl+B reste accepté.
document.addEventListener("keydown", (e) => {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.key.toLowerCase() !== "b") return;
  if (!e.shiftKey && document.activeElement?.closest(".xterm")) return;
  e.preventDefault();
  if (accueilVisible()) return; // le panneau s'ouvrirait dessous
  sftpToggle();
});

// ----- Progression des transferts -----

listen<Progression>("sftp-progress", (ev) => {
  progressionTransfert(ev.payload);
}).catch((e) => {
  ecouteIndisponible = String(e);
  signalerEcouteIndisponible();
});

// ----- Glisser-deposer depuis le bureau -----
//
// Tauri livre les chemins des fichiers deposes sur la fenetre. Le panneau
// s'ouvre de lui-meme si besoin : deposer un fichier dit assez clairement
// ce qu'on veut.
//
// Un seul écouteur pour les deux destinations, SFTP et bureau distant : rendre
// un volet actif ouvre ou ferme le panneau et déplace les volets, un second
// écouteur viserait alors l'autre session.

/** Envoie des fichiers déposés à la session sous le pointeur, qui devient
 *  l'active : par SFTP dans son dossier courant, ou offerts au bureau distant
 *  par le presse-papiers. */
function deposer(chemins: string[], position: { x: number; y: number } | undefined): void {
  const cible = ongletDuDepot(position);
  if (!cible) {
    if (vuePartagee()) notifyErreur(t("depot-hors-volet"));
    return;
  }
  if (cible.id !== state.active) focusTab(cible);
  if (cible.kind === "rdp") {
    offrirFichiers(cible.id, chemins);
    return;
  }
  const s = sftpSession();
  if (!s) return;
  if (!sftp.open) sftpToggle();
  void dossierConnu(s).then((dir) => sftpUploadPaths(chemins, s, dir));
}

/** Le dossier courant d'une session, en chemin absolu. Le panneau jamais ouvert,
 *  il n'est pas encore connu : c'est son dossier de départ, demandé pour elle, que
 *  l'on change d'onglet ou non pendant qu'un serveur lent répond. « . » mènerait
 *  au même endroit, mais des serveurs refusent de le lister, et la question
 *  « fusionner ? » ne se poserait pas. */
async function dossierConnu(s: Session): Promise<string> {
  if (s.sftpPath) return s.sftpPath;
  return (await invoke<string>("sftp_realpath", { id: s.id, path: "." }).catch(() => "")) || ".";
}

getCurrentWebview()
  .onDragDropEvent((ev) => {
    const panel = $("sftp-panel");
    const t = ev.payload.type;
    if (t === "enter" || t === "over") {
      if (!sftpSession() || sessionCouverte()) return;
      // En vue partagée, ouvrir le panneau déplacerait les volets sous le
      // pointeur : il attend le dépôt.
      if (!sftp.open && !vuePartagee()) sftpToggle();
      const cible = ongletDuDepot(ev.payload.position);
      panel.classList.toggle("dragging", cible?.kind === "ssh" && cible.id === state.active);
    } else if (t === "leave") {
      panel.classList.remove("dragging");
    } else if (t === "drop") {
      panel.classList.remove("dragging");
      if (!sessionCouverte()) deposer(ev.payload.paths, ev.payload.position);
    }
  })
  .catch(() => { /* hors Tauri (tests) : pas de glisser-deposer */ });
