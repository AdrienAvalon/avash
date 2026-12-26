// Avash, cœur du front : arbre des hôtes, onglets, terminaux (xterm.js ↔ PTY Rust), palette, amorçage.

// En premier, avant xterm.js : repère de mesure du démarrage (voir le module).
import "./mesure-demarrage";
import "@xterm/xterm/css/xterm.css";
import "./console.css";
import type { Terminal } from "@xterm/xterm";
import { chargerXterm } from "./xterm-charge";
import { invoke } from "@tauri-apps/api/core";
import { majMemoireOnglets, proposerRestauration, rouvrirConnexionDirecte } from "./onglets-restauration";
import { ajusterTerminaux, appliquerVue, basculerPartage, surFermeture, surFocus, vuePartagee } from "./vue-partagee";
import { listen } from "@tauri-apps/api/event";
import { ic, hydrateIcons } from "./icons";
import { confirmerFermetureOnglet, ctrlCopierColler, journalGlobal, partageClipboard, setConfirmerFermetureOnglet, setPartageClipboard, setSonBureau, setSondeAuDemarrage, sonBureau, sondeAuDemarrage, tailleTexte, historiqueTerminal, lecteurEcran } from "./prefs";
import { allTags, filterHosts, relanceMotDePasse, raisonDesCles, isHostKeyChanged, EchecOuverture, nettoyerMarqueurs, libelleSur, estTab, estRaccourciApplicatif, gesteCopierCollerCtrl, ouvrePaletteOuPanneau, nettoyerPourTerminal, etiquetteHote, libelleOnglet, cibleIdentifiants, hostInitials, hostHue, osBadge, type Host, type OsInfo, buildFolderTree, folderNodeCount, type FolderNode, classeSante, santePerimee, ilYA, santesARestaurer } from "./filters";
import { $, type RdpHostT, type Sante, type Session, collapsedFolders, osByHost, rememberOs, sansHoteDistant, saveCollapsed, state } from "./etat";
import { brancherParametres, parametresOpen } from "./parametres";
import { ouvrirSignalement } from "./signalement";
import { ouvrirGenerationDoc } from "./journal-doc";
import { estWindows } from "./vnc-clavier";
import { cesserStylesXterm, refleterStylesXterm } from "./styles-xterm";
import { FONT_STACK, applyTheme, cycleTheme, ensureFontLoaded, ensureGrasseChargee, etatsSessionsParHote, renderTagBar, terminalTheme } from "./theme";
import { focaliserMenuOuvert, modifierHote, nouvelHote, openHostMenu } from "./menu-hote";
import { majSelection, rangerHotes, supprimerDepuis } from "./gestion-hotes";
import { agirSurCourante, brancherEcranHotes, marquerDossier, montrerVue, rendreEcranHotes, trouver } from "./ecran-hotes";
import { manualOpenAvec } from "./connexion-directe";
import { noterUsage, usages } from "./usages";
import { TRI_INITIAL, correspond, lignesHotes, rang, trier, type LigneHote } from "./table-hotes";
import { brancherEpingles, rendreEpingles } from "./epingles";
import { brancherVues, criteres, listeVues } from "./vues";
import { brancherTouches, majTouches } from "./touches";
import { dossierProtege } from "./protection";
import { teinteDossier } from "./teinte-dossier";
import { choisis, cibles, cliquer, estHote, garderExistants, toutChoisir, viderSelection } from "./selection";
import { type ManualTarget } from "./connexion-directe";
import { annoncerPartageClip, bureauActif, bureauPrendDesFichiers, choisirEtOffrirFichiers, connectRdpSaved, etatBureau, openRdp, fichiersARecevoir, openRdpMenu, rdpSessions, recevoirFichiers, toggleRdpFullscreen } from "./rdp";
import { accueilVisible, apresCalque, calqueOuvert, montrerAccueil, quitterPleinEcran } from "./calque";
import { askConfirm, askPassword, collerPressePapiers, copierSelection, intercepterCollageNatif } from "./dialogues";
import { activerLien, texteAffiche } from "./lien-terminal";
import { annoncer, brancherOngletsAria } from "./onglets-aria";
import { devant, fermerOnglet, focusTab, orderedTabs } from "./raccourcis";
import { notify, notifyErreur } from "./notifications";
import { garderLaPlaceDesAvis } from "./place-des-avis";
import { openFolderMenu, openMoveModal } from "./dossiers";
import { openTermSearch, setFontSize } from "./terminal-outils";
import { setTitlebar, setupWindowControls } from "./titre";
import type { SecuriteSession } from "./securite-session";
import { sftp, sftpOpenAt, sftpRetraduire, sftpSyncButton, sftpAppliquerVue } from "./sftp";
import { tunnels } from "./tunnels";
import "./import";
import "./fleches-boutons";
// Modules à effet : ils branchent leurs écouteurs à l'import et n'exportent
// rien que le cœur utilise. Sans ces lignes, ils ne sont jamais chargés.
import "./maj";
import { enregistrementsOpen } from "./enregistrements";
import { basculerJournal, brancherJournal, journalOpen, majReperesJournal } from "./journal-commandes";
import { purgerJournalAuDemarrage } from "./conservation-journal";
// Écoute `journal-etat` dès le chargement : le premier état d'un onglet
// part avant la réponse de `pty_open`.
import { majVoyants, oublierVoyant, poserVoyant, proposerPhraseJournal } from "./journal-session";
import "./panneaux";
import { pluriel, appliquerLangue, langue, setLangue, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { direCoupure, texteFinSession, type Coupure } from "./fin-session";
import { creerEcrivainOrdonne } from "./ecriture-ordonnee";
import { expliquerEchec, phraseEchec } from "./erreurs-connexion";

// Tous les modules sont évalués ; ce qui suit est l'initialisation d'avash.
performance.mark("avash:modules-evalues");

// Un avis ne couvre pas les boutons d'une fenêtre ouverte.
garderLaPlaceDesAvis($("toasts"));

// ---------- Arbre des hôtes (dossiers unifiés SSH + RDP) ----------

type TreeItem = { kind: "ssh"; ssh: Host } | { kind: "rdp"; rdp: RdpHostT };
type TreeNode = FolderNode<TreeItem>;

/** Construit l'arbre unifié à partir du registre de dossiers et des hôtes SSH+RDP.
 *  (Logique pure dans filters.ts, testée ; ici on ne fait que l'alimenter.) */
function buildTree(): TreeNode {
  return buildFolderTree<TreeItem>(state.folders, [
    ...state.hosts.map((h) => ({ folder: h.folder ?? "", item: { kind: "ssh", ssh: h } as TreeItem })),
    ...state.rdpHosts.map((h) => ({ folder: h.folder ?? "", item: { kind: "rdp", rdp: h } as TreeItem })),
  ]);
}

// ---------- Rendu réconcilié ----------
//
// Reconstruire toute la liste à chaque changement d'état coûterait des
// milliers d'écouteurs et détacherait le nœud visé par un double-clic. Chaque
// fabrique de ligne rend donc aussi sa mise à jour en place (`maj`), rangée
// ici sous la clé de `data-cle` ; `rafraichirLignes` l'appelle, et
// `renderHosts` ne sert qu'aux changements de structure (liste, filtre, tags,
// dossiers, langue).

/** Ce que les mises à jour lisent, calculé une fois par passage. */
type ContexteLignes = { etats: Map<string, "live" | "connecting">; maintenant: number };
type Ligne = { el: HTMLElement; maj: (c: ContexteLignes) => void };
/** Les lignes affichées, par clé stable (`ssh:alias`, `rdp:id`, `dossier:chemin`). */
const lignes = new Map<string, Ligne>();

const contexteLignes = (): ContexteLignes => ({ etats: etatsSessionsParHote(), maintenant: Date.now() });

/** Classes de la pastille : l'état d'une session prime, sinon la dernière sonde. */
function classesPastille(session: string | undefined, cle: string, maintenant: number): string {
  return ["dot", session || classeSante(state.sante.get(cle), maintenant)].filter(Boolean).join(" ");
}

/** Met à jour en place les lignes de la barre latérale (clés `ssh:alias`,
 *  `rdp:id`, `dossier:chemin`), ou toutes si aucune clé n'est donnée : pastille,
 *  logo d'OS, badge de tunnels, infobulle. Ni nœud recréé, ni focus perdu, ni
 *  défilement touché (tunnels.ts l'appelle). */
export function rafraichirLignes(cles?: Iterable<string>): void {
  const c = contexteLignes();
  if (cles === undefined) {
    for (const l of lignes.values()) l.maj(c);
    return;
  }
  for (const cle of cles) lignes.get(cle)?.maj(c);
}

/** Les lignes de la barre latérale, dans l'ordre où on les parcourt.
 *  Hôtes SSH, bureaux RDP et dossiers confondus : c'est ce que voit l'œil. */
function lignesBarre(): HTMLElement[] {
  return [...$("host-list").querySelectorAll<HTMLElement>("[data-cle]")];
}

/** Un seul arrêt de tabulation pour toute la liste (« tabindex glissant »).
 *
 *  Un `tabindex=0` par ligne rendrait les boutons du bas inatteignables en
 *  pratique sur une longue liste : on y entre en un Tab, et on s'y déplace
 *  aux flèches. */
function majTabulation(courante?: HTMLElement): void {
  const lignes = lignesBarre();
  if (lignes.length === 0) return;
  const cible =
    courante ??
    lignes.find((l) => l.classList.contains("picked")) ??
    lignes[0];
  for (const l of lignes) l.tabIndex = l === cible ? 0 : -1;
}

/** Rend une ligne de la barre latérale utilisable au clavier.
 *
 *  Entrée agit, Maj+F10 et la touche Menu ouvrent le menu contextuel au bord de
 *  la ligne, les flèches se déplacent, Origine et Fin vont aux extrémités.
 *  `cle` identifie la ligne d'un rendu à l'autre, pour lui rendre le focus. */
function rendreAtteignableAuClavier(
  el: HTMLElement,
  cle: string,
  agir: () => void,
  menu: (position: { clientX: number; clientY: number }) => void,
): void {
  el.dataset.cle = cle;
  el.tabIndex = -1; // majTabulation() désignera l'unique arrêt
  el.setAttribute("role", "button");
  // Le focus vaut sélection : un cadre de sélection ailleurs que l'anneau de
  // focus laisserait douter de la ligne qui va agir.
  el.addEventListener("focus", () => {
    for (const n of $("host-list").querySelectorAll(".picked")) n.classList.remove("picked");
    el.classList.add("picked");
    majTabulation(el);
  });
  el.addEventListener("keydown", (e) => {
    // Sous une boîte, le clavier est à elle.
    if (calqueOuvert()) return;
    // Ctrl+Espace choisit sans ouvrir, comme Ctrl+clic.
    if (e.key === " " && e.ctrlKey && estHote(cle)) {
      e.preventDefault();
      cliquer(cle, { ctrlKey: true, metaKey: false, shiftKey: false }, []);
      majSelection();
      return;
    }
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      agir();
      return;
    }
    if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      e.preventDefault();
      const r = el.getBoundingClientRect();
      // Le menu s'ouvre au bord de la ligne ; `placerMenu` le recadre s'il
      // sort de la fenêtre (dernier hôte de la liste).
      menu({ clientX: r.left + 16, clientY: r.bottom - 4 });
      focaliserMenuOuvert(el);
      return;
    }
    const lignes = lignesBarre();
    const cles = lignes.map((l) => l.dataset.cle ?? "");
    if (e.ctrlKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      toutChoisir(cles);
      majSelection();
      return;
    }
    if (e.key === "Escape" && choisis.size > 0) {
      viderSelection();
      majSelection();
      return;
    }
    if (estHote(cle) && (e.key === "Delete" || e.key === "F2")) {
      e.preventDefault();
      if (e.key === "Delete") supprimerDepuis(cle);
      else modifierHote(cle);
      return;
    }
    const i = lignes.indexOf(el);
    const vise =
      e.key === "ArrowDown" ? i + 1
      : e.key === "ArrowUp" ? i - 1
      : e.key === "Home" ? 0
      : e.key === "End" ? lignes.length - 1
      : null;
    if (vise === null) return;
    e.preventDefault();
    lignes[Math.max(0, Math.min(vise, lignes.length - 1))]?.focus();
  });
}

/** Les gestes d'une ligne, souris et clavier, pour l'infobulle : c'est le
 *  seul endroit où les découvrir. */
const gestesLigne = () => t("gestes-ligne");

/** Remplit la méta d'une ligne : la cible, qui se tronque, puis le port, qui
 *  reste entier (c'est lui qui distingue deux hôtes de même adresse). Le
 *  texte de la méta reste la concaténation, infobulle et tests compris. */
