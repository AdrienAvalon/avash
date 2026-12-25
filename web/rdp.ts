// Bureaux RDP : sessions (canvas), entrées, presse-papiers, bureaux enregistrés.

import { expliquerBureau } from "./erreurs-connexion";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { readText as clipReadText, writeText as clipWriteText } from "@tauri-apps/plugin-clipboard-manager";
import { ic } from "./icons";
import { partageClipboard, sonBureau } from "./prefs";
import { ATTENTE_APRES_ANNONCE_MS, avecReessais, estCollage, estLettre, FileCollage, LECTURE_MAX_MS } from "./collage-rdp";
import { LecteurAudio } from "./audio";
import { estRaccourciApplicatif, estTab, rangOnglet, rdpScancode, le16, rdpMousePos, humanSize, debitLisible, tailleBureau, libelleSur, libelleOnglet, cibleIdentifiants, nettoyerPourTerminal, nettoyerMarqueurs } from "./filters";
import { decoderTrame, type BilanFichiers, type FichiersDistants } from "./trames-bureau";
import { pluriel, langue, tTexte } from "./i18n";
import { appuisMac, codeIsoMac, estMac, FiltreCtrlAltGrWindows, estWindows, keysymDe, messageKeysym } from "./vnc-clavier";
import { KeysymsParTouche, ToucheTenues } from "./touches-tenues";
import { supprimerHotes } from "./gestion-hotes";
import { majTouches } from "./touches";
import { rendreEcranHotes } from "./ecran-hotes";
import { horodatage } from "./fin-session";
import { accueilVisible, apresCalque, calqueOuvert, montrerAccueil } from "./calque";
import { noterUsage } from "./usages";
import { basculerEpingle, libelleEpingle } from "./epingles";
import { teinteDossier } from "./teinte-dossier";
import { cibles } from "./selection";
import { $, type RdpHostT, state } from "./etat";
import { askConfirm, askPassword } from "./dialogues";
import { majMemoireOnglets } from "./onglets-restauration";
import { appliquerVue, estAffiche, oublierVolet, reprendreVolet, retenirVolet, surFermeture, surFocus } from "./vue-partagee";
import { closeAllContextMenus, placerMenu } from "./menu-hote";
import { currentLocks } from "./verrous";
import { devant, fermerOnglet, focusTab, orderedTabs } from "./raccourcis";
import { loadHosts, rafraichirLignes } from "./main";
import { setTitlebar } from "./titre";
import { notify, notifyErreur } from "./notifications";
import { openMoveModal } from "./dossiers";
import { sftp, sftpAppliquerVue } from "./sftp";
import { noterBureauEnClair, rendreBarreSecurite } from "./securite-session";
import { t } from "./i18n";
import { diagnosticCoeur, messageCoeur, messageNomme } from "./messages-coeur";
import { dossierBureau } from "./protection";

// ---------- RDP (bureau distant, via le sidecar avash-rdp) ----------


/** `memoriser` : le mot de passe saisi va au trousseau, mais seulement une fois
 *  la session ouverte (voir `memoriserApresConnexion`). */
type RdpTarget = { host: string; port: number | null; user: string; password: string; width?: number; height?: number; hostId?: string; name?: string; sansNla?: boolean; tlsHerite?: boolean; vnc?: boolean; partage?: string; memoriser?: boolean; fiche?: { host: string; port: number; user: string } };

/** Le protocole d'un bureau enregistré, tel que le cœur le nomme. */
const protocoleDe = (h: RdpHostT): "rdp" | "vnc" => (h.protocole === "vnc" ? "vnc" : "rdp");

/** Serveurs pour lesquels on a accepté de se passer de NLA, le temps de la
 *  session. Un bureau enregistré, lui, retient ce choix dans son fichier. */
const sansNlaAccepte = new Set<string>();
/** Serveurs pour lesquels on a accepté les suites TLS héritées du système,
 *  le temps de la session (un bureau enregistré retient le choix, lui). */
const tlsHeriteAccepte = new Set<string>();

/** Le plus long texte du poste transmis à un bureau, en octets UTF-8. C'est la
 *  borne du client VNC porté (`vnc-rs`, 16 Mio) ; celle du canal local
 *  (`MESSAGE_MAX`, acces_local.rs) est au-dessus : un message qui la dépasse
 *  ferme la session. */
const TEXTE_POSTE_MAX = 16 * 1024 * 1024;

/** Le plus long texte repris d'un bureau (`TEXTE_VERS_INTERFACE_MAX`, côté
 *  processus) : au-delà, il annonce [27] à la place. */
const TEXTE_DU_BUREAU_MAX = 8 * 1024 * 1024;

/** La taille d'un texte du poste trop long pour partir, 0 s'il passe. */
function tailleEnTrop(texte: string): number {
  if (texte.length * 3 <= TEXTE_POSTE_MAX) return 0;
  const taille = new TextEncoder().encode(texte).length;
  return taille > TEXTE_POSTE_MAX ? taille : 0;
}

/** Le dernier texte trop long signalé : chaque clic dans un bureau relit le
 *  presse-papiers, l'avis ne revient pas à chaque fois. */
let tropLongSignale = "";

function direTropLong(taille: number): void {
  notifyErreur(tTexte("bureau-texte-trop-long", { taille: humanSize(taille, langue()), max: humanSize(TEXTE_POSTE_MAX, langue()) }));
}

/** Les dispositions de clavier sans équivalent déjà signalées. */
const claviersSignales = new Set<string>();

/** L'accusé de rendu (cadencement adaptatif) : le code 6 et le nombre d'images
 *  peintes depuis l'ouverture du WebSocket. */
function accuseDeRendu(peintes: number): Uint8Array<ArrayBuffer> {
  const m = new Uint8Array(5);
  m[0] = 6;
  new DataView(m.buffer).setUint32(1, peintes, true);
  return m;
}

// Presse-papiers poste -> bureau distant (CLIPRDR). On lit le presse-papiers
// local et on l'annonce à la session RDP active (voir `pousseAuGeste` pour
// les moments où il part). Message [8].
let lastClipText = "";

/** La molette : ce que vaut une ligne, et à partir de combien part un cran. */
const PIXELS_PAR_LIGNE = 16;
const PIXELS_PAR_CRAN = 40;
/** Au-delà, un nouveau mouvement de molette ne prolonge plus le précédent. */
const PAUSE_MOLETTE_MS = 150;

async function pushLocalClipboard(force = false, id: number | null = state.active): Promise<void> {
  // `id` : le bureau du geste (vue partagée : pas forcément l'actif au moment
  // où l'événement du canevas part) ; à défaut, l'onglet actif.
  if (!partageClipboard()) return;
  if (id === null || !rdpSessions.has(id)) return;
  await rdpSessions.get(id)?.miseEnPlace;
  let text: string;
  try {
    text = (await avecReessais(() => clipReadText())) ?? "";
  } catch {
    return; // pas de texte (image/fichier) ou accès refusé
  }
  if (!text) return;
  if (!force && text === lastClipText) return; // au switch d'onglet, on renvoie quand même
  const s = rdpSessions.get(id);
  // Le bureau l'a déjà : le lui réannoncer lui ferait oublier ce qu'on vient d'y
  // copier (un fichier, une image, un tableau). En VNC, [8] n'annonce rien.
  if (s && !s.target?.vnc && text === s.texteDistant) return;
  const enTrop = tailleEnTrop(text);
  if (s && enTrop > 0 && !s.target?.vnc) {
    if (text !== tropLongSignale) direTropLong(enTrop);
    tropLongSignale = text;
    return;
  }
  if (s?.ws && s.ws.readyState === WebSocket.OPEN) {
    lastClipText = text;
    // En VNC, un texte trop long se dit au collage, qui ne partira pas non plus.
    if (enTrop === 0) envoyerTextePoste(s.ws, text);
    s.texteAnnonce = text;
    // En VNC l'annonce ne quitte pas le poste : le texte reste à envoyer, sauf si
    // le bureau l'a déjà (il vient de le copier, ou on l'y a collé).
    if (s.target?.vnc) s.aColler = text !== s.texteDistant;
    else s.texteDistant = text;
  }
}

/** Message [8] : le texte du presse-papiers du poste, pour le bureau distant. */
function envoyerTextePoste(ws: WebSocket, text: string): void {
  const body = new TextEncoder().encode(text);
  const msg = new Uint8Array(1 + body.length);
  msg[0] = 8;
  msg.set(body, 1);
  ws.send(msg);
}

/** Avant un Ctrl+V (ou Maj+Inser) dans un bureau RDP : annonce au serveur le
 *  texte du poste s'il ne l'a pas déjà, puis lui laisse le temps de le prendre
 *  (voir collage-rdp.ts). */
async function annoncerAvantCollage(id: number): Promise<void> {
  if (!partageClipboard()) return;
  const s = rdpSessions.get(id);
  if (!s?.ws || s.ws.readyState !== WebSocket.OPEN) return;
  let text: string;
  try {
    const lu = await Promise.race([
      (s.miseEnPlace ?? Promise.resolve()).then(() => avecReessais(() => clipReadText())),
      new Promise<null>((r) => window.setTimeout(() => r(null), LECTURE_MAX_MS)),
    ]);
    text = lu ?? "";
  } catch {
    return; // pas de texte (image, fichier) ou accès refusé : la touche part telle quelle
  }
  // Déjà sur le bureau (il vient de le copier, ou on le lui a annoncé) : rien à
  // annoncer, la touche part sans attendre.
  if (!text || text === s.texteDistant) return;
  const enTrop = tailleEnTrop(text);
  if (enTrop > 0) { direTropLong(enTrop); return; }
  lastClipText = text;
  envoyerTextePoste(s.ws, text);
  s.texteDistant = text;
  s.texteAnnonce = text;
  await new Promise((r) => window.setTimeout(r, ATTENTE_APRES_ANNONCE_MS));
}
// Quand le presse-papiers du poste part vers le bureau distant (message [8]).
// RDP : [8] fait annoncer le format au serveur, qui peut alors réclamer le texte
// tout de suite. On ne l'envoie donc que sur un geste réel dans le bureau (un
// clic dans le canvas, mousedown), jamais au retour de la fenêtre, à la
// connexion ni à une bascule d'onglet : sinon un mot de passe fraîchement
// copié partirait vers tout serveur RDP qu'on ne fait que traverser
// (SECURITY.md promet « sur un geste dans le bureau distant »). Le serveur qui
// réclame ensuite (on_request_format_list) n'a du texte qu'après une telle
// annonce.
// VNC : [8] ne fait que mémoriser le texte côté sidecar ; rien ne part au serveur
// tant que l'utilisateur ne colle pas explicitement (Ctrl+V/Maj+Inser -> [22]).
// L'annonce peut donc y rester liée au focus, sans fuite.
// Le collage au clavier (Ctrl+V, Maj+Inser) tapé dans le bureau est un geste
// aussi explicite que le clic : en RDP il annonce le texte (collage-rdp.ts) ;
// en VNC il passe par son propre message [22].
export function pousseAuGeste(vnc: boolean, evenement: "focus" | "mousedown" | "connexion" | "bascule" | "collage"): boolean {
  if (evenement === "collage") return !vnc;
  return vnc ? evenement !== "mousedown" : evenement === "mousedown";
}
// Ce que le bureau distant a copié en dernier (`FichiersDistants`, message
// [15]) : liste et total, tels que le processus les annonce. Rien n'est
// téléchargé avant l'accord.

/** `etat` : où en est le bureau, comme l'onglet l'affiche ; la pastille de la
 *  barre latérale, le titre et la confirmation de fermeture le lisent.
 *  `presseEnAttente` : texte copié par ce bureau pendant qu'il était en
 *  arrière-plan, et ce que tenait alors le presse-papiers du poste (voir
 *  `mettreEnPlace`). `miseEnPlace` : son application en cours, à attendre avant
 *  de relire le presse-papiers.
 *  `texteDistant` : le dernier texte que ce bureau a dans son presse-papiers à
 *  notre connaissance (copié par lui, ou annoncé par nous), pour ne pas le
 *  réannoncer à chaque Ctrl+V. */
export const rdpSessions = new Map<number, { canvas: HTMLCanvasElement; tab: HTMLElement; ws: WebSocket | null; etat: "connecting" | "live" | "closed"; affiche?: boolean; presseEnAttente?: { texte: string; poste: Promise<string | null> } | null; miseEnPlace?: Promise<void>; texteDistant?: string; texteAnnonce?: string; aColler?: boolean; dernierGeste?: number; ro?: ResizeObserver; detachRect?: () => void; hostId?: string; dossier?: string; syncSize?: () => void; target?: RdpTarget; badge?: HTMLElement; fichiers?: FichiersDistants | null; reception?: boolean; audio?: LecteurAudio; finVolontaire?: boolean }>();

/** État d'un bureau enregistré pour sa pastille : `live` si l'une de ses
 *  sessions est connectée, `connecting` si l'une se connecte, rien sinon.
 *  L'état, pas la seule présence : une session coupée par le serveur reste
 *  dans la table et ne doit pas laisser l'hôte « connecté ». */
export function etatBureau(hostId: string): "live" | "connecting" | "" {
  let etat: "connecting" | "" = "";
  for (const s of rdpSessions.values()) {
    if (s.hostId !== hostId) continue;
    if (s.etat === "live") return "live";
    if (s.etat === "connecting") etat = "connecting";
  }
  return etat;
}

/** Applique au poste ce qu'un bureau distant a copié. */
function appliquerPressePapiers(texte: string): Promise<void> {
  lastClipText = texte; // ne pas le renvoyer aussitôt au distant
  return avecReessais(() => clipWriteText(texte)).catch((e: unknown) => {
    // Jamais silencieux : sinon le collage échoue sans explication.
    notifyErreur(tTexte("clip-ecriture-impossible", { e: messageCoeur(e) }));
  });
}

/** Le texte du presse-papiers du poste, `null` s'il n'en tient pas. */
const lireTextePoste = (): Promise<string | null> => avecReessais(() => clipReadText()).then((x) => x || null, () => null);

/** Applique un texte retenu, sauf si l'utilisateur a copié autre chose sur le
 *  poste depuis qu'il attend : le plus récent l'emporte. */
async function mettreEnPlace(attente: { texte: string; poste: Promise<string | null> }): Promise<void> {
  const [alors, maintenant] = await Promise.all([attente.poste, lireTextePoste()]);
  if (alors === maintenant) await appliquerPressePapiers(attente.texte);
}

/** Montre (ou met à jour) l'incrustation « connexion en cours » d'un bureau,
 *  avec de quoi renoncer : pendant TLS, NLA, un repli ou une reprise
 *  (message [23]), le bureau ne serait sinon qu'un rectangle noir. */
function montrerConnexion(id: number, texte: string): void {
  const wrap = rdpSessions.get(id)?.canvas.parentElement;
  if (!wrap) return;
  let ov = wrap.querySelector<HTMLElement>(".rdp-connexion");
  if (!ov) {
    ov = document.createElement("div");
    ov.className = "rdp-connexion";
    ov.setAttribute("role", "status");
    ov.innerHTML =
      `<div class="rdp-closed-box"><p></p><div class="rdp-closed-actions">` +
      `<button type="button" class="btn-ghost" data-act="annuler"></button></div></div>`;
    const annuler = ov.querySelector("button")!;
    annuler.textContent = t("annuler");
    annuler.addEventListener("click", () => closeRdp(id));
    wrap.appendChild(ov);
  }
  ov.querySelector("p")!.textContent = texte;
}

