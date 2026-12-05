// Avash — cœur du front : arbre des hôtes, onglets, terminaux (xterm.js ↔ PTY Rust), palette, amorçage.

// En premier, avant xterm.js : repère de mesure du démarrage (voir le module).
import "./mesure-demarrage";
import "@xterm/xterm/css/xterm.css";
import type { Terminal } from "@xterm/xterm";
import { chargerXterm } from "./xterm-charge";
import { invoke } from "@tauri-apps/api/core";
import { majMemoireOnglets, proposerRestauration, rouvrirConnexionDirecte } from "./onglets-restauration";
import { appliquerVue, basculerPartage, ongletsAffiches, surFermeture, surFocus, vuePartagee } from "./vue-partagee";
import { listen } from "@tauri-apps/api/event";
import { ic, hydrateIcons } from "./icons";
import { confirmerFermetureOnglet, ctrlCopierColler, journalGlobal, partageClipboard, setConfirmerFermetureOnglet, setPartageClipboard, setSonBureau, setSondeAuDemarrage, sonBureau, sondeAuDemarrage, tailleTexte, historiqueTerminal } from "./prefs";
import { filterHosts, isPasswordRequired, isHostKeyChanged, nettoyerMarqueurs, libelleSur, estRaccourciApplicatif, gesteCopierCollerCtrl, ouvrePaletteOuPanneau, nettoyerPourTerminal, etiquetteHote, libelleOnglet, cibleIdentifiants, hostInitials, hostHue, osBadge, type Host, type OsInfo, buildFolderTree, folderNodeCount, type FolderNode, classeSante, santePerimee, ilYA, santesARestaurer } from "./filters";
import { $, type RdpHostT, type Sante, type Session, collapsedFolders, osByHost, rememberOs, saveCollapsed, state } from "./etat";
import { brancherParametres, parametresOpen } from "./parametres";
import { ouvrirGenerationDoc } from "./journal-doc";
import { estWindows } from "./vnc-clavier";
import { cesserStylesXterm, refleterStylesXterm } from "./styles-xterm";
import { FONT_STACK, applyTheme, cycleTheme, ensureFontLoaded, ensureGrasseChargee, etatsSessionsParHote, renderTagBar, terminalTheme } from "./theme";
import { MENUS_CONTEXTUELS, openHostMenu, ouvrirMenuAuClavier } from "./menu-hote";
import { type ManualTarget } from "./connexion-directe";
import { annoncerPartageClip, bureauActif, choisirEtOffrirFichiers, connectRdpSaved, etatBureau, openRdp, fichiersARecevoir, openRdpMenu, rdpSessions, recevoirFichiers } from "./rdp";
import { askConfirm, askPassword, collerPressePapiers, copierSelection, intercepterCollageNatif } from "./dialogues";
import { fermerOnglet, focusTab, orderedTabs } from "./raccourcis";
import { notify, notifyErreur } from "./notifications";
import { openFolderMenu } from "./dossiers";
import { openTermSearch, setFontSize } from "./terminal-outils";
import { setTitlebar, setupWindowControls } from "./titre";
import { majBarreSecurite, type SecuriteSession } from "./securite-session";
import { sftp, sftpOpenAt, sftpSyncButton, sftpAppliquerVue } from "./sftp";
import { tunnels } from "./tunnels";
import "./import";
// Modules à effet : ils branchent leurs écouteurs à l'import et n'exportent
// rien que le cœur utilise. Sans ces lignes, ils ne sont jamais chargés.
import "./maj";
import { enregistrementsOpen } from "./enregistrements";
import { basculerJournal, brancherJournal, journalOpen, majReperesJournal, purgerJournal } from "./journal-commandes";
// Écoute `journal-etat` dès le chargement : le premier état d'un onglet
// part avant la réponse de `pty_open`.
import { oublierVoyant, poserVoyant, proposerPhraseJournal } from "./journal-session";
import "./panneaux";
import { appliquerLangue, langue, setLangue, t, tTexte } from "./i18n";
import { creerEcrivainOrdonne } from "./ecriture-ordonnee";

// Tous les modules sont évalués ; ce qui suit est l'initialisation d'avash.
performance.mark("avash:modules-evalues");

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
// Audit du 12 septembre 2026 (C-front-1) : `renderHosts` reconstruisait toute
// la liste à chaque changement d'état (session qui passe « live », logo d'OS,
// sonde, clic d'onglet, badge de tunnels) : `innerHTML = ""`, sept écouteurs
// par ligne, et l'état des sessions relu dans les classes CSS des onglets.
// Trois reconstructions par ouverture de session, 4200 écouteurs pour 200
// hôtes, et un double-clic qui tombait sur un nœud détaché (l'aléa E2E de
// vue-partagee). Chaque fabrique de ligne rend désormais aussi sa mise à jour
// en place (`maj`), rangée ici sous la clé de `data-cle` ; `rafraichirLignes`
// l'appelle, et `renderHosts` ne sert plus qu'aux changements de structure
// (liste, filtre, tags, dossiers, langue).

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
 *  défilement touché. Contrat K10 du même audit (tunnels.ts l'appelle). */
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
 *  Poser `tabindex=0` sur chaque ligne demandait deux cents pressions de Tab
 *  pour traverser une barre latérale bien remplie : le champ de recherche et
 *  les boutons du bas devenaient inatteignables en pratique. On entre donc dans
 *  la liste en un Tab, et on s'y déplace aux flèches. */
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
 *  Ces lignes étaient de simples `div` : la connexion passait par un
 *  double-clic et les options par un clic droit. Tab sautait donc du champ de
 *  recherche aux boutons du bas, la liste entière restant hors d'atteinte — on
 *  ne pouvait ni connecter, ni éditer, ni déplacer, ni supprimer un hôte sans
 *  souris. La palette rattrapait la connexion, rien d'autre.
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
  // Le focus vaut sélection : sans cela le cadre bleu restait sur la dernière
  // ligne cliquée pendant que l'anneau de focus était ailleurs, et l'on ne
  // savait plus laquelle des deux allait agir.
  el.addEventListener("focus", () => {
    for (const n of $("host-list").querySelectorAll(".picked")) n.classList.remove("picked");
    el.classList.add("picked");
    majTabulation(el);
  });
  el.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      agir();
      return;
    }
    if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
      e.preventDefault();
      const r = el.getBoundingClientRect();
      // Le menu s'ouvre au bord de la ligne ; `placerMenu` le recadre s'il
      // dépasse — le dernier hôte de la liste ouvrait sinon un menu dont le bas
      // sortait de la fenêtre.
      menu({ clientX: r.left + 16, clientY: r.bottom - 4 });
      const ouvert = MENUS_CONTEXTUELS.map((id) => $(id)).find((m) => m.classList.contains("open"));
      if (ouvert) ouvrirMenuAuClavier(ouvert, el);
      return;
    }
    const lignes = lignesBarre();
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

/** Les gestes d'une ligne, souris et clavier. Le suffixe était perdu sur les
 *  hôtes dont l'OS est connu — donc les plus utilisés — et n'a jamais nommé les
 *  gestes clavier, alors que l'infobulle est le seul endroit où les découvrir. */
const gestesLigne = () => t("gestes-ligne");