function remplirMeta(meta: Element, cible: string, port: number | string): void {
  const debut = document.createElement("span");
  debut.className = "meta-cible";
  debut.textContent = cible;
  const fin = document.createElement("span");
  fin.className = "meta-port";
  fin.textContent = `:${port}`;
  meta.replaceChildren(debut, fin);
}

/** Une ligne d'hôte SSH (avatar, logo distro, tags, état), déplaçable. */
function sshHostElement(h: Host, ctx: ContexteLignes): HTMLElement {
  const el = document.createElement("div");
  el.className = "host";
  const target = `${h.user ?? "?"}@${h.hostname ?? h.alias}:${h.port ?? 22}`;
  el.innerHTML = `<span class="avatar"><span class="ini"></span><span class="dot"></span></span><span class="info"><div class="alias"></div><div class="meta"></div></span>`;
  const ini = el.querySelector(".ini") as HTMLElement;
  el.querySelector(".alias")!.textContent = h.alias;
  remplirMeta(el.querySelector(".meta")!, `${h.user ?? "?"}@${h.hostname ?? h.alias}`, h.port ?? 22);
  // Badges : l'hôte transite par un bastion, ou porte des tunnels vifs.
  const info = el.querySelector(".info")!;
  if (h.proxy_jump) {
    const j = document.createElement("span");
    j.className = "jumptag";
    j.textContent = t("hote-rebond");
    j.title = tTexte("hote-passe-par", { rebond: h.proxy_jump ?? "" });
    info.appendChild(j);
  }
  // Le badge des tunnels existe toujours, masqué à zéro : `maj` n'a qu'à le
  // montrer.
  const tun = document.createElement("span");
  tun.className = "tun";
  tun.hidden = true;
  info.appendChild(tun);
  const dot = el.querySelector(".dot") as HTMLElement;
  if (h.alias === state.pickedAlias) el.classList.add("picked");
  const cle = `ssh:${h.alias}`;
  // Ce qui varie sans que la liste change : logo d'OS, badge de tunnels,
  // pastille (session ou sonde) et infobulle. `picked` n'y est pas : il suit
  // le clic et le focus, que ces mises à jour ne doivent pas défaire.
  const maj = (c: ContexteLignes) => {
    const os = osByHost.get(h.alias);
    if (os) {
      const b = osBadge(os);
      ini.textContent = b.glyph;
      ini.className = "ini logo";
      el.style.setProperty("--hue", b.color);
    } else {
      ini.textContent = hostInitials(h.alias);
      ini.className = "ini";
      el.style.setProperty("--hue", hostHue(h.alias));
    }
    const vifs = tunnels.byHost.get(h.alias) ?? 0;
    tun.hidden = vifs === 0;
    tun.textContent = String(vifs);
    tun.title = vifs > 0 ? tTexte(pluriel(vifs) ? "hote-tunnels-ouverts-pluriel" : "hote-tunnels-ouverts", { n: vifs }) : "";
    dot.className = classesPastille(c.etats.get(h.alias), cle, c.maintenant);
    dot.title = titreSante(cle, c.maintenant);
    // L'alias peut être tronqué et les tags ne tiennent pas dans la ligne : les
    // deux se retrouvent ici, où l'on va naturellement chercher le détail.
    // Le préfixe vient de t("tags") pour suivre la langue de l'interface.
    const detail = [h.alias, target, os?.pretty, h.tags.length > 0 ? `${t("tags").toLowerCase()} : ${h.tags.join(", ")}` : ""]
      .filter(Boolean)
      .join(" · ");
    el.title = `${detail} — ${gestesLigne()}`;
  };
  maj(ctx);
  el.addEventListener("click", (e) => {
    const surSelection = cliquer(cle, e, lignesBarre().map((l) => l.dataset.cle ?? ""));
    majSelection();
    if (surSelection) return;
    state.pickedAlias = h.alias;
    state.pickedRdp = null;
    for (const n of $("host-list").querySelectorAll(".host.picked")) n.classList.remove("picked");
    el.classList.add("picked");
  });
  el.addEventListener("dblclick", () => openSession(h));
  el.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    openHostMenu(h, e as MouseEvent);
  });
  rendreAtteignableAuClavier(el, cle, () => void openSession(h), (p) =>
    openHostMenu(h, p as MouseEvent));
  makeHostDraggable(el, cle);
  lignes.set(cle, { el, maj });
  return el;
}

/** Une ligne de bureau RDP enregistré, déplaçable. */
function rdpHostElement(h: RdpHostT, ctx: ContexteLignes): HTMLElement {
  const el = document.createElement("div");
  el.className = "host";
  el.innerHTML = `<span class="avatar rdp"><span class="ini logo"></span><span class="dot"></span></span><span class="info"><div class="alias"></div><div class="meta"></div></span>`;
  (el.querySelector(".ini") as HTMLElement).innerHTML = ic("monitor");
  const dotRdp = el.querySelector(".dot") as HTMLElement;
  const cle = `rdp:${h.id}`;
  const maj = (c: ContexteLignes) => {
    // L'état de ses sessions, pas leur présence : une session coupée par le
    // serveur reste dans la table et ne doit pas laisser l'hôte « connecté ».
    dotRdp.className = classesPastille(etatBureau(h.id) || undefined, cle, c.maintenant);
    dotRdp.title = titreSante(cle, c.maintenant);
  };
  maj(ctx);
  el.querySelector(".alias")!.textContent = h.name;
  // Un bureau VNC se lit comme tel dans la liste ; l'utilisateur y est
  // facultatif, on ne montre pas un « @ » orphelin.
  const sansPort = `${h.protocole === "vnc" ? "VNC · " : ""}${h.user ? `${h.user}@` : ""}${h.host}`;
  const meta = `${sansPort}:${h.port}`;
  remplirMeta(el.querySelector(".meta")!, sansPort, h.port);
  el.title = `${h.name} · ${meta} — ${gestesLigne()}`;
  if (h.id === state.pickedRdp) el.classList.add("picked");
  el.addEventListener("click", (e) => {
    const surSelection = cliquer(cle, e, lignesBarre().map((l) => l.dataset.cle ?? ""));
    majSelection();
    if (surSelection) return;
    state.pickedRdp = h.id;
    state.pickedAlias = null;
    for (const n of $("host-list").querySelectorAll(".host.picked")) n.classList.remove("picked");
    el.classList.add("picked");
  });
  el.addEventListener("dblclick", () => ouvrirBureau(h));
  el.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    openRdpMenu(h, e as MouseEvent);
  });
  rendreAtteignableAuClavier(el, cle, () => ouvrirBureau(h), (p) =>
    openRdpMenu(h, p as MouseEvent));
  makeHostDraggable(el, cle);
  lignes.set(cle, { el, maj });
  return el;
}

function makeHostDraggable(el: HTMLElement, cle: string) {
  el.draggable = true;
  el.addEventListener("dragstart", (e) => {
    el.classList.add("dragging");
    e.dataTransfer?.setData("text/avash-host", JSON.stringify(cibles(cle)));
    if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
  });
  el.addEventListener("dragend", () => el.classList.remove("dragging"));
}

/** Rend un élément « cible de dépôt » pour ranger un hôte dans `folder`. */
export function setupFolderDrop(el: HTMLElement, folder: string, hover = true) {
  // La zone racine (#host-list, hover = false) couvre toute la liste, et les
  // événements des lignes `.host` y remontent : relâcher un hôte sur une ligne
  // le renverrait à la racine. À la racine, on n'accepte donc que le vide hors
  // de toute ligne (`.host-empty` reste une cible légitime). Les `.folder-row`
  // ont leur propre écouteur (hover = true) et stoppent la propagation.
  const surLigne = (e: Event) =>
    !hover && (e.target as HTMLElement | null)?.closest(".host, .folder-row") != null;
  el.addEventListener("dragover", (e) => {
    if (!e.dataTransfer?.types.includes("text/avash-host")) return;
    // Pas de preventDefault sur une ligne : le curseur affiche « interdit ».
    if (surLigne(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "move";
    if (hover) el.classList.add("drop-hover");
  });
  el.addEventListener("dragleave", () => el.classList.remove("drop-hover"));
  el.addEventListener("drop", (e) => {
    if (surLigne(e)) return;
    e.preventDefault();
    e.stopPropagation();
    el.classList.remove("drop-hover");
    const raw = e.dataTransfer?.getData("text/avash-host");
    if (!raw) return;
    try {
      const cles = JSON.parse(raw) as unknown;
      if (Array.isArray(cles)) void rangerHotes(cles.filter((c): c is string => typeof c === "string" && estHote(c)), folder);
    } catch {
      /* charge utile invalide */
    }
  });
}

/** En-tête de dossier (chevron, icône, nom, compteur), repliable, cible de dépôt. */
function folderRow(node: TreeNode, depth: number, branche: string): HTMLElement {
  const row = document.createElement("div");
  row.className = "folder-row";
  row.style.setProperty("--depth", String(depth));
  const collapsed = collapsedFolders.has(node.path);
  row.innerHTML = `<span class="branche" aria-hidden="true"></span><span class="chev"></span><span class="fic">${ic("folder")}</span><span class="fname"></span><span class="fprot" hidden></span><span class="fmal"></span><span class="fcount"></span>`;
  row.querySelector(".branche")!.textContent = branche;
  row.classList.add(teinteDossier(node.path));
  row.querySelector(".chev")!.textContent = collapsed ? "▸" : "▾";
  row.querySelector(".fname")!.textContent = node.name;
  row.querySelector(".fcount")!.textContent = String(folderNodeCount(node));
  row.title = `${node.path} — ${t("dossier-gestes")}`;
  if (dossierProtege(node.path)) {
    const marque = row.querySelector<HTMLElement>(".fprot")!;
    marque.hidden = false;
    marque.innerHTML = ic("cadenas");
    marque.title = t("dossier-protege");
    marque.setAttribute("role", "img");
    marque.setAttribute("aria-label", t("dossier-protege"));
  }
  const deplier = () => {
    if (collapsedFolders.has(node.path)) collapsedFolders.delete(node.path);
    else collapsedFolders.add(node.path);
    saveCollapsed();
    renderHosts();
  };
  row.addEventListener("click", () => {
    deplier();
    // Le tableau, s'il est affiché, suit le dossier choisi.
    if (accueilVisible()) rendreEcranHotes(node.path);
  });
  row.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    openFolderMenu(node.path, e as MouseEvent);
  });
  rendreAtteignableAuClavier(
    row,
    `dossier:${node.path}`,
    () => row.click(),
    (p) => openFolderMenu(node.path, p as MouseEvent),
  );
  row.setAttribute("aria-expanded", String(!collapsed));
  setupFolderDrop(row, node.path);
  // Seul le nombre d'injoignables varie sans que la liste change.
  const maj = () => {
    const n = [
      ...state.hosts.map((h) => [`ssh:${h.alias}`, h.folder ?? ""]),
      ...state.rdpHosts.map((h) => [`rdp:${h.id}`, h.folder ?? ""]),
    ].filter(([cle, d]) => (d === node.path || d.startsWith(`${node.path}/`)) && state.sante.get(cle)?.etat === "injoignable").length;
    const mal = row.querySelector<HTMLElement>(".fmal")!;
    mal.textContent = n > 0 ? `${n} ✗` : "";
    mal.title = n > 0 ? tTexte(pluriel(n) ? "dossier-injoignables" : "dossier-injoignable", { n }) : "";
  };
  maj();
  lignes.set(`dossier:${node.path}`, { el: row, maj });
  return row;
}

function itemName(it: TreeItem): string {
  return it.kind === "ssh" ? it.ssh.alias : it.rdp.name;
}

/** Rend récursivement un nœud : sous-dossiers (triés) puis hôtes. */
function renderNode(node: TreeNode, container: HTMLElement, depth: number, ctx: ContexteLignes, amont = "") {
  const subs = [...node.children.values()].sort((a, b) => a.name.localeCompare(b.name));
  for (const [i, sub] of subs.entries()) {
    const dernier = i === subs.length - 1 && node.items.length === 0;
    container.appendChild(folderRow(sub, depth, `${amont}${dernier ? "└─" : "├─"}`));
    if (!collapsedFolders.has(sub.path)) renderNode(sub, container, depth + 1, ctx, `${amont}${dernier ? "  " : "│ "}`);
  }
  const items = [...node.items].sort((a, b) => itemName(a).localeCompare(itemName(b)));
  for (const it of items) {
    const el = it.kind === "ssh" ? sshHostElement(it.ssh, ctx) : rdpHostElement(it.rdp, ctx);
    el.style.setProperty("--depth", String(depth));
    container.appendChild(el);
  }
}

/** Reconstruit la liste : réservé aux changements de structure (hôtes chargés,
 *  recherche, tag, dossier replié, langue). Un changement d'état passe par
 *  `rafraichirLignes`. */
