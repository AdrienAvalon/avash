// Connexion directe (sans `~/.ssh/config`) : formulaire SSH ou RDP.

import { invoke } from "@tauri-apps/api/core";
import { $, RdpHostT } from "./etat";
import { closeSession, loadHosts, openDoom, openLocal, openManualSession, openSerie, type ShellLocal } from "./main";
import { choisirDossierPartage, openRdp } from "./rdp";
import { askPassword } from "./dialogues";
import { cibleIdentifiants, EchecOuverture, isHostKeyChanged, nettoyerMarqueurs, nettoyerPourTerminal } from "./filters";
import { langue, pluriel, t, tTexte } from "./i18n";
import { messageCoeur } from "./messages-coeur";
import { type Avis, direAvis } from "./avis";
import { defautCibleDirecte } from "./onglets-memoire";

/** L'hôte que ce formulaire vient d'enregistrer : l'onglet d'un nouvel essai garde
 *  son nom, tant que l'adresse et le port n'ont pas changé. */
let enregistreSous: { alias: string; addr: string; port: number | null } | null = null;

/** Le nom proposé d'après l'adresse : il la suit tant qu'on n'en écrit pas un autre. */
let nomPropose = "";

type PortSerie = { chemin: string; description: string };

// ---------- Connexion directe (sans ~/.ssh/config) ----------

export type ManualTarget = {
  addr: string;
  port: number | null;
  user: string;
  password: string | null;
  key_path: string | null;
};

const manualModal = () => $("manual-modal");
const manualError = () => $("m-error");

export function manualOpen() {
  manualError().hidden = true;
  // Les shells se cherchent de nouveau à chaque ouverture, et seulement au
  // choix de « Local » (`manualSyncProto`) : sous Windows la liste interroge
  // WSL, inutile pour ouvrir une connexion.
  ouverture += 1;
  shellsListes = null;
  manualSyncProto();
  manualModal().classList.add("open");
  ($("m-addr") as HTMLInputElement).focus();
  void listerPortsSerie();
}

/** La fenêtre de connexion, l'adresse déjà remplie. */
export function manualOpenAvec(cible: { user: string; addr: string; port: number | null }) {
  manualOpen();
  ($("m-addr") as HTMLInputElement).value = cible.addr;
  ($("m-port") as HTMLInputElement).value = cible.port === null ? "" : String(cible.port);
  ($("m-user") as HTMLInputElement).value = cible.user;
}

/** Les ports série du poste, proposés dans la liste du champ. */
async function listerPortsSerie(): Promise<void> {
  const liste = $("m-serie-ports") as HTMLDataListElement;
  let ports: PortSerie[];
  try {
    ports = await invoke<PortSerie[]>("serie_ports");
  } catch (e) {
    // L'échec de l'énumération (droits sur /dev, libudev absent, erreur de
    // `serialport`) se dit, au lieu de passer pour « aucun port série ». Le
    // chemin reste saisissable à la main.
    liste.textContent = "";
    $("m-serie-hint").textContent = tTexte("serie-enumeration-impossible", { e: messageCoeur(e) });
    return;
  }
  liste.textContent = "";
  for (const p of ports) {
    const o = document.createElement("option");
    o.value = p.chemin;
    if (p.description) o.label = p.description;
    liste.appendChild(o);
  }
  $("m-serie-hint").textContent = ports.length === 0
    ? t("serie-aucun-port")
    : tTexte(pluriel(ports.length) ? "serie-ports-trouves-pluriel" : "serie-ports-trouves", { n: ports.length });
}

/** Les shells du poste, proposés dans la liste ; celui de l'utilisateur est
 *  choisi d'avance. */
/** Compte les ouvertures de la fenêtre : une recherche de shells ou une
 *  validation commencée sous une ouverture ne touche pas à la suivante. */
let ouverture = 0;
/** La recherche des shells de cette ouverture de la fenêtre, lancée une
 *  fois ; la validation l'attend. */
let shellsListes: Promise<void> | null = null;
function shellsDuPoste(): Promise<void> {
  shellsListes ??= listerShells(ouverture);
  return shellsListes;
}