/** Une ligne d'hôte SSH (avatar, logo distro, tags, état), déplaçable. */
function sshHostElement(h: Host, ctx: ContexteLignes): HTMLElement {
  const el = document.createElement("div");
  el.className = "host";
  const target = `${h.user ?? "?"}@${h.hostname ?? h.alias}:${h.port ?? 22}`;
  el.innerHTML = `<span class="avatar"><span class="ini"></span><span class="dot"></span></span><span class="info"><div class="alias"></div><div class="meta"></div></span>`;
  const ini = el.querySelector(".ini") as HTMLElement;
  el.querySelector(".alias")!.textContent = h.alias;
  el.querySelector(".meta")!.textContent = target;
  // Deux badges étaient stylés depuis toujours mais jamais posés : rien
  // n'indiquait qu'un hôte transite par un bastion ni qu'il porte des tunnels
  // vifs — alors que le compte des tunnels était déjà calculé à chaque tick, et
  // déclenchait même un rendu complet de la liste, pour un badge inexistant.
  const info = el.querySelector(".info")!;
  if (h.proxy_jump) {
    const j = document.createElement("span");
    j.className = "jumptag";
    j.textContent = t("hote-rebond");
    j.title = tTexte("hote-passe-par", { rebond: h.proxy_jump ?? "" });
    info.appendChild(j);
  }
  // Le badge des tunnels existe toujours, masqué à zéro : `maj` n'a qu'à le
  // montrer (audit du 12 septembre 2026, C-front-1).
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
    tun.title = vifs > 0 ? tTexte("hote-tunnels-ouverts", { n: vifs }) : "";
    dot.className = classesPastille(c.etats.get(h.alias), cle, c.maintenant);
    dot.title = titreSante(cle, c.maintenant);
    // L'alias peut être tronqué et les tags ne tiennent pas dans la ligne : les
    // deux se retrouvent ici, où l'on va naturellement chercher le détail.
    // Trouvé par l'audit du 7 septembre 2026 : le préfixe « tags : » de
    // l'infobulle était écrit en dur en français ; en interface anglaise il
    // apparaissait au milieu du reste traduit. On le tire de t("tags").
    const detail = [h.alias, target, os?.pretty, h.tags.length > 0 ? `${t("tags").toLowerCase()} : ${h.tags.join(", ")}` : ""]
      .filter(Boolean)
      .join(" · ");
    el.title = `${detail} — ${gestesLigne()}`;
  };
  maj(ctx);
  el.addEventListener("click", () => {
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
  makeHostDraggable(el, "ssh", h.alias);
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
    // serveur reste dans la table, et laissait l'hôte « connecté » (audit du
    // 12 septembre 2026, C-SIL-1).
    dotRdp.className = classesPastille(etatBureau(h.id) || undefined, cle, c.maintenant);
    dotRdp.title = titreSante(cle, c.maintenant);
  };
  maj(ctx);
  el.querySelector(".alias")!.textContent = h.name;
  // Un bureau VNC se lit comme tel dans la liste ; l'utilisateur y est
  // facultatif, on ne montre pas un « @ » orphelin.
  const cible = `${h.user ? `${h.user}@` : ""}${h.host}:${h.port}`;
  const meta = h.protocole === "vnc" ? `VNC · ${cible}` : cible;
  el.querySelector(".meta")!.textContent = meta;
  el.title = `${h.name} · ${meta} — ${gestesLigne()}`;
  if (h.id === state.pickedRdp) el.classList.add("picked");
  el.addEventListener("click", () => {
    state.pickedRdp = h.id;
    state.pickedAlias = null;
    for (const n of $("host-list").querySelectorAll(".host.picked")) n.classList.remove("picked");
    el.classList.add("picked");
  });
  el.addEventListener("dblclick", () => connectRdpSaved(h));
  el.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    openRdpMenu(h, e as MouseEvent);
  });
  rendreAtteignableAuClavier(el, cle, () => void connectRdpSaved(h), (p) =>
    openRdpMenu(h, p as MouseEvent));
  makeHostDraggable(el, "rdp", h.id);
  lignes.set(cle, { el, maj });
  return el;
}

function makeHostDraggable(el: HTMLElement, kind: "ssh" | "rdp", id: string) {
  el.draggable = true;
  el.addEventListener("dragstart", (e) => {
    el.classList.add("dragging");
    e.dataTransfer?.setData("text/avash-host", JSON.stringify({ kind, id }));
    if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
  });
  el.addEventListener("dragend", () => el.classList.remove("dragging"));
}

/** Déplace un hôte (SSH ou RDP) dans un dossier, puis recharge. */
export async function moveHostTo(kind: string, id: string, folder: string) {
  // Trouvé par l'audit du 7 septembre 2026 : redéposer un hôte dans son propre
  // dossier réécrivait ~/.ssh/config pour rien. On ne bouge pas si la cible est
  // déjà son dossier. (Ne suffit pas à fermer le dépôt racine sur une ligne :
  // là, la cible « racine » diffère du dossier de l'hôte — voir setupFolderDrop.)
  const actuel =
    kind === "ssh"
      ? (state.hosts.find((h) => h.alias === id)?.folder ?? "")
      : (state.rdpHosts.find((h) => h.id === id)?.folder ?? "");
  if (actuel === folder) return;
  try {
    if (kind === "ssh") await invoke("host_set_folder", { alias: id, folder });
    else await invoke("rdp_host_set_folder", { id, folder });
    await loadHosts();
  } catch (e) {
    notifyErreur(tTexte("deplacement-impossible", { e: String(e) }));
  }
}

/** Rend un élément « cible de dépôt » pour ranger un hôte dans `folder`. */
export function setupFolderDrop(el: HTMLElement, folder: string, hover = true) {
  // Trouvé par l'audit du 7 septembre 2026 : la zone racine (#host-list, câblée
  // avec hover = false) couvre toute la liste. Les lignes `.host` n'ont aucun
  // écouteur de dépôt et les événements y remontaient jusqu'ici : relâcher un
  // hôte sur une autre ligne — ou sur lui-même après un micro-glissé, faute de
  // pointer-events:none sur `.dragging` — le renvoyait à la racine et réécrivait
  // ~/.ssh/config. À la racine, on n'accepte donc que le vide, hors de toute
  // ligne (le placeholder `.host-empty` reste une cible racine légitime). Les
  // `.folder-row` gardent leur propre écouteur (hover = true) et stoppent la
  // propagation, ce cas ne passe pas par ici.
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
      const { kind, id } = JSON.parse(raw) as { kind: string; id: string };
      void moveHostTo(kind, id, folder);
    } catch {
      /* charge utile invalide */
    }
  });
}

/** En-tête de dossier (chevron, icône, nom, compteur) — repliable, cible de dépôt. */
function folderRow(node: TreeNode, depth: number): HTMLElement {
  const row = document.createElement("div");
  row.className = "folder-row";
  row.style.setProperty("--depth", String(depth));
  const collapsed = collapsedFolders.has(node.path);
  row.innerHTML = `<span class="chev">${collapsed ? "▸" : "▾"}</span><span class="fic">${ic("folder")}</span><span class="fname"></span><span class="fcount"></span>`;
  row.querySelector(".fname")!.textContent = node.name;
  row.querySelector(".fcount")!.textContent = String(folderNodeCount(node));
  row.title = `${node.path} — ${t("dossier-gestes")}`;
  row.addEventListener("click", () => {
    if (collapsedFolders.has(node.path)) collapsedFolders.delete(node.path);
    else collapsedFolders.add(node.path);
    saveCollapsed();
    renderHosts();
  });
  row.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    openFolderMenu(node.path, e as MouseEvent);
  });
  rendreAtteignableAuClavier(
    row,
    `dossier:${node.path}`,
    () => {
      if (collapsedFolders.has(node.path)) collapsedFolders.delete(node.path);
      else collapsedFolders.add(node.path);
      saveCollapsed();
      renderHosts();
    },
    (p) => openFolderMenu(node.path, p as MouseEvent),
  );
  row.setAttribute("aria-expanded", String(!collapsed));
  setupFolderDrop(row, node.path);
  // Rien n'y varie hors changement de structure (le compte suit la liste) :
  // la clé est tenue pour que `rafraichirLignes` connaisse toutes les lignes.
  lignes.set(`dossier:${node.path}`, { el: row, maj: () => {} });
  return row;
}