export function renderHosts() {
  const list = $("host-list");
  // AVANT le vidage, impérativement : `innerHTML = ""` met scrollHeight à 0 et
  // le moteur borne aussitôt scrollTop, si bien qu'une lecture faite ensuite
  // rend toujours 0 : la liste sauterait au sommet pendant qu'on la fait
  // défiler.
  const defilement = list.scrollTop;
  // Même raison pour le focus : la ligne focalisée est sur le point d'être
  // détruite, et le focus retomberait sur <body>. On note laquelle, pour la
  // retrouver après reconstruction.
  const focalisee = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>(
    "#host-list [data-cle]",
  )?.dataset.cle;
  list.innerHTML = "";
  lignes.clear();
  const ctx = contexteLignes();
  // Une configuration illisible ne se confond pas avec une configuration vide :
  // le bandeau reste en tête de liste tant que la lecture échoue.
  for (const [erreur, cle] of [[erreurConfigSsh, "config-ssh-illisible"], [erreurRdpYaml, "rdp-yaml-illisible"]] as const) {
    if (!erreur) continue;
    const bandeau = document.createElement("div");
    bandeau.className = "host-empty host-erreur";
    bandeau.setAttribute("role", "alert");
    const p = document.createElement("p");
    p.textContent = tTexte(cle, { e: messageCoeur(erreur) });
    bandeau.appendChild(p);
    list.appendChild(bandeau);
  }
  // L'étiquette qui filtrait n'existe plus : sa barre a pu disparaître avec elle.
  if (state.tagFilter !== null && !allTags(state.hosts).includes(state.tagFilter)) state.tagFilter = null;
  renderTagBar();
  const filtering = state.tagFilter !== null;
  const sshShown = filterHosts(state.hosts, "", state.tagFilter);
  // Un bureau RDP ne porte pas de tag : filtrer par tag les écarte tous, de la
  // liste comme du compteur.
  const rdpShown = filtering ? [] : state.rdpHosts;
  $("host-count").textContent = String(sshShown.length + rdpShown.length);

  if (filtering) {
    // Recherche/filtre : liste plate, sans dossiers (on cherche, on ne range pas).
    for (const h of sshShown) list.appendChild(sshHostElement(h, ctx));
    for (const h of rdpShown) list.appendChild(rdpHostElement(h, ctx));
  } else {
    renderNode(buildTree(), list, 0, ctx);
  }

  if (state.hosts.length === 0 && state.rdpHosts.length === 0 && !erreurConfigSsh && !erreurRdpYaml) {
    const empty = document.createElement("div");
    empty.className = "host-empty";
    empty.innerHTML =
      `<p>${t("hotes-aucun-config")}</p>` +
      `<p class="sub">${t("hotes-aucun-conseil")}</p>`;
    list.appendChild(empty);
  } else if (filtering && sshShown.length + rdpShown.length === 0) {
    const empty = document.createElement("div");
    empty.className = "host-empty";
    const critere = `${t("hotes-tag")} ${state.tagFilter ?? ""}`;
    // textContent : le critère s'affiche tel quel, sans être interprété en HTML.
    const p = document.createElement("p");
    p.textContent = tTexte("hotes-aucun-correspond", { critere });
    empty.appendChild(p);
    list.appendChild(empty);
  }
  // Filtrer par tag écarte tous les bureaux RDP (ils n'en portent pas) : une
  // note le dit, pour que cela ne se lise pas comme une perte de données.
  if (state.tagFilter !== null && state.rdpHosts.length > 0) {
    const note = document.createElement("div");
    note.className = "host-empty";
    note.innerHTML =
      `<p class="sub">${t(pluriel(state.rdpHosts.length) ? "hotes-bureaux-masques" : "hotes-bureau-masque", { n: state.rdpHosts.length })}</p>`;
    list.appendChild(note);
  }
  // Ce qu'Avash ne lit pas comme `ssh` : une note sobre par disposition, une
  // fois, sous la liste.
  const { directives_ignorees, inclus_illisibles, ports_en_lettres } = avertissementsConfig;
  const desHotes = state.hosts.length > 0;
  for (const [actif, classe, cle, noms] of [
    // Celles-ci valent même sans hôte : elles peuvent expliquer qu'il en manque.
    [inclus_illisibles.length > 0, "host-note-inclus", "hotes-inclus-illisibles", inclus_illisibles],
    [avertissementsConfig.marque_d_ordre, "host-note-marque", "hotes-marque-d-ordre", []],
    [ports_en_lettres.length > 0 && desHotes, "host-note-ports", "hotes-ports-en-lettres", ports_en_lettres],
    [avertissementsConfig.blocs_match && desHotes, "host-note-match", "hotes-match-ignore", []],
    [avertissementsConfig.include_sous_un_hote && desHotes, "host-note-include", "hotes-include-sous-hote", []],
    [directives_ignorees.length > 0 && desHotes, "host-note-directives", "hotes-directives-ignorees", directives_ignorees],
    [avertissementsConfig.configuration_commune && desHotes, "host-note-commune", "hotes-configuration-commune", []],
  ] as const) {
    if (!actif) continue;
    const note = document.createElement("div");
    note.className = `host-empty ${classe}`;
    note.setAttribute("role", "note");
    const p = document.createElement("p");
    p.className = "sub";
    p.textContent = tTexte(cle, { noms: noms.join(", ") });
    note.appendChild(p);
    list.appendChild(note);
  }
  list.scrollTop = defilement;
  if (focalisee !== undefined) {
    list.querySelector<HTMLElement>(`[data-cle="${CSS.escape(focalisee)}"]`)?.focus();
  }
  majTabulation();
  // Un hôte masqué par le filtre reste choisi ; un hôte disparu, non.
  garderExistants((cle) => cle.startsWith("rdp:")
    ? state.rdpHosts.some((h) => h.id === cle.slice(4))
    : state.hosts.some((h) => h.alias === cle.slice(4)));
  majSelection();
  marquerDossier();
}

type SessionState = "connecting" | "live" | "closed";

/**
 * Reflète l'état d'une session sur son onglet.
 *
 * Sans ce retour, l'utilisateur ne distingue pas « ça charge » de
 * « c'est mort » : dans les deux cas le terminal ne bouge pas.
 */
function setSessionState(id: number, st: SessionState) {
  const s = state.sessions.get(id);
  if (!s) return;
  // L'état vit dans la session : la barre latérale le lit là, pas dans les
  // classes CSS de l'onglet.
  s.etat = st;
  if (st !== "closed") s.coupee = false;
  // Ce que la barre de sécurité savait vaut pour la poignée de main
  // précédente : sans cette remise à zéro, une reconnexion (après « oublier la
  // clé », par exemple) afficherait un instant l'ancienne empreinte et « clé
  // connue », le temps que le cœur réponde.
  s.securite = undefined;
  const dot = s.tab.querySelector(".state") as HTMLElement | null;
  if (dot) dot.className = `state ${st}`;
  s.tab.classList.toggle("dead", st === "closed");
  direEtat(s.tab, st, s.coupee === true);
  if (st === "live" && !sansHoteDistant(s) && state.hosts.some((h) => h.alias === s.alias)) {
    noterUsage(`ssh:${s.alias}`);
    rendreEcranHotes();
  }
  if (st === "live" && !s.serie) {
    // Un shell du poste n'a pas de poignée de main à relever, mais il a une
    // taille.
    if (!s.local) void releverSecurite(s);
    envoyerTailleManquee(s);
  }
  majReperesJournal();
  rafraichirLignes([`ssh:${s.alias}`]);
  sftpSyncButton();
  setTitlebar();
}

/** L'état d'un onglet en toutes lettres ; redit quand la langue change. */
function direEtat(tab: HTMLElement, etat: SessionState, coupee: boolean, aVerifier = false): void {
  const dot = tab.querySelector<HTMLElement>(".state");
  if (dot) {
    dot.title =
      etat === "connecting" ? t("session-connexion-en-cours") : etat === "live" ? t("session-connectee") : t(coupee ? "session-coupee" : "session-terminee");
  }
  poserMot(tab, etat === "closed" ? t(coupee ? "session-mot-coupee" : "session-mot-terminee") : aVerifier ? t("session-mot-a-verifier") : "");
}

/** Une clé d'hôte, la sienne ou celle d'un rebond, vient d'être apprise. */
const premierContact = (s: Session): boolean =>
  s.securite?.cle_hote === "premier-contact" || (s.securite?.rebonds_premier_contact?.length ?? 0) > 0;

/** Ce qu'une session demande de savoir, en un mot dans la liste : rien quand
 *  tout va bien. */
function poserMot(tab: HTMLElement, mot: string): void {
  const el = tab.querySelector(".mot");
  if (el) el.textContent = mot;
}

/** Le terminal a pu changer de taille pendant la connexion : son premier
 *  ajustement suit d'une image l'appel à `pty_open`, et le `pty_resize` qu'il
 *  déclenche est refusé tant que la session n'existe pas côté cœur. Le shell
 *  resterait à la taille d'ouverture (80×24) dans un terminal plus grand, et
 *  ConPTY, qui place ses redessins en coordonnées absolues, les écrirait sur
 *  d'autres lignes que celles d'xterm. */
function envoyerTailleManquee(s: Session): void {
  const { cols, rows } = s.term;
  if (s.tailleCoeur?.cols === cols && s.tailleCoeur.rows === rows) return;
  invoke("pty_resize", { id: s.id, cols, rows }).then(() => (s.tailleCoeur = { cols, rows }), () => {});
}

/** Demande au cœur ce que la poignée de main a établi, pour la barre d'état.
 *  Un échec ne casse rien : la barre reste sur « Connectée », sans détail. */
async function releverSecurite(s: Session): Promise<void> {
  try {
    s.securite = await invoke<SecuriteSession | null>("session_securite", { id: s.id });
  } catch {
    s.securite = null;
  }
  if (s.etat === "live") direEtat(s.tab, "live", false, premierContact(s));
  if (s.securite?.mot_de_passe_perime) notify(tTexte("mdp-perime", { hote: libelleSur(s.alias) }), "info");
  setTitlebar();
}

/** Retient le moteur de rendu du terminal et le confie au diagnostic.
 *
 *  Le repli WebGL → DOM est silencieux. Sous WebKitGTK sans compositing
 *  (`main.rs`), le WebGL est relu en mémoire centrale à chaque image et peut
 *  coûter plus que le DOM : savoir lequel tourne aide à diagnostiquer une
 *  lenteur. */
function noterRendu(rendu: "webgl" | "dom"): void {
  state.rendu = rendu;
  invoke("diagnostic_noter_rendu", { rendu }).catch(() => {});
}

/** Le terminal peut-il passer par WebGL ? Demandé au processus à chaque onglet
 *  (`terminal_webgl_permis`) : sous Linux, le compositing de WebKitGTK est
 *  coupé par défaut, et un canevas WebGL est alors relu du GPU à chaque image,
 *  ce qui peut retarder la frappe de plusieurs secondes. Seul un « non » explicite écarte WebGL. */
function terminalWebglPermis(): Promise<boolean> {
  return invoke<boolean>("terminal_webgl_permis").then((v) => v !== false, () => true);
}

/** Crée l'onglet et le terminal. La connexion elle-même est faite par l'appelant. */
/** `genre` : l'onglet n'a pas d'hôte derrière lui (console série ou shell du
 *  poste). Il le sait dès sa création : ni le dossier d'un hôte de même
 *  libellé, ni la mémoire des onglets ne le prennent pour sa session. */