function retirerConnexion(id: number): void {
  rdpSessions.get(id)?.canvas.parentElement?.querySelector(".rdp-connexion")?.remove();
}

/** Pose l'état d'un bureau : onglet, pastille de son hôte, titre. */
function poserEtat(id: number, etat: "connecting" | "live" | "closed"): void {
  const s = rdpSessions.get(id);
  if (!s) return;
  s.etat = etat;
  const st = s.tab.querySelector<HTMLElement>(".state");
  if (st) {
    st.className = `state ${etat}`;
    // Même infobulle que la pastille d'un terminal.
    st.title =
      etat === "connecting" ? t("session-connexion-en-cours") : etat === "live" ? t("session-connectee") : t("session-terminee");
  }
  const mot = s.tab.querySelector(".mot");
  if (mot) mot.textContent = etat === "closed" ? t("session-mot-terminee") : "";
  // La marque de sécurité RDP standard ne vaut que pour une session ouverte :
  // une reprise ou une reconnexion peut aboutir en TLS. Même règle pour celle
  // du VNC en clair (même classe), et pour la barre de sécurité qui la redit.
  if (etat !== "live") {
    s.tab.querySelector(".rdp-securite-faible")?.remove();
    noterBureauEnClair(id, false);
  }
  if (etat !== "connecting") retirerConnexion(id);
  if (s.hostId) rafraichirLignes([`rdp:${s.hostId}`]);
  setTitlebar();
  // Un bureau direct n'entre dans la mémoire des onglets qu'une fois connecté.
  if (etat === "live" && !s.hostId) majMemoireOnglets();
}

/** Envoie un message JSON au processus (fichiers par le presse-papiers). */
function envoyerJson(ws: WebSocket | null, code: number, valeur: unknown): boolean {
  if (!ws || ws.readyState !== WebSocket.OPEN) return false;
  const corps = new TextEncoder().encode(JSON.stringify(valeur));
  const m = new Uint8Array(1 + corps.length);
  m[0] = code;
  m.set(corps, 1);
  ws.send(m);
  return true;
}

/** L'onglet de bureau distant actif, s'il y en a un. */
export function bureauActif(): number | null {
  return state.active !== null && rdpSessions.has(state.active) ? state.active : null;
}

/** Le bureau actif prend-il des fichiers ? En RDP seulement : RFB n'en
 *  transporte pas. */
export function bureauPrendDesFichiers(): boolean {
  const id = bureauActif();
  return id !== null && !rdpSessions.get(id)?.target?.vnc;
}

/** Le bureau actif a-t-il des fichiers copiés à recevoir ? */
export function fichiersARecevoir(): boolean {
  const id = bureauActif();
  return id !== null && !!rdpSessions.get(id)?.fichiers;
}

/** Demande à recevoir ce que le bureau distant a copié. La confirmation est
 *  une boîte native (`rdp_recevoir_fichiers`) : c'est elle qui donne l'accord
 *  au processus RDP et choisit le dossier, pas la page. Le message [16] n'est
 *  qu'un signal de départ. */
export async function recevoirFichiers(id: number): Promise<void> {
  const s = rdpSessions.get(id);
  if (!s) return;
  // Le partage a pu être coupé après l'arrivée de la liste.
  if (!partageClipboard()) { notify(t("rdp-fichiers-aucun")); return; }
  const f = s.fichiers;
  if (!f) { notify(t("rdp-fichiers-aucun")); return; }
  if (s.reception) return;
  const ok = await invoke<boolean>("rdp_recevoir_fichiers", { id, anglais: langue() === "en" })
    .catch((e: unknown) => { notifyErreur(messageCoeur(e)); return false; });
  if (!ok) return;
  // Une autre copie là-bas pendant que la boîte attendait : l'accord visait la
  // première, que le processus a oubliée.
  if (s.fichiers !== f) { notifyErreur(t("rdp-fichiers-changes")); return; }
  if (envoyerJson(s.ws, 16, {})) {
    s.reception = true;
    if (s.badge) { s.badge.classList.add("en-cours"); s.badge.textContent = "⬇︎ …"; }
  }
}

/** Propose des fichiers du poste au bureau distant : ils se collent là-bas. */
export function offrirFichiers(id: number, chemins: string[]): void {
  const s = rdpSessions.get(id);
  if (!s || chemins.length === 0) return;
  if (s.target?.vnc) { notifyErreur(t("vnc-fichiers-impossible")); return; }
  envoyerJson(s.ws, 19, chemins);
}

/** Sélecteur de fichiers, puis offre au bureau actif. */
export async function choisirEtOffrirFichiers(): Promise<void> {
  const id = bureauActif();
  if (id === null) return;
  // Boîte de sélection native : le parent retient les chemins et les annonce
  // au processus de bureau distant, qui n'offre rien d'autre (voir
  // `commands::choix_locaux`).
  let choisis: string[];
  try {
    choisis = await invoke<string[]>("choisir_fichiers_locaux", { titre: t("rdp-fichiers-a-envoyer"), dossiers: false });
  } catch (e) {
    notifyErreur(tTexte("selecteur-indisponible", { e: messageCoeur(e) }));
    return;
  }
  if (choisis.length === 0) return;
  offrirFichiers(id, choisis);
}

/** Bilan d'une réception ou d'une offre (message [18]). */
async function bilanFichiers(id: number, b: BilanFichiers): Promise<void> {
  const s = rdpSessions.get(id);
  if (!s) return;
  if (b.sens === "offre") {
    if (b.erreurs.length) notifyErreur(tTexte("rdp-fichiers-offre-impossible", { e: b.erreurs.map(messageCoeur).join(" · ") }));
    else notify(tTexte(pluriel(b.fichiers) ? "rdp-fichiers-offerts-pluriel" : "rdp-fichiers-offerts", { n: b.fichiers, taille: humanSize(b.octets, langue()) }), "succes");
    const n = b.ecartes ?? 0;
    if (n > 0) notifyErreur(tTexte(pluriel(n) ? "rdp-fichiers-ecartes-pluriel" : "rdp-fichiers-ecartes", { n }));
    const liens = b.liens ?? 0;
    if (liens > 0) notifyErreur(tTexte(pluriel(liens) ? "rdp-fichiers-liens-pluriel" : "rdp-fichiers-liens", { n: liens }));
    return;
  }
  // Un refus, sans dossier, après l'arrivée d'une liste plus récente : elle a déjà
  // remplacé celle qu'on demandait, et reste à recevoir.
  if (b.dossier !== undefined || s.reception) {
    s.reception = false;
    s.fichiers = null;
    if (s.badge) { s.badge.hidden = true; s.badge.classList.remove("en-cours"); }
  }
  if (b.erreurs.length) notifyErreur(tTexte("rdp-fichiers-erreurs", { e: b.erreurs.map(messageNomme).join(" · ") }));
  if (b.dossier === undefined) return; // refusée : rien reçu, aucun dossier à ouvrir
  const ouvrir = await askConfirm(
    `${tTexte(pluriel(b.fichiers) ? "rdp-fichiers-recus-titre-pluriel" : "rdp-fichiers-recus-titre", { n: b.fichiers })}\n\n${tTexte("rdp-fichiers-recus-detail", { taille: humanSize(b.octets, langue()), dossier: b.dossier ?? "" })}`,
    { ok: t("rdp-ouvrir-dossier"), danger: false },
  );
  if (ouvrir && b.dossier) await invoke("rdp_ouvrir_dossier", { chemin: b.dossier }).catch((e) => notifyErreur(messageCoeur(e)));
}

/** Retire de la page ce qu'un onglet SSH pose autour de la zone des sessions
 *  et qu'un bureau n'a pas : la barre de sécurité (28 px sous le terminal) et
 *  le panneau SFTP (320 px à droite). À appeler avant de mesurer la zone d'un
 *  bureau qu'on ouvre.
 *
 *  Sinon un bureau ouvert depuis un onglet SSH mesure la zone rognée, négocie
 *  cette taille, puis voit son conteneur grandir quand `focusRdp` retire la
 *  barre : la demande de nouvelle taille ([5]) qui suit tombe, sur xrdp, sur
 *  la mire de connexion (écran figé ou session fermée).
 *
 *  Le panneau se referme sans sa transition de largeur, sinon la mesure qui
 *  suit lirait une largeur intermédiaire. Seule la classe change, pas
 *  `sftp.open` : le panneau reparaît tel quel au retour sur l'onglet SSH,
 *  comme dans `sftpAppliquerVue`. */
function degagerZone(): void {
  const barre = document.getElementById("barre-securite");
  if (barre) rendreBarreSecurite(barre, null);
  const panneau = document.getElementById("sftp-panel");
  if (panneau?.classList.contains("open")) {
    panneau.style.transition = "none";
    panneau.classList.remove("open");
    void panneau.offsetWidth; // la largeur nulle est posée avant de rendre la transition
    panneau.style.transition = "";
  }
}

/** Décide de la taille à demander au serveur pour un redimensionnement natif du
 *  bureau distant (message [5], Display Control DVC). Rend `[largeur, hauteur]`
 *  bornée (largeur paire, 200..8192) ou `null` s'il n'y a rien à faire.
 *
 *  - VNC (RFB) n'a aucun canal Display Control : le sidecar (vnc.rs) n'a pas de
 *    bras pour [5] et ne renvoie jamais de [1] de confirmation. Poser un drapeau
 *    « en vol » puis rejouer au filet des 3 s y tournerait en boucle permanente ;
 *    on n'y redimensionne donc pas (le canvas suit la fenêtre en CSS de toute
 *    façon).
 *  - un volet caché ne se redimensionne pas ; un écart de moins de 8 px est du
 *    bruit de sous-pixel du glissé, négligeable. */
export function prochainRedimensionnement(
  vnc: boolean,
  affiche: boolean,
  largeurConteneur: number,
  hauteurConteneur: number,
  largeurActuelle: number,
  hauteurActuelle: number,
  dpr: number = window.devicePixelRatio,
): [number, number] | null {
  if (vnc || !affiche) return null;
  // `largeurActuelle`/`hauteurActuelle` sont la taille confirmée par le serveur
  // (message CONNECTED), donc des pixels PHYSIQUES. On calcule la cible dans la
  // MÊME unité (via `tailleBureau`, qui multiplie le rect CSS par le DPR) : sinon
  // le seuil « négligeable » ci-dessous comparerait des pixels CSS à des pixels
  // physiques et, en HiDPI, le serveur renégocierait en boucle.
  const [w, h] = tailleBureau({ width: largeurConteneur, height: hauteurConteneur }, dpr);
  if (Math.abs(w - largeurActuelle) < 8 && Math.abs(h - hauteurActuelle) < 8) return null;
  return [w, h];
}

/** Faut-il redemander au sidecar l'image entière du bureau ([9]) quand un onglet
 *  RDP prend le focus ?
 *
 *  Le sidecar répond par une trame de l'image entière hors cadencement
 *  (plusieurs dizaines de Mo en 4K), peinte d'un `putImageData` plein écran :
 *  on ne la demande que si le canvas a pu perdre son contenu :
 *  - il passe de caché à visible (`!etaitAffiche`) et `canvasVide` le confirme
 *    (les trames sont opaques, un pixel transparent dit que le bitmap a été
 *    vidé, par exemple par WebKitGTK sous `display:none`) ;
 *  - son conteneur a été reparenté (`aEteReparente`) : `appliquerVue` détruit et
 *    recrée les `.volet` à chaque appel, donc en vue partagée le canvas est
 *    brièvement hors document sans que son `display` vaille « none ». Le [9]
 *    part alors d'office.
 *
 *  Un canvas déjà affiché et non reparenté n'a rien perdu : pas de [9]. */
export function doitRafraichir(etaitAffiche: boolean, aEteReparente: boolean, wsOuverte: boolean, canvasVide = true): boolean {
  return wsOuverte && (aEteReparente || (!etaitAffiche && canvasVide));
}

/** Le canvas a-t-il perdu son image ? Les trames du processus RDP sont opaques
 *  (alpha 255, `trames.rs`) : un premier pixel transparent veut dire un bitmap
 *  vidé, ou jamais peint. Lecture d'un seul pixel, bon marché sur un canevas
 *  logiciel (`willReadFrequently`). Illisible : on suppose le pire. */
export function canvasVide(canvas: HTMLCanvasElement): boolean {
  try {
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    return !ctx || ctx.getImageData(0, 0, 1, 1).data[3] === 0;
  } catch {
    return true;
  }
}

/** L'échec `e` porte-t-il le marqueur `marqueur` du processus RDP ? Seulement
 *  en tête du message (après un éventuel « Error: »), là où le processus
 *  l'écrit : le même texte repris au milieu d'une raison venue du serveur ne
 *  propose aucun repli. Même règle que le côté natif
 *  (`rdp_standard::apres_marqueur_en_tete`). */
function marqueEnTete(e: unknown, marqueur: string): boolean {
  return String(e).trimStart().replace(/^Error:\s*/, "").startsWith(marqueur);
}