function itemName(it: TreeItem): string {
  return it.kind === "ssh" ? it.ssh.alias : it.rdp.name;
}

/** Rend récursivement un nœud : sous-dossiers (triés) puis hôtes. */
function renderNode(node: TreeNode, container: HTMLElement, depth: number, ctx: ContexteLignes) {
  const subs = [...node.children.values()].sort((a, b) => a.name.localeCompare(b.name));
  for (const sub of subs) {
    container.appendChild(folderRow(sub, depth));
    if (!collapsedFolders.has(sub.path)) renderNode(sub, container, depth + 1, ctx);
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
  // rend toujours 0. Sans cela la liste saute au sommet à chaque événement sans
  // rapport — un logo d'OS qui arrive, un état de session qui change —
  // pendant qu'on la fait défiler.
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
  // Une configuration illisible ne se confond plus avec une configuration vide
  // (audit du 12 septembre 2026, C-SIL-4, contrat K5) : le bandeau reste en
  // tête de liste tant que la lecture échoue.
  for (const [erreur, cle] of [[erreurConfigSsh, "config-ssh-illisible"], [erreurRdpYaml, "rdp-yaml-illisible"]] as const) {
    if (!erreur) continue;
    const bandeau = document.createElement("div");
    bandeau.className = "host-empty host-erreur";
    bandeau.setAttribute("role", "alert");
    const p = document.createElement("p");
    p.textContent = tTexte(cle, { e: erreur });
    bandeau.appendChild(p);
    list.appendChild(bandeau);
  }
  renderTagBar();
  const q = state.filter.trim().toLowerCase();
  const filtering = q !== "" || state.tagFilter !== null;
  const sshShown = filterHosts(state.hosts, state.filter, state.tagFilter);
  // Un bureau RDP ne porte pas de tag : filtrer par tag doit donc les écarter
  // tous. Ils restaient affichés, et le compteur les comptait — le filtre avait
  // l'air cassé alors qu'il faisait son travail sur la moitié de la liste.
  const rdpShown = state.tagFilter !== null ? [] : state.rdpHosts.filter(
    (h) => !q || h.name.toLowerCase().includes(q) || h.host.toLowerCase().includes(q) || h.user.toLowerCase().includes(q),
  );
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
    // Filtrer par tag seul affichait « Aucun hôte ne correspond à «  » » : le
    // critère cité doit être celui qui filtre réellement.
    const critere = q !== "" ? state.filter : `${t("hotes-tag")} ${state.tagFilter ?? ""}`;
    // textContent : « a&b » s'affichait « ab » par `stripHtml`, qui supprimait au
    // lieu d'échapper (audit du 12 septembre 2026, FS-9 et C-front-13).
    const p = document.createElement("p");
    p.textContent = tTexte("hotes-aucun-correspond", { critere });
    empty.appendChild(p);
    list.appendChild(empty);
  }
  // Filtrer par tag écarte tous les bureaux RDP — ils n'en portent pas. Ils
  // disparaissaient de la liste et du compteur sans un mot, ce qui se lit comme
  // une perte de données.
  if (state.tagFilter !== null && state.rdpHosts.length > 0) {
    const note = document.createElement("div");
    note.className = "host-empty";
    note.innerHTML =
      `<p class="sub">${t(state.rdpHosts.length > 1 ? "hotes-bureaux-masques" : "hotes-bureau-masque", { n: state.rdpHosts.length })}</p>`;
    list.appendChild(note);
  }
  list.scrollTop = defilement;
  if (focalisee !== undefined) {
    list.querySelector<HTMLElement>(`[data-cle="${CSS.escape(focalisee)}"]`)?.focus();
  }
  majTabulation();
}

type SessionState = "connecting" | "live" | "closed";

/**
 * Reflete l'etat d'une session sur son onglet.
 *
 * Sans ce retour, l'utilisateur ne distingue pas « ca charge » de
 * « c'est mort » : dans les deux cas le terminal ne bouge pas.
 */
function setSessionState(id: number, st: SessionState) {
  const s = state.sessions.get(id);
  if (!s) return;
  // L'état vit dans la session : la barre latérale le lit là, plus dans les
  // classes CSS de l'onglet (audit du 12 septembre 2026, C-front-1).
  s.etat = st;
  // Ce que la barre de sécurité savait vaut pour la poignée de main
  // précédente : sans cette remise à zéro, une reconnexion (après « oublier la
  // clé », par exemple) affichait un instant l'ancienne empreinte et « clé
  // connue », le temps que le cœur réponde (audit du 22 novembre 2026).
  s.securite = undefined;
  const dot = s.tab.querySelector(".state") as HTMLElement | null;
  if (dot) {
    dot.className = `state ${st}`;
    dot.title =
      st === "connecting" ? t("session-connexion-en-cours") : st === "live" ? t("session-connectee") : t("session-terminee");
  }
  s.tab.classList.toggle("dead", st === "closed");
  if (st === "live" && !s.serie) void releverSecurite(s);
  majReperesJournal();
  rafraichirLignes([`ssh:${s.alias}`]);
  sftpSyncButton();
  setTitlebar();
}

/** Demande au cœur ce que la poignée de main a établi, pour la barre d'état.
 *  Un échec ne casse rien : la barre reste sur « Connectée », sans détail. */
async function releverSecurite(s: Session): Promise<void> {
  try {
    s.securite = await invoke<SecuriteSession | null>("session_securite", { id: s.id });
  } catch {
    s.securite = null;
  }
  majBarreSecurite();
}

/** Une fenêtre modale ou la palette est-elle ouverte par-dessus la vue ? */
function calqueOuvert(): boolean {
  return document.querySelector(".modal-backdrop.open, .palette-backdrop.open") !== null;
}

/** Retient le moteur de rendu du terminal et le confie au diagnostic.
 *
 *  Audit du 12 septembre 2026 (C-front-14, contrat K8) : le repli WebGL → DOM
 *  était silencieux. Sous WebKitGTK sans compositing (`main.rs`), le WebGL est
 *  relu en mémoire centrale à chaque image et peut coûter plus que le DOM :
 *  sans savoir lequel tournait, un « le terminal rame » était intranchable. */
function noterRendu(rendu: "webgl" | "dom"): void {
  state.rendu = rendu;
  invoke("diagnostic_noter_rendu", { rendu }).catch(() => {});
}

/** Le terminal peut-il passer par WebGL ? Demandé au processus à chaque onglet
 *  (`terminal_webgl_permis`) : sous Linux, le compositing de WebKitGTK est
 *  coupé par défaut, et un canevas WebGL est alors relu du GPU à chaque image.
 *  Sur un portable à deux cartes graphiques, la frappe mettait une à trois
 *  secondes à s'afficher (23 novembre 2026). Seul un « non » explicite écarte
 *  WebGL : sans réponse, on garde le comportement d'avant. */
function terminalWebglPermis(): Promise<boolean> {
  return invoke<boolean>("terminal_webgl_permis").then((v) => v !== false, () => true);
}