async function newSessionShell(label: string, derriere = false, genre?: "serie" | "local") {
  // xterm.js vit hors du paquet principal (voir xterm-charge.ts) : déjà là
  // après le premier terminal, ou déjà en route depuis l'accueil. La graisse
  // grasse de la police vient avec lui : le rendu WebGL met les
  // glyphes en cache, un gras dessiné avec la police de repli le resterait.
  const [{ Terminal, FitAddon, WebglAddon, SearchAddon, SerializeAddon, WebLinksAddon }, , webglAutorise] = await Promise.all([chargerXterm(), ensureGrasseChargee(), terminalWebglPermis()]);
  const id = state.nextId++;
  const term = new Terminal({
    theme: terminalTheme(),
    fontFamily: FONT_STACK,
    // Taille entière : une valeur fractionnaire donne un rendu flou.
    fontSize: state.terminalFontSize,
    lineHeight: 1.25,
    letterSpacing: 0,
    fontWeight: "400",
    fontWeightBold: "600",
    // xterm ne suit pas `prefers-reduced-motion` de lui-même : le curseur ne
    // clignote pas quand le système demande moins d'animations.
    cursorBlink: !window.matchMedia("(prefers-reduced-motion: reduce)").matches,
    cursorStyle: "bar",
    cursorWidth: 2,
    // Réglable dans Paramètres.
    scrollback: historiqueTerminal(),
    // Arbre d'accessibilité d'xterm, sur réglage (Paramètres) : sans lui, un
    // lecteur d'écran ne lit rien du terminal.
    screenReaderMode: lecteurEcran(),
    allowProposedApi: true,
    // Marge intérieure : du texte collé au bord se lit mal.
    // (xterm n'a pas d'option de padding, on le fait en CSS sur le container.)
    drawBoldTextInBrightColors: false,
    minimumContrastRatio: 1.5,
    // Hyperliens OSC 8 (`ls --hyperlink`, gcc, systemd) : xterm les active
    // d'office, par un confirm() natif en anglais puis window.open, hors de la
    // liste blanche de Rust. Même porte que les liens repérés dans le texte,
    // mais la destination se montre : au survol (infobulle), et dans une
    // confirmation quand le texte cliqué n'est pas l'adresse (lien-terminal.ts).
    linkHandler: {
      activate: (_e, uri, range) => {
        void activerLien(uri, texteAffiche(term, range), {
          confirmer: (adresse) =>
            askConfirm(t("lien-ouvrir-question") + "\n\n" + t("lien-ouvrir-detail"), {
              ok: t("lien-ouvrir"),
              danger: false,
              apercu: adresse,
            }),
          ouvrir: (adresse) => { invoke("open_external", { url: adresse }).catch(() => {}); },
        });
      },
      hover: (_e, uri) => {
        const c = term.element?.parentElement;
        if (c) c.title = libelleSur(uri);
      },
      leave: () => term.element?.parentElement?.removeAttribute("title"),
      allowNonHttpProtocols: false,
    },
  });
  const fit = new FitAddon();
  term.loadAddon(fit);

  // Onglet
  const tabs = $("tabs");
  tabs.querySelector(".no-session")?.remove();
  const tab = document.createElement("div");
  tab.className = "tab active";
  tab.innerHTML = `<span class="state" title="${t("session-connexion")}"></span><span class="label"></span><span class="mot"></span><span class="close">✕</span>`;
  tab.classList.add(teinteDossier(state.hosts.find((h) => h.alias === label)?.folder ?? ""));
  // Sans contrôle de direction : un alias portant U+202E réordonnerait le
  // libellé.
  tab.querySelector(".label")!.textContent = libelleSur(label);
  tab.addEventListener("click", () => focusSession(id));
  tab.querySelector(".close")!.addEventListener("click", (e) => {
    e.stopPropagation();
    void fermerOnglet({ kind: "ssh", id }); // confirmée si la session vit
  });
  tabs.querySelectorAll(".tab").forEach((t) => t.classList.remove("active"));
  tabs.appendChild(tab);
  // Avant la connexion : son premier `journal-etat` trouve le voyant posé.
  poserVoyant(id, tab);

  // Zone terminal : un container par session, hidden si inactif
  const avant = devant();
  if (!derriere) quitterPleinEcran();
  montrerAccueil(false);
  const container = document.createElement("div");
  container.className = "xterm-container";
  container.style.position = "absolute";
  // Marge un peu plus généreuse à gauche : le texte collé au bord se lit mal.
  container.style.inset = "10px 8px 6px 14px";
  $("terminal").appendChild(container);
  term.open(container);
  // Les <style> de xterm sont refusés par la CSP (nonce de Tauri) : sans ce
  // relais, le rendu DOM de Linux perd sa police (voir styles-xterm.ts).
  if (term.element) refleterStylesXterm(term.element);
  // Collage natif (Maj+Inser, clic du milieu, menu du système) : par la même
  // décision que Ctrl+Maj+V, confirmation comprise, jamais droit au PTY.
  intercepterCollageNatif(container, term);

  // Rendu GPU : nettement plus net et plus fluide que le rendu DOM.
  // On replie si le contexte WebGL est indisponible (machine virtuelle, pilote
  // graphique limité) : mieux vaut un rendu moins beau qu'un terminal qui
  // refuse de s'ouvrir. Le moteur retenu est noté pour le diagnostic.
  // Pas de WebGL non plus quand le processus le déconseille (compositing de
  // WebKitGTK coupé, voir `terminalWebglPermis`).
  let rendu: "webgl" | "dom" = "dom";
  if (webglAutorise) try {
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => {
      webgl.dispose();
      noterRendu("dom");
    });
    term.loadAddon(webgl);
    rendu = "webgl";
  } catch {
    /* rendu DOM par défaut */
  }
  if (state.rendu === null) noterRendu(rendu);

  const search = new SearchAddon();
  term.loadAddon(search);
  const serialiser = new SerializeAddon();
  term.loadAddon(serialiser);
  // Liens cliquables : ouverts dans le navigateur du système, jamais dans la
  // webview (qui a accès à invoke).
  term.loadAddon(
    new WebLinksAddon((_e, uri) => {
      invoke("open_external", { url: uri }).catch(() => {});
    }),
  );

  // Copier/coller : Ctrl+Shift+C copie la sélection, Ctrl+Shift+V colle.
  // On n'intercepte QUE ces combinaisons ; tout le reste (dont Ctrl+C
  // d'interruption) part au shell distant.
  term.attachCustomKeyEventHandler((e) => {
    // Alt+F4 ferme la fenêtre sous Windows, où xterm l'enverrait au serveur.
    if (e.key === "F4" && e.altKey && !e.ctrlKey && estWindows()) return false;
    // Une fenêtre ouverte par-dessus le terminal (enregistrements, tunnels,
    // confirmation…) ne lui prend pas toujours le focus : les frappes, Échap
    // compris, partiraient au shell DERRIÈRE la fenêtre. Tant qu'un calque est
    // ouvert, le terminal n'envoie rien, quel que soit le type d'événement, et
    // la touche remonte aux écouteurs de la fenêtre.
    if (calqueOuvert()) return false;
    if (e.type !== "keydown") return true;
    // Raccourcis de l'application : `false` et xterm n'envoie rien au shell, la
    // touche remonte aux écouteurs de la fenêtre. Ctrl+B (préfixe de tmux) et
    // Ctrl+K (kill-line) restent au shell : dans un terminal, le panneau SFTP
    // et la palette passent à Ctrl+Maj+B et Ctrl+Maj+K (décision dans
    // `estRaccourciApplicatif`).
    if (estRaccourciApplicatif(e)) {
      // Sans cela, Ctrl+Tab ferait sortir le focus du terminal quand il n'y a
      // pas d'autre onglet où aller.
      if (estTab(e)) e.preventDefault();
      return false;
    }
    // Ctrl+C et Ctrl+V comme dans Windows Terminal, si l'option est active
    // (d'office sous Windows) : Ctrl+C copie la sélection et l'efface, et
    // sans sélection part au shell (interruption) ; Ctrl+V colle. L'action
    // par défaut est empêchée, comme pour Ctrl+Maj+V : WebView2 collerait
    // sinon une seconde fois.
    const geste = gesteCopierCollerCtrl(e, ctrlCopierColler(estWindows()), term.hasSelection());
    if (geste === "copier") {
      e.preventDefault();
      copierSelection(term.getSelection());
      term.clearSelection();
      return false;
    }
    if (geste === "coller") {
      e.preventDefault();
      void collerPressePapiers(term);
      return false;
    }
    const mod = e.ctrlKey && e.shiftKey;
    if (mod && e.code === "KeyC") {
      const sel = term.getSelection();
      // Copie de la sélection du terminal : un rejet reste muet à dessein, le
      // geste est répétable et sans conséquence (contrairement à une clé
      // publique collée dans authorized_keys).
      copierSelection(sel);
      return false;
    }
    if (mod && e.code === "KeyV") {
      // L'action par défaut est empêchée : WebView2 y voit « coller en texte
      // brut » et ferait son propre collage natif, en double de
      // l'interception. La lecture par le plugin est le seul chemin.
      e.preventDefault();
      void collerPressePapiers(term);
      return false;
    }
    if (mod && e.code === "KeyF") {
      openTermSearch(id);
      return false;
    }
    // Ctrl +/- / 0 : zoom de police, comme un navigateur.
    if (e.ctrlKey && (e.code === "Equal" || e.code === "NumpadAdd")) {
      setFontSize(state.terminalFontSize + 1);
      return false;
    }
    if (e.ctrlKey && (e.code === "Minus" || e.code === "NumpadSubtract")) {
      setFontSize(state.terminalFontSize - 1);
      return false;
    }
    if (e.ctrlKey && e.code === "Digit0") {
      setFontSize(14);
      return false;
    }
    return true;
  });

  // Second verrou du même défaut : le filtre des touches ne voit que le
  // clavier. Sous WebView2, un caractère imprimable arrive par l'événement
  // `input` du champ caché de xterm, comme une saisie IME, et passerait donc
  // quand même au shell derrière la fenêtre. On l'arrête à la source, en
  // phase de capture, avant l'écouteur de xterm. Pas dans `onData` : il porte aussi les réponses du
  // terminal aux requêtes du shell (position du curseur, attributs), qu'une
  // fenêtre ouverte n'a pas à faire perdre.
  for (const type of ["beforeinput", "input", "compositionstart"] as const) {
    container.addEventListener(type, (e) => {
      if (!calqueOuvert()) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.target instanceof HTMLTextAreaElement) e.target.value = "";
    }, true);
  }

  term.onData((data) => {
    // Session terminée : Entrée relance la connexion, le reste est ignoré
    // (l'écrire au backend ne ferait qu'afficher « Session inconnue »).
    if (s.closed) {
      if (data === "\r" && s.reconnect) void s.reconnect();
      return;
    }
    // Pendant la connexion, la session n'est pas encore inscrite côté cœur :
    // `pty_write` serait refusé (« Session inconnue ») à chaque frappe. Rien ne
    // part avant que le shell existe ; les identifiants se demandent dans une
    // boîte, jamais dans le terminal.
    if (s.etat === "connecting") return;
    s.capteur?.frappe(data);
    s.ecrire(data);
  });
  // Le shell distant n'a besoin que de la taille finale : on attend une
  // courte accalmie avant de la lui envoyer (un SIGWINCH par image le
  // ferait redessiner son invite en boucle).
  let resizeTimer = 0;
  term.onResize(({ cols, rows }) => {
    clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(() => {
      // Refusé tant que `pty_open` n'a pas répondu (« Session inconnue ») :
      // `setSessionState` renvoie la taille quand la session devient vivante.
      invoke("pty_resize", { id, cols, rows }).then(() => (s.tailleCoeur = { cols, rows }), () => {});
    }, 60);
  });

  const s: Session = { id, alias: label, term, fit, tab, search, serialiser, closed: false, etat: "connecting", reconnect: null, sftpPath: "",
    ecrire: creerEcrivainOrdonne(
      (data, secret) => invoke("pty_write", secret ? { id, data, secret: true } : { id, data }),
      (e) => term.write(`\r\n⚠️ ${nettoyerPourTerminal(tTexte("ecriture-impossible", { e: messageCoeur(e) }))}\r\n`),
    ) };
  if (genre) s[genre] = true;
  s.capteur = brancherJournal(s, term);
  if (!genre) s.dossier = state.hosts.find((h) => h.alias === label)?.folder;
  state.sessions.set(id, s);
  // Le nouvel onglet prend la place de l'actif (ou son volet, en vue
  // partagée) ; la vue cache le reste, bureaux RDP compris : leur conteneur
  // est absolu (inset:0) et déborderait dans la marge du terminal.
  const precedent = ongletActif();
  if (state.active !== id) $("term-search").classList.remove("open");
  state.active = id;
  majMemoireOnglets();
  surFocus({ kind: "ssh", id }, precedent);
  appliquerVue();
  for (const r of rdpSessions.values()) r.tab.classList.remove("active");
  if (derriere) avant.remettre();
  else focusTerminal(s);
  return { id, term, session: s };
}

/**
 * Avertit dans le terminal si l'écoute des événements a échoué : sans elle,
 * la session s'ouvre mais rien ne s'affichera jamais.
 */
function warnIfDeaf(term: Terminal) {
  if (!ptyListenError) return;
  term.write(
    `\x1b[33m⚠️  ${t("pty-sourd-1")}\r\n` +
      `   ${t("pty-sourd-2")}\r\n` +
      `   ${tTexte("pty-sourd-detail", { e: ptyListenError })}\x1b[0m\r\n\r\n`,
  );
}

/** L'onglet s'est fermé juste avant que le cœur n'inscrive la connexion : il n'en
 *  a rien su, et elle resterait ouverte sans onglet. Elle se ferme ici. */
function sansOnglet(id: number): boolean {
  if (state.sessions.has(id)) return false;
  invoke("pty_close", { id }).catch(() => {});
  return true;
}