/** `derriere` : l'onglet s'ouvre sans prendre l'écran ni le clavier. */
export async function openRdp(cible: RdpTarget, derriere = false) {
  suivreFenetre();
  // La fiche telle qu'à l'ouverture : « Autres identifiants » s'en écarte exprès,
  // une fiche corrigée depuis s'en écarte autrement (voir `reconnecter`).
  const fiche = state.rdpHosts.find((h) => h.id === cible.hostId);
  if (fiche) cible.fiche ??= { host: fiche.host, port: fiche.port, user: fiche.user };
  const id = state.nextId++;
  // Onglet
  const tabs = $("tabs");
  tabs.querySelector(".no-session")?.remove();
  const tab = document.createElement("div");
  tab.className = "tab active";
  tab.innerHTML = `<span class="state connecting"></span><span class="label"></span><span class="mot"></span><span class="close"></span>`;
  // Même règle que les onglets SSH : le nom de l'hôte enregistré, et à défaut
  // « utilisateur@adresse » pour une connexion directe. Les deux protocoles se
  // lisent ainsi de la même façon dans la barre d'onglets.
  // Sans contrôle de direction. Le port s'y lit quand ce n'est pas celui du
  // protocole.
  const libelle = cible.name !== undefined ? libelleSur(cible.name) : libelleOnglet(cible, cible.vnc ? "vnc" : "rdp");
  tab.querySelector(".label")!.textContent = libelle;
  tab.querySelector(".close")!.innerHTML = ic("x");
  tab.classList.add(teinteDossier(state.rdpHosts.find((h) => h.id === cible.hostId)?.folder ?? ""));
  tabs.querySelectorAll(".tab").forEach((x) => x.classList.remove("active"));
  tabs.appendChild(tab);

  // Résolution = taille de la zone disponible d'Avash (adaptatif), sauf si
  // une taille précise est imposée. RDP : largeur paire, bornes 200..8192.
  // La zone se mesure telle que ce bureau l'occupera : voir `degagerZone`.
  degagerZone();
  const area = $("terminal").getBoundingClientRect();
  const even = (n: number) => n - (n % 2);
  // Mutables : au redimensionnement natif, le serveur renvoie la vraie taille
  // (message CONNECTED) et on les remet à jour ; le mappage souris suit.
  //
  // HiDPI : la zone adaptative est mesurée en pixels CSS ; on la convertit en
  // pixels PHYSIQUES (`tailleBureau`, ×DPR) pour ne pas négocier un bureau flou
  // à 200 %. Une taille IMPOSÉE par un bureau enregistré est déjà en pixels du
  // bureau : on la borne telle quelle, sans DPR. VNC : on ne double PAS
  // (dpr=1), le protocole RFB n'a pas d'équivalent du `desktop_scale_factor`
  // de RDP ; doubler la définition rétrécirait le texte distant sans
  // compensation possible.
  let rdpW: number;
  let rdpH: number;
  if (cible.width && cible.height) {
    rdpW = Math.max(200, Math.min(8192, even(Math.round(cible.width))));
    rdpH = Math.max(200, Math.min(8192, Math.round(cible.height)));
  } else {
    [rdpW, rdpH] = tailleBureau(
      { width: area.width || 1280, height: area.height || 800 },
      cible.vnc ? 1 : window.devicePixelRatio,
    );
  }

  // Canvas dans la zone terminal
  const avant = devant();
  montrerAccueil(false);
  const wrap = document.createElement("div");
  wrap.className = "rdp-container";
  const canvas = document.createElement("canvas");
  canvas.width = rdpW;
  canvas.height = rdpH;
  canvas.tabIndex = 0;
  // Nom accessible : un canevas focalisable sans nom est lu « graphique ».
  canvas.setAttribute("aria-label", tTexte("bureau-distant-nomme", { nom: libelle }));
  // Indicateur de qualité en direct (fps / débit / latence). Clic pour masquer.
  const hud = document.createElement("div");
  hud.className = "rdp-hud";
  hud.title = t("rdp-hud-titre");
  hud.addEventListener("click", () => hud.classList.toggle("mini"));
  // Pastille des fichiers copiés sur le bureau distant : un clic pour recevoir.
  const badge = document.createElement("button");
  badge.type = "button";
  badge.className = "rdp-fichiers";
  badge.hidden = true;
  badge.addEventListener("click", () => void recevoirFichiers(id));
  wrap.appendChild(canvas);
  wrap.appendChild(hud);
  wrap.appendChild(badge);
  $("terminal").appendChild(wrap);
  // Canvas LOGICIEL, pas accéléré : `willReadFrequently` fait vivre le bitmap
  // en mémoire centrale. Un canvas 2D accéléré est une texture GPU, et sous
  // une session RDP le GPU est virtualisé : à chaque perte de contexte (une
  // reconnexion suffit), Chromium efface la texture et ne repeint ensuite que
  // les rectangles que le serveur renvoie : le reste resterait NOIR. On ne
  // fait que des putImageData : le chemin logiciel est le bon de toute façon.
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  rdpSessions.set(id, { canvas, tab, ws: null, etat: "connecting", hostId: cible.hostId, dossier: dossierBureau({ hostId: cible.hostId }), target: cible, badge, fichiers: null });
  majMemoireOnglets();
  reprendreVolet({ kind: "rdp", id });
  // Le clavier tout de suite, pas une fois connecté : il resterait sinon à la
  // session que ce bureau recouvre, et la frappe d'attente partirait chez elle.
  // Le canevas jette ce qu'il reçoit tant que rien n'est ouvert.
  focusRdp(id);
  if (derriere) avant.remettre();
  montrerConnexion(id, tTexte("connexion-a", { cible: libelle }));
  if (cible.hostId) rafraichirLignes([`rdp:${cible.hostId}`]);

  tab.addEventListener("click", () => focusRdp(id));
  // Confirmée si le bureau est connecté.
  tab.querySelector(".close")!.addEventListener("click", (e) => { e.stopPropagation(); void fermerOnglet({ kind: "rdp", id }); });

  // Souris/clavier → sidecar via le WebSocket (binaire). Ignoré si non prêt.
  const send = (bytes: number[]) => {
    const s = rdpSessions.get(id);
    // Pendant une reprise ([23], jusqu'à 35 s), le processus ne lit rien : ce
    // qu'on tape sans rien voir se rejouerait d'un bloc dans la session neuve.
    if (s?.etat !== "live") return;
    if (s.ws && s.ws.readyState === WebSocket.OPEN) s.ws.send(new Uint8Array(bytes));
  };
  // Les frappes passent par cette file : un Ctrl+V y fait attendre la touche,
  // et tout ce qui suit, le temps d'annoncer le texte du poste (collage-rdp.ts).
  const file = new FileCollage(() => annoncerAvantCollage(id));
  // Touches et boutons tenus enfoncés dans CETTE session, pour tout relâcher si
  // le canvas perd le focus alors qu'une touche l'est encore (Alt+Tab, Super,
  // ou Ctrl+Tab, le raccourci d'onglet d'Avash) : sinon le keyup part à l'autre
  // fenêtre et la touche reste tenue sur le bureau distant.
  const tenues = new ToucheTenues(
    cible.vnc
      ? (jeton) => { const [ks, sc] = jeton.split("/").map(Number); return messageKeysym(ks, false, sc); }
      : (jeton) => { const sc = rdpScancode(jeton); return sc ? [4, ...le16(sc), 0] : null; },
  );
  const keysymsVnc = new KeysymsParTouche();
  const boutonsTenus = new Set<number>();
  let moveX = 0, moveY = 0; // dernière position souris connue (relâchement d'un bouton au blur)
  // Relâche tout ce qui est tenu (touches puis boutons souris) et vide le suivi.
  const relacherTenues = () => {
    for (const m of tenues.relacherTout()) send(m);
    keysymsVnc.vider();
    filtreClavier.oublier();
    modifsTenus.clear();
    modifsAjoutes.clear();
    // Un glissé commencé sur le canvas et relâché ailleurs (barre d'onglets,
    // panneau SFTP, hors de la fenêtre) ne produit jamais de mouseup ici : le
    // bouton resterait enfoncé côté distant. Message [2] bouton, relâché.
    for (const b of boutonsTenus) send([2, b, 0, ...le16(moveX), ...le16(moveY)]);
    boutonsTenus.clear();
  };
  // L'onglet passe en arrière-plan (fenêtre minimisée, autre onglet système) :
  // les keyup ne viendront plus. On relâche comme au blur.
  const surVisibiliteCachee = () => { if (document.hidden) file.executer(relacherTenues); };
  document.addEventListener("visibilitychange", surVisibiliteCachee);
  // Mappage souris -> pixels du bureau (letterbox object-fit:contain), testé.
  // getBoundingClientRect force un recalcul de mise en page synchrone : l'appeler
  // à CHAQUE mousemove (jusqu'à 1000/s sur une souris rapide) rivaliserait avec
  // les putImageData de la même trame. On mémorise le rect et on ne l'invalide que
  // lorsque la géométrie change réellement (redimensionnement, défilement, focus).
  let rectCache: DOMRect | null = null;
  const rectCanvas = (): DOMRect => (rectCache ??= canvas.getBoundingClientRect());
  const invaliderRect = () => { rectCache = null; };
  const pos = (e: MouseEvent): [number, number] =>
    rdpMousePos(e.clientX, e.clientY, rectCanvas(), rdpW, rdpH);
  // Le rect bouge avec la fenêtre et le défilement de la page ; on l'oublie alors.
  window.addEventListener("resize", invaliderRect);
  window.addEventListener("scroll", invaliderRect, true);
  const surRelache = (e: MouseEvent) => {
    if (!boutonsTenus.delete(e.button)) return;
    const [x, y] = pos(e);
    send([2, e.button, 0, ...le16(x), ...le16(y)]);
  };
  // Retirés à la fermeture de l'onglet : sans quoi ils s'accumuleraient à chaque
  // bureau ouvert puis fermé.
  let detacherDpr: (() => void) | null = null; // watcher HiDPI, armé plus bas
  const detachRect = () => {
    window.removeEventListener("mouseup", surRelache, true);
    window.removeEventListener("resize", invaliderRect);
    window.removeEventListener("scroll", invaliderRect, true);
    document.removeEventListener("visibilitychange", surVisibiliteCachee);
    detacherDpr?.();
    // Les minuteurs de redimensionnement (débounce, rejeu après [1], filet de
    // 3 s) ne doivent pas survivre à la session : `sendResize` tournerait
    // encore sur un onglet fermé, `window` parfois déjà détruit (tests).
    window.clearTimeout(resizeTimer);
    window.clearTimeout(resizeGuard);
  };
  // Mouvements souris throttlés au rAF : un seul paquet par frame d'affichage.
  let movePending = false;
  canvas.addEventListener("mousemove", (e) => {
    [moveX, moveY] = pos(e);
    if (movePending) return;
    movePending = true;
    requestAnimationFrame(() => { movePending = false; send([1, ...le16(moveX), ...le16(moveY)]); });
  });
  canvas.addEventListener("mousedown", (e) => { e.preventDefault(); canvas.focus(); alignerModifs(e); const [x, y] = pos(e); boutonsTenus.add(e.button); send([2, e.button, 1, ...le16(x), ...le16(y)]);
    // Un clic dans le bureau = geste réel : on annonce le presse-papiers du poste
    // (le seul chemin qui le fait en RDP). Forcé pour couvrir un second bureau
    // dont le sidecar n'a pas encore reçu ce texte. Cf. `pousseAuGeste`.
    noterGeste(id);
    if (pousseAuGeste(cible.vnc === true, "mousedown")) void pushLocalClipboard(true, id);
  });
  // Le relâchement s'écoute sur la fenêtre : un glissé qui déborde du bureau
  // (barre d'onglets, colonne de gauche) le laisserait sinon en cours là-bas.
  window.addEventListener("mouseup", surRelache, true);
  // Clic droit : uniquement pour le bureau distant. On empêche le menu du
  // navigateur ET la remontée vers #terminal (qui ouvrirait le menu d'Avash).
  canvas.addEventListener("contextmenu", (e) => { e.preventDefault(); e.stopPropagation(); });
  // Un cran par événement au plus. Le premier mouvement après une pause, ou dans
  // l'autre sens, en vaut un tout de suite : une souris tournée lentement sous
  // macOS n'annonce que quelques pixels par cran. Ensuite les miettes d'un pavé
  // tactile se cumulent. Un geste horizontal (deltaY nul) ne fait rien.
  let roule = 0;
  let sens = 0;
  let dernierRoulement = -Infinity;
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    const dy = e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? e.deltaY : e.deltaY * PIXELS_PAR_LIGNE;
    if (dy === 0) return;
    const nouveau = Math.sign(dy) !== sens || e.timeStamp - dernierRoulement > PAUSE_MOLETTE_MS;
    dernierRoulement = e.timeStamp;
    sens = Math.sign(dy);
    roule = nouveau ? 0 : roule + dy;
    if (!nouveau && Math.abs(roule) < PIXELS_PAR_CRAN) return;
    send([3, ...le16((sens > 0 ? -120 : 120) & 0xffff), 0, 0, 0, 0]);
    roule = 0;
  });
  // Traitement VNC réel d'une touche (keysym, suivi des tenues, envoi). Passé au
  // filtre Ctrl/AltGr pour qu'il puisse différer ou abandonner un keydown.
  // Le relâchement vise le keysym envoyé à l'appui de la même touche
  // physique, pas celui de l'événement (voir `KeysymsParTouche`).
  const emettreVnc = (e: { key: string; code: string }, enfonce: boolean) => {
    const sc = rdpScancode(e.code) ?? 0;
    // Une touche morte n'a pas de keysym : 0, que seul un serveur à touches
    // physiques (QEMU) reçoit.
    const ksEvenement = keysymDe(e) ?? (sc !== 0 ? 0 : null);
    if (enfonce) {
      if (ksEvenement === null) return;
      const ks = keysymsVnc.appui(e.code, ksEvenement);
      tenues.enfoncer(`${ks}/${sc}`);
      send(messageKeysym(ks, true, sc));
      return;
    }
    const ks = keysymsVnc.relache(e.code, ksEvenement);
    // Un keyup sans keydown dans cette session (le relâchement de Ctrl après
    // un Ctrl+Tab atterrit sur le nouveau canvas) ne doit rien envoyer : le
    // serveur VNC recevrait un release fantôme d'une touche jamais pressée.
    if (ks === null || !tenues.relacher(`${ks}/${sc}`)) return;
    send(messageKeysym(ks, false, sc));
  };
  // Sous Windows, AltGr est émulé par un Ctrl gauche synthétique suivi d'Alt
  // droite : sans ce filtre, « @ # { } | \ ~ € » arriveraient comme
  // Ctrl+caractère sur un serveur VNC X11. RDP (scancodes) et Linux (vraie
  // ISO_Level3_Shift) ne sont pas concernés.
  const filtreClavier = new FiltreCtrlAltGrWindows(cible.vnc === true && estWindows(), emettreVnc);
  // RDP transporte la touche physique (scancode), VNC le caractère obtenu
  // (keysym) : même écouteur, deux messages.
  const mac = estMac();
  const touche = (e: KeyboardEvent, enfonce: boolean) => {
    for (const appui of mac ? appuisMac(e, enfonce) : [enfonce]) uneTouche(e, appui);
  };
  // Le code retenu à l'appui sert au relâchement : Option lâchée entre les deux
  // change le caractère, donc ce que `codeIsoMac` en conclurait.
  const codesTenus = new Map<string, string>();
  const codeDe = (e: KeyboardEvent, enfonce: boolean): string => {
    if (!mac) return e.code;
    const code = (enfonce ? undefined : codesTenus.get(e.code)) ?? codeIsoMac(e);
    if (enfonce) codesTenus.set(e.code, code);
    else codesTenus.delete(e.code);
    return code;
  };
  // Ctrl ou Maj enfoncé avant que le bureau n'ait le clavier : le clic en porte la
  // marque, mais la touche n'est jamais partie. On l'enfonce là-bas avant le clic,
  // et on la relâche avec la vraie, de quelque côté qu'elle soit.
  const modifsTenus = new Set<string>();
  const modifsAjoutes = new Set<string>();
  const emettreModif = (nom: "Control" | "Shift", enfonce: boolean) => {
    const code = `${nom}Left`;
    if (enfonce) modifsAjoutes.add(nom);
    else modifsAjoutes.delete(nom);
    if (cible.vnc) { emettreVnc({ key: nom, code }, enfonce); return; }
    if (enfonce) tenues.enfoncer(code);
    else tenues.relacher(code);
    send([4, ...le16(rdpScancode(code)!), enfonce ? 1 : 0]);
  };
  const alignerModifs = (e: MouseEvent) => {
    // AltGr sous Windows se dit Ctrl + Alt : un caractère, pas un raccourci.
    for (const [nom, tenu] of [["Control", e.ctrlKey && !e.altKey], ["Shift", e.shiftKey]] as const) {
      const connu = modifsTenus.has(`${nom}Left`) || modifsTenus.has(`${nom}Right`) || modifsAjoutes.has(nom);
      if (tenu && !connu) emettreModif(nom, true);
      else if (!tenu && modifsAjoutes.has(nom)) emettreModif(nom, false);
    }
  };
  const suivreModif = (code: string, enfonce: boolean) => {
    const nom = /^(Control|Shift)(?:Left|Right)$/.exec(code)?.[1] as "Control" | "Shift" | undefined;
    if (!nom) return;
    if (enfonce) modifsTenus.add(code);
    else modifsTenus.delete(code);
    if (!enfonce && modifsAjoutes.has(nom)) emettreModif(nom, false);
  };
  const uneTouche = (e: KeyboardEvent, enfonce: boolean) => {
    const code = codeDe(e, enfonce);
    suivreModif(code, enfonce);
    if (cible.vnc) {
      filtreClavier.traiter({ key: e.key, code }, enfonce);
    } else {
      const sc = rdpScancode(code);
      if (!sc) return;
      // RDP : ironrdp filtre déjà un release non pressé (was_pressed=false), on
      // envoie donc tel quel ; on tient juste le suivi à jour pour le blur.
      if (enfonce) tenues.enfoncer(code);
      else tenues.relacher(code);
      send([4, ...le16(sc), enfonce ? 1 : 0]);
    }
  };
  // Un collage local -> distant en VNC (Ctrl+V ou Maj+Inser). En RFB il n'y a
  // pas de phase de demande comme en RDP : le presse-papiers du poste ne part au
  // serveur que sur ce geste explicite. Le sidecar mémorise l'annonce [8] (le
  // focus la pousse) et n'émet le ClientCutText que sur ce message [22].
  const estCollageVnc = (e: KeyboardEvent): boolean =>
    cible.vnc === true && ((e.ctrlKey && estLettre(e, "v")) || (e.shiftKey && e.code === "Insert"));
  canvas.addEventListener("keydown", (e) => {
    if (calqueOuvert()) return; // la frappe est pour la boîte
    if (e.code === "F11") { e.preventDefault(); return; } // géré globalement (plein écran)
    // Un raccourci d'Avash (Ctrl+W, Ctrl+Tab, Ctrl+1…) n'agit pas aussi là-bas ;
    // celui dont il n'a rien à faire (un seul onglet) va au bureau.
    if (raccourciPris(e)) return;
    const copie = /^(KeyC|KeyX|Insert)$/.test(e.code) || estLettre(e, "c") || estLettre(e, "x");
    if (((e.ctrlKey || e.metaKey) && copie) || /^(PrintScreen|ContextMenu|Enter)$/.test(e.code)) noterGeste(id);
    e.preventDefault();
    // Bureau fermé : Entrée reconnecte, comme dans un terminal SSH terminé.
    if (rdpSessions.get(id)?.etat === "closed") {
      if (e.key === "Enter" && !e.repeat && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) reconnecter(id);
      return;
    }
    if (rdpSessions.get(id)?.etat !== "live") return; // voir `send`
    // Émis AVANT la frappe : l'ordre FIFO du WebSocket garantit que le texte est
    // posé côté serveur avant la touche qui le colle. Sans ce geste explicite,
    // rien ne part au serveur VNC.
    // Une seule fois par texte neuf : sinon l'ancien texte du poste écraserait ce
    // qu'on vient de copier dans le bureau, image ou fichier compris.
    if (estCollageVnc(e) && rdpSessions.get(id)?.aColler) {
      // Au-delà de la borne du client VNC porté (16 Mio), le collage ferait
      // tomber la session sans un mot : on ne le demande pas, et on dit
      // pourquoi.
      const annonce = rdpSessions.get(id)?.texteAnnonce ?? "";
      const taille = tailleEnTrop(annonce);
      if (taille > 0) {
        notifyErreur(tTexte("vnc-collage-trop-long", { taille: humanSize(taille, langue()), max: humanSize(TEXTE_POSTE_MAX, langue()) }));
      } else {
        send([22]);
        const s = rdpSessions.get(id)!;
        s.texteDistant = annonce;
        s.aColler = false;
      }
    }
    // Pas de resynchronisation ici : le navigateur ne sait pas lire ces verrous
    // sous WebKitGTK, et renvoyer sa valeur éteindrait le pavé numérique du
    // distant dès la première frappe. Verr.Num est de toute façon transmise
    // comme n'importe quelle touche : le bureau distant bascule lui-même.
    // RDP : un collage annonce d'abord le texte du poste (collage-rdp.ts) ;
    // `e.repeat` exclu, une touche tenue ne relit pas le presse-papiers.
    if (!e.repeat && estCollage(e) && pousseAuGeste(cible.vnc === true, "collage")) file.coller(() => touche(e, true));
    else file.executer(() => touche(e, true));
  });
  canvas.addEventListener("keyup", (e) => { e.preventDefault(); file.executer(() => touche(e, false)); });
  // Le canvas perd le focus (Alt+Tab, changement d'onglet, clic sur la barre
  // d'onglets ou le panneau SFTP) : les keyup/mouseup restants partiront
  // ailleurs. On relâche tout de suite pour ne rien laisser tenu côté distant.
  canvas.addEventListener("blur", () => file.executer(relacherTenues));
  // Au focus du canvas : le rect est peut-être périmé (onglet redevenu visible)
  // et les verrous du poste sont à resynchroniser. Le presse-papiers, lui, ne
  // part qu'en VNC (le sidecar le retient jusqu'au collage) : en RDP, le focus
  // n'est PAS un geste (il survient aussi au retour de la fenêtre) et [8] y
  // ferait fuir un mot de passe fraîchement copié. Cf. `pousseAuGeste`.
  canvas.addEventListener("focus", () => {
    invaliderRect(); // l'onglet vient (peut-être) de devenir visible : rect à relire
    void currentLocks().then((l) => { if (l !== null) send([10, l]); });
    if (pousseAuGeste(cible.vnc === true, "focus")) void pushLocalClipboard(true, id);
  });

  // Redimensionnement NATIF du bureau distant : quand la zone Avash change, on
  // demande au serveur de re-rendre à la nouvelle taille (Display Control DVC).
  // Débounce pour ne pas spammer pendant le glissé de la fenêtre. Message [5].
  let resizeTimer: number | undefined;
  let resizeInFlight = false; // une seule renégociation RDP à la fois
  let resizeGuard: number | undefined;
  // La taille demandée, et si le serveur y a répondu. Sans réponse (canal pas
  // encore prêt), elle se redemande un nombre borné de fois. S'il répond par une
  // autre, une seule fois : elle a pu croiser une ouverture de session, mais un
  // serveur qui plafonne la définition referait à chaque demande une
  // désactivation et une réactivation.
  let demandee: [number, number] | null = null;
  let repondue = false;
  let relances = 0;
  // Celle d'avant, si une autre l'a remplacée avant sa réponse : cette réponse-là
  // ne dit rien de la nouvelle.
  let precedente: [number, number] | null = null;
  const memeTaille = (a: [number, number] | null, l: number, h: number) => !!a && Math.abs(a[0] - l) < 8 && Math.abs(a[1] - h) < 8;
  const oublierDemande = () => {
    demandee = precedente = null;
    repondue = resizeInFlight = false;
    relances = 0;
    window.clearTimeout(resizeGuard);
  };
  const tailleVoulue = () => tailleBureau(wrap.getBoundingClientRect(), window.devicePixelRatio);
  const sendResize = () => {
    if (rdpSessions.get(id)?.etat !== "live") return; // rien ne partirait ; le [1] rejouera
    // Seul un bureau affiché se redimensionne : l'actif, ou l'autre volet de la
    // vue partagée. La taille est celle de son conteneur, pas de toute la zone.
    const a = wrap.getBoundingClientRect();
    const taille = prochainRedimensionnement(cible.vnc === true, estAffiche({ kind: "rdp", id }), a.width, a.height, rdpW, rdpH);
    if (!taille) return;
    if (resizeInFlight) return; // une renégociation en cours ; le filet rejouera la taille courante
    if (memeTaille(demandee, ...taille)) {
      if (relances >= (repondue ? 1 : RELANCES_TAILLE_MAX)) return;
      relances++;
    } else {
      precedente = repondue ? null : demandee;
      demandee = taille;
      repondue = false;
      relances = 0;
    }
    resizeInFlight = true;
    window.clearTimeout(resizeGuard);
    // Filet : si le serveur ne confirme pas par [1] (son canal Display Control
    // n'avait pas encore reçu ses capacités quand le [5] est parti, et le
    // sidecar l'ignore alors en silence), on relâche le drapeau ET on rejoue la
    // taille courante. Sans ce rejeu, un redimensionnement demandé avant
    // l'ouverture du canal resterait perdu. La même taille se rejoue de plus en
    // plus tard ; une nouvelle, elle, part dès le drapeau relâché.
    resizeGuard = window.setTimeout(() => {
      resizeInFlight = false;
      const a = memeTaille(demandee, ...tailleVoulue()) ? DELAI_TAILLE_MS * (2 ** relances - 1) : 0;
      window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(sendResize, a);
    }, DELAI_TAILLE_MS);
    // L'échelle avec la taille : sans elle, une fenêtre passée sur un écran à
    // 200 % demande deux fois plus de pixels et le texte distant rapetisse.
    send([5, ...le16(taille[0]), ...le16(taille[1]), ...le16(Math.round(window.devicePixelRatio * 100))]);
  };
  const ro = new ResizeObserver(() => {
    invaliderRect(); // la zone a changé de taille : le rect mémorisé est périmé
    window.clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(sendResize, 400);
  });
  // Le conteneur, pas la zone : dans un volet, c'est lui qui a la bonne taille.
  ro.observe(wrap);
  // Un changement de ratio de pixels (fenêtre déplacée d'un écran 100 % vers un
  // écran 200 %, ou échelle du bureau modifiée) laisse la taille CSS identique :
  // le ResizeObserver ne se déclenche pas et la session resterait à l'ancienne
  // définition (floue ou trop grande). On écoute donc la résolution elle-même et
  // on rejoue le calcul. `matchMedia` est figé sur le dppx courant, donc on le
  // réarme sur le nouveau à chaque changement.
  let mqDpr: MediaQueryList | null = null;
  const surChangementDpr = () => {
    invaliderRect();
    sendResize();
    armerMediaDpr();
  };
  const armerMediaDpr = () => {
    mqDpr?.removeEventListener("change", surChangementDpr);
    mqDpr = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
    mqDpr.addEventListener("change", surChangementDpr);
  };
  armerMediaDpr();
  detacherDpr = () => mqDpr?.removeEventListener("change", surChangementDpr);
  rdpSessions.get(id)!.ro = ro;
  rdpSessions.get(id)!.detachRect = detachRect;
  // Par le même délai que le ResizeObserver, jamais sur-le-champ :
  // `appliquerVue` appelle `syncSize` au changement d'onglet AVANT que la
  // barre de sécurité de l'onglet SSH quitté soit retirée (`setTitlebar`) et
  // pendant que le panneau SFTP se referme. Mesuré tout de suite, le conteneur
  // serait trop petit et le bureau renégocierait deux fois (ce qu'un xrdp
  // supporte mal). Après le délai, la page est posée et la mesure est juste.
  rdpSessions.get(id)!.syncSize = () => {
    window.clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(sendResize, 400);
  };

  // Bureau reçu via WebSocket local BINAIRE (ArrayBuffer natif : ni base64 ni
  // JSON, pour le débit maximal même en grande définition).
  //   [1] CONNECTED w,h · [2] FRAME x,y,w,h + RGBA · [3] ERROR utf8
  try {
    const conn = await invoke<{ port: number; token: string }>("rdp_open", {
      id, host: cible.host, port: cible.port, user: cible.user, password: cible.password,
      width: rdpW, height: rdpH,
      // HiDPI : on négocie la taille en pixels
      // physiques ; il faut alors annoncer l'échelle au serveur RDP
      // (`desktopScaleFactor`, MS-RDPBCGR : 100..500) pour qu'il rende son
      // interface plus grande, comme mstsc. Sans cela le texte distant serait net
      // mais deux fois plus petit à 200 %. VNC ignore ce champ (pas d'équivalent).
      desktopScaleFactor: Math.round(window.devicePixelRatio * 100),
      // Les quatre choix indépendants voyagent groupés (`Options` côté Rust) :
      // aucun ne peut prendre la place d'un autre.
      options: {
        sansNla: cible.sansNla === true || sansNlaAccepte.has(`${cible.host}:${cible.port ?? 3389}`),
        tlsHerite: cible.tlsHerite === true || tlsHeriteAccepte.has(`${cible.host}:${cible.port ?? 3389}`),
        vnc: cible.vnc === true,
        sansSon: !sonBureau(),
        // Coupé dès le lancement, avant même l'ouverture de la WebSocket et
        // pour toute reprise.
        sansPressePapiers: !partageClipboard(),
      },
      partage: cible.partage ?? null,
    });
    // L'onglet a pu être fermé pendant la connexion (TLS + NLA prennent du
    // temps) : sans cette garde, l'affectation lèverait une exception,
    // présentée plus bas comme un échec de connexion.
    const session = rdpSessions.get(id);
    if (!session) { void invoke("rdp_close", { id }).catch(() => {}); return; }
    const ws = new WebSocket(`ws://127.0.0.1:${conn.port}`);
    ws.binaryType = "arraybuffer";
    session.ws = ws;
    ws.onopen = () => {
      ws.send(new TextEncoder().encode(conn.token));
      // Partage du presse-papiers ET visibilité : un bureau masqué entre
      // `new WebSocket` et ici (restauration des onglets) resterait sinon en
      // flux plein, `marquerVisibilite` ne pouvant rien envoyer avant
      // l'ouverture.
      annoncerEtat(session);
      // Annonce initiale du presse-papiers seulement en VNC (le sidecar le retient
      // jusqu'au collage explicite). En RDP, rien à la connexion : l'annoncer sans
      // geste ferait fuir le presse-papiers vers un serveur qu'on vient d'ouvrir.
      // Au bureau qui vient de se connecter, s'il est toujours l'actif, et à
      // aucun autre.
      if (pousseAuGeste(cible.vnc === true, "connexion")) {
        window.setTimeout(() => { if (state.active === id) void pushLocalClipboard(true, id); }, 600);
      }
    };
    let peintes = 0;
    ws.onmessage = (ev) => {
      if (!rdpSessions.has(id)) return;
      const buf = ev.data as ArrayBuffer;
      // Le décodage est pur et testé (trames-bureau.ts) ; ici on n'applique
      // que le résultat. Un message de forme inattendue ne lève pas : il est
      // ignoré, et la trame suivante passe.
      const tr = decoderTrame(buf);
      switch (tr.type) {
        case "image": {
          // Une trame [13] porte plusieurs rectangles (une union englobante
          // ferait d'un coin à l'autre un rectangle plein écran). Une seule
          // trame, donc un seul accusé : le cadencement reste exact. Vues sans
          // copie sur le tampon reçu.
          try {
            for (const r of tr.rects) {
              ctx.putImageData(new ImageData(new Uint8ClampedArray(buf, r.decalage, r.largeur * r.hauteur * 4), r.largeur, r.hauteur), r.x, r.y);
            }
          } catch (err) {
            console.warn("trame RDP invalide", err);
          }
          if (!tr.complete) console.warn("trame RDP incomplète : une partie annoncée manquait");
          // ACK de rendu (même si la trame était invalide, pour ne pas figer le flux).
          peintes++;
          if (ws.readyState === WebSocket.OPEN) ws.send(accuseDeRendu(peintes));
          break;
        }
        case "qualite": {
          const q = tr.latence < 40 ? "q-ok" : tr.latence < 100 ? "q-mid" : "q-bad";
          const rate = debitLisible(tr.kbps, langue());
          const fps = document.createElement("b");
          fps.textContent = String(tr.fps);
          const latence = document.createElement("span");
          latence.className = q;
          latence.textContent = `${tr.latence} ms`;
          hud.replaceChildren(fps, ` fps · ${rate} · `, latence);
          break;
        }
        case "connecte": {
          // Changer la taille du canvas l'efface : on capture l'image courante et
          // on la réétire dans la nouvelle taille, le temps que le serveur renvoie
          // une image complète. Pas de flash noir pendant la renégociation.
          let snap: HTMLCanvasElement | null = null;
          if (canvas.width > 0 && canvas.height > 0) {
            snap = document.createElement("canvas");
            snap.width = canvas.width;
            snap.height = canvas.height;
            snap.getContext("2d", { willReadFrequently: true })!.drawImage(canvas, 0, 0);
          }
          rdpW = tr.largeur;
          rdpH = tr.hauteur;
          canvas.width = rdpW;
          canvas.height = rdpH;
          if (snap) ctx.drawImage(snap, 0, 0, rdpW, rdpH);
          // Onglet « live », incrustation retirée, pastille de l'hôte allumée
          // en place, titre : `poserEtat`.
          const premiere = rdpSessions.get(id)?.etat !== "live";
          poserEtat(id, "live");
          // Une fois par session : cette trame revient à chaque changement de
          // taille du bureau.
          if (premiere && cible.hostId) {
            noterUsage(`rdp:${cible.hostId}`);
            rendreEcranHotes();
          }
          memoriserApresConnexion(id);
          // Un tour de connexion qui aboutit annule une fin annoncée au tour
          // précédent (reprise après une fin sans image).
          { const s = rdpSessions.get(id); if (s) s.finVolontaire = false; }
          // Un [1] suit aussi toute reprise (redirection d'un courtier RDS,
          // GNOME Remote Desktop, reprise avec le canal graphique), qui refait
          // la session distante par en dessous : partage du presse-papiers et
          // pause y repartiraient à leur valeur par défaut (partage actif même
          // coupé par l'utilisateur). On les redit à chaque fois ; le processus
          // les garde aussi de son côté.
          { const s = rdpSessions.get(id); if (s) annoncerEtat(s); }
          // Aligner les verrous du bureau distant sur ceux du poste.
          void currentLocks().then((l) => { if (l !== null) send([10, l]); });
          // La réponse à une demande déjà remplacée : celle qui compte reste en vol.
          if (memeTaille(precedente, rdpW, rdpH) && !memeTaille(demandee, rdpW, rdpH)) {
            precedente = null;
            break;
          }
          // Renégociation terminée : si la fenêtre a encore bougé entre-temps, on
          // applique la taille finale (une seule fois, évite les cascades).
          precedente = null;
          repondue = demandee !== null;
          resizeInFlight = false;
          window.clearTimeout(resizeGuard);
          window.clearTimeout(resizeTimer);
          resizeTimer = window.setTimeout(sendResize, memeTaille(demandee, ...tailleVoulue()) ? DELAI_TAILLE_MS : 120);
          break;
        }
        case "securite-standard":
          marquerSecuriteStandard(tab);
          break;
        case "vnc-clair":
          marquerVncClair(id, tab);
          break;
        case "clavier-sans-equivalent":
          // Une fois par lancement : c'est le poste, pas ce bureau.
          if (claviersSignales.has(tr.disposition)) break;
          claviersSignales.add(tr.disposition);
          notify(tTexte("rdp-clavier-sans-equivalent", { disposition: tr.disposition }), "attention");
          break;
        case "copie-trop-longue": {
          if (!partageClipboard()) return;
          // Ce qu'on colle en VNC est désormais ce texte-là, pas celui du poste.
          const s = rdpSessions.get(id);
          if (s) s.aColler = false;
          notifyErreur(tTexte("bureau-copie-trop-longue", { max: humanSize(TEXTE_DU_BUREAU_MAX, langue()) }));
          break;
        }
        case "fin-volontaire": {
          // L'utilisateur a quitté la session lui-même : la fermeture qui suit
          // n'est pas une erreur à afficher.
          const s = rdpSessions.get(id);
          if (s) s.finVolontaire = true;
          break;
        }
        case "reprise":
          // Le processus refait toute la connexion (redirection d'un broker RDS
          // ou de GNOME Remote Desktop, reprise du canal graphique), jusqu'à
          // 35 s : l'onglet repasse « connexion » et le dit ; le [1] suivant le
          // remet « live ».
          poserEtat(id, "connecting");
          oublierDemande(); // le [1] qui suit portera la taille d'origine
          // Son presse-papiers repart de rien : le texte du poste se réannonce.
          { const s = rdpSessions.get(id); if (s) { s.finVolontaire = false; s.texteDistant = undefined; } }
          montrerConnexion(id, t("rdp-reprise"));
          break;
        case "presse-papiers": {
          // Le bureau distant a copié du texte -> presse-papiers du poste. Le
          // réglage vaut dans les deux sens : sinon un bureau hostile pourrait
          // remplacer le presse-papiers local (la commande qu'on s'apprête à
          // coller dans un terminal) même partage coupé.
          if (!partageClipboard()) return;
          // Et seulement pour le bureau qu'on regarde : en arrière-plan, il
          // écraserait ce qu'on vient de copier ailleurs. Le texte attend son
          // prochain focus, sauf s'il suit de près un geste dans ce bureau : on
          // l'a copié puis changé d'onglet avant qu'il n'arrive.
          const s = rdpSessions.get(id);
          if (!s) return;
          s.texteDistant = tr.texte;
          s.aColler = false;
          if (state.active === id || Date.now() - (s.dernierGeste ?? 0) < GESTE_DE_COPIE_MS) {
            s.presseEnAttente = null;
            void appliquerPressePapiers(tr.texte).then(() => {
              // Un bureau VNC passé devant entre-temps a mémorisé l'ancien texte.
              const devantLui = bureauActif();
              if (devantLui !== null && devantLui !== id && rdpSessions.get(devantLui)?.target?.vnc) void pushLocalClipboard(true, devantLui);
            });
          } else {
            s.presseEnAttente = { texte: tr.texte, poste: lireTextePoste() };
          }
          break;
        }
        case "erreur":
          poserEtat(id, "closed");
          notifyErreur(`${cible.vnc ? "VNC" : "RDP"} : ${messageCoeur(tr.texte)}`);
          break;
        case "son":
        case "volume": {
          // Son du distant : blocs PCM joués à la suite, volume demandé.
          const s = rdpSessions.get(id);
          if (s) {
            s.audio ??= new LecteurAudio();
            if (tr.type === "son") s.audio.jouer(buf);
            else s.audio.volume(tr.gauche, tr.droite);
          }
          break;
        }
        case "fichiers-copies": {
          // Fichiers par le presse-papiers : la liste copiée sur le distant.
          // Partage coupé, elle ne s'affiche pas plus que le texte, et la
          // réception n'est pas proposée.
          if (!partageClipboard()) return;
          const s = rdpSessions.get(id);
          if (!s) return;
          const f: FichiersDistants = tr.liste;
          s.fichiers = f;
          s.reception = false;
          badge.classList.remove("en-cours");
          badge.textContent = tTexte(f.fichiers.length === 1 && !f.fichiers[0].dossier ? "rdp-fichier-copie" : "rdp-fichiers-copies", { n: f.fichiers.length, taille: humanSize(f.octets, langue()) });
          badge.hidden = false;
          break;
        }
        case "progression-fichiers": {
          // La progression d'une réception ; le nom, venu du distant, est borné.
          const p = tr.progression;
          badge.classList.add("en-cours");
          badge.textContent = tTexte("rdp-fichiers-en-cours", { fichier: p.fichier, fait: humanSize(p.fait, langue()), total: humanSize(p.total, langue()), termines: p.termines, nombre: p.nombre });
          badge.hidden = false;
          break;
        }
        case "bilan-fichiers":
          // Le bilan d'une réception ou d'une offre.
          void bilanFichiers(id, tr.bilan);
          break;
        case "presse-papiers-change": {
          // Le presse-papiers distant a changé (texte ou autre format) : la liste
          // de fichiers offerte est caduque, ses verrous côté serveur vont
          // expirer. On efface la pastille et l'état pour ne plus proposer une
          // réception vouée à l'échec. Sauf réception en cours : le sidecar ne
          // l'envoie déjà pas dans ce cas, garde-fou ici aussi pour ne pas
          // effacer la pastille « ⬇︎ … » d'un transfert légitime.
          const s = rdpSessions.get(id);
          if (s && !s.reception) {
            s.fichiers = null;
            badge.hidden = true;
            badge.classList.remove("en-cours");
          }
          // Ce qui vient d'être copié là-bas est plus récent que le texte du
          // poste : le prochain clic ne doit pas le lui réannoncer par-dessus.
          // Sans geste récent ici, c'est le bureau qui l'a changé de lui-même
          // (gestionnaire de presse-papiers) : le texte du poste reste à annoncer.
          if (s && !cible.vnc && Date.now() - (s.dernierGeste ?? 0) < GESTE_DE_COPIE_MS) {
            const avant = s.texteDistant;
            void clipReadText().then((texte) => { if (texte && s.texteDistant === avant) s.texteDistant = texte; }, () => {});
          }
          break;
        }
        case "invalide":
          console.warn(`message ${tr.code} du bureau distant ignoré : ${tr.raison}`);
          break;
        case "inconnue":
          break;
      }
    };
    ws.onclose = () => {
      // Onglet, pastille de l'hôte et titre passent « fermé » après une
      // coupure du serveur.
      poserEtat(id, "closed");
      tab.classList.add("dead");
      // Le processus RDP, l'observateur de taille, les écouteurs d'invalidation
      // de rect (resize/scroll/visibilitychange) et le contexte audio (créé au
      // premier bloc de son, message [20]) ne doivent pas survivre à la
      // coupure (entrée dans la table côté Rust, observation d'un canvas mort,
      // écouteurs accumulés, flux audio ouvert). On relâche donc les mêmes
      // ressources locales qu'à la fermeture explicite (`terminerSession`).
      // L'onglet et le canvas restent : « Reconnecter » doit rester possible.
      const s = rdpSessions.get(id);
      if (s) terminerSession(s);
      // Fin voulue par l'utilisateur : aucune erreur à dire, une ligne
      // rappelle seulement comment reprendre.
      if (s?.finVolontaire) {
        montrerFinVolontaire(id);
        void invoke("rdp_close", { id }).catch(() => {});
        return;
      }
      const mot = tab.querySelector(".mot");
      if (mot) mot.textContent = t("session-mot-coupee");
      // `rdp_close` et `rdp_diagnostic` sont des commandes synchrones,
      // exécutées en ligne côté Rust dans l'ordre d'émission : `rdp_close`
      // retire le journal que `showRdpClosed` lit. On montre donc
      // l'incrustation d'abord, et `rdp_close` attend la fin de cette lecture :
      // le processus écrit la raison d'une fin en erreur APRÈS la fermeture de
      // cette WebSocket.
      void showRdpClosed(id).finally(() => { void invoke("rdp_close", { id }).catch(() => {}); });
    };
    ws.onerror = () => { /* onclose suivra */ };
  } catch (e) {
    // Fermeture volontaire pendant la connexion : le back le signale par un
    // marqueur. Rien à afficher, l'onglet n'existe déjà plus.
    if (marqueEnTete(e, "[AVASH_RDP_ANNULE]")) return;
    if (!rdpSessions.has(id)) return;
    // Le serveur a coupé pendant la poignée TLS : il n'a aucune suite moderne
    // en commun avec rustls (suites TLS anciennes seulement). La pile du
    // système sait lui parler, mais c'est à l'utilisateur d'en décider.
    if (marqueEnTete(e, "[AVASH_RDP_TLS_HERITE]") && (await proposerTlsHerite(cible, String(e), () => rdpSessions.has(id)))) {
      closeRdp(id, true);
      await openRdp({ ...cible, tlsHerite: true });
      return;
    }
    // Un serveur épinglé en sécurité RDP standard propose maintenant TLS : sa
    // configuration a changé. Le processus RDP refuse (l'épingle ne se
    // remplace pas seule) ; on le dit dans la langue de l'interface, avec la
    // marche à suivre, plutôt que par sa phrase française.
    if (marqueEnTete(e, "[AVASH_RDP_TLS_APRES_STANDARD]")) {
      poserEtat(id, "closed");
      void showRdpClosed(id, String(e), tTexte("rdp-tls-apres-standard", { cle: `${cible.host}:${cible.port ?? 3389}` }));
      if (regarde(id)) focusRdp(id);
      return;
    }
    // Le serveur ne propose que l'ancienne sécurité RDP : RC4, serveur non
    // authentifié. Jamais en silence, et jamais de ce côté-ci : la question
    // se pose dans une boîte NATIVE, que la page peut demander mais à laquelle
    // elle ne peut pas répondre, et l'accord reste côté natif. On rouvre
    // simplement : `rdp_open` trouvera l'accord, ou refusera de nouveau.
    if (marqueEnTete(e, "[AVASH_RDP_SECURITE_STANDARD]")
      && (await invoke<boolean>("rdp_accord_securite_standard", { id, anglais: langue() === "en" }).catch(() => false))) {
      closeRdp(id, true);
      await openRdp(cible);
      return;
    }
    // Le serveur VNC n'offre pas de chiffrement, hors boucle locale : même
    // parcours, même boîte native, et l'accord reste côté natif.
    if (marqueEnTete(e, "[AVASH_VNC_CLAIR]")
      && (await invoke<boolean>("rdp_accord_vnc_clair", { id, anglais: langue() === "en" }).catch(() => false))) {
      closeRdp(id, true);
      await openRdp(cible);
      return;
    }
    // Le serveur ne sait pas faire d'authentification réseau. Ce n'est pas
    // forcément une attaque (un xrdp dont le module PAM n'est pas configuré
    // est dans ce cas), mais ce n'est pas à nous d'en décider en silence.
    if (marqueEnTete(e, "[AVASH_RDP_SANS_NLA]") && (await proposerSansNla(cible, String(e), () => rdpSessions.has(id)))) {
      closeRdp(id, true);
      await openRdp({ ...cible, sansNla: true });
      return;
    }
    poserEtat(id, "closed");
    // L'échec au démarrage (port fermé, nom inconnu) arrive ici, pas dans le
    // diagnostic du sidecar, encore vide. Le bandeau le dit, en clair quand
    // sa cause est sûre, le brut restant le détail technique ; aucune
    // notification en plus, une erreur n'a qu'une surface.
    void showRdpClosed(id, String(e));
  }
  // Des secondes ont pu passer : si l'on regarde un autre onglet, on y reste.
  if (regarde(id)) focusRdp(id);
}

