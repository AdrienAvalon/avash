// Dossiers : création, menu contextuel, déplacement d'hôtes.

import { invoke } from "@tauri-apps/api/core";
import { allFolderPaths } from "./filters";
import { $, collapsedFolders, saveCollapsed, state } from "./etat";
import { askText } from "./dialogues";
import { closeAllContextMenus, placerMenu } from "./menu-hote";
import { loadHosts, renderHosts, setupFolderDrop } from "./main";
import { basculerProtection, deplacerProtection, dossierProtege, habitants, oublierProtection } from "./protection";
import { deplacerVues } from "./vues";
import { setTitlebar } from "./titre";
import { nomDe, rangerHotes, supprimerDossier } from "./gestion-hotes";
import { nouvelHote } from "./menu-hote";
import { ouvrirReglagesDossier } from "./reglages-dossier";
import { notify, notifyErreur } from "./notifications";
import { t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { deplacerFiltre } from "./ecran-hotes";

// ---------- Gestion des dossiers (création, menu, déplacement) ----------

/** Ensemble des dossiers connus (registre + dérivés des hôtes), triés. */
function allFolders(): string[] {
  return allFolderPaths(state.folders, [
    ...state.hosts.map((h) => h.folder ?? ""),
    ...state.rdpHosts.map((h) => h.folder ?? ""),
  ]);
}

async function createFolder(parent: string) {
  const name = await askText(
    parent ? t("dossiers-nouveau-sous-dossier") : t("nouveau-dossier-2"),
    parent ? tTexte("dossiers-dans", { parent }) : t("dossiers-nom"),
    "",
    t("creer"),
  );
  if (!name || !name.trim()) return;
  const path = parent ? `${parent}/${name.trim()}` : name.trim();
  try {
    await invoke("folder_create", { path });
    collapsedFolders.delete(parent);
    saveCollapsed();
    await loadHosts();
  } catch (e) {
    notifyErreur(tTexte("dossiers-creation-impossible", { e: messageCoeur(e) }));
  }
}

$("new-folder-btn").addEventListener("click", () => void createFolder(""));

export function openFolderMenu(path: string, e: MouseEvent) {
  closeAllContextMenus();
  const m = $("folder-context");
  m.dataset.path = path;
  m.querySelector('[data-act="protect"]')!.textContent = t(dossierProtege(path) ? "dossier-ne-plus-proteger" : "dossier-proteger");
  placerMenu(m, e);
  m.classList.add("open");
}
window.addEventListener("click", () => $("folder-context").classList.remove("open"));
$("folder-context").addEventListener("click", async (e) => {
  const act = (e.target as HTMLElement).closest("[data-act]")?.getAttribute("data-act");
  const path = $("folder-context").dataset.path ?? "";
  $("folder-context").classList.remove("open");
  if (!act || !path) return;
  if (act === "new") {
    await createFolder(path);
  } else if (act === "rename") {
    const leaf = path.split("/").pop() ?? path;
    const name = await askText(t("dossiers-renommer"), tTexte("dossiers-nouveau-nom", { nom: leaf }), leaf, t("renommer-action"));
    if (!name || !name.trim() || name.trim() === leaf) return;
    const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
    await renommerDossier(path, `${parent}/${name}`, "dossiers-renommage-impossible");
  } else if (act === "host") {
    nouvelHote(path);
  } else if (act === "move") {
    openMoveFolder(path);
  } else if (act === "settings") {
    await ouvrirReglagesDossier(path);
  } else if (act === "protect") {
    basculerProtection(path);
    renderHosts();
    setTitlebar();
  } else if (act === "delete" || act === "delete-all") {
    await supprimerDossier(path, act === "delete-all");
  }
});

/** Un chemin de dossier tel que le natif le garde (`folders::normalize`) : la
 *  protection, les vues et le filtre se rangent sous le même nom que lui. */
const normaliser = (chemin: string): string =>
  chemin.split("/").map((s) => s.trim()).filter((s) => s !== "" && s !== "." && s !== ".." && !/\p{Cc}/u.test(s)).join("/");

/** Renomme ou déplace un dossier, avec tout ce qui le cite. */
async function renommerDossier(de: string, voulu: string, echec: "dossiers-renommage-impossible" | "deplacement-impossible"): Promise<void> {
  const vers = normaliser(voulu);
  if (!vers || vers === de) return;
  // Le renommage natif fusionnerait deux dossiers du même nom, et le choix de
  // protection de l'un passerait à l'autre.
  if (allFolders().includes(vers)) {
    notifyErreur(tTexte("dossier-existe-deja", { chemin: vers }));
    return;
  }
  try {
    await invoke("folder_rename", { from: de, to: vers });
    deplacerProtection(de, vers, true);
    deplacerVues(de, vers);
    deplacerFiltre(de, vers);
    await loadHosts();
    // Un bloc `Host a b` ne se range pas : ses hôtes restent dans l'ancien
    // dossier, qui garde alors sa protection.
    const restes = habitants(de).filter((nom) => !habitants(vers).includes(nom));
    if (restes.length === 0) oublierProtection(de, vers);
    else notify(tTexte("dossier-hotes-restes", { noms: restes.join(", "), chemin: de }), "attention");
  } catch (e) {
    notifyErreur(tTexte(echec, { e: messageCoeur(e) }));
  }
}

/** Ce que la fenêtre « Déplacer » déplace : des hôtes, ou un dossier. */
let deplacer: ((dossier: string) => Promise<void>) | null = null;

/** Ouvre la fenêtre « Déplacer ». `actuel` est marqué et désactivé (y déplacer
 *  ne ferait rien) ; `interdit` écarte un dossier de la liste. */
function ouvrirDeplacer(
  titre: string,
  actuel: string | null,
  interdit: (dossier: string) => boolean,
  agir: (dossier: string) => Promise<void>,
) {
  deplacer = agir;
  $("move-error").hidden = true;
  ($("move-new") as HTMLInputElement).value = "";
  ($("move-submit") as HTMLButtonElement).disabled = true;
  $("move-modal-title").textContent = titre;
  const listEl = $("move-list");
  listEl.innerHTML = "";
  const addRow = (label: string, folder: string) => {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "move-row";
    const ici = folder === actuel;
    row.textContent = ici ? tTexte("dossiers-actuel", { dossier: label }) : label;
    row.disabled = ici;
    if (ici) row.setAttribute("aria-current", "true");
    row.addEventListener("click", () => void doMove(folder));
    listEl.appendChild(row);
  };
  addRow(t("dossiers-racine"), "");
  for (const f of allFolders()) if (!interdit(f)) addRow(f, f);
  $("move-modal").classList.add("open");
  focusEnVue = window.setTimeout(() => ($("move-new") as HTMLInputElement).focus(), 30);
}
/** La saisie prend le clavier un peu après l'ouverture ; refermée avant, plus. */
let focusEnVue = 0;
export function closeMoveModal() {
  window.clearTimeout(focusEnVue);
  $("move-modal").classList.remove("open");
  deplacer = null;
}
async function doMove(folder: string) {
  const agir = deplacer;
  if (!agir) return;
  closeMoveModal();
  await agir(folder);
}

/** Déplacer des hôtes (clés `ssh:alias`, `rdp:id`) : un seul est nommé. */
export function openMoveModal(cles: string[]) {
  if (cles.length === 0) return;
  const dossiers = new Set(cles.map((c) => (c.startsWith("rdp:")
    ? state.rdpHosts.find((h) => h.id === c.slice(4))
    : state.hosts.find((h) => h.alias === c.slice(4)))?.folder ?? ""));
  ouvrirDeplacer(
    cles.length === 1 ? tTexte("deplacer-hote-vers", { nom: nomDe(cles[0]) }) : tTexte("deplacer-hotes-vers", { n: cles.length }),
    dossiers.size === 1 ? [...dossiers][0] : null,
    () => false,
    (dossier) => rangerHotes(cles, dossier),
  );
}

/** Ranger un dossier dans un autre : le même renommage, chemin compris. */
function openMoveFolder(chemin: string) {
  const nom = chemin.split("/").pop() ?? chemin;
  const parent = chemin.includes("/") ? chemin.slice(0, chemin.lastIndexOf("/")) : "";
  ouvrirDeplacer(
    tTexte("deplacer-dossier-vers", { nom }),
    parent,
    // Ni dans lui-même, ni dans un de ses sous-dossiers.
    (f) => f === chemin || f.startsWith(`${chemin}/`),
    async (dossier) => {
      await renommerDossier(chemin, `${dossier}/${nom}`, "deplacement-impossible");
    },
  );
}
$("move-cancel").addEventListener("click", closeMoveModal);
// « Créer et déplacer » n'a rien à créer tant que le champ est vide.
$("move-new").addEventListener("input", () => {
  ($("move-submit") as HTMLButtonElement).disabled = !($("move-new") as HTMLInputElement).value.trim();
});
$("move-form").addEventListener("submit", (e) => {
  e.preventDefault();
  const f = ($("move-new") as HTMLInputElement).value.trim();
  if (!f) {
    $("move-error").textContent = t("dossiers-nom-requis");
    $("move-error").hidden = false;
    return;
  }
  void doMove(f);
});

// Racine : d\u00e9poser un h\u00f4te sur la zone vide de la liste le remet \u00e0 la racine.
setupFolderDrop($("host-list"), "", false);