/** Ouvre un port série du poste dans un onglet de terminal. */
export async function openSerie(cible: { chemin: string; vitesse: number }) {
  await ensureFontLoaded();
  const { id, term, session } = await newSessionShell(cible.chemin, false, "serie");
  sftpSyncButton();
  warnIfDeaf(term);
  const connecter = async () => {
    session.closed = false;
    setSessionState(id, "connecting");
    // Le chemin et surtout la description du port série viennent du descripteur
    // USB du périphérique branché : du texte que l'utilisateur n'a pas écrit.
    term.write(`\x1b[90m${nettoyerPourTerminal(tTexte("connexion-a", { cible: `${cible.chemin} @ ${cible.vitesse}` }))}\x1b[0m\r\n`);
    try {
      const label = await invoke<string>("serie_open", { id, chemin: cible.chemin, vitesse: cible.vitesse });
      if (sansOnglet(id)) return;
      session.alias = label;
      session.tab.querySelector(".label")!.textContent = libelleSur(label);
      setSessionState(id, "live");
    } catch (e) {
      // « echec-connexion » (variable {e}), comme le chemin SSH : le message du
      // cœur (port occupé, chemin absent, droits) reste visible.
      term.write(`\r\n\x1b[31m${nettoyerPourTerminal(tTexte("echec-connexion", { e: messageCoeur(e) }))}\x1b[0m\r\n`);
      session.closed = true;
      setSessionState(id, "closed");
      throw e;
    }
  };
  // Entrée sur un onglet mort relance `connecter`, dont l'échec est déjà écrit
  // dans le terminal : la promesse rejetée est absorbée. Le premier appel, lui,
  // rejette : le formulaire de connexion directe en a besoin.
  session.reconnect = () => connecter().catch(() => {});
  await connecter();
}

/** Un shell du poste, tel que le cœur le propose (`local_shells`). */
export type ShellLocal = { id: string; nom: string; defaut: boolean };

/**
 * Ouvre un shell du poste dans un onglet de terminal : celui que l'on a
 * choisi dans la liste du cœur, ou sans choix celui que le poste propose
 * d'abord. Le cœur ne reçoit que l'identifiant d'un shell de sa propre liste,
 * jamais un chemin ni une commande.
 */
export async function openLocal(shell?: Pick<ShellLocal, "id" | "nom">) {
  // Un shell du poste a vos droits : l'accord se donne dans une boîte native,
  // que la page ne peut pas remplir, et vaut jusqu'à la fermeture d'Avash.
  // Sans lui le cœur refuse l'ouverture ; aucun onglet n'est créé.
  let accord: boolean;
  try {
    accord = await invoke<boolean>("local_accord", { anglais: langue() === "en" });
  } catch (e) {
    notifyErreur(messageCoeur(e));
    return;
  }
  if (!accord) return;
  await ensureFontLoaded();
  // Un libellé qui porte une espace, comme celui que le cœur rendra : aucun
  // alias d'hôte ne s'y confond, même le temps de l'ouverture.
  const { id, term, session } = await newSessionShell(shell ? `${shell.nom} (local)` : t("palette-local"), false, "local");
  sftpSyncButton();
  warnIfDeaf(term);
  const lancer = async () => {
    session.closed = false;
    setSessionState(id, "connecting");
    try {
      session.tailleCoeur = { cols: term.cols, rows: term.rows };
      const label = await invoke<string>("local_open", { id, shell: shell?.id ?? null, ...session.tailleCoeur });
      if (sansOnglet(id)) return;
      session.alias = label;
      session.tab.querySelector(".label")!.textContent = libelleSur(label);
      setSessionState(id, "live");
    } catch (e) {
      term.write(`\r\n\x1b[31m${nettoyerPourTerminal(tTexte("local-echec", { e: messageCoeur(e) }))}\x1b[0m\r\n`);
      session.closed = true;
      setSessionState(id, "closed");
      throw e;
    }
  };
  // Entrée sur un onglet terminé relance le shell ; l'échec est déjà écrit
  // dans le terminal.
  session.reconnect = () => lancer().catch(() => {});
  await lancer();
}

/**
 * L'hôte « doom » de la connexion directe : un onglet de terminal sans aucune
 * connexion. Le moteur tourne dans un worker de la page (voir doom-hote.ts),
 * rien ne passe par le cœur : ni PTY, ni journal de session, ni SFTP.
 */
export async function openDoom() {
  await ensureFontLoaded();
  const { id, term, session } = await newSessionShell("doom", false, "serie");
  // Mêmes exclusions qu'un port série : pas de SFTP, pas de sonde, pas de
  // relevé de commandes. Et le clavier ne part pas au cœur, qui ne connaît
  // pas cet onglet.
  session.ecrire = () => {};
  sftpSyncButton();
  let arreter: (() => void) | null = null;
  session.aLaFermeture = () => arreter?.();
  const lancer = async () => {
    session.closed = false;
    setSessionState(id, "connecting");
    term.write(`\x1b[90m${nettoyerPourTerminal(tTexte("connexion-a", { cible: "doom" }))}\x1b[0m\r\n`);
    const { lancerDoom } = await import("./doom-hote");
    try {
      arreter = await lancerDoom({
        term,
        visible: () => !document.hidden && !!term.element && term.element.offsetParent !== null,
        couvert: calqueOuvert,
        surFin: () => {
          arreter = null;
          markClosed(session, t("session-terminee"), [], false);
        },
      });
    } catch (e) {
      // Une fin de partie pendant le chargement est déjà écrite par `surFin`.
      if (!session.closed) markClosed(session, tTexte("echec-connexion", { e: messageCoeur(e) }));
      return;
    }
    // L'onglet a pu être fermé pendant le chargement.
    if (!state.sessions.has(id)) {
      arreter();
      return;
    }
    setSessionState(id, "live");
  };
  session.reconnect = lancer;
  await lancer();
}

/** Ouvre une session sur un hôte déclaré dans ~/.ssh/config. */
export async function openSession(h: Host, derriere = false) {
  await ensureFontLoaded();
  const { session } = await newSessionShell(h.alias, derriere);
  warnIfDeaf(session.term);
  // La fiche a pu changer depuis : la boîte de mot de passe et le trousseau
  // suivent celle d'aujourd'hui, comme le natif qui relit la configuration.
  session.reconnect = () => connectByAlias(session, state.hosts.find((x) => x.alias === session.alias) ?? h);
  await connectByAlias(session, h);
}

/**
 * Connecte (ou reconnecte) un onglet existant à un hôte de `~/.ssh/config`.
 * Le même id est réutilisé : le backend remplace l'ancienne session.
 */
async function connectByAlias(s: Session, h: Host) {
  const { id, term } = s;
  s.closed = false;
  setSessionState(id, "connecting");
  // Composée par `etiquetteHote`, qui neutralise les caractères de contrôle :
  // ces trois champs viennent de ~/.ssh/config, qu'un autre outil a pu piéger,
  // et l'étiquette part à la fois dans le terminal et dans la modale de mot de
  // passe.
  const label = etiquetteHote(h);

  // Le mot de passe n'est demandé que si le serveur le réclame, comme le
  // fait OpenSSH : jamais avant la connexion, donc ni pour un serveur éteint
  // ni avant l'empreinte du premier contact. Le mot de passe mémorisé au
  // trousseau sert d'office (`pty_open` le lit quand aucune saisie n'est
  // passée).
  let password: string | null = null;
  let rememberAsked = false;

  term.write(`\x1b[90m${nettoyerPourTerminal(tTexte("connexion-a", { cible: label }))}\x1b[0m\r\n`);

  // Trois mots de passe refusés au plus. La clé d'hôte oubliée puis réapprise
  // n'en fait pas partie, sinon le troisième mot de passe saisi ne serait
  // jamais essayé. Elle ne se réapprend qu'une fois : un serveur dont la clé
  // change encore s'arrête là.
  let refuses = 0;
  let cleReapprise = false;
  for (;;) {
    // L'onglet a pu être fermé pendant qu'on attendait : sans cette garde, la
    // boucle continuerait pour lui (modale de mot de passe, session SSH
    // établie puis jetée, écriture dans un Terminal détruit).
    if (!state.sessions.has(id)) return;
    try {
      s.tailleCoeur = { cols: term.cols, rows: term.rows };
      await invoke("pty_open", { id, alias: h.alias, password, ...s.tailleCoeur });
      if (sansOnglet(id)) return;
      setSessionState(id, "live");
      // On ne mémorise qu'après une connexion RÉUSSIE : enregistrer un mot
      // de passe refusé le ferait redemander à chaque fois sans jamais
      // marcher, et l'utilisateur ne saurait pas d'où vient l'échec.
      if (password && rememberAsked) {
        await invoke("password_save", {
          alias: h.alias,
          addr: h.hostname ?? h.alias,
          port: h.port,
          user: h.user ?? null,
          password,
        }).catch((e) => term.write(`\r\n\x1b[33m⚠️ ${nettoyerPourTerminal(tTexte("memorisation-impossible", { e: messageCoeur(e) }))}\x1b[0m\r\n`));
      }
      return;
    } catch (e) {
      const msg = String(e);
      if (isHostKeyChanged(msg)) {
        // Le message peut porter du texte venu du serveur : on retire tous les
        // marqueurs internes (pas seulement celui-ci) et les caractères de
        // contrôle avant de le montrer dans la boîte de confirmation.
        const clean = nettoyerPourTerminal(nettoyerMarqueurs(messageCoeur(msg)));
        if (cleReapprise) {
          markClosed(s, clean);
          return;
        }
        // La question se pose dans une boîte NATIVE, qui montre l'hôte et
        // l'empreinte présentée : la page peut la demander, pas y répondre,
        // et seul l'accord donné là oublie l'ancienne clé (côté natif, pour
        // l'hôte que le cœur a nommé).
        term.write(`\x1b[33m${clean}\x1b[0m\r\n`);
        let ok: boolean;
        try {
          ok = await invoke<boolean>("ssh_accord_cle_changee", { id, anglais: langue() === "en" });
        } catch (fe) {
          markClosed(s, tTexte("cle-hote-oubli-impossible", { e: messageCoeur(fe) }));
          return;
        }
        // Onglet fermé pendant la question : rien ne se réessaie pour lui.
        if (!state.sessions.has(id)) return;
        if (!ok) {
          markClosed(s, t("connexion-annulee-cle-changee"));
          return;
        }
        term.write(`\x1b[33m⚠️ ${t("cle-hote-oubliee-nouvelle-tentative")}\x1b[0m\r\n`);
        cleReapprise = true;
        continue; // réessayer : TOFU réapprend la nouvelle clé
      }
      const relance = relanceMotDePasse(msg, password !== null);
      if (relance === null) {
        // Fermeture volontaire pendant la connexion : rien à signaler, l'onglet
        // n'existe plus. Le back le marque explicitement.
        if (msg.includes("[AVASH_ANNULE]")) return;
        fermerSurEchec(s, msg);
        return;
      }
      // Mot de passe manquant, ou refusé : on redemande, trois refus au plus.
      // Seules les saisies comptent : le mot de passe mémorisé, essayé
      // d'office, laisse ses trois essais à l'utilisateur.
      if (password !== null) refuses++;
      if (refuses >= 3) {
        markClosed(s, t("trois-tentatives"));
        return;
      }
      const rep = await askPassword(
        label,
        [relance.message === null ? null : t(relance.message), raisonDesCles(msg, messageCoeur)].filter(Boolean).join(" ") || undefined,
        () => state.sessions.has(id),
        { memoriser: relance.memoriser },
      );
      if (!rep) {
        markClosed(s, t("connexion-annulee"));
        return;
      }
      password = rep.password;
      rememberAsked = rep.remember;
    }
  }
}

/**
 * Marque un onglet terminé et explique quoi faire : sans cette ligne,
 * l'utilisateur ne sait pas si ça charge encore ni comment relancer.
 * `echec` faux : fin normale (`exit`), écrite sans rouge.
 */
function markClosed(s: Session, raison: string, suite: readonly string[] = [], echec = true) {
  const why = nettoyerPourTerminal(raison);
  // L'onglet peut avoir été fermé entre-temps : `term` est alors détruit et
  // l'écriture se perd au mieux.
  if (!state.sessions.has(s.id)) return;
  s.closed = true;
  setSessionState(s.id, "closed");
  // L'onglet mort dit pourquoi au survol : le terminal l'a écrit, mais un
  // onglet qu'on n'a pas sous les yeux ne le montre pas ; et la suite bout en
  // bout le lit là, faute de texte dans un terminal rendu par WebGL.
  s.tab.title = why;
  s.term.write(texteFinSession(raison, suite, echec, new Date(), s.local === true));
  // Dit aussi hors du terminal, que le lecteur d'écran ne lit pas forcément.
  annoncer(`${s.tab.querySelector(".label")?.textContent ?? ""} — ${[why, ...suite.map(nettoyerPourTerminal)].join(" ")}`);
}

/**
 * Ferme l'onglet sur un échec de connexion SSH. Une erreur reconnue dit ce
 * qui s'est passé en rouge, puis quoi faire et le message d'origine en gris ;
 * une erreur inconnue s'affiche telle quelle.
 */