/** Est-ce ce bureau qu'on a sous les yeux ? Ni un autre onglet, ni l'écran des
 *  hôtes, rouvert pendant que le bureau se connectait. */
const regarde = (id: number): boolean => state.active === id && !accueilVisible();

/** Les phrases du processus RDP (en français) qui accompagnent le marqueur
 *  « sans NLA », reconnues par un fragment, et leur traduction : la boîte
 *  parle la langue de l'interface. Une phrase inconnue reste telle quelle. */
const RAISONS_SANS_NLA: [string, string][] = [
  ["et exige un simple canal TLS", "rdp-sans-nla-tls-seul"],
  ["a répondu par un autre protocole", "rdp-sans-nla-hors-offre"],
  ["a fermé la connexion sans répondre", "rdp-sans-nla-coupure"],
  ["n'a pas abouti", "rdp-sans-nla-delai"],
];

function raisonSansNla(raison: string): string | null {
  const connue = RAISONS_SANS_NLA.find(([motif]) => raison.includes(motif));
  return connue ? t(connue[1]) : null;
}

/** Demande s'il faut se connecter à un serveur qui ne propose pas NLA.
 *
 *  Le message doit dire ce qu'on perd, et ce qu'on garde. Sans NLA, le mot de
 *  passe part dans le canal TLS sans que le serveur se soit authentifié auprès
 *  de nous par CredSSP. Mais Avash épingle malgré tout l'empreinte du serveur,
 *  comme il le fait pour une clé d'hôte SSH : dès la deuxième connexion, un
 *  imposteur est refusé. Le risque se limite donc au premier contact : c'est
 *  exactement le compromis du TOFU, et il faut le dire tel quel plutôt que
 *  d'agiter un avertissement vague.
 */
