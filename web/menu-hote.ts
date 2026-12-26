// Menu contextuel d'un hôte et modale de modification.

import { invoke } from "@tauri-apps/api/core";
import { type Host, libelleSur } from "./filters";
import { $, deplacerOs, sansHoteDistant, state } from "./etat";
import { MODALES_AU_DESSUS } from "./dialogues";
import { closeEditRdp, openEditRdp } from "./rdp";
import { type Operation, annoncer, supprimerHotes } from "./gestion-hotes";
import { type Avis, direAvis } from "./avis";
import { cibles } from "./selection";
import { deplacerUsage } from "./usages";
import { basculerEpingle, deplacerEpingle, libelleEpingle } from "./epingles";
import { closeMoveModal, openMoveModal } from "./dossiers";
import { fermerReglagesDossier, montrerHeritage } from "./reglages-dossier";
import { loadHosts, openSession } from "./main";
import { majMemoireOnglets } from "./onglets-restauration";
import { notify, notifyErreur } from "./notifications";
import { snippetsClose, snippetsModal } from "./snippets";
import { tunnelsClose, tunnelsOpen } from "./tunnels";
import { langue, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { basculerJournalPour, deplacerExceptionJournal, journalActifPour } from "./prefs";
import { basculerEnregistrementHote, sessionsEnregistreesPour } from "./journal-session";
import { majReperesJournal } from "./journal-commandes";
import { rangerSeparateurs } from "./separateurs-menu";

// ---------- Menu contextuel d'un hôte ----------

const MENUS_CONTEXTUELS = ["host-context", "rdp-context", "folder-context", "vue-context", "sftp-context"];

export function closeAllContextMenus() {
  for (const id of MENUS_CONTEXTUELS) $(id).classList.remove("open");
}

/**
 * Échap ferme un menu contextuel ouvert à la souris.
 *
 * Un menu ouvert au clavier (Maj+F10, voir `ouvrirMenuAuClavier`) a sa propre
 * écoute ; celle-ci couvre le clic droit, le cas courant. L'écoute se fait en
 * capture, avant le terminal : la touche ne part pas au shell distant ni ne
 * ferme la boîte d'où vient le menu. Le menu qui a le focus (ouvert au
 * clavier) garde sa propre fermeture, qui rend le focus à son origine.
 */
function fermerMenuSurEchap(e: KeyboardEvent): void {
  if (e.key !== "Escape") return;
  const ouverts = [...document.querySelectorAll<HTMLElement>(".ctx-menu.open")];
  if (ouverts.length === 0) return;
  if (ouverts.some((m) => m.contains(document.activeElement))) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  for (const m of ouverts) m.classList.remove("open");
}
window.addEventListener("keydown", fermerMenuSurEchap, true);

/** Donne le clavier au menu contextuel ouvert, depuis la ligne `origine`. */
export function focaliserMenuOuvert(origine: HTMLElement): void {
  const ouvert = MENUS_CONTEXTUELS.map((id) => $(id)).find((m) => m.classList.contains("open"));
  if (ouvert) ouvrirMenuAuClavier(ouvert, origine);
}

/** Rend un menu contextuel utilisable au clavier, après Maj+F10.
 *
 *  Le focus entre dans le menu : resté sur la ligne, les flèches et Entrée
 *  agiraient *derrière* le menu ouvert. Le focus revient à l'élément d'où l'on vient, comme pour les modales. */
// Un écouteur clavier par menu au plus : on retient le retrait du précédent
// pour l'appeler avant d'en poser un neuf.
const nettoyagesClavier = new WeakMap<HTMLElement, () => void>();
export function ouvrirMenuAuClavier(menu: HTMLElement, origine: HTMLElement): void {
  // Une fermeture souris ne retire que la classe `open` et laisse surTouche
  // attaché ; les menus étant réutilisés, les écouteurs s'empileraient. On
  // retire tout écouteur restant avant d'en poser un.
  nettoyagesClavier.get(menu)?.();
  const items = [...menu.querySelectorAll<HTMLElement>("[data-act]")].filter((i) => !i.hidden);
  if (items.length === 0) return;
  for (const i of items) i.tabIndex = -1;
  items[0].focus();
  const surTouche = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopImmediatePropagation();
      fermer();
      return;
    }
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const pas = e.key === "ArrowDown" ? 1 : -1;
      items[(i + pas + items.length) % items.length].focus();
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      // Si le focus a quitté les items (état incohérent), on ne clique rien :
      // un repli sur `items[0]` ouvrirait une session non demandée.
      if (i < 0) { fermer(); return; }
      const choisi = items[i];
      fermer();
      choisi.click();
    } else if (e.key === "Tab") {
      // Une tabulation sort du menu : on le referme plutôt que de laisser un
      // menu ouvert sans focus dedans.
      fermer();
    }
  };
  function fermer() {
    menu.removeEventListener("keydown", surTouche, true);
    nettoyagesClavier.delete(menu);
    menu.classList.remove("open");
    if (origine.isConnected) origine.focus();
  }
  menu.addEventListener("keydown", surTouche, true);
  nettoyagesClavier.set(menu, () => menu.removeEventListener("keydown", surTouche, true));
}
/**
 * Positionne un menu contextuel en le gardant dans la fenêtre.
 *
 * Aux coordonnées brutes du clic, un menu ouvert près du bas de la fenêtre
 * aurait ses dernières entrées hors d'atteinte. On mesure la taille réelle
 * plutôt que de la supposer.
 */