function fermerSurEchec(s: Session, brut: string) {
  const e = expliquerEchec(brut);
  markClosed(s, e.resume, [e.action, e.detail].filter((x): x is string => x !== null));
}

/**
 * Ouvre une session sur une adresse saisie à la main.
 *
 * Contrairement au chemin par alias, l'échec doit remonter à l'appelant :
 * le formulaire affiche le message et reste ouvert pour corriger la saisie.
 * On referme donc l'onglet plutôt que de laisser une coquille morte.
 */
/// `alias` : le nom sous lequel l'hôte vient d'être enregistré, s'il l'a été.
///
/// Il nomme l'onglet et rattache la session à sa ligne de la barre latérale
/// (voyant, menu).
/** `surOnglet` reçoit l'id de l'onglet dès sa création : la connexion directe
 *  peut ainsi l'annuler (Échap) pendant qu'il se connecte. */
export async function openManualSession(cible: ManualTarget, alias?: string, surOnglet?: (id: number) => void, derriere = false) {
  await ensureFontLoaded();
  // Sans alias, « utilisateur@adresse », et le port quand ce n'est pas le 22 :
  // deux connexions directes à la même machine se distinguent.
  const { id, term, session } = await newSessionShell(alias?.trim() || libelleOnglet({ user: cible.user, host: cible.addr, port: cible.port }, "ssh"), derriere);
  surOnglet?.(id);
  warnIfDeaf(term);
  try {
    await connectManual(session, cible);
  } catch (e) {
    closeSession(id);
    // Le numéro de l'onglet accompagne l'échec : une clé d'hôte changée se
    // tranche ensuite dans la boîte native retenue pour lui.
    throw new EchecOuverture(e instanceof Error ? e.message : String(e), id);
  }
  // Retenue pour la proposer au prochain lancement : hôte, port, utilisateur,
  // rien de la cible qui porte le mot de passe. Seulement une fois la
  // connexion établie : une adresse fautive ou un mot de passe refusé ne
  // laisse rien sur le disque.
  session.directe = { protocole: "ssh", host: cible.addr, port: cible.port ?? 22, user: cible.user };
  majMemoireOnglets();
  // La cible (mot de passe compris) reste en mémoire le temps de l'onglet :
  // la reconnexion ne redemande rien. Un échec s'affiche alors dans le
  // terminal, l'onglet n'a plus de formulaire à qui remonter.
  session.reconnect = async () => {
    try {
      await connectManual(session, cible);
    } catch (e) {
      if (String(e).includes("[AVASH_ANNULE]")) return;
      fermerSurEchec(session, String(e));
    }
  };
}

async function connectManual(s: Session, cible: ManualTarget) {
  const { id, term } = s;
  s.closed = false;
  setSessionState(id, "connecting");
  // Le port, toujours, comme pour un hôte déclaré.
  term.write(`\x1b[90m${nettoyerPourTerminal(tTexte("connexion-a", { cible: cibleIdentifiants({ user: cible.user, host: cible.addr, port: cible.port }, "ssh") }))}\x1b[0m\r\n`);
  s.tailleCoeur = { cols: term.cols, rows: term.rows };
  const label = await invoke<string>("pty_open_manual", {
    id,
    addr: cible.addr,
    port: cible.port,
    user: cible.user,
    password: cible.password,
    keyPath: cible.key_path,
    cols: term.cols,
    rows: term.rows,
  });
  if (sansOnglet(id)) throw new Error("[AVASH_ANNULE]");
  // Le cœur renvoie toujours « utilisateur@adresse ». L'onglet, lui, a déjà été
  // nommé par `newSessionShell`, avec l'alias sous lequel l'hôte vient d'être
  // enregistré le cas échéant : ne pas l'écraser.
  if (!s.alias) {
    s.alias = label;
    s.tab.querySelector(".label")!.textContent = libelleSur(label);
  }
  setSessionState(id, "live");
}

function focusTerminal(s: Session) {
  // Sous une boîte, le clavier reste à elle ; il vient au terminal quand elle se
  // ferme, s'il est encore devant et que personne n'écrit ailleurs.
  if (calqueOuvert()) {
    apresCalque(() => {
      const champ = document.activeElement?.closest("input, textarea");
      const ecritAilleurs = champ != null && champ.closest(".xterm") === null;
      if (state.active === s.id && !accueilVisible() && !ecritAilleurs) s.term.focus();
    });
  } else s.term.focus();
  requestAnimationFrame(() => s.fit.fit());
}

/** L'onglet actif, tel que la vue partagée le nomme. */
export function ongletActif(): { kind: "ssh" | "rdp"; id: number } | null {
  if (state.active === null) return null;
  return rdpSessions.has(state.active) ? { kind: "rdp", id: state.active } : { kind: "ssh", id: state.active };
}

export function focusSession(id: number) {
  const precedent = ongletActif();
  quitterPleinEcran();
  if (state.active !== id) $("term-search").classList.remove("open");
  state.active = id;
  surFocus({ kind: "ssh", id }, precedent);
  appliquerVue();
  state.sessions.forEach((s, sid) => {
    const active = sid === id;
    s.tab.classList.toggle("active", active);
    if (active) focusTerminal(s);
  });
  for (const r of rdpSessions.values()) r.tab.classList.remove("active");
  const cur = state.sessions.get(id);
  // `sftpAppliquerVue` (et non le seul `sftpSyncButton`) pose aussi la classe
  // « open » du panneau : au retour d'un onglet RDP, qui l'avait masquée, elle
  // la remet selon `sftp.open`.
  sftpAppliquerVue();
  if (sftp.open && cur) void sftpOpenAt(cur, cur.sftpPath);
  // Pas de `renderHosts()` ici : un clic d'onglet ne change ni la liste ni
  // `pickedAlias`.
}

export function closeSession(id: number) {
  const s = state.sessions.get(id);
  if (!s) return;
  const surLAccueil = accueilVisible();
  surFermeture({ kind: "ssh", id });
  if (surLAccueil) {
    montrerAccueil(true);
    majTouches();
  }
  s.aLaFermeture?.();
  invoke("pty_close", { id }).catch(() => {});
  // Le conteneur se retient AVANT de disposer du terminal : après, xterm a
  // détaché son élément et `parentElement` ne mène plus nulle part.
  const conteneur = s.term.element?.parentElement;
  cesserStylesXterm(s.term.element);
  // Le capteur du journal d'abord : son minuteur d'écho lirait sinon le
  // terminal détruit et écrirait pour un onglet que le cœur ne connaît plus.
  s.capteur?.dispose();
  s.term.dispose();
  s.tab.remove();
  oublierVoyant(id);
  conteneur?.remove();
  state.sessions.delete(id);
  // La pastille de l'hôte s'éteint avec l'onglet, sans attendre le rendu
  // suivant.
  rafraichirLignes([`ssh:${s.alias}`]);
  majMemoireOnglets();
  if (state.active === id) {
    // Repli dans l'ordre des onglets, les deux protocoles confondus : un
    // bureau RDP vivant ne doit pas se retrouver sous l'écran « Aucune
    // session ».
    const suivant = orderedTabs().find((t) => !(t.kind === "ssh" && t.id === id));
    if (!suivant) {
      state.active = null;
      montrerAccueil(true);
      // Le panneau SFTP appartient à une session : sans session, il n'a plus
      // rien à montrer. On le ferme en même temps que la dernière connexion.
      sftp.open = false;
      sftpAppliquerVue();
      setTitlebar();
    } else if (accueilVisible()) {
      // Fermé depuis l'écran des hôtes : aucune autre session ne surgit.
      state.active = null;
      sftpAppliquerVue();
      setTitlebar();
    } else {
      focusTab(suivant);
    }
  }
}

// Écoute du flux PTY côté Rust → xterm
type PtyPayload = { id: number; data: string; seq?: number };
void listenPty();
async function listenPty() {
  try {
    // Les quatre écoutes partent ensemble : un seul aller-retour au démarrage.
    await Promise.all([
    listen<PtyPayload>("pty-output", (ev) => {
      const { id, data, seq } = ev.payload;
      const s = state.sessions.get(id);
      if (!s) return;
      // Onglet actif ou non, le terminal garde tout. L'accusé part une fois
      // xterm passé sur ces octets, un seul par message : c'est lui qui
      // retient le relais côté Rust. Sans lui, `cat` d'un gros journal
      // remplirait sans borne les files de la webview et de xterm, et Ctrl+C
      // attendrait derrière.
      s.term.write(data, typeof seq === "number" ? () => { invoke("pty_ack", { id, seq }).catch(() => {}); } : undefined);
    }),
    listen<{ id: number; label: string; os: OsInfo }>("host-os", (ev) => {
      rememberOs(ev.payload.label, ev.payload.os);
      rafraichirLignes([`ssh:${ev.payload.label}`]);
    }),
    listen<{ id: number; coupure?: Coupure }>("pty-closed", (ev) => {
      const s = state.sessions.get(ev.payload.id);
      // Un événement d'une session déjà remplacée (reconnexion) ne doit pas
      // marquer la nouvelle comme morte.
      if (!s || s.closed) return;
      const coupee = direCoupure(ev.payload.coupure, s.serie === true);
      if (!coupee) {
        markClosed(s, t("session-terminee"), [], false);
        return;
      }
      s.coupee = true;
      markClosed(s, coupee.raison, coupee.suite);
    }),
    // L'enregistrement a échoué en cours de route (disque plein) : le back a
    // retiré l'enregistreur, on éteint le voyant et on prévient, plutôt que de
    // laisser croire à un fichier complet.
    listen<{ id: number; chemin: string; erreur: string }>("enregistrement-erreur", (ev) => {
      const s = state.sessions.get(ev.payload.id);
      s?.tab.classList.remove("rec");
      notifyErreur(tTexte("enregistrement-erreur", { e: messageCoeur(ev.payload.erreur) }));
    }),
    ]);
  } catch (e) {
    // Un échec ici rend TOUS les terminaux muets : la sortie du serveur
    // n'arrive jamais. Le signaler visiblement, pas seulement en console (par
    // exemple une permission absente de capabilities/default.json).
    ptyListenError = String(e);
    console.warn("Écoute des événements PTY indisponible :", e);
  }
}

/** Renseigne si l'écoute des événements a échoué au démarrage. */
let ptyListenError: string | null = null;

// Le trousseau du système ne répond pas (D-Bus absent, portefeuille verrouillé
// et refusé) : le cœur le dit une fois par lancement, pour qu'un trousseau en
// panne ne passe pas pour « aucun mot de passe mémorisé ». La phrase est
// composée par le cœur (`message_trousseau`, commands/secrets.rs).
void listen<{ message: string }>("trousseau-indisponible", (ev) => {
  notifyErreur(messageCoeur(ev.payload.message));
}).catch((e) => console.warn("Écoute du trousseau indisponible :", e));

// Un accord « toujours » (sécurité RDP standard, VNC en clair) n'a pas pu
// s'inscrire dans la fiche du bureau : la phrase, cause comprise, vient du
// cœur (`signaler_si_non_inscrit`, rdp.rs).
void listen<{ message: string }>("rdp-accord-non-inscrit", (ev) => {
  notifyErreur(messageCoeur(ev.payload.message));
}).catch((e) => console.warn("Écoute des accords non inscrits :", e));

// Windows : Avash lancé sur l'écran du poste puis repris par RDP, ou
// l'inverse. Les arguments de WebView2 (composition logicielle contre les
// carrés noirs) sont figés au lancement : seul un redémarrage les adapte.
// Le cœur le signale une fois.
void listen<{ distante: boolean }>("session-distante-changee", (ev) => {
  notify(t(ev.payload.distante ? "session-devenue-distante" : "session-redevenue-locale"), "info");
}).catch((e) => console.warn("Écoute du type de session indisponible :", e));

/** L'écran d'accueil s'adapte : sans hôte, il dit par où commencer. */
function refreshEmptyHint() {
  // Avec des hôtes, la liste parle d'elle-même : la ligne ne se montre que
  // pour dire par où commencer quand il n'y en a aucun.
  $("empty-hint").hidden = state.hosts.length > 0;
  $("empty-hint").textContent = t("accueil-aucun-hote");
}

/** Dernière erreur de lecture de `~/.ssh/config` et de `rdp.yaml`, montrée en
 *  tête de liste. Un fichier absent n'en est pas une : le cœur rend alors une
 *  liste vide. */
let erreurConfigSsh: string | null = null;
let erreurRdpYaml: string | null = null;
/** Ce que ~/.ssh/config contient et qu'Avash ne lit pas comme `ssh` : une
 *  note le dit sous la liste des hôtes. */