async function proposerSansNla(cible: RdpTarget, erreur: string, encoreVoulu: () => boolean): Promise<boolean> {
  // Le processus RDP distingue deux cas : le serveur refuse NLA d'emblée, ou il
  // l'annonce sans mener l'échange à terme. On reprend SA phrase plutôt que
  // d'en inventer une générique qui serait fausse dans l'un des deux cas.
  // Nettoyée, comme pour la connexion directe : reprise du serveur, elle peut
  // porter des retours à la ligne qui repousseraient les boutons hors de
  // l'écran.
  const phrase = (e: string): string => nettoyerPourTerminal(e.replace(/^.*\[AVASH_RDP_SANS_NLA\]\s*/s, ""));
  const raison = raisonSansNla(phrase(erreur)) ?? phrase(messageCoeur(erreur));
  const ok = await askConfirm(
    `${cible.name ?? cible.host} — ${raison}\n\n` + t("rdp-sans-nla-explication"),
    { ok: t("rdp-se-connecter-sans-nla"), encoreVoulu },
  );
  // Un onglet fermé pendant la question : aucun accord ne s'inscrit pour lui.
  if (!ok || !encoreVoulu()) return false;
  sansNlaAccepte.add(`${cible.host}:${cible.port ?? 3389}`);
  // Un bureau enregistré retient le choix ; une connexion directe ne vaut que
  // pour cette session.
  if (cible.hostId) {
    await invoke("rdp_host_set_sans_nla", { id: cible.hostId, valeur: true }).catch(() => {});
  }
  return true;
}