/** Cree l'onglet et le terminal. La connexion elle-meme est faite par l'appelant. */
async function newSessionShell(label: string) {
  // xterm.js vit hors du paquet principal (voir xterm-charge.ts) : déjà là
  // après le premier terminal, ou déjà en route depuis l'accueil. La graisse
  // grasse de la police vient avec lui (C-front-8) : le rendu WebGL met les
  // glyphes en cache, un gras dessiné avec la police de repli le resterait.
  const [{ Terminal, FitAddon, WebglAddon, SearchAddon, SerializeAddon, WebLinksAddon }, , webglAutorise] = await Promise.all([chargerXterm(), ensureGrasseChargee(), terminalWebglPermis()]);
  const id = state.nextId++;
  const term = new Terminal({
    theme: terminalTheme(),
    fontFamily: FONT_STACK,
    // Taille entiere : une valeur fractionnaire donne un rendu flou.
    fontSize: state.terminalFontSize,
    lineHeight: 1.25,
    letterSpacing: 0,
    fontWeight: "400",
    fontWeightBold: "600",
    // Un curseur qui clignote pour qui a demandé au système de ne plus rien
    // animer : la CSS respectait `prefers-reduced-motion`, xterm non (audit du
    // 12 septembre 2026, C-front-10).
    cursorBlink: !window.matchMedia("(prefers-reduced-motion: reduce)").matches,
    cursorStyle: "bar",
    cursorWidth: 2,
    // Réglable dans Paramètres (audit du 27 novembre 2026, ME-2).
    scrollback: historiqueTerminal(),
    macOptionIsMeta: true,
    allowProposedApi: true,
    // Marge interieure : du texte colle au bord se lit mal.
    // (xterm n'a pas d'option de padding, on le fait en CSS sur le container.)
    drawBoldTextInBrightColors: false,
    minimumContrastRatio: 1.5,
    // Hyperliens OSC 8 (`ls --hyperlink`, gcc, systemd) : xterm les active
    // d'office, par un confirm() natif en anglais puis window.open, hors de la
    // liste blanche de Rust. Même porte que les liens repérés dans le texte
    // (audit du 12 septembre 2026, FS-3).
    linkHandler: {
      activate: (_e, uri) => {
        invoke("open_external", { url: uri }).catch(() => {});
      },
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
  tab.innerHTML = `<span class="state" title="${t("session-connexion")}"></span><span class="label"></span><span class="close">✕</span>`;
  // Sans contrôle de direction : un alias portant U+202E réordonnait le
  // libellé (audit du 12 septembre 2026, FS-10).
  tab.querySelector(".label")!.textContent = libelleSur(label);
  tab.addEventListener("click", () => focusSession(id));
  tab.querySelector(".close")!.addEventListener("click", (e) => {
    e.stopPropagation();
    void fermerOnglet({ kind: "ssh", id }); // confirmée si la session vit (C-front-6)
  });
  tabs.querySelectorAll(".tab").forEach((t) => t.classList.remove("active"));
  tabs.appendChild(tab);
  // Avant la connexion : son premier `journal-etat` trouve le voyant posé.
  poserVoyant(id, tab);

  // Zone terminal : un container par session, hidden si inactif
  $("terminal-empty").style.display = "none";
  const container = document.createElement("div");
  container.className = "xterm-container";
  container.style.position = "absolute";
  // Marge un peu plus genereuse a gauche : le texte colle au bord se lit mal.
  container.style.inset = "10px 8px 6px 14px";
  $("terminal").appendChild(container);
  term.open(container);
  // Les <style> de xterm sont refusés par la CSP (nonce de Tauri) : sans ce
  // relais, le rendu DOM de Linux perdait sa police (voir styles-xterm.ts).
  if (term.element) refleterStylesXterm(term.element);
  // Collage natif (Maj+Inser, clic du milieu, menu du système) : par la même
  // décision que Ctrl+Maj+V, confirmation comprise. Il allait droit au PTY
  // (audit du 12 septembre 2026, FS-2, contrat K9).
  intercepterCollageNatif(container, term);

  // Rendu GPU : nettement plus net et plus fluide que le rendu DOM.
  // On replie si le contexte WebGL est indisponible (machine virtuelle, pilote
  // graphique limite) — mieux vaut un rendu moins beau qu'un terminal qui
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
    /* rendu DOM par defaut */
  }
  if (state.rendu === null) noterRendu(rendu);

  const search = new SearchAddon();
  term.loadAddon(search);
  const serialiser = new SerializeAddon();
  term.loadAddon(serialiser);
  // Liens cliquables : ouverts dans le navigateur du systeme, jamais dans la
  // webview (qui a acces a invoke). openUrl passe par l'API Tauri.
  term.loadAddon(
    new WebLinksAddon((_e, uri) => {
      invoke("open_external", { url: uri }).catch(() => {});
    }),
  );

  // Copier/coller — indispensable, et attendu par tout le monde :
  //   Ctrl+Shift+C copie la selection, Ctrl+Shift+V colle.
  // On n'intercepte QUE ces combinaisons ; tout le reste (dont Ctrl+C
  // d'interruption) part au shell distant.
  term.attachCustomKeyEventHandler((e) => {
    // Une fenêtre ouverte par-dessus le terminal (enregistrements, tunnels,
    // confirmation…) ne lui prend pas toujours le focus : les frappes
    // partaient alors au shell DERRIÈRE la fenêtre, Échap compris, qui ne la
    // fermait donc pas. Vu en intégration le 22 novembre 2026 : Échap sur la
    // liste des enregistrements arrivait au shell, la fenêtre restait ouverte
    // et la commande suivante était avalée. Tant qu'un calque est ouvert, le
    // terminal n'envoie rien, quel que soit le type d'événement, et la touche
    // remonte aux écouteurs de la fenêtre.
    if (calqueOuvert()) return false;
    if (e.type !== "keydown") return true;
    // Raccourcis de l'application : `false` et xterm n'envoie rien au shell, la
    // touche remonte aux écouteurs de la fenêtre. Ctrl+Tab partait en
    // tabulation (complétion du shell) au lieu de changer d'onglet, Ctrl+W
    // effaçait un mot ; à l'inverse Ctrl+B (préfixe de tmux) et Ctrl+K
    // (kill-line) étaient confisqués. Dans un terminal, le panneau SFTP et la
    // palette passent donc à Ctrl+Maj+B et Ctrl+Maj+K (audit du 12 septembre
    // 2026, C-front-2 et C-front-3 ; décision dans `estRaccourciApplicatif`).
    if (estRaccourciApplicatif(e)) {
      // Sans cela, Ctrl+Tab ferait sortir le focus du terminal quand il n'y a
      // pas d'autre onglet où aller.
      if (e.key === "Tab") e.preventDefault();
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
      // Copie de la selection du terminal : un rejet reste muet a dessein, le
      // geste est repetable et sans consequence (contrairement a une cle
      // publique collee dans authorized_keys), audit du 7 septembre 2026.
      copierSelection(sel);
      return false;
    }
    if (mod && e.code === "KeyV") {
      // L'action par défaut est empêchée : WebView2 y voit « coller en texte
      // brut » et faisait son propre collage natif, que l'interception
      // collait une seconde fois (« ça copie en double en SSH », 26 novembre
      // 2026). La lecture par le plugin est le seul chemin.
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
  // `input` du champ caché de xterm, comme une saisie IME, et passait donc
  // quand même au shell derrière la fenêtre (suite bout en bout Windows,
  // 22 novembre 2026). On l'arrête à la source, en phase de capture, avant
  // l'écouteur de xterm. Pas dans `onData` : il porte aussi les réponses du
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
    // Session terminee : Entree relance la connexion, le reste est ignore
    // (l'ecrire au backend ne ferait qu'afficher « Session inconnue »).
    if (s.closed) {
      if (data === "\r" && s.reconnect) void s.reconnect();
      return;
    }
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
      invoke("pty_resize", { id, cols, rows }).catch(() => {});
    }, 60);
  });

  const s: Session = { id, alias: label, term, fit, tab, search, serialiser, closed: false, etat: "connecting", reconnect: null, sftpPath: "",
    ecrire: creerEcrivainOrdonne(
      (data, secret) => invoke("pty_write", secret ? { id, data, secret: true } : { id, data }),
      (e) => term.write(`\r\n⚠️ write: ${nettoyerPourTerminal(String(e))}\r\n`),
    ) };
  s.capteur = brancherJournal(s, term);
  state.sessions.set(id, s);
  // Le nouvel onglet prend la place de l'actif (ou son volet, en vue
  // partagée) ; la vue cache le reste, bureaux RDP compris : leur conteneur
  // est absolu (inset:0) et déborderait dans la marge du terminal.
  const precedent = ongletActif();
  state.active = id;
  majMemoireOnglets();
  surFocus({ kind: "ssh", id }, precedent);
  appliquerVue();
  for (const r of rdpSessions.values()) r.tab.classList.remove("active");
  focusTerminal(s);
  return { id, term, session: s };
}

/**
 * Avertit dans le terminal si l'ecoute des evenements a echoue : sans elle,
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

/** Ouvre un port série du poste dans un onglet de terminal. */
export async function openSerie(cible: { chemin: string; vitesse: number }) {
  await ensureFontLoaded();
  const { id, term, session } = await newSessionShell(cible.chemin);
  session.serie = true;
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
      session.alias = label;
      session.tab.querySelector(".label")!.textContent = libelleSur(label);
      setSessionState(id, "live");
    } catch (e) {
      // Trouvé par l'audit du 7 septembre 2026 : « connexion-impossible »
      // n'existe dans aucun dictionnaire, t() affichait la clé brute et
      // avalait le message du cœur (port occupé, chemin absent, droits).
      // On réutilise « echec-connexion » (même variable {e}), déjà servie par
      // le chemin SSH juste en dessous.
      term.write(`\r\n\x1b[31m${nettoyerPourTerminal(tTexte("echec-connexion", { e: String(e) }))}\x1b[0m\r\n`);
      session.closed = true;
      setSessionState(id, "closed");
      throw e;
    }
  };
  // Entrée sur un onglet mort relance `connecter`, dont l'échec est déjà écrit
  // dans le terminal : la promesse rejetée partait sinon dans le vide (audit du
  // 12 septembre 2026, C-SIL-11). Le premier appel, lui, rejette : le
  // formulaire de connexion directe en a besoin.
  session.reconnect = () => connecter().catch(() => {});
  await connecter();
}