type AvertissementsConfig = {
  blocs_match: boolean; include_sous_un_hote: boolean; directives_ignorees: string[]; configuration_commune: boolean;
  inclus_illisibles: string[]; marque_d_ordre: boolean; ports_en_lettres: string[];
};
let avertissementsConfig: AvertissementsConfig = {
  blocs_match: false, include_sous_un_hote: false, directives_ignorees: [], configuration_commune: false,
  inclus_illisibles: [], marque_d_ordre: false, ports_en_lettres: [],
};

export async function loadHosts() {
  // Les trois lectures, indépendantes, partent ensemble : le premier
  // affichage n'attend qu'un aller-retour IPC.
  //
  // Une lecture en échec ne doit pas se lire comme « Aucun hôte » : on garde
  // la liste d'avant, et on le dit dans la liste et par une notification (une
  // fois par erreur).
  const avantSsh = erreurConfigSsh, avantRdp = erreurRdpYaml;
  const [hotes, bureaux, dossiers, avertissements] = await Promise.all([
    invoke<Host[]>("list_hosts").then(
      (h) => { erreurConfigSsh = null; return h; },
      (e) => { erreurConfigSsh = String(e); return state.hosts; },
    ),
    invoke<RdpHostT[]>("rdp_hosts").then(
      (b) => { erreurRdpYaml = null; return b; },
      (e) => { erreurRdpYaml = String(e); return state.rdpHosts; },
    ),
    invoke<string[]>("folders_list").catch(() => [] as string[]),
    invoke<Partial<AvertissementsConfig> | null>("config_ssh_avertissements").catch(() => null),
  ]);
  if (erreurConfigSsh && erreurConfigSsh !== avantSsh) notifyErreur(tTexte("config-ssh-illisible", { e: messageCoeur(erreurConfigSsh) }));
  if (erreurRdpYaml && erreurRdpYaml !== avantRdp) notifyErreur(tTexte("rdp-yaml-illisible", { e: messageCoeur(erreurRdpYaml) }));
  state.hosts = hotes;
  state.rdpHosts = bureaux;
  state.folders = dossiers;
  avertissementsConfig = {
    blocs_match: avertissements?.blocs_match === true,
    include_sous_un_hote: avertissements?.include_sous_un_hote === true,
    directives_ignorees: avertissements?.directives_ignorees ?? [],
    configuration_commune: avertissements?.configuration_commune === true,
    inclus_illisibles: avertissements?.inclus_illisibles ?? [],
    marque_d_ordre: avertissements?.marque_d_ordre === true,
    ports_en_lettres: avertissements?.ports_en_lettres ?? [],
  };
  replierParDefaut();
  renderHosts();
  rendreEcranHotes();
  rendreEpingles();
  // Un hôte rangé ailleurs change de cadre, session ouverte ou non.
  setTitlebar();
  refreshEmptyHint();
}

/** Au-delà, l'arborescence s'ouvre repliée : des centaines de lignes ne se
 *  parcourent pas, le tableau s'en charge. En deçà, tout se voit d'un coup. */
const HOTES_DEPLIES_MAX = 30;
/** Une seule fois, et jamais contre un choix déjà fait. */
function replierParDefaut(): void {
  let choisi = true;
  try { choisi = localStorage.getItem("avash.folders.collapsed") !== null; } catch { /* stockage indisponible */ }
  if (choisi || state.hosts.length + state.rdpHosts.length <= HOTES_DEPLIES_MAX) return;
  for (const h of [...state.hosts, ...state.rdpHosts]) {
    const parts = (h.folder ?? "").split("/").filter(Boolean);
    parts.forEach((_, i) => collapsedFolders.add(parts.slice(0, i + 1).join("/")));
  }
  saveCollapsed();
}

// Palette
const paletteEl = $("palette") as HTMLDivElement;
const paletteInput = $("palette-input") as HTMLInputElement;
function paletteOpen() {
  paletteEl.classList.add("open");
  paletteInput.value = "";
  paletteIndex = 0;
  // aria-expanded suit l'état réel de la liste : le combobox annonce « développé »
  // tant que la palette est ouverte.
  paletteInput.setAttribute("aria-expanded", "true");
  renderPalette();
  paletteInput.focus();
}
function paletteClose() {
  paletteEl.classList.remove("open");
  // À la fermeture, retirer aria-activedescendant : sinon l'input pointe encore
  // vers une option retirée du DOM (aria-required-parent / descendant fantôme).
  paletteInput.setAttribute("aria-expanded", "false");
  paletteInput.removeAttribute("aria-activedescendant");
}
/** Une entrée de la palette : SSH ou bureau RDP, avec son action d'ouverture. */
type EntreePalette = { nom: string; detail: string; icone: string; ouvrir: () => void };

/** Ligne sélectionnée dans la palette (index dans la liste affichée). */
let paletteIndex = 0;
let paletteEntrees: EntreePalette[] = [];

/** Réglages atteignables à la palette, avant la liste des hôtes.
 *  La palette est déjà le seul point d'entrée entièrement au clavier : y placer
 *  les réglages évite d'ajouter une fenêtre de préférences pour un interrupteur. */
/** Infobulle du voyant : ce que la sonde a vu, et depuis quand si ce n'est
 *  plus récent. */
function titreSante(cle: string, maintenant: number): string {
  const s = state.sante.get(cle);
  if (!s) return "";
  const vu = s.etat === "joignable"
    ? tTexte("sante-joignable", { ms: s.latence_ms })
    : tTexte(s.etat === "inconnu" ? "sante-inconnu" : "sante-injoignable", { raison: messageCoeur(s.raison) });
  if (!santePerimee(s, maintenant) || typeof s.quand !== "number") return vu;
  return `${vu} · ${tTexte("sante-sondee", { quand: ilYA(maintenant - s.quand, langue()) })}`;
}

const SANTE_KEY = "avash.sante";

/** La dernière sonde survit au relancement, datée : les voyants reviennent
 *  grisés passé une heure, et rien au-delà de sept jours : une sonde
 *  ancienne ne doit pas passer pour un état actuel. */
function restaurerSante() {
  try {
    const brut = localStorage.getItem(SANTE_KEY);
    if (!brut) return;
    const lu: unknown = JSON.parse(brut);
    if (!Array.isArray(lu)) return;
    const entrees = lu.filter((e): e is [string, unknown] => Array.isArray(e) && e.length === 2);
    for (const [cle, sante] of santesARestaurer(entrees, Date.now())) state.sante.set(cle, sante);
  } catch {
    /* rien de mémorisé, ou illisible : on repart sans voyants */
  }
}

let santeEnCours = false;
/** `silencieux` : au démarrage, pas d'annonce ; les voyants suffisent. */
async function verifierSante(silencieux = false) {
  if (santeEnCours) return;
  santeEnCours = true;
  if (!silencieux) notify(t("sante-en-cours"));
  try {
    const r = await invoke<{ cle: string; sante: Sante }[]>("hosts_health");
    state.sante.clear();
    const quand = Date.now();
    for (const { cle, sante } of r) state.sante.set(cle, { ...sante, quand });
    try {
      localStorage.setItem(SANTE_KEY, JSON.stringify([...state.sante]));
    } catch {
      /* stockage indisponible : les voyants vivent le temps de la session */
    }
    rafraichirLignes();
    rendreEcranHotes();
    const up = r.filter((x) => x.sante.etat === "joignable").length;
    if (!silencieux) notify(tTexte("sante-bilan", { up, down: r.length - up }), up === r.length ? "succes" : "info");
  } catch (e) {
    if (!silencieux) notifyErreur(tTexte("sante-impossible", { e: messageCoeur(e) }));
  } finally {
    santeEnCours = false;
  }
}

/** « Exporter un diagnostic… » : l'utilisateur choisit où, le cœur écrit
 *  (versions, système, configuration en nombre, journaux du processus de
 *  bureau distant ; jamais un mot de passe). Ce qu'on joint à un ticket.
 *
 *  La page ne choisit pas le chemin : la commande ouvre elle-même
 *  « Enregistrer sous » et rend le chemin écrit, `null` si l'utilisateur
 *  renonce. Un script dans la webview ne peut donc pas faire écrire le
 *  diagnostic où il veut. */
async function exporterDiagnostic(): Promise<void> {
  try {
    const ecrit = await invoke<string | null>("diagnostic_exporter");
    if (ecrit) notify(tTexte("diagnostic-ecrit", { chemin: ecrit }), "succes");
  } catch (e) {
    notifyErreur(tTexte("diagnostic-erreur", { e: messageCoeur(e) }));
  }
}

function commandesPalette(): EntreePalette[] {
  const actif = partageClipboard();
  const anglais = langue() === "en";
  return [
    {
      nom: actif ? t("palette-clip-stop") : t("palette-clip-start"),
      detail: actif ? t("palette-clip-actif") : t("palette-clip-inactif"),
      icone: "copy",
      ouvrir: () => {
        setPartageClipboard(!actif);
        // Les sessions ouvertes doivent suivre : le réglage ne vaudrait sinon
        // qu'à partir de la prochaine connexion.
        for (const s of rdpSessions.values()) if (s.ws) annoncerPartageClip(s.ws);
        notify(actif ? t("clip-plus-echange") : t("clip-echange"));
      },
    },
    {
      nom: t(sonBureau() ? "palette-son-off" : "palette-son-on"),
      detail: t("palette-son-detail"),
      icone: "copy",
      ouvrir: () => {
        setSonBureau(!sonBureau());
        notify(t(sonBureau() ? "son-active" : "son-coupe"), "succes");
      },
    },
    {
      nom: t("palette-journal"),
      detail: t("palette-journal-detail"),
      icone: "film",
      ouvrir: () => void journalOpen(),
    },
    {
      nom: t(journalGlobal() ? "palette-journal-off" : "palette-journal-on"),
      detail: t("palette-journal-bascule-detail"),
      icone: "film",
      ouvrir: () => basculerJournal(),
    },
    {
      nom: t("palette-enregistrements"),
      detail: t("palette-enregistrements-detail"),
      icone: "film",
      ouvrir: () => void enregistrementsOpen(),
    },
    // Fichiers par le presse-papiers RDP : seulement sur un bureau distant actif,
    // et pas en VNC, qui n'en transporte pas.
    ...(bureauPrendDesFichiers()
      ? [
          {
            nom: t("palette-rdp-envoyer-fichiers"),
            detail: t("palette-rdp-envoyer-fichiers-detail"),
            icone: "copy",
            ouvrir: () => void choisirEtOffrirFichiers(),
          },
          ...(fichiersARecevoir()
            ? [{
                nom: t("palette-rdp-recevoir-fichiers"),
                detail: t("palette-rdp-recevoir-fichiers-detail"),
                icone: "copy",
                ouvrir: () => { const id = bureauActif(); if (id !== null) void recevoirFichiers(id); },
              }]
            : []),
        ]
      : []),
    {
      nom: t("palette-local"),
      detail: t("palette-local-detail"),
      icone: "zap",
      // L'échec s'écrit dans l'onglet lui-même.
      ouvrir: () => void openLocal().catch(() => {}),
    },
    {
      nom: t("palette-sante"),
      detail: t("palette-sante-detail"),
      icone: "refresh",
      ouvrir: () => void verifierSante(),
    },
    // Vue partagée : seulement quand il y a de quoi partager, ou refermer.
    ...(vuePartagee() || orderedTabs().length >= 2
      ? [{
          nom: t(vuePartagee() ? "palette-partage-fermer" : "palette-partage-ouvrir"),
          detail: t("palette-partage-detail"),
          icone: "copy",
          ouvrir: () => basculerPartage(),
        }]
      : []),
    {
      nom: t("palette-jdoc"),
      detail: t("palette-jdoc-detail"),
      icone: "book",
      ouvrir: () => void ouvrirGenerationDoc(),
    },
    {
      nom: t("palette-parametres"),
      detail: t("palette-parametres-detail"),
      icone: "book",
      ouvrir: () => parametresOpen(),
    },
    {
      nom: t("signaler-ouvrir"),
      detail: t("signaler-palette-detail"),
      icone: "book",
      ouvrir: () => void ouvrirSignalement(),
    },
    {
      nom: t("palette-diagnostic"),
      detail: t("palette-diagnostic-detail"),
      icone: "film",
      ouvrir: () => void exporterDiagnostic(),
    },
    {
      nom: t(sondeAuDemarrage() ? "palette-sante-demarrage-off" : "palette-sante-demarrage-on"),
      detail: t("palette-sante-demarrage-detail"),
      icone: "refresh",
      ouvrir: () => {
        setSondeAuDemarrage(!sondeAuDemarrage());
        notify(t(sondeAuDemarrage() ? "sante-demarrage-active" : "sante-demarrage-coupe"), "succes");
      },
    },
    {
      nom: t(confirmerFermetureOnglet() ? "palette-fermeture-demander-off" : "palette-fermeture-demander-on"),
      detail: t("palette-fermeture-detail"),
      icone: "x",
      ouvrir: () => {
        setConfirmerFermetureOnglet(!confirmerFermetureOnglet());
        notify(t(confirmerFermetureOnglet() ? "fermeture-demandee" : "fermeture-sans-question"), "succes");
      },
    },
    {
      nom: t(anglais ? "palette-langue-fr" : "palette-langue-en"),
      detail: t("palette-langue-detail"),
      icone: "book",
      ouvrir: () => {
        setLangue(anglais ? "fr" : "en");
        retraduire();
        majReperesJournal();
        majVoyants();
        notify(t("langue-changee"), "succes");
      },
    },
  ];
}