/** Marque l'onglet d'une session en sécurité RDP standard, tant qu'elle vit.
 *
 *  C'est le processus RDP qui l'annonce (message [24]), pas l'option passée :
 *  un serveur qui sait de nouveau faire TLS est rejoint en TLS malgré l'accord
 *  mémorisé, et ne doit alors porter aucune marque. */
function marquerSecuriteStandard(tab: HTMLElement) {
  if (tab.querySelector(".rdp-securite-faible")) return;
  const marque = document.createElement("span");
  marque.className = "rdp-securite-faible";
  marque.textContent = tTexte("rdp-securite-standard-sigle");
  marque.title = tTexte("rdp-securite-standard-marque");
  marque.setAttribute("role", "img");
  marque.setAttribute("aria-label", tTexte("rdp-securite-standard-marque"));
  tab.insertBefore(marque, tab.querySelector(".close"));
  notify(tTexte("rdp-securite-standard-marque"), "attention");
  // Un accord « toujours pour cet hôte » vient d'être inscrit dans la fiche,
  // côté natif, maintenant que la session est ouverte : la liste le relit.
  void loadHosts();
}

/** Marque l'onglet d'une session VNC ouverte sans chiffrement, tant qu'elle
 *  vit, et le fait dire à la barre de sécurité.
 *
 *  C'est le processus de bureau distant qui l'annonce (message [26]), d'après
 *  le transport réellement monté : un serveur joint sous VeNCrypt malgré
 *  l'accord, ou par la boucle locale (tunnel SSH), ne porte aucune marque. */
function marquerVncClair(id: number, tab: HTMLElement) {
  if (tab.querySelector(".rdp-securite-faible")) return;
  const marque = document.createElement("span");
  marque.className = "rdp-securite-faible vnc-clair";
  marque.textContent = tTexte("vnc-clair-sigle");
  marque.title = tTexte("vnc-clair-marque");
  marque.setAttribute("role", "img");
  marque.setAttribute("aria-label", tTexte("vnc-clair-marque"));
  tab.insertBefore(marque, tab.querySelector(".close"));
  noterBureauEnClair(id, true);
  setTitlebar();
  notify(tTexte("vnc-clair-marque"), "attention");
  // Un accord « toujours pour ce bureau » vient d'être inscrit dans la fiche,
  // côté natif, maintenant que la session est ouverte : la liste le relit.
  void loadHosts();
}

/** Demande s'il faut parler à un serveur avec les suites TLS héritées du système.
 *
 *  Même contrat que pour NLA : dire ce qu'on perd et ce qu'on garde. On perd les
 *  suites modernes (AES-GCM, ChaCha20) au profit d'AES-CBC ou d'un échange de
 *  clé RSA sans confidentialité persistante, celles d'un Windows d'avant 2016.
 *  On garde tout le reste : le canal chiffré, NLA, et l'empreinte du serveur
 *  épinglée dès ce premier contact. Un attaquant sur le chemin ne peut pas
 *  forcer une suite plus faible que celles du serveur (la négociation est
 *  authentifiée) : le risque est donc celui du serveur lui-même, et il faut le
 *  nommer plutôt que d'agiter un avertissement vague.
 */
async function proposerTlsHerite(cible: RdpTarget, erreur: string, encoreVoulu: () => boolean): Promise<boolean> {
  const raison = nettoyerPourTerminal(messageCoeur(erreur).replace(/^.*\[AVASH_RDP_TLS_HERITE\]\s*/s, "")); // cf. proposerSansNla
  const ok = await askConfirm(
    `${cible.name ?? cible.host} — ${raison}\n\n` + t("rdp-tls-herite-explication"),
    { ok: t("rdp-se-connecter-tls-herite"), encoreVoulu },
  );
  if (!ok || !encoreVoulu()) return false; // cf. proposerSansNla
  tlsHeriteAccepte.add(`${cible.host}:${cible.port ?? 3389}`);
  if (cible.hostId) {
    await invoke("rdp_host_set_tls_herite", { id: cible.hostId, valeur: true }).catch(() => {});
  }
  return true;
}

/** Dit au sidecar si son bureau est visible. Message [11], 1 = en pause.
 *
 *  Un onglet masqué qui accuse réception de chaque trame laisse le sidecar
 *  pousser sans relâche des images entières vers un canvas invisible. */
/** Annonce au sidecar si le partage de presse-papiers est autorisé. Message [12].
 *
 *  Sans cela le sidecar réclamerait au serveur le contenu de son presse-papiers
 *  à chaque annonce de copie, même quand l'interface n'a pas le droit de
 *  l'appliquer : du trafic et une lecture inutiles. */
export function annoncerPartageClip(ws: WebSocket): void {
  if (ws.readyState === WebSocket.OPEN) ws.send(new Uint8Array([12, partageClipboard() ? 1 : 0]));
}

export function marquerVisibilite(s: { ws: WebSocket | null; affiche?: boolean }, visible: boolean): void {
  s.affiche = visible;
  envoyerVisibilite(s);
}

/** La fenêtre d'Avash est-elle réduite, ou la page masquée ? Alors aucun bureau
 *  n'est vu, quel que soit l'onglet affiché.
 *
 *  La pause ne suit pas que l'onglet affiché : réduit, Avash continuerait sinon
 *  de recevoir, peindre et accuser chaque image. Sous Windows, WebView2 ne
 *  passe pas `document.hidden` à vrai à la réduction (wry n'appelle pas
 *  `SetIsVisible(false)`), d'où l'événement de la fenêtre. */
let fenetreReduite = false;
let pageCachee = false;

/** Ce bureau est-il regardé ? Son onglet est affiché (dernier avis
 *  d'`appliquerVue`, affiché par défaut tant qu'elle ne s'est pas prononcée) et
 *  la fenêtre est à l'écran. */
export function bureauVu(s: { affiche?: boolean }): boolean {
  return s.affiche !== false && !fenetreReduite && !pageCachee;
}

function envoyerVisibilite(s: { ws: WebSocket | null; affiche?: boolean }): void {
  if (s.ws && s.ws.readyState === WebSocket.OPEN) s.ws.send(new Uint8Array([11, bureauVu(s) ? 0 : 1]));
}

/** Redit au processus RDP ce que la page sait de lui : le partage du
 *  presse-papiers ([12]) puis la visibilité ([11]). À l'ouverture de la
 *  WebSocket et après toute reprise. */
function annoncerEtat(s: { ws: WebSocket | null; affiche?: boolean }): void {
  if (!s.ws) return;
  annoncerPartageClip(s.ws);
  envoyerVisibilite(s);
}

/** La fenêtre a été réduite ou restaurée, la page masquée ou montrée : chaque
 *  bureau apprend s'il est encore vu. Exportée pour les tests. */
export function surEtatFenetre(etat: { reduite?: boolean; cachee?: boolean }): void {
  const avant = fenetreReduite || pageCachee;
  if (etat.reduite !== undefined) fenetreReduite = etat.reduite;
  if (etat.cachee !== undefined) pageCachee = etat.cachee;
  if ((fenetreReduite || pageCachee) === avant) return;
  for (const s of rdpSessions.values()) envoyerVisibilite(s);
}

/** Branche, une seule fois, le suivi de la fenêtre. L'état réduit se relit par
 *  `isMinimized()` sur deux événements : le redimensionnement (Windows envoie
 *  WM_SIZE à la réduction) et la perte ou le retour du focus (une réduction
 *  fait perdre le focus partout, une restauration le rend), regroupés comme
 *  dans `titre.ts` pour ne pas saturer le pont IPC pendant un glissé. */
let suiviFenetre = false;
function suivreFenetre(): void {
  if (suiviFenetre) return;
  suiviFenetre = true;
  document.addEventListener("visibilitychange", () => surEtatFenetre({ cachee: document.hidden }));
  let win: ReturnType<typeof getCurrentWindow>;
  try {
    win = getCurrentWindow();
  } catch {
    return; // hors de Tauri : la visibilité de la page reste suivie
  }
  if (typeof win.isMinimized !== "function") return;
  let relecture: number | undefined;
  const relire = () => {
    window.clearTimeout(relecture);
    relecture = window.setTimeout(() => {
      win.isMinimized().then((reduite) => surEtatFenetre({ reduite }), () => { /* état illisible : inchangé */ });
    }, 150);
  };
  win.onResized?.(relire).catch(() => {});
  win.onFocusChanged?.(relire).catch(() => {});
}

/** Ce qu'on copie là-bas change son presse-papiers dans la foulée du geste. */
const GESTE_DE_COPIE_MS = 3000;

/** Ce qu'on laisse au serveur pour confirmer une taille, et le nombre de fois où
 *  la même se redemande sans réponse : une minute et demie en tout. */
const DELAI_TAILLE_MS = 3000;
const RELANCES_TAILLE_MAX = 5;

function noterGeste(id: number): void {
  const s = rdpSessions.get(id);
  if (s) s.dernierGeste = Date.now();
}

/** Avash fera-t-il quelque chose de cette touche, ou va-t-elle au bureau ? */
function raccourciPris(e: KeyboardEvent): boolean {
  if (!estRaccourciApplicatif(e)) return false;
  const n = orderedTabs().length;
  if (estTab(e)) return n > 1;
  if (e.key.toLowerCase() === "b") return false; // le panneau SFTP est à un terminal
  const rang = rangOnglet(e);
  // L'onglet demandé est déjà là : la touche est pour le bureau (Ctrl+1 d'Excel).
  return rang === null || (rang < n && orderedTabs()[rang].id !== state.active);
}

/** Donne le focus clavier au bureau, et s'assure qu'il l'a bien pris.
 *
 *  Le canvas vient de passer de `display: none` à visible. Un `focus()` posé
 *  dans la même tâche que ce changement n'aboutit pas toujours : le moteur n'a
 *  pas encore calculé la disposition, et un élément sans boîte n'est pas
 *  focalisable.
 *
 *  On réessaie donc à l'image suivante si le focus n'a pas pris. Deux
 *  tentatives suffisent : au-delà, c'est que quelque chose d'autre le retient
 *  (une boîte de dialogue ouverte, par exemple), et le lui arracher serait pire.
 */
function donnerLeFocusAuBureau(canvas: HTMLCanvasElement): void {
  if (calqueOuvert()) {
    // La boîte rend le clavier à son déclencheur, souvent une ligne d'hôte que le
    // bureau vient de cacher : personne ne l'aurait plus.
    apresCalque(() => {
      const a = document.activeElement;
      const perdu = !a || a === document.body || a.closest(".modal-backdrop") !== null;
      if (perdu && canvas.isConnected && rdpSessions.get(state.active ?? -1)?.canvas === canvas) canvas.focus();
    });
    return;
  }
  canvas.focus();
  if (document.activeElement === canvas) return;
  requestAnimationFrame(() => {
    // Ouvert derrière, ce bureau n'est déjà plus l'actif : le clavier reste où il est.
    if (canvas.isConnected && !calqueOuvert() && rdpSessions.get(state.active ?? -1)?.canvas === canvas && document.activeElement !== canvas) canvas.focus();
  });
}