export function placerMenu(menu: HTMLElement, e: MouseEvent): void {
  // Avant la mesure : un séparateur masqué change la hauteur du menu.
  rangerSeparateurs(menu);
  menu.style.visibility = "hidden";
  menu.classList.add("open");
  const { width, height } = menu.getBoundingClientRect();
  menu.style.left = `${Math.max(4, Math.min(e.clientX, window.innerWidth - width - 8))}px`;
  menu.style.top = `${Math.max(4, Math.min(e.clientY, window.innerHeight - height - 8))}px`;
  menu.style.visibility = "";
}

export function openHostMenu(h: Host, e: MouseEvent) {
  closeAllContextMenus();
  const m = $("host-context");
  m.dataset.alias = h.alias;
  $("host-context-pin").textContent = libelleEpingle(`ssh:${h.alias}`);
  // L'entrée du journal dit ce qu'elle fera pour cette connexion.
  $("host-context-journal").textContent = t(journalActifPour(h.alias) ? "hote-journal-off" : "hote-journal-on");
  // L'enregistrement des sessions se lit dans le cœur : l'entrée suit dès
  // que la réponse arrive, si le menu vise toujours cet hôte.
  $("host-context-jsess").textContent = t("hote-jsess-off");
  void sessionsEnregistreesPour(h.alias).then((enregistre) => {
    if (m.dataset.alias === h.alias) $("host-context-jsess").textContent = t(enregistre === false ? "hote-jsess-on" : "hote-jsess-off");
  });
  placerMenu(m, e);
  m.classList.add("open");
}
function hideHostMenu() { $("host-context").classList.remove("open"); }
window.addEventListener("click", hideHostMenu);
window.addEventListener("blur", hideHostMenu);

$("host-context").addEventListener("click", async (e) => {
  const act = (e.target as HTMLElement).closest("[data-act]")?.getAttribute("data-act");
  const alias = $("host-context").dataset.alias;
  hideHostMenu();
  if (!alias) return;
  const h = state.hosts.find((x) => x.alias === alias);
  if (!h) return;
  if (act === "connect") {
    void openSession(h);
  } else if (act === "edit") {
    await openEditHost(alias);
  } else if (act === "pin") {
    basculerEpingle(`ssh:${alias}`);
  } else if (act === "move") {
    openMoveModal(cibles(`ssh:${alias}`));
  } else if (act === "tunnels") {
    await tunnelsOpen(alias);
  } else if (act === "journal") {
    basculerJournalPour(alias);
    majReperesJournal();
    notify(tTexte(journalActifPour(alias) ? "hote-journal-active" : "hote-journal-coupe", { alias }), "succes");
  } else if (act === "jsess") {
    await basculerEnregistrementHote(alias);
  } else if (act === "delete") {
    await supprimerHotes(cibles(`ssh:${alias}`));
  } else if (act === "forget") {
    // Succès comme échec se disent : un échec (trousseau verrouillé, D-Bus
    // absent) ne doit pas laisser croire le secret effacé.
    try {
      await invoke("password_forget", {
        alias: h.alias,
        addr: h.hostname ?? h.alias,
        port: h.port,
        user: h.user ?? null,
      });
      notify(tTexte("hote-mdp-oublie", { alias: h.alias }), "succes");
    } catch (err) {
      notifyErreur(tTexte("hote-mdp-non-oublie", { e: messageCoeur(err) }));
    }
  }
});


// ---------- Modifier un hôte ----------