/** Les textes produits par le code, qu'`appliquerLangue` ne voit pas. */
function retraduire(): void {
  renderHosts();
  rendreEcranHotes();
  rendreEpingles();
  for (const s of state.sessions.values()) direEtat(s.tab, s.etat, s.coupee === true, premierContact(s));
  // Un bureau coupé l'a été après s'être connecté ; sinon, il n'a pas abouti.
  for (const r of rdpSessions.values()) {
    direEtat(r.tab, r.etat, r.ws !== null && r.finVolontaire !== true);
    r.canvas.setAttribute("aria-label", tTexte("bureau-distant-nomme", { nom: r.tab.querySelector(".label")?.textContent ?? "" }));
  }
  refreshEmptyHint();
  setTitlebar();
  applyTheme();
  sftpRetraduire();
}

/** L'entrée de palette d'une ligne du tableau. */
function entreeHote(l: LigneHote): EntreePalette[] {
  const h = trouver(l.cle);
  if (!h) return [];
  if ("ssh" in h) {
    return [{ nom: h.ssh.alias, detail: `${h.ssh.user ?? "?"}@${h.ssh.hostname ?? h.ssh.alias}`, icone: "terminal", ouvrir: () => void openSession(h.ssh) }];
  }
  const b = h.bureau;
  return [{
    nom: b.name,
    // Comme la barre latérale : pas de « @ » orphelin pour un VNC sans utilisateur.
    detail: `${b.protocole === "vnc" ? "VNC · " : ""}${b.user ? `${b.user}@` : ""}${b.host}:${b.port}`,
    icone: "monitor",
    ouvrir: () => ouvrirBureau(b),
  }];
}

function renderPalette() {
  const q = paletteInput.value.toLowerCase();
  const res = $("palette-results");
  res.innerHTML = "";

  // Les hôtes de l'écran des hôtes, trouvés et rangés comme lui. Un nom ou une
  // adresse écrits en entier passent même devant les commandes.
  const toutes = lignesHotes(state.hosts, state.rdpHosts, usages);
  const trouvees = q.trim() ? trier(toutes.filter((l) => correspond(l, q)), TRI_INITIAL, q) : toutes;
  const exact = (l: LigneHote) => rang(l, q) < 2;
  paletteEntrees = [
    ...trouvees.filter(exact).flatMap(entreeHote),
    ...commandesPalette().filter((c) => !q || c.nom.toLowerCase().includes(q)),
    ...listeVues().filter((v) => !q || v.nom.toLowerCase().includes(q)).map((v) => ({
      nom: v.nom,
      detail: `${t("vue")} · ${criteres(v)}`,
      icone: "search",
      ouvrir: () => montrerVue(v),
    })),
    ...trouvees.filter((l) => !exact(l)).flatMap(entreeHote),
  ];

  if (paletteEntrees.length === 0) {
    // Aucune option rendue : l'input ne doit plus désigner de descendant actif,
    // sinon aria-activedescendant pointe dans le vide.
    paletteInput.removeAttribute("aria-activedescendant");
    const vide = document.createElement("div");
    vide.className = "empty";
    vide.textContent = tTexte("palette-aucun-hote", { q });
    res.appendChild(vide);
    return;
  }
  paletteIndex = Math.min(paletteIndex, paletteEntrees.length - 1);
  paletteEntrees.forEach((e, i) => {
    const item = document.createElement("div");
    item.className = "item" + (i === paletteIndex ? " hl" : "");
    item.id = `palette-item-${i}`;
    item.setAttribute("role", "option");
    item.setAttribute("aria-selected", String(i === paletteIndex));
    item.innerHTML = `<span class="pico">${ic(e.icone)}</span><span class="name"></span><span class="sub"></span>`;
    item.querySelector(".name")!.textContent = e.nom;
    item.querySelector(".sub")!.textContent = e.detail;
    item.title = e.detail; // la ligne le coupe s'il est long
    item.addEventListener("click", () => { paletteClose(); e.ouvrir(); });
    res.appendChild(item);
  });
  paletteInput.setAttribute("aria-activedescendant", `palette-item-${paletteIndex}`);
}
paletteInput.addEventListener("input", () => { paletteIndex = 0; renderPalette(); });

// Une palette de commandes qui exige la souris perd sa raison d'être : les
// flèches déplacent la sélection, Entrée ouvre la session.
paletteInput.addEventListener("keydown", (e) => {
  if (e.key === "Escape") { paletteClose(); return; }
  if (paletteEntrees.length === 0) return;
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const pas = e.key === "ArrowDown" ? 1 : -1;
    const ancienne = document.getElementById(`palette-item-${paletteIndex}`);
    paletteIndex = (paletteIndex + pas + paletteEntrees.length) % paletteEntrees.length;
    // Seul le surlignage bouge : reconstruire la liste à chaque flèche coûte
    // trop en répétition clavier. `renderPalette` ne sert qu'à la saisie.
    ancienne?.classList.remove("hl");
    ancienne?.setAttribute("aria-selected", "false");
    const nouvelle = document.getElementById(`palette-item-${paletteIndex}`);
    if (nouvelle) {
      nouvelle.classList.add("hl");
      nouvelle.setAttribute("aria-selected", "true");
      paletteInput.setAttribute("aria-activedescendant", nouvelle.id);
      nouvelle.scrollIntoView({ block: "nearest" });
    }
  } else if (e.key === "Enter") {
    e.preventDefault();
    const choisie = paletteEntrees[paletteIndex];
    paletteClose();
    choisie?.ouvrir();
  }
});
paletteEl.addEventListener("click", (e) => { if (e.target === paletteEl) paletteClose(); });
/** Le focus est-il dans une session ? Ctrl+K y va au shell ou au bureau. */
function terminalFocalise(): boolean {
  return !!(document.activeElement as HTMLElement | null)?.closest(".xterm, .rdp-container");
}
document.addEventListener("keydown", (e) => {
  // Dans un terminal, Ctrl+K est le kill-line de readline : la palette y
  // demande Ctrl+Maj+K.
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k" && ouvrePaletteOuPanneau(e, terminalFocalise())) {
    // Ne pas s'ouvrir par-dessus une boîte de dialogue : la palette volerait
    // le focus à la demande de mot de passe, et le mot de passe tapé
    // partirait en clair dans son champ de recherche.
    if (document.querySelector(".modal-backdrop.open")) return;
    e.preventDefault();
    paletteOpen();
  }
});

// Le redimensionnement à la souris envoie des dizaines d'événements par
// seconde ; ajuster le terminal à chacun (canvas WebGL refait, shell distant
// notifié) figerait l'interface. Un seul ajustement par image suffit.
let resizeRaf = 0;
window.addEventListener("resize", () => {
  if (resizeRaf) return;
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0;
    ajusterTerminaux();
  });
});

// ---------- Amorçage ----------
//
// En dernier, une fois tout branché : langue, icônes, thème, contrôles de
// fenêtre, puis la liste des hôtes et la police du terminal.

// Rôles d'onglet, sélection et clavier de la barre d'onglets (onglets-aria.ts).
brancherOngletsAria($("tabs"));
appliquerLangue();
hydrateIcons();
$("theme-toggle").addEventListener("click", cycleTheme);
// La taille du texte retenue, avant le premier terminal.
state.terminalFontSize = tailleTexte();
brancherParametres({ langue: retraduire });
const ouvrirCle = (cle: string) => {
  const h = trouver(cle);
  if (!h) return;
  if ("ssh" in h) void openSession(h.ssh);
  else ouvrirBureau(h.bureau);
};
/** Bureaux demandés dont l'onglet n'existe pas encore : le trousseau peut mettre
 *  un moment à répondre, et une seconde Entrée poserait deux fois la question. */
const bureauxDemandes = new Set<string>();
function ouvrirBureau(h: RdpHostT): void {
  if (bureauxDemandes.has(h.id)) return;
  bureauxDemandes.add(h.id);
  const servi = () => void bureauxDemandes.delete(h.id);
  // Libéré dès que l'onglet existe : fermé en pleine connexion, il se redemande.
  void connectRdpSaved(h, false, servi).finally(servi);
}
/** Le menu d'un hôte. `origine` : la ligne d'où il s'ouvre au clavier, à qui le
 *  focus revient. */
const menuCle = (cle: string, e: MouseEvent, origine?: HTMLElement) => {
  const h = trouver(cle);
  if (!h) return;
  if ("ssh" in h) openHostMenu(h.ssh, e);
  else openRdpMenu(h.bureau, e);
  if (origine) focaliserMenuOuvert(origine);
};
brancherEcranHotes({
  ouvrir: ouvrirCle,
  modifier: modifierHote,
  supprimer: supprimerDepuis,
  deplacer: (cle) => openMoveModal(cibles(cle)),
  dossier: () => $("new-folder-btn").click(),
  menu: menuCle,
  selection: majSelection,
  joindre: manualOpenAvec,
  nouveau: nouvelHote,
  verifier: () => void verifierSante(),
});
brancherEpingles({ ouvrir: ouvrirCle, menu: menuCle });
brancherVues({ ouvrir: montrerVue, change: rendreEcranHotes });
$("palette-btn").addEventListener("click", paletteOpen);
brancherTouches({
  hotes: [
    { touche: "touche-entree", libelle: "touche-ouvrir", agir: () => agirSurCourante("Enter") },
    { touche: "touche-espace", libelle: "touche-choisir", agir: () => agirSurCourante(" ") },
    { touche: "F2", libelle: "touche-modifier", agir: () => agirSurCourante("F2") },
    { touche: "F5", libelle: "touche-verifier", agir: () => agirSurCourante("F5") },
    { touche: "F6", libelle: "touche-deplacer", agir: () => agirSurCourante("F6") },
    { touche: "F7", libelle: "touche-dossier", agir: () => agirSurCourante("F7") },
    { touche: "F8", libelle: "touche-supprimer", agir: () => agirSurCourante("F8") },
  ],
  bureau: [
    { touche: "touche-palette", libelle: "touche-hotes", agir: () => paletteOpen() },
    { touche: "F11", libelle: "touche-plein-ecran", agir: () => void toggleRdpFullscreen() },
  ],
  session: [
    { touche: "touche-palette", libelle: "touche-hotes", agir: () => paletteOpen() },
    { touche: "touche-fichiers", libelle: "fichiers", agir: () => $("sftp-toggle").click() },
    { touche: "touche-chercher", libelle: "touche-rechercher", agir: () => {
      if (state.active !== null && state.sessions.has(state.active)) openTermSearch(state.active);
    } },
  ],
});
applyTheme();
void setupWindowControls();

restaurerSante();
// Les jours du journal des commandes au-delà de la durée de conservation,
// seulement si la durée choisie se relit (voir conservation-journal.ts).
purgerJournalAuDemarrage();
// Sans trousseau, le journal des sessions tourne sous une clé éphémère : la
// phrase de passe est proposée tout de suite, jamais imposée.
void proposerPhraseJournal();
void loadHosts().then(() => {
  if (sondeAuDemarrage()) void verifierSante(true);
  // Les onglets de la dernière fois : proposés, jamais imposés.
  void proposerRestauration(async (o, derriere) => {
    if (o.kind === "ssh") {
      const h = state.hosts.find((x) => x.alias === o.alias);
      if (h) await openSession(h, derriere);
    } else if (o.kind === "rdp") {
      const b = state.rdpHosts.find((x) => x.id === o.host_id);
      if (b) await connectRdpSaved(b, derriere);
    } else {
      // Un échec (mot de passe refusé, hôte injoignable) se dit, puis on
      // passe à la suivante : l'onglet SSH direct se referme sur échec.
      await rouvrirConnexionDirecte(o, { ssh: (c) => openManualSession(c, undefined, undefined, derriere), bureau: (c) => openRdp(c, derriere) })
        .catch((e) => notifyErreur(phraseEchec(String(e))));
    }
  });
});
// Préchargement : au moment du clic, la police est déjà prête.
void ensureFontLoaded();
// Le terminal se charge à l'oisiveté, après l'accueil : le premier onglet ne
// l'attend pas, et l'accueil ne l'a pas attendu non plus.
(window.requestIdleCallback ?? ((f: () => void) => setTimeout(f, 0)))(() => void chargerXterm());