async function listerShells(pour: number): Promise<void> {
  const liste = $("m-local-shell") as HTMLSelectElement;
  const aide = $("m-local-hint");
  liste.replaceChildren();
  liste.disabled = true;
  aide.textContent = t("local-recherche");
  let shells: ShellLocal[];
  try {
    shells = await invoke<ShellLocal[]>("local_shells");
  } catch (e) {
    if (pour !== ouverture) return;
    liste.replaceChildren();
    liste.disabled = true;
    aide.textContent = tTexte("local-liste-impossible", { e: messageCoeur(e) });
    return;
  }
  // Fenêtre fermée puis rouverte entre-temps : cette réponse n'est plus la
  // sienne, et elle écraserait le choix déjà fait dans la nouvelle liste.
  if (pour !== ouverture) return;
  liste.replaceChildren(
    ...shells.map((s) => {
      const o = document.createElement("option");
      o.value = s.id;
      o.textContent = s.nom;
      o.selected = s.defaut;
      return o;
    }),
  );
  liste.disabled = shells.length === 0;
  aide.textContent = shells.length === 0 ? t("local-aucun-shell") : t("local-aide");
}

/** Le protocole choisi dans le formulaire. */
function protocoleChoisi(): "ssh" | "rdp" | "vnc" | "serie" | "local" {
  const v = (document.querySelector('input[name="proto"]:checked') as HTMLInputElement | null)?.value;
  return v === "rdp" || v === "vnc" || v === "serie" || v === "local" ? v : "ssh";
}

/** Le mot du bouton de validation : un shell du poste s'ouvre, il ne se
 *  joint pas. */
function motDuBouton(): string {
  return protocoleChoisi() === "local" ? "local-ouvrir" : "se-connecter";
}

/** Adapte le formulaire au protocole : un bureau (RDP ou VNC) n'a ni clé, ni
 *  sauvegarde config ; en VNC l'utilisateur est facultatif ; un port série et
 *  un terminal local n'ont ni adresse, ni utilisateur, ni mot de passe. */
function manualSyncProto() {
  const proto = protocoleChoisi();
  const serie = proto === "serie";
  const local = proto === "local";
  const sansCible = serie || local;
  const bureau = proto === "rdp" || proto === "vnc";
  $("m-addr-row").hidden = sansCible;
  $("m-port-row").hidden = sansCible;
  $("m-user-row").hidden = sansCible;
  $("m-serie-row").hidden = !serie;
  $("m-serie-vitesse-row").hidden = !serie;
  $("m-local-row").hidden = !local;
  if (local) void shellsDuPoste();
  ($("m-addr") as HTMLInputElement).required = !sansCible;
  $("m-auth-switch").hidden = bureau || sansCible;
  $("m-key-row").hidden = bureau || sansCible || (document.querySelector('input[name="auth"]:checked') as HTMLInputElement | null)?.value !== "key";
  $("m-save-row").hidden = bureau || sansCible;
  $("m-alias-row").hidden = bureau || sansCible || !($("m-save") as HTMLInputElement).checked;
  // Mot de passe toujours visible pour un bureau (seule auth), sinon selon le mode.
  if (bureau) $("m-password-row").hidden = false;
  else if (sansCible) $("m-password-row").hidden = true;
  else manualSyncAuthRows();
  const bouton = $("m-submit");
  bouton.dataset.i18n = motDuBouton();
  bouton.textContent = t(motDuBouton());
  $("m-rdp-remember-row").hidden = !bureau;
  $("m-rdp-save-row").hidden = !bureau;
  $("m-rdp-name-row").hidden = !bureau || !($("m-rdp-save") as HTMLInputElement).checked;
  $("m-vnc-hint").hidden = proto !== "vnc";
  // Le lecteur partagé n'existe qu'en RDP : VNC n'a pas de canal pour ça.
  $("m-rdp-partage-row").hidden = proto !== "rdp";
  // L'utilisateur n'est pas exigé ici : s'il manque, la boîte d'identifiants
  // le demande à la connexion.
  ($("m-port") as HTMLInputElement).placeholder = proto === "rdp" ? "3389" : proto === "vnc" ? "5900" : "22";
  ($("m-password") as HTMLInputElement).placeholder = "";
}

/** Connexion SSH en vol : l'onglet qu'elle a ouvert, dès qu'il existe. */
let connexionEnVol: { onglet: number | null } | null = null;

/** Échap et « Annuler » : pendant une connexion SSH, ils l'annulent (l'onglet
 *  se ferme, le cœur répond `[AVASH_ANNULE]`) et la boîte reste ouverte, saisie
 *  intacte. Fermer la boîte en laissant la connexion courir faisait
 *  disparaître son échec sans un mot. Hors connexion, ils ferment la boîte. */