export function focusRdp(id: number) {
  const precedent = state.active === null ? null
    : rdpSessions.has(state.active) ? { kind: "rdp" as const, id: state.active } : { kind: "ssh" as const, id: state.active };
  $("term-search").classList.remove("open");
  state.active = id;
  surFocus({ kind: "rdp", id }, precedent);
  // Ce que ce bureau a copié pendant qu'il était en arrière-plan.
  const session = rdpSessions.get(id);
  const enAttente = session?.presseEnAttente;
  if (session && enAttente) {
    session.presseEnAttente = null;
    if (partageClipboard()) session.miseEnPlace = mettreEnPlace(enAttente);
  }
  // On relève, AVANT d'appliquer la vue, l'état du bureau qui prend le focus :
  // était-il déjà affiché, et sous quel parent ? `appliquerVue` peut le
  // reparenter (elle détruit et recrée les `.volet` en vue partagée).
  const avant = rdpSessions.get(id);
  const etaitAffiche = !!avant && (avant.canvas.parentElement as HTMLElement).style.display !== "none";
  const parentAvant = avant?.canvas.parentElement?.parentElement ?? null;
  // La vue montre l'actif (et l'autre volet), cache le reste, prévient chaque
  // bureau de sa visibilité et rattrape la taille des affichés : une session
  // inactive n'a pas suivi les redimensionnements de la fenêtre.
  appliquerVue();
  for (const [sid, s] of rdpSessions) {
    const active = sid === id;
    s.tab.classList.toggle("active", active);
    if (active) {
      donnerLeFocusAuBureau(s.canvas);
      // Un canvas caché ou reparenté peut avoir perdu son contenu (backing-store
      // WebKitGTK) : on redemande alors l'image entière (message [9]). Sinon
      // rien n'a été perdu et on économise une trame plein écran hors
      // cadencement (voir `doitRafraichir`).
      const aEteReparente = (s.canvas.parentElement?.parentElement ?? null) !== parentAvant;
      const wsOuverte = !!s.ws && s.ws.readyState === WebSocket.OPEN;
      // Un canvas déjà affiché ou reparenté ne se sonde pas : la décision n'en
      // dépend pas, et la lecture est épargnée au clic sur l'onglet actif.
      const vide = !etaitAffiche && !aEteReparente && canvasVide(s.canvas);
      if (doitRafraichir(etaitAffiche, aEteReparente, wsOuverte, vide) && s.ws) s.ws.send(new Uint8Array([9]));
    }
  }
  state.sessions.forEach((s) => { s.tab.classList.remove("active"); });
  // Bascule d'onglet : en VNC on renvoie le presse-papiers à la session qui
  // devient active (le sidecar le retient jusqu'au collage explicite, sans
  // fuite), sinon le collage local->distant ne marche pas après un changement
  // d'onglet. En RDP, NON : une bascule n'est pas un geste dans le bureau et [8]
  // ferait annoncer un mot de passe fraîchement copié à un serveur qu'on ne fait
  // que traverser (Ctrl+Tab). Le contenu part alors au premier clic dans le
  // canvas.
  // Ce que ce bureau a copié en arrière-plan rejoint d'abord le presse-papiers du
  // poste (`miseEnPlace`).
  if (pousseAuGeste(rdpSessions.get(id)?.target?.vnc === true, "bascule")) void pushLocalClipboard(true);
  // Un bureau distant n'a pas de système de fichiers : on grise le bouton
  // « Fichiers (SFTP) » et on masque le panneau, hérités de l'onglet SSH
  // précédent. `sftp.open` reste la préférence, restaurée au retour sur le SSH.
  sftpAppliquerVue();
  // Pas de `renderHosts()` : un clic d'onglet ne change pas la liste.
}

/** Relâche les ressources locales d'une session de bureau (observateur de
 *  taille, écouteurs d'invalidation de rect, contexte audio) sans retirer
 *  l'onglet ni le canvas, qui doivent survivre pour « Reconnecter ». Partagé
 *  par la coupure serveur (`ws.onclose`) et la fermeture explicite
 *  (`closeRdp`). `fermer()` étant idempotent, le second appel après une
 *  coupure ne coûte rien. */
export function terminerSession(s: { ro?: ResizeObserver; detachRect?: () => void; audio?: LecteurAudio }): void {
  s.ro?.disconnect();
  s.detachRect?.();
  s.audio?.fermer();
}

/** `rouvre` : l'onglet se ferme pour se rouvrir ; en vue partagée, son volet
 *  l'attend. */
export function closeRdp(id: number, rouvre = false) {
  const s = rdpSessions.get(id);
  if (!s) return;
  const surLAccueil = accueilVisible();
  if (rouvre) retenirVolet({ kind: "rdp", id });
  surFermeture({ kind: "rdp", id });
  if (surLAccueil) {
    montrerAccueil(true);
    majTouches();
  }
  if (document.body.classList.contains("rdp-full")) {
    document.body.classList.remove("rdp-full");
    getCurrentWindow().setFullscreen(false).catch(() => {});
  }
  terminerSession(s);
  s.ws?.close();
  invoke("rdp_close", { id }).catch(() => {});
  s.canvas.parentElement?.remove();
  s.tab.remove();
  rdpSessions.delete(id);
  noterBureauEnClair(id, false);
  majMemoireOnglets();
  if (state.active === id) {
    // `focusRdp` masque tous les terminaux SSH : fermer le bureau actif doit
    // donc rendre la main à l'onglet suivant, sinon la zone centrale reste
    // vide.
    const suivant = orderedTabs().find((t) => !(t.kind === "rdp" && t.id === id));
    state.active = null;
    if (suivant && accueilVisible()) {
      // Fermé depuis l'écran des hôtes : aucune autre session ne surgit.
      sftpAppliquerVue();
      setTitlebar();
    } else if (suivant) {
      focusTab(suivant);
    } else {
      montrerAccueil(true);
      // Pendant de `closeSession` : sans plus aucun onglet, le panneau SFTP n'a
      // rien à montrer. Nécessaire ici aussi : si le dernier onglet fermé est
      // un bureau, la branche de `closeSession` ne s'est pas exécutée.
      sftp.open = false;
      sftpAppliquerVue();
      setTitlebar();
    }
  }
  // Éteint le voyant de l'hôte fermé, en place.
  if (s.hostId) rafraichirLignes([`rdp:${s.hostId}`]);
}

/** Bureau RDP fermé (serveur/réseau) : propose de reconnecter ou fermer
 *  l'onglet, équivalent du message « Entrée : reconnecter · Ctrl+W : fermer »
 *  du SSH. */
/** Lit le diagnostic d'un bureau fermé, en relançant tant que la réponse est vide.
 *
 *  La dernière ligne « Error: … » d'anyhow est écrite par le sidecar APRÈS la
 *  fermeture de la WebSocket (au retour d'`executer`) : une lecture unique et
 *  immédiate rend souvent une chaîne vide. On relit quelques fois à 300 ms pour
 *  attraper cette dernière ligne.
 *
 *  `lire` et `pause` sont injectables pour les tests (invoke moqué, sans délai).
 */
export async function lireDiagnosticRdp(
  id: number,
  // `attendreFin` : le processus écrit sa raison au moment de sortir, après la
  // fermeture de la WebSocket ; la première lecture, jamais vide (« connecté :
  // WxH »), la manquerait sans relancer.
  lire: (id: number) => Promise<string> = (i) => invoke<string>("rdp_diagnostic", { id: i, attendreFin: true }),
  pause: (ms: number) => Promise<void> = (ms) => new Promise((r) => { setTimeout(r, ms); }),
): Promise<string> {
  for (let essai = 0; essai < 3; essai++) {
    const diag = (await lire(id).catch(() => "")).trim();
    if (diag) return diag;
    if (essai < 2) await pause(300);
  }
  return "";
}

/** Redemande les identifiants d'un bureau fermé et rend la cible à rouvrir,
 *  `null` sur annulation. RDP : utilisateur et mot de passe, jamais
 *  préremplis (on se reconnecte souvent sous un autre compte ou un autre
 *  domaine). VNC classique : le mot de passe seul, il n'a pas d'utilisateur.
 *  « Mémoriser » remplace au trousseau le secret qui vient d'échouer. */
export async function autresIdentifiants(cible: RdpTarget): Promise<RdpTarget | null> {
  const protocole = cible.vnc ? "vnc" : "rdp";
  const rep = await askPassword(
    cibleIdentifiants({ user: "", host: cible.host, port: cible.port }, protocole),
    undefined,
    undefined,
    cible.vnc ? {} : { utilisateur: "avec" },
  );
  if (!rep) return null;
  const user = cible.vnc ? cible.user : (rep.user ?? cible.user);
  // Comme dans `connectRdpSaved` : mémorisé une fois la session ouverte.
  return { ...cible, user, password: rep.password, memoriser: rep.remember && !!rep.password };
}

/** Le mot de passe saisi avec « mémoriser » rejoint le trousseau quand le
 *  bureau accepte la session (premier [1]), jamais avant : un mot de passe
 *  refusé, mémorisé, serait renvoyé d'office à chaque connexion et
 *  « Reconnecter » (de quoi verrouiller un compte de domaine). Une fois au
 *  trousseau, il quitte la cible de l'onglet : `rdp_open` le relit côté natif. */
function memoriserApresConnexion(id: number): void {
  const s = rdpSessions.get(id);
  const c = s?.target;
  if (!s || !c?.memoriser || !c.password) return;
  s.target = { ...c, memoriser: false };
  invoke("rdp_password_save", { host: c.host, port: c.port, user: c.user, password: c.password, protocole: c.vnc ? "vnc" : "rdp" })
    .then(
      () => {
        const cible = rdpSessions.get(id)?.target;
        if (cible) cible.password = "";
        void loadHosts();
      },
      // L'échec se dit : sans message, le mot de passe serait redemandé
      // « sans raison » à la connexion suivante.
      (e) => notifyErreur(tTexte("memorisation-impossible", { e: messageCoeur(e) })),
    );
}

/** Reconnecte un bureau fermé : un onglet neuf vers la même cible. */
function reconnecter(id: number): void {
  const cible = rdpSessions.get(id)?.target;
  closeRdp(id, true);
  if (!cible) return;
  // La fiche a pu être corrigée depuis : c'est elle qu'on rejoint.
  const fiche = state.rdpHosts.find((h) => h.id === cible.hostId);
  const avant = cible.fiche;
  const changee = fiche !== undefined && avant !== undefined
    && (fiche.host !== avant.host || fiche.port !== avant.port || fiche.user !== avant.user);
  void (changee ? connectRdpSaved(fiche) : openRdp(cible)).finally(oublierVolet);
}

/** Fin voulue par l'utilisateur (fermeture de session, déconnexion) : pas
 *  d'erreur à dire, une ligne discrète rappelle comment reprendre, comme
 *  dans un terminal SSH. */
function montrerFinVolontaire(id: number): void {
  const wrap = rdpSessions.get(id)?.canvas.parentElement;
  if (!wrap || wrap.querySelector(".rdp-fin, .rdp-closed")) return;
  const ligne = document.createElement("p");
  ligne.className = "rdp-fin";
  ligne.setAttribute("role", "status");
  // `data-i18n` : ces textes suivent un changement de langue.
  ligne.innerHTML =
    `<span data-i18n="session-terminee">${t("session-terminee")}</span> · ` +
    `<kbd data-i18n="touche-entree">${t("touche-entree")}</kbd> : <span data-i18n="se-reconnecter">${t("se-reconnecter")}</span> · ` +
    `<kbd>Ctrl+W</kbd> : <span data-i18n="fermer-l-onglet">${t("fermer-l-onglet")}</span>`;
  ligne.prepend(`${horodatage()} · `);
  wrap.appendChild(ligne);
}

/** Bandeau de fin imprévue d'un bureau : la cause en clair quand elle est
 *  sûre, le détail technique replié dessous, et de quoi reprendre. Rend la
 *  lecture du diagnostic, que `ws.onclose` attend avant `rdp_close`.
 *
 *  `erreurDemarrage` : l'échec rendu par `rdp_open` ; `causeDite` : une
 *  explication déjà rédigée, qui tient lieu de cause. */
function showRdpClosed(id: number, erreurDemarrage?: string, causeDite?: string): Promise<void> {
  const s = rdpSessions.get(id);
  if (!s) return Promise.resolve(); // fermeture volontaire (l'onglet est déjà retiré)
  const wrap = s.canvas.parentElement as HTMLElement | null;
  if (!wrap || wrap.querySelector(".rdp-closed")) return Promise.resolve();
  wrap.querySelector(".rdp-fin")?.remove();
  const ov = document.createElement("div");
  ov.className = "rdp-closed";
  ov.setAttribute("role", "alert");
  // Ordre des boutons : l'action qui ne conclut pas à gauche, le principal
  // en dernier. `data-i18n` : ces textes suivent un changement de langue.
  ov.innerHTML =
    `<div class="rdp-closed-box"><div class="rdp-closed-texte">` +
    `<p class="rdp-closed-titre"></p>` +
    `<p class="rdp-closed-heure"></p>` +
    `<p class="rdp-closed-cause" hidden></p>` +
    `<details class="rdp-closed-detail" hidden><summary data-i18n="detail-technique">${t("detail-technique")}</summary>` +
    `<pre class="rdp-closed-diag"></pre></details></div>` +
    `<div class="rdp-closed-actions">` +
    `<button type="button" class="btn-ghost" data-act="identifiants" data-i18n="rdp-autres-identifiants">${t("rdp-autres-identifiants")}</button>` +
    `<button type="button" class="btn-ghost" data-act="close" data-i18n="fermer-l-onglet-maj">${t("fermer-l-onglet-maj")}</button>` +
    `<button type="button" class="btn-primary" data-act="reconnect" data-i18n="rdp-reconnecter">${t("rdp-reconnecter")}</button>` +
    `</div></div>`;
  const titre = ov.querySelector<HTMLElement>(".rdp-closed-titre")!;
  titre.dataset.i18n = s.target?.vnc ? "vnc-connexion-fermee" : "rdp-connexion-fermee";
  titre.textContent = t(titre.dataset.i18n);
  ov.querySelector(".rdp-closed-heure")!.textContent = horodatage();
  const cause = ov.querySelector<HTMLElement>(".rdp-closed-cause")!;
  const detail = ov.querySelector<HTMLDetailsElement>(".rdp-closed-detail")!;
  const zone = ov.querySelector<HTMLElement>(".rdp-closed-diag")!;
  // Le texte brut (anglais du système, « Error: », « Caused by: ») ne se lit
  // que déplié ; replié d'office quand la cause est dite en clair, ouvert
  // quand il est la seule explication.
  const montrerDetail = (texte: string) => {
    zone.textContent = texte;
    detail.hidden = false;
    detail.open = cause.hidden === true;
  };
  // « Connexion RDP fermée » sans un mot de plus ne dit pas si le serveur a
  // redémarré, si le réseau a lâché ou si le processus a échoué. Le sidecar
  // écrit ses raisons ; on les montre (avec relances, cf. `lireDiagnosticRdp`).
  // La cause dite en clair : d'abord celle de l'erreur de démarrage, si on en
  // a une ; le diagnostic du sidecar, lu ensuite, la remplace s'il est plus
  // précis (identifiants refusés, compte verrouillé).
  const direCause = (texte: string) => {
    if (causeDite) return;
    const clair = expliquerBureau(texte);
    if (!clair) return;
    const resume = document.createElement("strong");
    resume.textContent = clair.resume;
    cause.replaceChildren(resume, document.createTextNode(" " + clair.action));
    cause.hidden = false;
    detail.open = false;
  };
  if (causeDite) {
    cause.textContent = causeDite;
    cause.hidden = false;
  }
  const brut = erreurDemarrage ? nettoyerMarqueurs(erreurDemarrage).trim() : "";
  // Le texte d'origine sert à reconnaître ; `dit`, à montrer.
  const dit = erreurDemarrage ? nettoyerMarqueurs(messageCoeur(erreurDemarrage)).trim() : "";
  if (erreurDemarrage) {
    direCause(erreurDemarrage);
    if (brut) montrerDetail(dit);
  }
  const lecture = lireDiagnosticRdp(id).then((diag) => {
    // L'utilisateur a pu reconnecter ou fermer l'onglet pendant les relances :
    // ne rien écrire dans un bandeau déjà retiré du document.
    if (!zone.isConnected || !diag) return;
    const fin = (d: string): string => d.split("\n").slice(-4).join("\n");
    const queue = fin(diag);
    const queueDite = fin(diagnosticCoeur(diag));
    // L'échec de démarrage reste en tête s'il n'est pas déjà dans le journal.
    montrerDetail(brut && !queue.includes(brut) ? `${dit}\n${queueDite}` : queueDite);
    // Le diagnostic reste le détail technique ; quand il dit sans ambiguïté
    // ce qui s'est passé (identifiants refusés, compte verrouillé, port
    // fermé), on le dit d'abord en clair, avec l'action à mener.
    direCause(queue);
  }).catch(() => { /* pas de diagnostic : le bandeau reste sobre */ });
  ov.querySelector('[data-act="reconnect"]')!.addEventListener("click", () => reconnecter(id));
  // Un mot de passe refusé (saisi de travers, ou périmé au trousseau) se
  // rattrape d'ici : « Reconnecter » renverrait le même. L'onglet reste en
  // place tant que la demande n'est pas validée : annuler ne perd rien.
  ov.querySelector('[data-act="identifiants"]')!.addEventListener("click", () => {
    const t = s.target;
    if (!t) return;
    void autresIdentifiants(t).then((cible) => {
      if (!cible || !rdpSessions.has(id)) return;
      closeRdp(id, true);
      void openRdp(cible);
    });
  });
  ov.querySelector('[data-act="close"]')!.addEventListener("click", () => closeRdp(id));
  wrap.appendChild(ov);
  return lecture;
}