/** Le formulaire sert à modifier et à créer : `e-old` vide dit « créer ». */
function preparerFiche(creer: boolean, dossier: string): void {
  $("edit-modal-title").textContent = t(creer ? "nouvel-hote" : "modifier-l-hote");
  $("e-type-ligne").hidden = !creer;
  ($("e-type") as HTMLSelectElement).value = "ssh";
  $("e-error").hidden = true;
  ($("edit-form") as HTMLFormElement).dataset.folder = dossier;
  void montrerHeritage(dossier, creer ? "" : ($("e-old") as HTMLInputElement).value);
  $("edit-modal").classList.add("open");
}

/** Ajoute un hôte sans s'y connecter. */
export function nouvelHote(dossier: string): void {
  for (const id of ["e-old", "e-alias", "e-addr", "e-port", "e-user", "e-key", "e-jump", "e-tags"]) {
    ($(id) as HTMLInputElement).value = "";
  }
  preparerFiche(true, dossier);
  setTimeout(() => ($("e-alias") as HTMLInputElement).focus(), 30);
}
// Un bureau a sa propre fiche : elle prend la suite, dans le même dossier.
$("e-type").addEventListener("change", () => {
  const protocole = ($("e-type") as HTMLSelectElement).value;
  if (protocole !== "rdp" && protocole !== "vnc") return;
  const port = Number(($("e-port") as HTMLInputElement).value);
  closeEditHost();
  proposerSsh();
  openEditRdp({
    id: "", name: ($("e-alias") as HTMLInputElement).value.trim(), host: ($("e-addr") as HTMLInputElement).value.trim(),
    // Un port tapé pour ce serveur le suit ; celui de SSH, non.
    port: port && port !== PORTS.ssh ? port : PORTS[protocole], user: ($("e-user") as HTMLInputElement).value.trim(),
    folder: ($("edit-form") as HTMLFormElement).dataset.folder ?? "", protocole, width: 0, height: 0,
  });
});

const PORTS = { ssh: 22, rdp: 3389, vnc: 5900 };

/** À la création, la fiche d'un bureau propose aussi SSH : un mauvais choix se
 *  corrige sans tout retaper. `openEditRdp` la retire pour un bureau enregistré,
 *  qui ne devient pas un hôte SSH. */
function proposerSsh(): void {
  const choix = $("re-proto") as HTMLSelectElement;
  if (choix.querySelector('option[value="ssh"]')) return;
  choix.prepend(new Option("SSH", "ssh"));
}

// Le port d'usage suit le protocole ; un port saisi reste.
$("re-proto").addEventListener("change", () => {
  const protocole = ($("re-proto") as HTMLSelectElement).value as keyof typeof PORTS;
  const port = $("re-port") as HTMLInputElement;
  const usuel = Object.values(PORTS).includes(Number(port.value));
  if (protocole !== "ssh") {
    if (usuel) port.value = String(PORTS[protocole]);
    return;
  }
  // Retour à la fiche SSH, dont la clé, le rebond et les étiquettes sont restés.
  for (const [de, vers] of [["re-name", "e-alias"], ["re-addr", "e-addr"], ["re-user", "e-user"]]) {
    ($(vers) as HTMLInputElement).value = ($(de) as HTMLInputElement).value;
  }
  ($("e-port") as HTMLInputElement).value = usuel ? "" : port.value;
  const dossier = ($("rdp-edit-form") as HTMLFormElement).dataset.folder ?? "";
  closeEditRdp();
  preparerFiche(true, dossier);
  setTimeout(() => $("e-type").focus(), 30);
});

/** F2 : la fiche de l'hôte ou du bureau. */
export function modifierHote(cle: string): void {
  if (cle.startsWith("ssh:")) {
    void openEditHost(cle.slice(4));
    return;
  }
  const h = state.rdpHosts.find((x) => x.id === cle.slice(4));
  if (h) openEditRdp(h);
}

async function openEditHost(alias: string) {
  try {
    const h = await invoke<Host>("host_get", { alias });
    ($("e-old") as HTMLInputElement).value = h.alias;
    ($("e-alias") as HTMLInputElement).value = h.alias;
    ($("e-addr") as HTMLInputElement).value = h.hostname ?? "";
    ($("e-port") as HTMLInputElement).value = h.port ? String(h.port) : "";
    ($("e-user") as HTMLInputElement).value = h.user ?? "";
    ($("e-key") as HTMLInputElement).value = h.identity_file ?? "";
    ($("e-jump") as HTMLInputElement).value = h.proxy_jump ?? "";
    ($("e-tags") as HTMLInputElement).value = h.tags.join(", ");
    preparerFiche(false, h.folder ?? "");
    setTimeout(() => ($("e-alias") as HTMLInputElement).focus(), 30);
  } catch (e) {
    notifyErreur(tTexte("hote-chargement-impossible", { e: messageCoeur(e) }));
  }
}