function annulerOuFermer() {
  if (connexionEnVol) {
    if (connexionEnVol.onglet !== null) closeSession(connexionEnVol.onglet);
    return;
  }
  manualClose();
}

function manualClose() {
  ouverture += 1;
  shellsListes = null;
  manualModal().classList.remove("open");
  ($("manual-form") as HTMLFormElement).reset();
  enregistreSous = null;
  manualSyncAuthRows();
  manualSyncSaveRow();
  manualSyncProto();
}

/** N'affiche que le champ correspondant au mode d'authentification choisi. */
export function manualSyncSaveRow() {
  $("m-alias-row").hidden = !($("m-save") as HTMLInputElement).checked;
}

function manualSyncAuthRows() {
  const mode = (document.querySelector('input[name="auth"]:checked') as HTMLInputElement | null)?.value;
  $("m-password-row").hidden = mode !== "password";
  $("m-key-row").hidden = mode !== "key";
}

/**
 * Demande l'utilisateur dans la boîte d'identifiants, seul ou avec le mot de
 * passe, et redemande tant que la saisie porte un « : » (voir
 * `defautCibleDirecte`). `null` si la personne annule.
 */
async function demanderUtilisateur(cible: string, mode: "avec" | "seul") {
  let erreur: string | undefined;
  for (;;) {
    const rep = await askPassword(cible, erreur, undefined, { utilisateur: mode });
    if (!rep?.user) return null;
    const defaut = defautCibleDirecte("x", rep.user);
    if (!defaut) return { user: rep.user, password: rep.password, memoriser: rep.remember };
    erreur = t(defaut);
  }
}

/**
 * Les identifiants d'un bureau RDP direct, complétés par la boîte quand il en
 * manque : utilisateur et mot de passe ensemble si l'utilisateur manque, le
 * mot de passe seul s'il n'est ni saisi ni au trousseau. `null` sur annulation.
 */
async function identifiantsBureau(addr: string, port: number, user: string, password: string) {
  if (!user) return parDessus(() => demanderUtilisateur(cibleIdentifiants({ user: "", host: addr, port }, "rdp"), "avec"));
  if (password) return { user, password, memoriser: false };
  const connu = await invoke<boolean>("rdp_password_known", { host: addr, port, user, protocole: "rdp" }).catch(() => false);
  // Vide et connu : `rdp_open` le lira lui-même dans le trousseau.
  if (connu) return { user, password: "", memoriser: false };
  const rep = await parDessus(() => askPassword(cibleIdentifiants({ user, host: addr, port }, "rdp")));
  return rep ? { user, password: rep.password, memoriser: rep.remember } : null;
}

/**
 * Pose une demande à la place de la boîte de connexion, sans l'empiler.
 *
 * La boîte de connexion s'efface le temps de la demande seulement (pas
 * pendant la lecture du trousseau, sans quoi elle clignote), garde sa saisie,
 * et revient avec le focus : retirer `open` le rend au bouton de la barre
 * latérale, caché derrière le fond.
 */
async function parDessus<T>(demande: () => Promise<T>): Promise<T> {
  manualModal().classList.remove("open");
  try {
    return await demande();
  } finally {
    manualModal().classList.add("open");
    ($("m-submit") as HTMLButtonElement).focus();
  }
}

export function manualReadForm(): ManualTarget {
  const val = (id: string) => ($(id) as HTMLInputElement).value.trim();
  const mode = (document.querySelector('input[name="auth"]:checked') as HTMLInputElement).value;
  const portRaw = val("m-port");
  return {
    addr: val("m-addr"),
    port: portRaw ? Number(portRaw) : null,
    user: val("m-user"),
    // Mot de passe lu brut (pas de trim) : ses espaces de bord font partie du
    // secret. `|| null` sur la valeur brute garde
    // la distinction du vide, mais « espaces seuls » reste un vrai mot de passe.
    password: mode === "password" ? ($("m-password") as HTMLInputElement).value || null : null,
    key_path: mode === "key" ? val("m-key") || null : null,
  };
}

/** Une soumission à la fois : le volet bureau lit le trousseau et peut
 *  ouvrir une boîte avant de griser son bouton ; deux Entrée rapprochées
 *  lançaient deux parcours (deux boîtes, deux onglets). */