/** Connexion à un bureau RDP enregistré (mot de passe du trousseau, sinon demandé). */
/** `ongletCree` : appelé une fois les identifiants connus, quand l'onglet naît. */
export async function connectRdpSaved(h: RdpHostT, derriere = false, ongletCree: () => void = () => {}) {
  // On demande au cœur s'il connaît ce compte, sans jamais rapatrier le secret :
  // un mot de passe vide indique à `rdp_open` de le lire lui-même dans le
  // trousseau. Il ne traverse donc pas l'IPC et ne séjourne pas dans le tas de
  // la webview pour toute la durée de l'onglet.
  const protocole = protocoleDe(h);
  const connu = await invoke<boolean>("rdp_password_known", { host: h.host, port: h.port, user: h.user, protocole }).catch(() => false);
  let pw = "";
  let memoriser = false;
  if (!connu) {
    // Port toujours dit : c'est ici que l'utilisateur vérifie à qui part son
    // mot de passe.
    const rep = await askPassword(cibleIdentifiants(h, protocole));
    if (!rep) return;
    pw = rep.password;
    // Mémorisé une fois la session ouverte (`memoriserApresConnexion`).
    memoriser = rep.remember && !!pw;
  }
  const ouverture = openRdp({
    host: h.host, port: h.port, user: h.user, password: pw,
    hostId: h.id, name: h.name,
    // Choix déjà donné pour ce bureau : on ne le redemande pas à chaque fois.
    sansNla: h.sans_nla === true,
    tlsHerite: h.tls_herite === true,
    vnc: protocole === "vnc",
    partage: h.partage,
    memoriser,
  }, derriere);
  ongletCree();
  await ouverture;
}

export function openRdpMenu(h: RdpHostT, e: MouseEvent) {
  closeAllContextMenus();
  const m = $("rdp-context");
  m.dataset.id = h.id;
  $("rdp-context-pin").textContent = libelleEpingle(`rdp:${h.id}`);
  placerMenu(m, e);
  m.classList.add("open");
}
window.addEventListener("click", () => $("rdp-context").classList.remove("open"));
$("rdp-context").addEventListener("click", async (e) => {
  const act = (e.target as HTMLElement).closest("[data-act]")?.getAttribute("data-act");
  const id = $("rdp-context").dataset.id;
  $("rdp-context").classList.remove("open");
  const h = state.rdpHosts.find((x) => x.id === id);
  if (!act || !h) return;
  if (act === "connect") void connectRdpSaved(h);
  else if (act === "edit") openEditRdp(h);
  else if (act === "pin") basculerEpingle(`rdp:${h.id}`);
  else if (act === "move") openMoveModal(cibles(`rdp:${h.id}`));
  else if (act === "forget") {
    // cf. le volet SSH : une action muette ne se distingue pas d'un clic raté.
    await invoke("rdp_password_forget", { host: h.host, port: h.port, user: h.user, protocole: protocoleDe(h) })
      .then(() => notify(tTexte("hote-mdp-oublie", { alias: h.name }), "succes"))
      .catch((err) => notifyErreur(tTexte("hote-mdp-non-oublie", { e: messageCoeur(err) })));
  } else if (act === "delete") {
    await supprimerHotes(cibles(`rdp:${h.id}`));
  }
});

/** Ouvre la fiche d'un bureau, pré-remplie ; sans identifiant, elle en crée un. */
export function openEditRdp(h: RdpHostT) {
  $("rdp-edit-modal-title").textContent = t(h.id ? "modifier-le-bureau-rdp" : "nouvel-hote");
  $("re-error").hidden = true;
  const f = $("rdp-edit-form") as HTMLFormElement;
  f.dataset.oldHost = h.host;
  f.dataset.oldPort = String(h.port);
  f.dataset.oldUser = h.user;
  f.dataset.oldProto = protocoleDe(h);
  if (h.id) $("re-proto").querySelector('option[value="ssh"]')?.remove(); // voir `proposerSsh`
  ($("re-proto") as HTMLSelectElement).value = protocoleDe(h);
  syncProtoEdition();
  ($("re-id") as HTMLInputElement).value = h.id;
  ($("re-name") as HTMLInputElement).value = h.name;
  ($("re-addr") as HTMLInputElement).value = h.host;
  ($("re-port") as HTMLInputElement).value = String(h.port);
  ($("re-user") as HTMLInputElement).value = h.user;
  ($("re-password") as HTMLInputElement).value = "";
  ($("re-partage") as HTMLInputElement).value = h.partage ?? "";
  // L'accord pour la sécurité RDP standard se voit et se retire ici ; il ne
  // s'y donne pas (seule la boîte native l'inscrit). La case n'apparaît donc
  // que pour un bureau qui le porte.
  $("re-securite-standard-row").hidden = h.securite_standard !== true;
  ($("re-securite-standard") as HTMLInputElement).checked = h.securite_standard === true;
  // Même règle pour l'accord au VNC en clair.
  $("re-vnc-clair-row").hidden = h.vnc_clair !== true;
  ($("re-vnc-clair") as HTMLInputElement).checked = h.vnc_clair === true;
  ($("rdp-edit-form") as HTMLFormElement).dataset.folder = h.folder ?? "";
  $("rdp-edit-modal").classList.add("open");
  setTimeout(() => ($("re-name") as HTMLInputElement).focus(), 30);
}

export function closeEditRdp() {
  $("rdp-edit-modal").classList.remove("open");
  // Comme la boîte de mot de passe : le secret ne reste pas dans le DOM caché.
  ($("re-password") as HTMLInputElement).value = "";
}

/** Le formulaire suit le protocole choisi : port par défaut, avertissement VNC. */
function syncProtoEdition() {
  const vnc = ($("re-proto") as HTMLSelectElement).value === "vnc";
  $("re-vnc-hint").hidden = !vnc;
  // Pas de lecteur en VNC : le RFB n'a pas de canal pour ça.
  $("re-partage-row").hidden = vnc;
  ($("re-port") as HTMLInputElement).placeholder = vnc ? "5900" : "3389";
}
$("re-proto").addEventListener("change", syncProtoEdition);

/** Sélecteur de dossier natif pour le lecteur partagé ; annulé, le champ ne
 *  bouge pas.
 *
 *  La page ne doit pas choisir quel dossier du poste servir au bureau distant
 *  (un script de la webview pourrait y mettre `~`). La boîte est native : le
 *  chemin qu'elle rend est désigné côté Rust, et `rdp_open` comme
 *  `rdp_host_save` refusent un dossier qui ne l'a pas été (sauf celui déjà
 *  enregistré pour le bureau). Le champ est en lecture seule ; « Retirer » le
 *  vide. */
export async function choisirDossierPartage(champ: HTMLInputElement) {
  let choix: string[];
  try {
    choix = await invoke<string[]>("choisir_fichiers_locaux", { titre: t("dossier-partage-titre"), dossiers: true });
  } catch (e) {
    notifyErreur(tTexte("selecteur-indisponible", { e: messageCoeur(e) }));
    return;
  }
  if (choix[0]) champ.value = choix[0];
}
$("re-partage-choisir").addEventListener("click", () => void choisirDossierPartage($("re-partage") as HTMLInputElement));
// « Retirer » des deux formulaires (fiche d'un bureau, connexion directe) : le
// champ en lecture seule n'a plus d'autre moyen d'être vidé. Câblés ici, à côté
// du sélecteur qu'ils partagent.
for (const [bouton, champ] of [["re-partage-retirer", "re-partage"], ["m-rdp-partage-retirer", "m-rdp-partage"]]) {
  document.getElementById(bouton)?.addEventListener("click", () => {
    const c = document.getElementById(champ) as HTMLInputElement | null;
    if (c) c.value = "";
  });
}

$("re-cancel").addEventListener("click", closeEditRdp);
$("rdp-edit-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const val = (id: string) => ($(id) as HTMLInputElement).value.trim();
  const err = $("re-error");
  const submit = $("re-submit") as HTMLButtonElement;
  const f = $("rdp-edit-form") as HTMLFormElement;
  const name = val("re-name");
  const host = val("re-addr");
  const user = val("re-user");
  const protocole = ($("re-proto") as HTMLSelectElement).value === "vnc" ? "vnc" : "rdp";
  const portRaw = val("re-port");
  const port = portRaw ? Number(portRaw) : (protocole === "vnc" ? 5900 : 3389);
  const pw = ($("re-password") as HTMLInputElement).value;
  // L'authentification VNC classique n'a qu'un mot de passe : l'utilisateur
  // n'y est pas requis.
  if (!name || !host || (!user && protocole !== "vnc")) {
    err.textContent = t(protocole === "vnc" ? "rdp-nom-adresse-requis" : "rdp-nom-adresse-utilisateur-requis");
    err.hidden = false;
    return;
  }
  submit.disabled = true;
  try {
    // Si le compte du trousseau change (hôte, port, utilisateur, protocole),
    // le natif fait suivre le mot de passe mémorisé lui-même, à partir de la
    // fiche qu'il tient ; vers un autre serveur, seulement après l'accord
    // donné dans une boîte native. Un mot de passe saisi ici le remplace.
    const enregistre = await invoke<{ avertissement?: string | null }>("rdp_host_save", {
      id: val("re-id") || null, name, host, port, user, width: 0, height: 0,
      folder: ($("rdp-edit-form") as HTMLFormElement).dataset.folder ?? null, protocole,
      partage: protocole === "vnc" ? null : (val("re-partage") || null),
      reprendreMotDePasse: !pw, anglais: langue() === "en",
    });
    if (enregistre?.avertissement) notifyErreur(messageCoeur(enregistre.avertissement));
    // Accord de sécurité RDP standard décoché : il se retire, après la fiche
    // (qui le garde tant que le serveur et le compte ne changent pas).
    if (!$("re-securite-standard-row").hidden && !($("re-securite-standard") as HTMLInputElement).checked) {
      await invoke("rdp_host_retirer_securite_standard", { id: val("re-id") })
        .catch((ex) => notifyErreur(tTexte("memorisation-impossible", { e: messageCoeur(ex) })));
    }
    // Même retrait pour l'accord au VNC en clair.
    if (!$("re-vnc-clair-row").hidden && !($("re-vnc-clair") as HTMLInputElement).checked) {
      await invoke("rdp_host_retirer_vnc_clair", { id: val("re-id") })
        .catch((ex) => notifyErreur(tTexte("memorisation-impossible", { e: messageCoeur(ex) })));
    }
    const oldHost = f.dataset.oldHost ?? host;
    const oldPort = Number(f.dataset.oldPort ?? String(port));
    const oldUser = f.dataset.oldUser ?? user;
    const oldProtocole = f.dataset.oldProto ?? protocole;
    const accountChanged = oldHost !== host || oldPort !== port || oldUser !== user || oldProtocole !== protocole;
    // Chaque échec du trousseau (Secret Service absent, session verrouillée,
    // écriture refusée) est notifié : sinon la connexion suivante redemanderait
    // le mot de passe sans explication. La fiche peut rester fermée : le
    // bureau, lui, est bien sauvé.
    if (pw) {
      await invoke("rdp_password_save", { host, port, user, password: pw, protocole })
        .catch((ex) => notifyErreur(tTexte("memorisation-impossible", { e: messageCoeur(ex) })));
      // À la création, l'« ancien » compte n'est que la saisie d'avant : il peut
      // être celui d'un autre bureau.
      const partage = state.rdpHosts.some((h) => h.id !== val("re-id")
        && h.host === oldHost && h.port === oldPort && h.user === oldUser && protocoleDe(h) === oldProtocole);
      if (accountChanged && val("re-id") && !partage) {
        await invoke("rdp_password_forget", { host: oldHost, port: oldPort, user: oldUser, protocole: oldProtocole })
          .catch((ex) => notifyErreur(tTexte("hote-mdp-non-oublie", { e: messageCoeur(ex) })));
      }
    }
    closeEditRdp();
    await loadHosts();
  } catch (ex) {
    err.textContent = messageCoeur(ex);
    err.hidden = false;
  } finally {
    submit.disabled = false;
  }
});

/** Plein écran du bureau RDP : fenêtre en plein écran + châssis masqué. */
export async function toggleRdpFullscreen() {
  const full = !document.body.classList.contains("rdp-full");
  // On n'y entre que sur un bureau qu'on regarde ; on en sort de partout.
  if (full && (state.active === null || !rdpSessions.has(state.active) || accueilVisible())) return;
  document.body.classList.toggle("rdp-full", full);
  try { await getCurrentWindow().setFullscreen(full); } catch { /* */ }
  const s = state.active !== null ? rdpSessions.get(state.active) : null;
  s?.canvas.focus();
}
window.addEventListener("keydown", (e) => {
  if (e.key === "F11") { e.preventDefault(); void toggleRdpFullscreen(); }
});

/** Table minimale code clavier → scancode PC (set 1). Suffisant pour saisir. */