/**
 * L'hôte « doom » de la connexion directe : un onglet de terminal sans aucune
 * connexion. Le moteur tourne dans un worker de la page (voir doom-hote.ts),
 * rien ne passe par le cœur : ni PTY, ni journal de session, ni SFTP.
 */
export async function openDoom() {
  await ensureFontLoaded();
  const { id, term, session } = await newSessionShell("doom");
  // Mêmes exclusions qu'un port série : pas de SFTP, pas de sonde, pas de
  // relevé de commandes. Et le clavier ne part pas au cœur, qui ne connaît
  // pas cet onglet.
  session.serie = true;
  session.ecrire = () => {};
  sftpSyncButton();
  // Des cellules sans interligne : les deux pixels d'une cellule (demi-bloc)
  // ont alors la même hauteur, l'image n'est pas rayée.
  term.options.lineHeight = 1;
  session.fit.fit();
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
        peindre: state.rendu !== "webgl",
        visible: () => !document.hidden && !!term.element && term.element.offsetParent !== null,
        couvert: calqueOuvert,
        surFin: () => {
          arreter = null;
          markClosed(session, `── ${t("session-terminee-minuscule")} ──`);
        },
      });
    } catch (e) {
      // Une fin de partie pendant le chargement est déjà écrite par `surFin`.
      if (!session.closed) markClosed(session, "⚠️ " + tTexte("echec-connexion", { e: String(e) }));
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

/** Marqueur pose par le backend quand seul le mot de passe manque. */
/** Ouvre une session sur un hote declare dans ~/.ssh/config. */
export async function openSession(h: Host) {
  await ensureFontLoaded();
  const { session } = await newSessionShell(h.alias);
  warnIfDeaf(session.term);
  session.reconnect = () => connectByAlias(session, h);
  await connectByAlias(session, h);
}

/**
 * Connecte (ou reconnecte) un onglet existant a un hote de `~/.ssh/config`.
 * Le meme id est reutilise : le backend remplace l'ancienne session.
 */
async function connectByAlias(s: Session, h: Host) {
  const { id, term } = s;
  s.closed = false;
  setSessionState(id, "connecting");
  // Composée par `etiquetteHote`, qui neutralise les caractères de contrôle :
  // ces trois champs viennent de ~/.ssh/config, qu'un autre outil a pu piéger,
  // et l'étiquette part à la fois dans le terminal et dans la modale de mot de
  // passe. Trouvé par la relecture de l'audit du 9 septembre 2026 : le
  // durcissement n'avait couvert que le CLI `avash list`, pas le Tauri.
  const label = etiquetteHote(h);

  // Un hote sans IdentityFile n'a aucun moyen de s'authentifier : autant
  // demander le mot de passe AVANT, plutot que d'echouer puis redemander.
  let password: string | null = null;
  let rememberAsked = false;
  try {
    // `host_needs_password` tient compte du trousseau : si un mot de passe
    // y est deja memorise, on ne redemande rien.
    if (await invoke<boolean>("host_needs_password", { alias: h.alias })) {
      const rep = await askPassword(label, undefined, () => state.sessions.has(id));
      // Annulation : l'onglet existe déjà (créé avant la connexion), il doit
      // dire qu'il est fermé et se relancer par Entrée. Audit du 27 novembre
      // 2026 (FI-11) : ce `return` nu datait d'avant la création anticipée de
      // l'onglet, qui restait figé sur « connexion en cours » pour toujours.
      if (!rep) {
        markClosed(s, t("connexion-annulee"));
        return;
      }
      password = rep.password;
      rememberAsked = rep.remember;
    }
  } catch {
    /* on tentera sans, le backend dira ce qui manque */
  }

  term.write(`\x1b[90m${nettoyerPourTerminal(tTexte("connexion-a", { cible: label }))}\x1b[0m\r\n`);

  // Trois mots de passe refusés au plus. La clé d'hôte oubliée puis réapprise
  // n'en fait pas partie : elle consommait un des trois essais, et le
  // troisième mot de passe saisi n'était jamais essayé (audit du 12 septembre
  // 2026, C-front-13). Elle ne se réapprend qu'une fois : un serveur dont la
  // clé change encore s'arrête là.
  let refuses = 0;
  let cleReapprise = false;
  for (;;) {
    // L'onglet a pu être fermé pendant qu'on attendait : sans cette garde, la
    // boucle continuait pour un onglet qui n'existe plus — une modale « Mot de
    // passe » s'ouvrait pour lui, et la remplir établissait une vraie session
    // SSH sur le serveur, aussitôt jetée. Les autres branches écrivaient dans
    // un Terminal déjà détruit.
    if (!state.sessions.has(id)) return;
    try {
      await invoke("pty_open", { id, alias: h.alias, password, cols: term.cols, rows: term.rows });
      setSessionState(id, "live");
      // On ne memorise qu'apres une connexion REUSSIE : enregistrer un mot
      // de passe refuse le ferait redemander a chaque fois sans jamais
      // marcher, et l'utilisateur ne saurait pas d'ou vient l'echec.
      if (password && rememberAsked) {
        await invoke("password_save", {
          addr: h.hostname ?? h.alias,
          port: h.port,
          user: h.user ?? null,
          password,
        }).catch((e) => term.write(`\r\n\x1b[33m⚠️ ${nettoyerPourTerminal(tTexte("memorisation-impossible", { e: String(e) }))}\x1b[0m\r\n`));
      }
      return;
    } catch (e) {
      const msg = String(e);
      if (isHostKeyChanged(msg)) {
        // Le message peut porter du texte venu du serveur : on retire tous les
        // marqueurs internes (pas seulement celui-ci) et les caractères de
        // contrôle avant de le montrer dans la boîte de confirmation.
        const clean = nettoyerPourTerminal(nettoyerMarqueurs(msg));
        if (cleReapprise) {
          markClosed(s, clean);
          return;
        }
        const ok = await askConfirm(`${clean}\n\n${t("cle-hote-oublier-question")}`);
        if (!ok) {
          markClosed(s, t("connexion-annulee-cle-changee"));
          return;
        }
        try {
          await invoke("known_hosts_forget", { addr: h.hostname ?? h.alias, port: h.port ?? null });
          term.write(`\x1b[33m⚠️ ${t("cle-hote-oubliee-nouvelle-tentative")}\x1b[0m\r\n`);
        } catch (fe) {
          markClosed(s, tTexte("cle-hote-oubli-impossible", { e: String(fe) }));
          return;
        }
        cleReapprise = true;
        continue; // réessayer : TOFU réapprend la nouvelle clé
      }
      if (!isPasswordRequired(msg)) {
        // Fermeture volontaire pendant la connexion : rien à signaler, l'onglet
        // n'existe plus. Le back le marque explicitement.
        if (msg.includes("[AVASH_ANNULE]")) return;
        markClosed(s, "⚠️ " + tTexte("echec-connexion", { e: msg }));
        return;
      }
      // Mot de passe manquant, ou refusé : on redemande, trois refus au plus.
      if (password !== null) refuses++;
      if (refuses >= 3) {
        markClosed(s, "⚠️ " + t("trois-tentatives"));
        return;
      }
      const rep = await askPassword(
        label,
        password === null ? undefined : t("mdp-refuse-nouvelle-tentative"),
        () => state.sessions.has(id),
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
 * Marque un onglet termine et explique quoi faire : sans cette ligne,
 * l'utilisateur ne sait pas si ca charge encore ni comment relancer.
 */
function markClosed(s: Session, raison: string) {
  // Trouvé par l'audit du 9 septembre 2026 : ce texte peut contenir un message
  // du serveur distant (invite `keyboard-interactive` recopiée par le cœur), et
  // il partait tel quel dans xterm.js, donc avec ses séquences ANSI, capables
  // d'effacer l'écran ou d'imiter une invite locale.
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
  s.term.write(
    `\r\n\x1b[31m${why}\x1b[0m\r\n` +
      `\x1b[90m── \x1b[0m\x1b[1m${t("touche-entree")}\x1b[0m\x1b[90m : ${t("se-reconnecter")} · \x1b[0m` +
      `\x1b[1mCtrl+W\x1b[0m\x1b[90m : ${t("fermer-l-onglet")} ──\x1b[0m\r\n`,
  );
}

/**
 * Ouvre une session sur une adresse saisie a la main.
 *
 * Contrairement au chemin par alias, l'echec doit remonter a l'appelant :
 * le formulaire affiche le message et reste ouvert pour corriger la saisie.
 * On referme donc l'onglet plutot que de laisser une coquille morte.
 */
/// `alias` : le nom sous lequel l'hôte vient d'être enregistré, s'il l'a été.
///
/// Sans lui, l'onglet s'intitulait `utilisateur@adresse` alors que l'hôte
/// portait un alias, et la session n'était rattachée à aucune ligne de la barre
/// latérale — voyant éteint, menu qui ne la reconnaît pas. Il fallait fermer
/// l'onglet et se reconnecter depuis la liste pour retrouver le bon nom.
export async function openManualSession(cible: ManualTarget, alias?: string) {
  await ensureFontLoaded();
  // Sans alias, « utilisateur@adresse », et le port quand ce n'est pas le 22 :
  // deux connexions directes à la même machine se distinguent (#185).
  const { id, term, session } = await newSessionShell(alias?.trim() || libelleOnglet({ user: cible.user, host: cible.addr, port: cible.port }, "ssh"));
  warnIfDeaf(term);
  try {
    await connectManual(session, cible);
  } catch (e) {
    closeSession(id);
    throw e;
  }
  // Retenue pour la proposer au prochain lancement (#189) : hôte, port,
  // utilisateur, rien de la cible qui porte le mot de passe. Seulement une
  // fois la connexion établie (relecture adverse) : une adresse fautive ou un
  // mot de passe refusé ne laisse rien sur le disque.
  session.directe = { protocole: "ssh", host: cible.addr, port: cible.port ?? 22, user: cible.user };
  majMemoireOnglets();
  // La cible (mot de passe compris) reste en memoire le temps de l'onglet :
  // la reconnexion ne redemande rien. Un echec s'affiche alors dans le
  // terminal, l'onglet n'a plus de formulaire a qui remonter.
  session.reconnect = async () => {
    try {
      await connectManual(session, cible);
    } catch (e) {
      if (String(e).includes("[AVASH_ANNULE]")) return;
      markClosed(session, "⚠️ " + tTexte("echec-connexion", { e: String(e) }));
    }
  };
}

async function connectManual(s: Session, cible: ManualTarget) {
  const { id, term } = s;
  s.closed = false;
  setSessionState(id, "connecting");
  // Le port, toujours, comme pour un hôte déclaré (#185, relecture).
  term.write(`\x1b[90m${nettoyerPourTerminal(tTexte("connexion-a", { cible: cibleIdentifiants({ user: cible.user, host: cible.addr, port: cible.port }, "ssh") }))}\x1b[0m\r\n`);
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
  // Le cœur renvoie toujours « utilisateur@adresse ». L'onglet, lui, a déjà été
  // nommé par `newSessionShell` — avec l'alias sous lequel l'hôte vient d'être
  // enregistré, le cas échéant. L'écraser ici rendait le titre faux, et il le
  // restait jusqu'à ce qu'on ferme l'onglet et rouvre depuis la barre latérale.
  if (!s.alias) {
    s.alias = label;
    s.tab.querySelector(".label")!.textContent = libelleSur(label);
  }
  setSessionState(id, "live");
}

function focusTerminal(s: Session) {
  s.term.focus();
  requestAnimationFrame(() => s.fit.fit());
}

/** L'onglet actif, tel que la vue partagée le nomme. */
export function ongletActif(): { kind: "ssh" | "rdp"; id: number } | null {
  if (state.active === null) return null;
  return rdpSessions.has(state.active) ? { kind: "rdp", id: state.active } : { kind: "ssh", id: state.active };
}

export function focusSession(id: number) {
  const precedent = ongletActif();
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
  // « open » du panneau : au retour d'un onglet RDP, qui l'avait masquee, elle
  // la remet selon `sftp.open`. Trouve par l'audit du 7 septembre 2026.
  sftpAppliquerVue();
  if (sftp.open && cur) void sftpOpenAt(cur, cur.sftpPath);
  // Plus de `renderHosts()` ici : un clic d'onglet ne change ni la liste ni
  // `pickedAlias`, la reconstruction ne servait à rien (C-front-1).
}

export function closeSession(id: number) {
  const s = state.sessions.get(id);
  if (!s) return;
  surFermeture({ kind: "ssh", id });
  s.aLaFermeture?.();
  invoke("pty_close", { id }).catch(() => {});
  // Le conteneur se retient AVANT de disposer du terminal : après, xterm a
  // détaché son élément et `parentElement` ne mène plus nulle part ; chaque
  // onglet fermé laissait un conteneur vide dans la zone centrale.
  const conteneur = s.term.element?.parentElement;
  cesserStylesXterm(s.term.element);
  // Le capteur du journal d'abord (audit du 27 novembre 2026, ME-1) : son
  // minuteur d'écho (1,5 s) lisait sinon le terminal détruit et notait dans le
  // journal d'un onglet que le cœur ne connaît plus ; l'échec signalé
  // (« journal : écriture impossible ») faisait taire les vraies erreurs.
  s.capteur?.dispose();
  s.term.dispose();
  s.tab.remove();
  oublierVoyant(id);
  conteneur?.remove();
  state.sessions.delete(id);
  // La pastille de l'hôte s'éteint avec l'onglet ; elle restait verte jusqu'au
  // rendu suivant (audit du 12 septembre 2026).
  rafraichirLignes([`ssh:${s.alias}`]);
  majMemoireOnglets();
  if (state.active === id) {
    // Le repli se faisait sur la première session SSH seulement : fermer le
    // dernier onglet SSH pendant qu'un bureau RDP vivait affichait l'écran
    // « Aucune session » par-dessus une session bien vivante. On reprend
    // l'ordre réel des onglets, les deux protocoles confondus.
    const suivant = orderedTabs().find((t) => !(t.kind === "ssh" && t.id === id));
    if (!suivant) {
      state.active = null;
      $("terminal-empty").style.display = "flex";
      // Le panneau SFTP appartient a une session : sans session, il n'a plus
      // rien a montrer. On le ferme en meme temps que la derniere connexion.
      sftp.open = false;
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
    // Les quatre écoutes partent ensemble : elles s'enchaînaient, quatre
    // allers-retours au démarrage pour ce qui en vaut un (audit du
    // 12 septembre 2026, C-front-9).
    await Promise.all([
    listen<PtyPayload>("pty-output", (ev) => {
      const { id, data, seq } = ev.payload;
      const s = state.sessions.get(id);
      if (!s) return;
      // Onglet actif ou non, le terminal garde tout. L'accusé part une fois
      // xterm passé sur ces octets, un seul par message : c'est lui qui
      // retient le relais côté Rust. Sans lui, `cat` d'un gros journal
      // remplissait sans borne la file d'évaluation de la webview et celle de
      // xterm, et Ctrl+C attendait derrière (C-front-4, contrat K6).
      s.term.write(data, typeof seq === "number" ? () => { invoke("pty_ack", { id, seq }).catch(() => {}); } : undefined);
    }),
    listen<{ id: number; label: string; os: OsInfo }>("host-os", (ev) => {
      rememberOs(ev.payload.label, ev.payload.os);
      rafraichirLignes([`ssh:${ev.payload.label}`]);
    }),
    listen<{ id: number }>("pty-closed", (ev) => {
      const s = state.sessions.get(ev.payload.id);
      // Un evenement d'une session deja remplacee (reconnexion) ne doit pas
      // marquer la nouvelle comme morte.
      if (!s || s.closed) return;
      markClosed(s, `── ${t("session-terminee-minuscule")} ──`);
    }),
    // L'enregistrement a échoué en cours de route (disque plein) : le back a
    // retiré l'enregistreur, on éteint le voyant et on prévient, plutôt que de
    // laisser croire à un fichier complet. Trouvé par l'audit du 7 septembre 2026.
    listen<{ id: number; chemin: string; erreur: string }>("enregistrement-erreur", (ev) => {
      const s = state.sessions.get(ev.payload.id);
      s?.tab.classList.remove("rec");
      notifyErreur(tTexte("enregistrement-erreur", { e: ev.payload.erreur }));
    }),
    ]);
  } catch (e) {
    // Un echec ici rend TOUS les terminaux muets : la sortie du serveur
    // n'arrive jamais. Le signaler visiblement plutot que dans une console
    // que personne n'ouvre — c'est ce silence qui a masque l'absence de
    // permissions Tauri (capabilities/default.json).
    ptyListenError = String(e);
    console.warn("Écoute des événements PTY indisponible :", e);
  }
}

/** Renseigne si l'ecoute des evenements a echoue au demarrage. */
let ptyListenError: string | null = null;

// Le trousseau du système ne répond pas (D-Bus absent, portefeuille verrouillé
// et refusé) : le cœur le dit une fois par lancement. Sans cela, un trousseau
// en panne passait pour « aucun mot de passe mémorisé », et un bureau RDP
// échouait en « mot de passe refusé » alors que le mot de passe était bon
// (audit du 12 septembre 2026, C-SIL-8, contrat K1). La phrase est composée
// par le cœur (`message_trousseau`, commands/secrets.rs), cause comprise.
void listen<{ message: string }>("trousseau-indisponible", (ev) => {
  notifyErreur(ev.payload.message);
}).catch((e) => console.warn("Écoute du trousseau indisponible :", e));

// Windows : Avash lancé sur l'écran du poste puis repris par RDP, ou
// l'inverse. Les arguments de WebView2 (composition logicielle contre les
// carrés noirs) sont figés au lancement : seul un redémarrage les adapte.
// Le cœur le signale une fois (audit du 27 novembre 2026, WI-10).
void listen<{ distante: boolean }>("session-distante-changee", (ev) => {
  notify(t(ev.payload.distante ? "session-devenue-distante" : "session-redevenue-locale"), "info");
}).catch((e) => console.warn("Écoute du type de session indisponible :", e));

/** L'ecran d'accueil s'adapte : sans hote, « double-clic » n'aide personne. */
function refreshEmptyHint() {
  $("empty-hint").textContent =
    state.hosts.length === 0
      ? t("accueil-aucun-hote")
      : t("double-clic-sur-un-hote-pour-te-connecter");
}

/** Dernière erreur de lecture de `~/.ssh/config` et de `rdp.yaml`, montrée en
 *  tête de liste (audit du 12 septembre 2026, C-SIL-4, contrat K5). Un fichier
 *  absent n'en est pas une : le cœur rend alors une liste vide. */
let erreurConfigSsh: string | null = null;
let erreurRdpYaml: string | null = null;

export async function loadHosts() {
  // Les trois lectures s'enchaînaient, chacune attendant la précédente : trois
  // allers-retours IPC en série sur le chemin du tout premier affichage, alors
  // qu'elles ne dépendent pas les unes des autres.
  //
  // Une lecture en échec gardait « Aucun hôte » à l'écran, message d'un poste
  // sans configuration, et l'erreur partait dans une console que personne
  // n'ouvre : on croyait sa configuration perdue. On garde la liste d'avant,
  // on le dit dans la liste et par une notification (une fois par erreur).
  const avantSsh = erreurConfigSsh, avantRdp = erreurRdpYaml;
  const [hotes, bureaux, dossiers] = await Promise.all([
    invoke<Host[]>("list_hosts").then(
      (h) => { erreurConfigSsh = null; return h; },
      (e) => { erreurConfigSsh = String(e); return state.hosts; },
    ),
    invoke<RdpHostT[]>("rdp_hosts").then(
      (b) => { erreurRdpYaml = null; return b; },
      (e) => { erreurRdpYaml = String(e); return state.rdpHosts; },
    ),
    invoke<string[]>("folders_list").catch(() => [] as string[]),
  ]);
  if (erreurConfigSsh && erreurConfigSsh !== avantSsh) notifyErreur(tTexte("config-ssh-illisible", { e: erreurConfigSsh }));
  if (erreurRdpYaml && erreurRdpYaml !== avantRdp) notifyErreur(tTexte("rdp-yaml-illisible", { e: erreurRdpYaml }));
  state.hosts = hotes;
  state.rdpHosts = bureaux;
  state.folders = dossiers;
  renderHosts();
  refreshEmptyHint();
}

// Search sidebar
const searchEl = $("search") as HTMLInputElement;
// Un rendu complet par frappe : à 200 hôtes, chaque ligne coûte une analyse
// HTML, quatre requêtes de sélecteur et six écouteurs. On regroupe les frappes
// d'une même rafale sur une image, ce qui reste imperceptible à la saisie.
let rechercheEnAttente: number | undefined;
searchEl.addEventListener("input", () => {
  state.filter = searchEl.value;
  window.clearTimeout(rechercheEnAttente);
  rechercheEnAttente = window.setTimeout(renderHosts, 50);
});

// Palette
const paletteEl = $("palette") as HTMLDivElement;
const paletteInput = $("palette-input") as HTMLInputElement;
function paletteOpen() {
  paletteEl.classList.add("open");
  paletteInput.value = "";
  paletteIndex = 0;
  // aria-expanded suit l'état réel de la liste : le combobox annonce « développé »
  // tant que la palette est ouverte (trouvé par l'audit du 7 septembre 2026).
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
 *  plus récent (audit du 12 septembre 2026, C-SIL-3). */
function titreSante(cle: string, maintenant: number): string {
  const s = state.sante.get(cle);
  if (!s) return "";
  const vu = s.etat === "joignable"
    ? tTexte("sante-joignable", { ms: s.latence_ms })
    : tTexte(s.etat === "inconnu" ? "sante-inconnu" : "sante-injoignable", { raison: s.raison });
  if (!santePerimee(s, maintenant) || typeof s.quand !== "number") return vu;
  return `${vu} · ${tTexte("sante-sondee", { quand: ilYA(maintenant - s.quand, langue()) })}`;
}

const SANTE_KEY = "avash.sante";

/** La dernière sonde survit au relancement, datée : les voyants reviennent
 *  grisés passé une heure, et rien au-delà de sept jours (audit du
 *  12 septembre 2026, C-SIL-3 : un hôte vu joignable lundi restait vert
 *  vendredi, la sonde au démarrage étant coupée par défaut). */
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
    const up = r.filter((x) => x.sante.etat === "joignable").length;
    if (!silencieux) notify(tTexte("sante-bilan", { up, down: r.length - up }), up === r.length ? "succes" : "info");
  } catch (e) {
    if (!silencieux) notifyErreur(tTexte("sante-impossible", { e: String(e) }));
  } finally {
    santeEnCours = false;
  }
}

/** « Exporter un diagnostic… » : l'utilisateur choisit où, le cœur écrit
 *  (versions, système, configuration en nombre, journaux du processus de
 *  bureau distant ; jamais un mot de passe). Ce qu'on joint à un ticket.
 *
 *  Contrat K13 (audit du 12 septembre 2026) : la page ne choisit plus le
 *  chemin. La commande ouvre elle-même « Enregistrer sous » et rend le chemin
 *  écrit, `null` si l'utilisateur renonce ; un script dans la webview ne peut
 *  donc plus faire écrire le diagnostic où il veut. */
async function exporterDiagnostic(): Promise<void> {
  try {
    const ecrit = await invoke<string | null>("diagnostic_exporter");
    if (ecrit) notify(tTexte("diagnostic-ecrit", { chemin: ecrit }), "succes");
  } catch (e) {
    notifyErreur(tTexte("diagnostic-erreur", { e: String(e) }));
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
    // Fichiers par le presse-papiers RDP : seulement sur un bureau distant actif.
    ...(bureauActif() !== null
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
        // Les textes produits par le code se retraduisent au prochain rendu :
        // on en provoque un tout de suite pour la barre latérale.
        renderHosts();
        majReperesJournal();
        notify(t("langue-changee"), "succes");
      },
    },
  ];
}

function renderPalette() {
  const q = paletteInput.value.toLowerCase();
  const res = $("palette-results");
  res.innerHTML = "";

  // Les deux protocoles, comme dans la barre latérale : un bureau RDP était
  // jusqu'ici introuvable à la palette, alors qu'elle promet « un nom d'hôte ».
  paletteEntrees = [
    ...commandesPalette().filter((c) => !q || c.nom.toLowerCase().includes(q)),
    ...filterHosts(state.hosts, q).map((h) => ({
      nom: h.alias,
      detail: `${h.user ?? "?"}@${h.hostname ?? h.alias}`,
      icone: "terminal",
      ouvrir: () => void openSession(h),
    })),
    ...state.rdpHosts
      .filter((h) => !q || h.name.toLowerCase().includes(q) || h.host.toLowerCase().includes(q))
      .map((h) => ({
        nom: h.name,
        detail: `${h.user}@${h.host}:${h.port}`,
        icone: "monitor",
        ouvrir: () => void connectRdpSaved(h),
      })),
  ];

  if (paletteEntrees.length === 0) {
    // Aucune option rendue : l'input ne doit plus désigner de descendant actif,
    // sinon aria-activedescendant pointe dans le vide (audit du 7 septembre 2026).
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
    // Seul le surlignage bouge : chaque flèche reconstruisait toutes les
    // lignes, 6000 nœuds par seconde en répétition clavier sur 200 hôtes
    // (audit du 12 septembre 2026, C-front-12). `renderPalette` ne sert plus
    // qu'à la saisie.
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
/** Le focus est-il dans un terminal ? Ctrl+K et Ctrl+B y vont au shell. */
function terminalFocalise(): boolean {
  return !!(document.activeElement as HTMLElement | null)?.closest(".xterm");
}
document.addEventListener("keydown", (e) => {
  // Dans un terminal, Ctrl+K est le kill-line de readline : la palette y
  // demande Ctrl+Maj+K (audit du 12 septembre 2026, C-front-3).
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k" && ouvrePaletteOuPanneau(e, terminalFocalise())) {
    // Ne pas s'ouvrir par-dessus une boîte de dialogue : la palette prenait le
    // focus à la demande de mot de passe, et la frappe suivante — le mot de
    // passe — partait en clair dans son champ de recherche.
    if (document.querySelector(".modal-backdrop.open")) return;
    e.preventDefault();
    paletteOpen();
  }
});

// Le redimensionnement a la souris envoie des dizaines d'evenements par
// seconde ; ajuster le terminal a chacun (canvas WebGL refait, shell distant
// notifie) figeait l'interface. Un seul ajustement par image suffit.
let resizeRaf = 0;
window.addEventListener("resize", () => {
  if (resizeRaf) return;
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0;
    // Tous les terminaux affichés, pas seulement l'actif : en vue partagée,
    // l'autre volet change de taille aussi.
    for (const o of ongletsAffiches()) if (o.kind === "ssh") state.sessions.get(o.id)?.fit.fit();
  });
});

// ---------- Amorçage ----------
//
// En dernier, une fois tout branché : langue, icônes, thème, contrôles de
// fenêtre, puis la liste des hôtes et la police du terminal.

appliquerLangue();
hydrateIcons();
$("theme-toggle").addEventListener("click", cycleTheme);
// La taille du texte retenue, avant le premier terminal.
state.terminalFontSize = tailleTexte();
brancherParametres({ langue: () => renderHosts() });
applyTheme();
void setupWindowControls();

restaurerSante();
// Les jours du journal des commandes au-delà de la durée de conservation.
purgerJournal();
// Sans trousseau, le journal des sessions tourne sous une clé éphémère : la
// phrase de passe est proposée tout de suite, jamais imposée.
void proposerPhraseJournal();
void loadHosts().then(() => {
  if (sondeAuDemarrage()) void verifierSante(true);
  // Les onglets de la dernière fois : proposés, jamais imposés.
  void proposerRestauration(async (o) => {
    if (o.kind === "ssh") {
      const h = state.hosts.find((x) => x.alias === o.alias);
      if (h) await openSession(h);
    } else if (o.kind === "rdp") {
      const b = state.rdpHosts.find((x) => x.id === o.host_id);
      if (b) await connectRdpSaved(b);
    } else {
      // Un échec (mot de passe refusé, hôte injoignable) se dit, puis on
      // passe à la suivante : l'onglet SSH direct se referme sur échec.
      await rouvrirConnexionDirecte(o, { ssh: (c) => openManualSession(c), bureau: (c) => openRdp(c) })
        .catch((e) => notifyErreur(tTexte("echec-connexion", { e: String(e) })));
    }
  });
});
// Prechargement : au moment du clic, la police est deja prete.
void ensureFontLoaded();
// Le terminal se charge à l'oisiveté, après l'accueil : le premier onglet ne
// l'attend pas, et l'accueil ne l'a pas attendu non plus.
(window.requestIdleCallback ?? ((f: () => void) => setTimeout(f, 0)))(() => void chargerXterm());