function closeEditHost() { $("edit-modal").classList.remove("open"); }

$("e-cancel").addEventListener("click", closeEditHost);
window.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  // Une boîte ouverte PAR-DESSUS (confirmation, saisie, mot de passe) a déjà
  // traité la touche : sans cette garde, renoncer à une suppression fermerait
  // aussi la fenêtre Tunnels ou Snippets d'où l'on vient.
  if (MODALES_AU_DESSUS.some((id) => $(id).classList.contains("open"))) return;
  // Un seul `return` par branche : sinon elles s'enchaîneraient toutes.
  if ($("edit-modal").classList.contains("open")) { closeEditHost(); return; }
  if ($("rdp-edit-modal").classList.contains("open")) { closeEditRdp(); return; }
  if ($("move-modal").classList.contains("open")) { closeMoveModal(); return; }
  if ($("folder-settings-modal").classList.contains("open")) { fermerReglagesDossier(); return; }
  if ($("tunnels-modal").classList.contains("open")) { tunnelsClose(); return; }
  if (snippetsModal().classList.contains("open")) { snippetsClose(); return; }
});

/** Les réglages rangés par alias suivent l'hôte renommé. */
function deplacerReglages(ancien: string, nouveau: string): void {
  deplacerExceptionJournal(ancien, nouveau);
  deplacerOs(ancien, nouveau);
  deplacerUsage(`ssh:${ancien}`, `ssh:${nouveau}`);
  deplacerEpingle(`ssh:${ancien}`, `ssh:${nouveau}`);
  // Un onglet ouvert suit aussi : il garde l'exclusion du journal, le dossier, et
  // se reconnecte.
  for (const s of state.sessions.values()) {
    if (s.alias !== ancien || sansHoteDistant(s)) continue;
    s.alias = nouveau;
    const libelle = s.tab.querySelector(".label");
    if (libelle) libelle.textContent = libelleSur(nouveau);
  }
  majReperesJournal();
}

$("edit-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const val = (id: string) => ($(id) as HTMLInputElement).value.trim();
  const portRaw = val("e-port");
  const err = $("e-error");
  const submit = $("e-submit") as HTMLButtonElement;
  submit.disabled = true;
  try {
    const ancien = val("e-old");
    const folder = ($("edit-form") as HTMLFormElement).dataset.folder ?? null;
    if (!ancien) {
      const ecrit = await invoke<{ alertes?: Avis[] } | null>("host_save", {
        alias: val("e-alias"), addr: val("e-addr"), port: portRaw ? Number(portRaw) : null, user: val("e-user"),
        keyPath: val("e-key") || null, proxyJump: val("e-jump") || null, tags: val("e-tags") || null, folder,
      });
      closeEditHost();
      await loadHosts();
      direAvis(ecrit?.alertes);
      return;
    }
    const nouveau = val("e-alias");
    const op = await invoke<Operation>("host_update", {
      oldAlias: ancien,
      alias: nouveau,
      addr: val("e-addr"),
      port: portRaw ? Number(portRaw) : null,
      user: val("e-user") || null,
      keyPath: val("e-key") || null,
      proxyJump: val("e-jump") || null,
      tags: val("e-tags") || null,
      folder,
      // Si l'adresse change, le natif demande dans une boîte native, dans
      // cette langue, si le mot de passe mémorisé doit suivre.
      anglais: langue() === "en",
    });
    deplacerReglages(ancien, nouveau);
    closeEditHost();
    await loadHosts();
    if (ancien === nouveau) direAvis(op.alertes);
    else {
      // Une fois la liste relue : la mémoire des onglets écarte un hôte absent.
      majMemoireOnglets();
      annoncer(op, tTexte("avis-renomme", { ancien, nouveau }), undefined, () => {
        deplacerReglages(nouveau, ancien);
        void loadHosts().then(majMemoireOnglets);
      });
    }
  } catch (ex) {
    err.textContent = messageCoeur(ex);
    err.hidden = false;
  } finally {
    submit.disabled = false;
  }
});