let soumissionEnCours = false;

export async function manualSubmit(ev: Event) {
  ev.preventDefault();
  if (soumissionEnCours) return;
  soumissionEnCours = true;
  try {
    await soumettre();
  } finally {
    soumissionEnCours = false;
    reprendreClavier();
  }
}

/** La boîte encore ouverte (refus, annulation) reprend le clavier que l'onglet
 *  refermé ou le bouton grisé ont laissé à la page. */
function reprendreClavier(): void {
  if (!manualModal().classList.contains("open") || (document.activeElement && document.activeElement !== document.body)) return;
  ($("m-addr") as HTMLInputElement).focus();
}

/** Le nom proposé suit l'adresse, tant qu'on n'en a pas écrit un autre. */
function proposerNom(): void {
  const alias = $("m-alias") as HTMLInputElement;
  if (alias.value.trim() && alias.value !== nomPropose) return;
  nomPropose = ($("m-addr") as HTMLInputElement).value.trim();
  alias.value = nomPropose;
}

async function soumettre() {
  // Entrée dans l'adresse valide sans quitter le champ.
  proposerNom();
  const submit = $("m-submit") as HTMLButtonElement;
  const proto = protocoleChoisi();
  if (proto === "serie") {
    const chemin = ($("m-serie-chemin") as HTMLInputElement).value.trim();
    const vitesse = Number(($("m-serie-vitesse") as HTMLSelectElement).value);
    if (!chemin) {
      manualError().textContent = t("cd-port-serie-requis");
      manualError().hidden = false;
      return;
    }
    manualClose();
    // L'échec s'affiche dans l'onglet lui-même, comme pour un hôte SSH.
    await openSerie({ chemin, vitesse }).catch(() => {});
    return;
  }
  if (proto === "local") {
    // Validé pendant la recherche : la liste d'abord. Fenêtre fermée
    // pendant l'attente : la validation est abandonnée avec elle.
    const pour = ouverture;
    await shellsDuPoste();
    if (pour !== ouverture || !manualModal().classList.contains("open")) return;
    const liste = $("m-local-shell") as HTMLSelectElement;
    const choix = liste.selectedOptions[0];
    if (!choix) {
      manualError().textContent = t("local-aucun-shell");
      manualError().hidden = false;
      return;
    }
    const shell = { id: choix.value, nom: choix.textContent ?? "" };
    manualClose();
    // L'échec s'affiche dans l'onglet lui-même.
    await openLocal(shell).catch(() => {});
    return;
  }
  if (proto !== "ssh") {
    // Bureau distant : on passe par le sidecar, pas de sauvegarde ~/.ssh.
    const vnc = proto === "vnc";
    const addr = ($("m-addr") as HTMLInputElement).value.trim();
    let user = ($("m-user") as HTMLInputElement).value.trim();
    let password = ($("m-password") as HTMLInputElement).value;
    if (!addr) {
      manualError().textContent = t("cd-adresse-requise");
      manualError().hidden = false;
      return;
    }
    const defaut = defautCibleDirecte(addr, user);
    if (defaut) {
      manualError().textContent = t(defaut);
      manualError().hidden = false;
      return;
    }
    const portRaw = ($("m-port") as HTMLInputElement).value.trim();
    const rport = portRaw ? Number(portRaw) : (vnc ? 5900 : 3389);
    const enregistrer = ($("m-rdp-save") as HTMLInputElement).checked;
    let memoriser = ($("m-rdp-remember") as HTMLInputElement).checked;
    const nomRdp = ($("m-rdp-name") as HTMLInputElement).value.trim();
    const partage = vnc ? "" : ($("m-rdp-partage") as HTMLInputElement).value.trim();
    // Comme le volet SSH, refuser un nom vide : la barre latérale aurait une
    // ligne sans libellé.
    if (enregistrer && !nomRdp) {
      manualError().textContent = t("cd-nom-bureau");
      manualError().hidden = false;
      return;
    }
    // Identifiants manquants : on les demande, au lieu de partir sans eux (un
    // mot de passe vide veut dire « lis le trousseau », qui peut être vide).
    // Le VNC classique n'a pas d'utilisateur et peut ne pas avoir de mot de
    // passe : rien à demander.
    if (!vnc) {
      const identifiants = await identifiantsBureau(addr, rport, user, password);
      if (!identifiants) return;
      // L'utilisateur saisi dans la boîte rejoint le formulaire : si
      // l'enregistrement qui suit échoue, le nouvel envoi ne le redemande pas.
      ($("m-user") as HTMLInputElement).value = identifiants.user;
      ({ user, password } = identifiants);
      memoriser ||= identifiants.memoriser;
    }
    submit.disabled = true;
    const libelleRdp = submit.textContent;
    submit.textContent = t("cd-connexion-en-cours");
    // Le bureau tel qu'il vient d'être enregistré : l'onglet doit porter son
    // nom et la ligne de la barre latérale sa pastille verte, sans avoir à
    // fermer l'onglet et rouvrir depuis la liste : `openRdp` reçoit donc
    // `hostId` et `name` (la pastille se calcule par identifiant).
    let enregistre: RdpHostT | null = null;
    try {
      if (enregistrer) {
        enregistre = await invoke<RdpHostT>("rdp_host_save", {
          id: null, name: nomRdp,
          host: addr, port: rport, user, width: 0, height: 0, protocole: proto,
          partage: partage || null,
        });
      }
      if (enregistrer) await loadHosts();
    } catch (e) {
      manualError().textContent = messageCoeur(e instanceof Error ? e.message : e);
      manualError().hidden = false;
      return;
    } finally {
      submit.disabled = false;
      submit.textContent = libelleRdp;
    }
    manualClose();
    // « Mémoriser le mot de passe » vaut aussi sans « Enregistrer la
    // connexion » ; il rejoint le trousseau une fois la session ouverte.
    await openRdp({
      host: addr, port: rport, user, password, vnc, partage: partage || undefined,
      hostId: enregistre?.id, name: enregistre?.name, memoriser: memoriser && !!password,
    });
    return;
  }
  const target = manualReadForm();
  // L'hôte « doom », sans port : un onglet local, aucune connexion (voir
  // `openDoom`). Une vraie machine de ce nom se joint en donnant son port.
  if (target.addr.toLowerCase() === "doom" && target.port === null) {
    manualClose();
    await openDoom().catch(() => {});
    return;
  }
  // Un identifiant glissé dans l'adresse ou l'utilisateur ne part nulle part.
  const defaut = defautCibleDirecte(target.addr, target.user);
  if (defaut) {
    manualError().textContent = t(defaut);
    manualError().hidden = false;
    return;
  }
  manualError().hidden = true;
  // Pas d'utilisateur : on le demande (champ vide, jamais deviné). Le mot de
  // passe, lui, n'est demandé qu'ensuite et seulement si le serveur le veut.
  if (!target.user) {
    const user = await demanderUtilisateur(
      cibleIdentifiants({ user: "", host: target.addr, port: target.port }, "ssh"), "seul",
    );
    if (!user) return;
    target.user = user.user;
  }
  submit.disabled = true;
  submit.textContent = t("cd-connexion-en-cours");
  const enVol = { onglet: null as number | null };
  connexionEnVol = enVol;
  const surOnglet = (id: number) => { enVol.onglet = id; };
  // Retenu hors du bloc : l'onglet doit porter ce nom-là, pas
  // « utilisateur@adresse ».
  let alias: string | undefined;
  let enregistre = false;
  const aliasSaisi = ($("m-alias") as HTMLInputElement).value.trim();
  try {
    if (($("m-save") as HTMLInputElement).checked) {
      // Enregistrer AVANT de connecter : si l'ecriture echoue (alias deja
      // pris, fichier illisible), l'utilisateur le voit dans le formulaire
      // plutot que de decouvrir plus tard que rien n'a ete sauve.
      alias = aliasSaisi;
      if (!alias) throw new Error(t("cd-nom-hote"));
      const ecrit = await invoke<{ alertes?: Avis[] } | null>("host_save", {
        alias,
        addr: target.addr,
        port: target.port,
        user: target.user,
        keyPath: target.key_path,
        proxyJump: null,
        tags: null,
      });
      enregistreSous = { alias, addr: target.addr, port: target.port };
      direAvis(ecrit?.alertes);
      await loadHosts();
      // L'hôte est en config : on décoche, sans quoi un nouvel essai après un
      // échec de connexion rappellerait host_save, refusé (« déjà déclaré »).
      enregistre = true;
      ($("m-save") as HTMLInputElement).checked = false;
      manualSyncSaveRow();
    } else if (enregistreSous?.addr === target.addr && enregistreSous.port === target.port) {
      // Case déjà décochée (enregistrement réussi au submit précédent) :
      // on ne réécrit pas l'hôte, mais on garde son nom pour l'onglet. Un nom
      // seulement proposé ne sert pas : il peut être celui d'un autre serveur,
      // dont l'onglet prendrait le dossier et la protection.
      alias = enregistreSous.alias;
    }
    await openManualSession(target, alias, surOnglet);
    connexionEnVol = null;
    manualClose();
  } catch (e) {
    // Le cœur préfixe certains messages d'un marqueur destiné à l'interface
    // ([AVASH_HOST_KEY_CHANGED], [AVASH_PASSWORD_REQUIRED], [AVASH_ANNULE]).
    // Une clé d'hôte changée propose de l'oublier, comme le chemin par alias ;
    // tout marqueur restant est retiré avant affichage.
    const msg = e instanceof Error ? e.message : String(e);
    // Annulée par Échap ou « Annuler » : la boîte reste telle quelle.
    if (msg.includes("[AVASH_ANNULE]")) return;
    if (isHostKeyChanged(msg)) {
      // `nettoyerPourTerminal` en plus : le message peut porter du texte du serveur, dont des retours à la ligne en
      // nombre qui repousseraient le reste du formulaire hors de l'écran.
      const clean = nettoyerPourTerminal(nettoyerMarqueurs(messageCoeur(msg)));
      // La question se pose dans une boîte NATIVE, retenue pour l'onglet de
      // la tentative : la page la demande, n'y répond pas.
      const onglet = e instanceof EchecOuverture ? e.onglet : null;
      let echec = "";
      const ok = onglet !== null
        && (await invoke<boolean>("ssh_accord_cle_changee", { id: onglet, anglais: langue() === "en" }).catch((x) => {
          // L'accord donné n'a pas pris : le dire, au lieu de répéter le refus.
          echec = tTexte("cle-hote-oubli-impossible", { e: messageCoeur(x) });
          return false;
        }));
      if (!ok) {
        manualError().textContent = echec || clean;
        manualError().hidden = false;
        return;
      }
      try {
        // Un seul nouvel essai, sans ré-enregistrer l'hôte : l'alias existe déjà
        // (host_save au-dessus a réussi), le réécrire échouerait.
        await openManualSession(target, alias, surOnglet);
        connexionEnVol = null;
        manualClose();
      } catch (fe) {
        manualError().textContent = nettoyerMarqueurs(messageCoeur(fe instanceof Error ? fe.message : fe));
        manualError().hidden = false;
      }
    } else {
      // La case vient peut-être d'être décochée après un enregistrement réussi :
      // on le rappelle, sinon ce décochage silencieux laisserait croire que
      // l'hôte n'a pas été sauvé.
      const clean = nettoyerMarqueurs(messageCoeur(msg));
      manualError().textContent = enregistre ? `${t("cd-hote-enregistre")} ${clean}` : clean;
      manualError().hidden = false;
    }
  } finally {
    if (connexionEnVol === enVol) connexionEnVol = null;
    submit.disabled = false;
    submit.textContent = t(motDuBouton());
  }
}

// Cablage du formulaire de connexion directe.
$("manual-btn").addEventListener("click", manualOpen);
$("m-cancel").addEventListener("click", annulerOuFermer);
$("manual-form").addEventListener("submit", manualSubmit);
$("m-save").addEventListener("change", manualSyncSaveRow);
// Pre-remplir le nom avec l'adresse : c'est presque toujours ce qu'on veut.
$("m-addr").addEventListener("blur", proposerNom);
document
  .querySelectorAll('input[name="auth"]')
  .forEach((r) => r.addEventListener("change", manualSyncAuthRows));
document.querySelectorAll('input[name="proto"]').forEach((r) => r.addEventListener("change", manualSyncProto));
$("m-rdp-save").addEventListener("change", manualSyncProto);
$("m-rdp-partage-choisir").addEventListener("click", () => void choisirDossierPartage($("m-rdp-partage") as HTMLInputElement));
// Fermeture à Échap seulement (pas au clic dehors : évite de perdre la saisie).
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && manualModal().classList.contains("open")) annulerOuFermer();
});
manualSyncAuthRows();
