// Bureaux RDP : sessions (canvas), entrées, presse-papiers, bureaux enregistrés.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { readText as clipReadText, writeText as clipWriteText } from "@tauri-apps/plugin-clipboard-manager";
import { ic } from "./icons";
import { partageClipboard, sonBureau } from "./prefs";
import { ATTENTE_APRES_ANNONCE_MS, avecReessais, estCollage, FileCollage, LECTURE_MAX_MS } from "./collage-rdp";
import { LecteurAudio } from "./audio";
import { rdpScancode, le16, rdpMousePos, humanSize, debitLisible, tailleBureau, libelleSur, libelleOnglet, cibleIdentifiants, nettoyerPourTerminal } from "./filters";
import { decoderTrame, type BilanFichiers, type FichiersDistants } from "./trames-bureau";
import { langue, tTexte } from "./i18n";
import { FiltreCtrlAltGrWindows, estWindows, keysymDe, messageKeysym } from "./vnc-clavier";
import { ToucheTenues } from "./touches-tenues";
import { $, type RdpHostT, state } from "./etat";
import { askConfirm, askPassword } from "./dialogues";
import { majMemoireOnglets } from "./onglets-restauration";
import { appliquerVue, estAffiche, surFermeture, surFocus } from "./vue-partagee";
import { closeAllContextMenus, placerMenu } from "./menu-hote";
import { currentLocks } from "./verrous";
import { fermerOnglet, focusTab, orderedTabs } from "./raccourcis";
import { loadHosts, rafraichirLignes } from "./main";
import { setTitlebar } from "./titre";
import { notify, notifyErreur } from "./notifications";
import { openMoveModal } from "./dossiers";
import { sftp, sftpAppliquerVue } from "./sftp";
import { rendreBarreSecurite } from "./securite-session";
import { t } from "./i18n";

// ---------- RDP (bureau distant, via le sidecar avash-rdp) ----------


type RdpTarget = { host: string; port: number | null; user: string; password: string; width?: number; height?: number; hostId?: string; name?: string; sansNla?: boolean; tlsHerite?: boolean; vnc?: boolean; partage?: string };

/** Le protocole d'un bureau enregistré, tel que le cœur le nomme. */
const protocoleDe = (h: RdpHostT): "rdp" | "vnc" => (h.protocole === "vnc" ? "vnc" : "rdp");

/** Serveurs pour lesquels on a accepté de se passer de NLA, le temps de la
 *  session. Un bureau enregistré, lui, retient ce choix dans son fichier. */
const sansNlaAccepte = new Set<string>();
/** Serveurs pour lesquels on a accepté les suites TLS héritées du système,
 *  le temps de la session (un bureau enregistré retient le choix, lui). */
const tlsHeriteAccepte = new Set<string>();

/** Le plus long texte collé dans un bureau VNC : la borne du client porté
 *  (`vnc-rs`, 16 Mio), que le processus applique aussi. */
const COLLAGE_VNC_MAX = 16 * 1024 * 1024;

const RDP_ACK = new Uint8Array([6]); // accusé de rendu (cadencement adaptatif)

// Presse-papiers poste -> bureau distant (CLIPRDR). On lit le presse-papiers
// local et on l'annonce à la session RDP active quand Avash reprend le focus
// (tu copies ailleurs, tu reviens, tu colles dans le distant). Message [8].
let lastClipText = "";

async function pushLocalClipboard(force = false): Promise<void> {
  if (!partageClipboard()) return;
  if (state.active === null || !rdpSessions.has(state.active)) return;
  let text: string;
  try {
    text = (await avecReessais(() => clipReadText())) ?? "";
  } catch {
    return; // pas de texte (image/fichier) ou accès refusé
  }
  if (!text) return;
  if (!force && text === lastClipText) return; // au switch d'onglet, on renvoie quand même
  lastClipText = text;
  const s = rdpSessions.get(state.active);
  if (s?.ws && s.ws.readyState === WebSocket.OPEN) {
    envoyerTextePoste(s.ws, text);
    s.texteDistant = text;
    s.texteAnnonce = text;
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
 *  texte du poste s'il ne l'a pas déjà, puis lui laisse le temps de le prendre.
 *  Voir collage-rdp.ts pour l'histoire du cas. */
async function annoncerAvantCollage(id: number): Promise<void> {
  if (!partageClipboard()) return;
  const s = rdpSessions.get(id);
  if (!s?.ws || s.ws.readyState !== WebSocket.OPEN) return;
  let text: string;
  try {
    const lu = await Promise.race([
      avecReessais(() => clipReadText()),
      new Promise<null>((r) => window.setTimeout(() => r(null), LECTURE_MAX_MS)),
    ]);
    text = lu ?? "";
  } catch {
    return; // pas de texte (image, fichier) ou accès refusé : la touche part telle quelle
  }
  // Déjà sur le bureau (il vient de le copier, ou on le lui a annoncé) : rien à
  // annoncer, la touche part sans attendre.
  if (!text || text === s.texteDistant) return;
  lastClipText = text;
  envoyerTextePoste(s.ws, text);
  s.texteDistant = text;
  s.texteAnnonce = text;
  await new Promise((r) => window.setTimeout(r, ATTENTE_APRES_ANNONCE_MS));
}
// Quand le presse-papiers du poste part vers le bureau distant (message [8]).
// RDP : [8] fait annoncer le format au serveur, qui peut alors réclamer le texte
// tout de suite. On ne l'envoie donc que sur un geste réel dans le bureau — un
// clic dans le canvas (mousedown) —, jamais au simple retour de la fenêtre, à la
// connexion, ni à une bascule d'onglet (Ctrl+Tab, Ctrl+1..9, clic d'onglet) : le
// focus n'est pas un geste (il se déclenche aussi au retour de la fenêtre), et
// sinon un mot de passe fraîchement copié partait vers tout serveur RDP ouvert
// qu'on ne faisait que traverser. Le serveur qui réclame ensuite
// (on_request_format_list) n'a du texte qu'après une telle annonce.
// VNC : [8] ne fait que mémoriser le texte côté sidecar ; rien ne part au serveur
// tant que l'utilisateur ne colle pas explicitement (Ctrl+V/Maj+Inser -> [22]).
// L'annonce peut donc y rester liée au focus, sans fuite.
// Trouvé par l'audit du 7 septembre 2026 : SECURITY.md promet « sur un geste dans
// le bureau distant », le code poussait au focus, à la connexion et à la bascule.
// Le collage au clavier (Ctrl+V, Maj+Inser) tapé dans le bureau est un geste
// aussi explicite que le clic : en RDP il annonce le texte (24 novembre 2026,
// collage-rdp.ts) ; en VNC il passe par son propre message [22].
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
 *  arrière-plan, appliqué au presse-papiers du poste à son prochain focus.
 *  `texteDistant` : le dernier texte que ce bureau a dans son presse-papiers à
 *  notre connaissance (copié par lui, ou annoncé par nous), pour ne pas le
 *  réannoncer à chaque Ctrl+V. */
export const rdpSessions = new Map<number, { canvas: HTMLCanvasElement; tab: HTMLElement; ws: WebSocket | null; etat: "connecting" | "live" | "closed"; affiche?: boolean; presseEnAttente?: string | null; texteDistant?: string; texteAnnonce?: string; ro?: ResizeObserver; detachRect?: () => void; hostId?: string; syncSize?: () => void; target?: RdpTarget; badge?: HTMLElement; fichiers?: FichiersDistants | null; reception?: boolean; audio?: LecteurAudio }>();

/** État d'un bureau enregistré pour sa pastille : `live` si l'une de ses
 *  sessions est connectée, `connecting` si l'une se connecte, rien sinon.
 *
 *  Audit du 12 septembre 2026 (C-SIL-1) : la pastille se calculait sur la seule
 *  présence d'une session ; une coupure du serveur laissait la session dans la
 *  table, et l'hôte « connecté » dans la barre latérale tant que l'onglet
 *  n'était pas fermé à la main. Le même faux connecté qu'on a retiré au SSH. */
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
function appliquerPressePapiers(texte: string): void {
  lastClipText = texte; // ne pas le renvoyer aussitôt au distant
  avecReessais(() => clipWriteText(texte)).catch((e: unknown) => {
    // Plus silencieux : c'était l'un des « parfois ça ne colle pas ».
    notifyErreur(tTexte("clip-ecriture-impossible", { e: String(e) }));
  });
}

/** Montre (ou met à jour) l'incrustation « connexion en cours » d'un bureau,
 *  avec de quoi renoncer. Audit du 12 septembre 2026 (C-front-15) : pendant
 *  TLS, NLA ou un repli, des secondes durant, le bureau n'était qu'un rectangle
 *  noir, et l'on double-cliquait une seconde fois ; pendant une reprise
 *  (message [23], C-SIL-10), le canvas restait noir « connecté ». */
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
  const st = s.tab.querySelector(".state");
  if (st) st.className = `state ${etat}`;
  // La marque de sécurité RDP standard ne vaut que pour une session ouverte :
  // une reprise ou une reconnexion peut aboutir en TLS.
  if (etat !== "live") s.tab.querySelector(".rdp-securite-faible")?.remove();
  if (etat !== "connecting") retirerConnexion(id);
  if (s.hostId) rafraichirLignes([`rdp:${s.hostId}`]);
  setTitlebar();
  // Un bureau direct n'entre dans la mémoire des onglets qu'une fois connecté
  // (#189, relecture adverse).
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

/** Le bureau actif a-t-il des fichiers copiés à recevoir ? */
export function fichiersARecevoir(): boolean {
  const id = bureauActif();
  return id !== null && !!rdpSessions.get(id)?.fichiers;
}

/** Demande à recevoir ce que le bureau distant a copié. La confirmation est
 *  une boîte native (`rdp_recevoir_fichiers`) : c'est elle qui donne l'accord
 *  au processus RDP et choisit le dossier, pas la page (relecture adverse du
 *  2 décembre 2026). Le message [16] n'est plus qu'un signal de départ. */
export async function recevoirFichiers(id: number): Promise<void> {
  const s = rdpSessions.get(id);
  if (!s) return;
  // Le partage a pu être coupé après l'arrivée de la liste (PF-3).
  if (!partageClipboard()) { notify(t("rdp-fichiers-aucun")); return; }
  const f = s.fichiers;
  if (!f) { notify(t("rdp-fichiers-aucun")); return; }
  if (s.reception) return;
  const ok = await invoke<boolean>("rdp_recevoir_fichiers", { id, anglais: langue() === "en" })
    .catch((e: unknown) => { notifyErreur(String(e)); return false; });
  if (!ok) return;
  if (envoyerJson(s.ws, 16, {})) {
    s.reception = true;
    if (s.badge) { s.badge.classList.add("en-cours"); s.badge.textContent = "⬇︎ …"; }
  }
}

/** Propose des fichiers du poste au bureau distant : ils se collent là-bas. */
function offrirFichiers(id: number, chemins: string[]): void {
  const s = rdpSessions.get(id);
  if (!s || chemins.length === 0) return;
  envoyerJson(s.ws, 19, chemins);
}

/** Sélecteur de fichiers, puis offre au bureau actif. */
export async function choisirEtOffrirFichiers(): Promise<void> {
  const id = bureauActif();
  if (id === null) return;
  // Boîte de sélection native : le parent retient les chemins et les annonce
  // au processus de bureau distant, qui n'offre rien d'autre (audit du
  // 9 septembre 2026, voir `commands::choix_locaux`).
  let choisis: string[];
  try {
    choisis = await invoke<string[]>("choisir_fichiers_locaux", { titre: t("rdp-fichiers-a-envoyer"), dossiers: false });
  } catch (e) {
    notifyErreur(tTexte("selecteur-indisponible", { e: String(e) }));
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
    if (b.erreurs.length) notifyErreur(tTexte("rdp-fichiers-offre-impossible", { e: b.erreurs.join(" · ") }));
    else notify(tTexte("rdp-fichiers-offerts", { n: b.fichiers, taille: humanSize(b.octets, langue()) }), "succes");
    return;
  }
  s.reception = false;
  s.fichiers = null;
  if (s.badge) { s.badge.hidden = true; s.badge.classList.remove("en-cours"); }
  if (b.erreurs.length) notifyErreur(tTexte("rdp-fichiers-erreurs", { e: b.erreurs.join(" · ") }));
  const ouvrir = await askConfirm(
    `${tTexte("rdp-fichiers-recus-titre", { n: b.fichiers })}\n\n${tTexte("rdp-fichiers-recus-detail", { taille: humanSize(b.octets, langue()), dossier: b.dossier ?? "" })}`,
    { ok: t("rdp-ouvrir-dossier"), danger: false },
  );
  if (ouvrir && b.dossier) await invoke("rdp_ouvrir_dossier", { chemin: b.dossier }).catch((e) => notifyErreur(String(e)));
}

/** Retire de la page ce qu'un onglet SSH pose autour de la zone des sessions
 *  et qu'un bureau n'a pas : la barre de sécurité (28 px sous le terminal) et
 *  le panneau SFTP (320 px à droite). À appeler avant de mesurer la zone d'un
 *  bureau qu'on ouvre.
 *
 *  Ticket #213, suite du 3 décembre 2026, relevé dans l'application réelle
 *  contre xrdp 0.9.21.1 : un bureau ouvert pendant qu'un onglet SSH était actif
 *  mesurait la zone rognée (911x658 au lieu de 911x686), négociait cette
 *  taille, puis voyait son conteneur grandir quand `focusRdp` retirait la
 *  barre. 130 ms après la connexion partait donc une demande de nouvelle
 *  taille ([5]) que personne n'avait faite. Sur un xrdp, elle tombait sur la
 *  mire de connexion : écran figé en 0.18.2, session fermée en 0.18.3.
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
 *  Trouvé par l'audit du 7 septembre 2026 :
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
  // le seuil « négligeable » ci-dessous comparait des pixels CSS à des pixels
  // physiques et, à DPR=2, l'écart valait la moitié de la définition — sendResize
  // repartait à chaque ResizeObserver et le serveur renégociait en boucle.
  // Trouvé par l'audit du 7 septembre 2026 (HiDPI).
  const [w, h] = tailleBureau({ width: largeurConteneur, height: hauteurConteneur }, dpr);
  if (Math.abs(w - largeurActuelle) < 8 && Math.abs(h - hauteurActuelle) < 8) return null;
  return [w, h];
}

/** Faut-il redemander au sidecar l'image entière du bureau ([9]) quand un onglet
 *  RDP prend le focus ?
 *
 *  Trouvé par l'audit du 7 septembre 2026 : `focusRdp` envoyait [9] à CHAQUE
 *  activation d'onglet, sans regarder si le canvas était déjà affiché. Le
 *  sidecar répond par une trame de l'image entière hors cadencement (8,3 Mo en
 *  1080p, 33 Mo en 4K), poussée sur la boucle locale puis peinte d'un
 *  `putImageData` plein écran — payé pour rien, y compris quand l'utilisateur
 *  clique l'onglet DÉJÀ actif, qui n'a rien perdu.
 *
 *  On ne rafraîchit donc que si le canvas a pu perdre son contenu :
 *  - il passait de caché à visible (`!etaitAffiche`) : le backing-store d'un
 *    canvas resté en `display:none` peut avoir été vidé par WebKitGTK ;
 *  - son conteneur a été reparenté (`aEteReparente`) : `appliquerVue` détruit et
 *    recrée les `.volet` à chaque appel, donc en vue partagée le canvas est
 *    brièvement hors document alors que son `display` n'a jamais valu « none » —
 *    c'est justement là que le backing-store est le plus susceptible d'être
 *    perdu. Se fier au seul `display` supprimerait le rafraîchissement dans ce
 *    cas et rejouerait le flash noir consigné plus haut.
 *
 *  Un canvas déjà affiché et non reparenté n'a rien perdu : pas de [9].
 *
 *  Audit du 27 novembre 2026 (PF-5) : un canvas qui revient de `display:none`
 *  n'a pas forcément perdu son image (l'écran noir du 30 août venait d'avant le
 *  canevas logiciel), et chaque retour sur un bureau coûtait un écran entier,
 *  même immobile. On regarde donc (`canvasVide`) au lieu de supposer : les
 *  trames sont opaques, un pixel transparent dit que le bitmap a été vidé. Le
 *  reparentage garde le [9] d'office, c'est là que la perte a été vue. */
export function doitRafraichir(etaitAffiche: boolean, aEteReparente: boolean, wsOuverte: boolean, canvasVide = true): boolean {
  return wsOuverte && (aEteReparente || (!etaitAffiche && canvasVide));
}

/** Le canvas a-t-il perdu son image ? Les trames du processus RDP sont opaques
 *  (alpha 255, `trames.rs`) : un premier pixel transparent veut dire un bitmap
 *  vidé, ou jamais peint. Lecture d'un seul pixel, bon marché sur un canevas
 *  logiciel (`willReadFrequently`). Illisible : on suppose le pire, l'ancien
 *  comportement. */
export function canvasVide(canvas: HTMLCanvasElement): boolean {
  try {
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    return !ctx || ctx.getImageData(0, 0, 1, 1).data[3] === 0;
  } catch {
    return true;
  }
}

export async function openRdp(cible: RdpTarget) {
  suivreFenetre();
  const id = state.nextId++;
  // Onglet
  const tabs = $("tabs");
  tabs.querySelector(".no-session")?.remove();
  const tab = document.createElement("div");
  tab.className = "tab active";
  tab.innerHTML = `<span class="state connecting"></span><span class="label"></span><span class="close"></span>`;
  // Même règle que les onglets SSH : le nom de l'hôte enregistré, et à défaut
  // « utilisateur@adresse » pour une connexion directe. Les deux protocoles se
  // lisent ainsi de la même façon dans la barre d'onglets.
  // Sans contrôle de direction (audit du 12 septembre 2026, FS-10).
  // Le port s'y lit quand ce n'est pas celui du protocole (#185).
  const libelle = cible.name !== undefined ? libelleSur(cible.name) : libelleOnglet(cible, cible.vnc ? "vnc" : "rdp");
  tab.querySelector(".label")!.textContent = libelle;
  tab.querySelector(".close")!.innerHTML = ic("x");
  tabs.querySelectorAll(".tab").forEach((x) => x.classList.remove("active"));
  tabs.appendChild(tab);

  // Résolution = taille de la zone disponible d'Avash (adaptatif), sauf si
  // une taille précise est imposée. RDP : largeur paire, bornes 200..8192.
  // La zone se mesure telle que ce bureau l'occupera : voir `degagerZone`.
  degagerZone();
  const area = $("terminal").getBoundingClientRect();
  const even = (n: number) => n - (n % 2);
  // Mutables : au redimensionnement natif, le serveur renvoie la vraie taille
  // (message CONNECTED) et on les remet à jour — le mappage souris suit.
  //
  // HiDPI (audit du 7 septembre 2026) : la zone adaptative est mesurée en pixels
  // CSS ; on la convertit en pixels PHYSIQUES (`tailleBureau`, ×DPR) pour ne pas
  // négocier un bureau flou à 200 %. Une taille IMPOSÉE par un bureau enregistré
  // est déjà en pixels du bureau : on la borne telle quelle, sans DPR. VNC : on
  // ne double PAS (dpr=1) — le protocole RFB n'a pas d'équivalent du
  // `desktop_scale_factor` de RDP, donc doubler la définition rétrécirait le
  // texte distant sans compensation possible ; on préfère l'état actuel (grand,
  // quitte à être un peu flou) à un texte net mais deux fois plus petit.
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
  $("terminal-empty").style.display = "none";
  const wrap = document.createElement("div");
  wrap.className = "rdp-container";
  const canvas = document.createElement("canvas");
  canvas.width = rdpW;
  canvas.height = rdpH;
  canvas.tabIndex = 0;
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
  // les rectangles que le serveur renvoie — le reste restait NOIR, jusqu'à ce
  // qu'un survol ou une frappe fasse renvoyer la zone. Reproduit le
  // 2026-09-03 sur un avash Windows 0.6.2 ouvert dans une session RDP, où le
  // bouton OK d'un avertissement de connexion manquait jusqu'au passage de la
  // souris, dans notre client comme dans FreeRDP : la tuile était perdue côté
  // WebView2, pas au décodage. On ne fait que des putImageData : le chemin
  // logiciel est le bon de toute façon.
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  rdpSessions.set(id, { canvas, tab, ws: null, etat: "connecting", hostId: cible.hostId, target: cible, badge, fichiers: null });
  majMemoireOnglets();
  state.active = id;
  montrerConnexion(id, tTexte("connexion-a", { cible: libelle }));
  if (cible.hostId) rafraichirLignes([`rdp:${cible.hostId}`]);

  tab.addEventListener("click", () => focusRdp(id));
  // Confirmée si le bureau est connecté (audit du 12 septembre 2026, C-front-6).
  tab.querySelector(".close")!.addEventListener("click", (e) => { e.stopPropagation(); void fermerOnglet({ kind: "rdp", id }); });

  // Souris/clavier → sidecar via le WebSocket (binaire). Ignore si non prêt.
  const send = (bytes: number[]) => {
    const s = rdpSessions.get(id);
    if (s?.ws && s.ws.readyState === WebSocket.OPEN) s.ws.send(new Uint8Array(bytes));
  };
  // Les frappes passent par cette file : un Ctrl+V y fait attendre la touche,
  // et tout ce qui suit, le temps d'annoncer le texte du poste (collage-rdp.ts).
  const file = new FileCollage(() => annoncerAvantCollage(id));
  // Touches et boutons tenus enfoncés dans CETTE session, pour tout relâcher si
  // le canvas perd le focus alors qu'une touche l'est encore (Alt+Tab, Super,
  // ou Ctrl+Tab — le raccourci d'onglet d'Avash) : sinon le keyup part à l'autre
  // fenêtre et la touche reste tenue sur le bureau distant. Audit du 7 sept 2026.
  const tenues = new ToucheTenues(
    cible.vnc
      ? (jeton) => messageKeysym(Number(jeton), false)
      : (jeton) => { const sc = rdpScancode(jeton); return sc ? [4, ...le16(sc), 0] : null; },
  );
  const boutonsTenus = new Set<number>();
  let moveX = 0, moveY = 0; // dernière position souris connue (relâchement d'un bouton au blur)
  // Relâche tout ce qui est tenu (touches puis boutons souris) et vide le suivi.
  const relacherTenues = () => {
    for (const m of tenues.relacherTout()) send(m);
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
  // à CHAQUE mousemove (jusqu'à 1000/s sur une souris rapide) rivalisait avec les
  // putImageData de la même trame. On mémorise le rect et on ne l'invalide que
  // lorsque la géométrie change réellement (redimensionnement, défilement, focus).
  let rectCache: DOMRect | null = null;
  const rectCanvas = (): DOMRect => (rectCache ??= canvas.getBoundingClientRect());
  const invaliderRect = () => { rectCache = null; };
  const pos = (e: MouseEvent): [number, number] =>
    rdpMousePos(e.clientX, e.clientY, rectCanvas(), rdpW, rdpH);
  // Le rect bouge avec la fenêtre et le défilement de la page ; on l'oublie alors.
  window.addEventListener("resize", invaliderRect);
  window.addEventListener("scroll", invaliderRect, true);
  // Retirés à la fermeture de l'onglet : sans quoi ils s'accumuleraient à chaque
  // bureau ouvert puis fermé.
  let detacherDpr: (() => void) | null = null; // watcher HiDPI, armé plus bas
  const detachRect = () => {
    window.removeEventListener("resize", invaliderRect);
    window.removeEventListener("scroll", invaliderRect, true);
    document.removeEventListener("visibilitychange", surVisibiliteCachee);
    detacherDpr?.();
    // Les minuteurs de redimensionnement (débounce, rejeu après [1], filet de
    // 3 s) survivaient à la session : `sendResize` tournait encore sur un
    // onglet fermé. Vu le 12 octobre 2026 en CI : le rejeu de 120 ms posé par
    // [1] partait après la fin d'un fichier de test, `window` déjà détruit.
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
  canvas.addEventListener("mousedown", (e) => { e.preventDefault(); canvas.focus(); const [x, y] = pos(e); boutonsTenus.add(e.button); send([2, e.button, 1, ...le16(x), ...le16(y)]);
    // Un clic dans le bureau = geste réel : on annonce le presse-papiers du poste
    // (le seul chemin qui le fait en RDP). Forcé pour couvrir un second bureau
    // dont le sidecar n'a pas encore reçu ce texte. Cf. `pousseAuGeste`.
    if (pousseAuGeste(cible.vnc === true, "mousedown")) void pushLocalClipboard(true);
  });
  canvas.addEventListener("mouseup", (e) => { const [x, y] = pos(e); boutonsTenus.delete(e.button); send([2, e.button, 0, ...le16(x), ...le16(y)]); });
  // Clic droit : uniquement pour le bureau distant. On empêche le menu du
  // navigateur ET la remontée vers #terminal (qui ouvrirait le menu d'Avash).
  canvas.addEventListener("contextmenu", (e) => { e.preventDefault(); e.stopPropagation(); });
  canvas.addEventListener("wheel", (e) => { e.preventDefault(); const d = e.deltaY > 0 ? -120 : 120; send([3, ...le16(d & 0xffff), 0, 0, 0, 0]); });
  // Traitement VNC réel d'une touche (keysym, suivi des tenues, envoi). Passé au
  // filtre Ctrl/AltGr pour qu'il puisse différer ou abandonner un keydown.
  const emettreVnc = (e: { key: string; code: string }, enfonce: boolean) => {
    const ks = keysymDe(e);
    if (ks === null) return;
    const jeton = String(ks);
    if (enfonce) tenues.enfoncer(jeton);
    // Un keyup sans keydown dans cette session (le relâchement de Ctrl après
    // un Ctrl+Tab atterrit sur le nouveau canvas) ne doit rien envoyer : le
    // serveur VNC recevrait un release fantôme d'une touche jamais pressée.
    else if (!tenues.relacher(jeton)) return;
    send(messageKeysym(ks, enfonce));
  };
  // Sous Windows, AltGr est émulé par un Ctrl gauche synthétique suivi d'Alt
  // droite : sans ce filtre, « @ # { } | \ ~ € » arrivaient comme Ctrl+caractère
  // sur un serveur VNC X11. Trouvé par l'audit du 7 septembre 2026. RDP (scancodes)
  // et Linux (vraie ISO_Level3_Shift) ne sont pas concernés.
  const filtreClavier = new FiltreCtrlAltGrWindows(cible.vnc === true && estWindows(), emettreVnc);
  // RDP transporte la touche physique (scancode), VNC le caractère obtenu
  // (keysym) : même écouteur, deux messages.
  const touche = (e: KeyboardEvent, enfonce: boolean) => {
    if (cible.vnc) {
      filtreClavier.traiter(e, enfonce);
    } else {
      const sc = rdpScancode(e.code);
      if (!sc) return;
      // RDP : ironrdp filtre déjà un release non pressé (was_pressed=false), on
      // envoie donc comme avant ; on tient juste le suivi à jour pour le blur.
      if (enfonce) tenues.enfoncer(e.code);
      else tenues.relacher(e.code);
      send([4, ...le16(sc), enfonce ? 1 : 0]);
    }
  };
  // Un collage local -> distant en VNC (Ctrl+V ou Maj+Inser). En RFB il n'y a
  // pas de phase de demande comme en RDP : le presse-papiers du poste ne part au
  // serveur que sur ce geste explicite. Le sidecar mémorise l'annonce [8] (le
  // focus la pousse) et n'émet le ClientCutText que sur ce message [22].
  const estCollageVnc = (e: KeyboardEvent): boolean =>
    cible.vnc === true && ((e.ctrlKey && e.code === "KeyV") || (e.shiftKey && e.code === "Insert"));
  canvas.addEventListener("keydown", (e) => {
    if (e.code === "F11") { e.preventDefault(); return; } // géré globalement (plein écran)
    e.preventDefault();
    // Émis AVANT la frappe : l'ordre FIFO du WebSocket garantit que le texte est
    // posé côté serveur avant la touche qui le colle. Trouvé par l'audit du
    // 7 septembre 2026 : sans geste explicite, le VNC envoyait le presse-papiers
    // du poste au serveur dès la connexion et à chaque focus (fuite).
    if (estCollageVnc(e)) {
      // Au-delà de la borne du client VNC porté (16 Mio), le collage faisait
      // tomber la session sans un mot (relecture adverse de #191) : on ne le
      // demande pas, et on dit pourquoi.
      const annonce = rdpSessions.get(id)?.texteAnnonce ?? "";
      const taille = annonce.length * 3 <= COLLAGE_VNC_MAX ? 0 : new TextEncoder().encode(annonce).length;
      if (taille > COLLAGE_VNC_MAX) {
        notifyErreur(tTexte("vnc-collage-trop-long", { taille: humanSize(taille, langue()), max: humanSize(COLLAGE_VNC_MAX, langue()) }));
      } else {
        send([22]);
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
  // n'est PAS un geste — il survient aussi au retour de la fenêtre — et [8] y
  // ferait fuir un mot de passe fraîchement copié. Cf. `pousseAuGeste`.
  canvas.addEventListener("focus", () => {
    invaliderRect(); // l'onglet vient (peut-être) de devenir visible : rect à relire
    void currentLocks().then((l) => { if (l !== null) send([10, l]); });
    if (pousseAuGeste(cible.vnc === true, "focus")) void pushLocalClipboard(true);
  });

  // Redimensionnement NATIF du bureau distant : quand la zone Avash change, on
  // demande au serveur de re-rendre à la nouvelle taille (Display Control DVC).
  // Débounce pour ne pas spammer pendant le glissé de la fenêtre. Message [5].
  let resizeTimer: number | undefined;
  let resizeInFlight = false; // une seule renégociation RDP à la fois
  let resizeGuard: number | undefined;
  const sendResize = () => {
    // Seul un bureau affiché se redimensionne : l'actif, ou l'autre volet de la
    // vue partagée. La taille est celle de son conteneur, pas de toute la zone.
    const a = wrap.getBoundingClientRect();
    const taille = prochainRedimensionnement(cible.vnc === true, estAffiche({ kind: "rdp", id }), a.width, a.height, rdpW, rdpH);
    if (!taille) return;
    if (resizeInFlight) return; // une renégociation en cours ; le filet rejouera la taille courante
    resizeInFlight = true;
    window.clearTimeout(resizeGuard);
    // Filet : si le serveur ne confirme pas par [1] (son canal Display Control
    // n'avait pas encore reçu ses capacités quand le [5] est parti — le sidecar
    // l'ignore alors en silence), on relâche le drapeau ET on rejoue la taille
    // courante. Sans ce rejeu, un redimensionnement demandé avant l'ouverture du
    // canal restait perdu jusqu'à ce que l'utilisateur bouge lui-même la fenêtre
    // (bureau letterboxé). Trouvé par l'audit du 7 septembre 2026.
    resizeGuard = window.setTimeout(() => { resizeInFlight = false; sendResize(); }, 3000);
    send([5, ...le16(taille[0]), ...le16(taille[1])]);
  };
  const ro = new ResizeObserver(() => {
    invaliderRect(); // la zone a changé de taille : le rect mémorisé est périmé
    window.clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(sendResize, 400);
  });
  // Le conteneur, pas la zone : dans un volet, c'est lui qui a la bonne taille.
  ro.observe(wrap);
  // Un changement de ratio de pixels — fenêtre déplacée d'un écran 100 % vers un
  // écran 200 %, ou échelle du bureau modifiée — laisse la taille CSS identique :
  // le ResizeObserver ne se déclenche pas et la session resterait à l'ancienne
  // définition (floue ou trop grande). On écoute donc la résolution elle-même et
  // on rejoue le calcul. `matchMedia` est figé sur le dppx courant, donc on le
  // réarme sur le nouveau à chaque changement. Trouvé par l'audit du 7 septembre
  // 2026 (HiDPI).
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
  // faisait 28 px de moins : le bureau demandait 910x658, puis 910x686 une
  // seconde plus tard, deux renégociations à chaque retour d'un onglet SSH
  // (ticket #213, suite du 3 décembre 2026 ; contre un xrdp, la 0.18.2 y
  // restait figée). Après le délai, la page est posée et la mesure est juste.
  rdpSessions.get(id)!.syncSize = () => {
    window.clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(sendResize, 400);
  };

  // Bureau reçu via WebSocket local BINAIRE (ArrayBuffer natif : ni base64 ni
  // JSON — débit maximal, même en 3440×1440).
  //   [1] CONNECTED w,h · [2] FRAME x,y,w,h + RGBA · [3] ERROR utf8
  try {
    const conn = await invoke<{ port: number; token: string }>("rdp_open", {
      id, host: cible.host, port: cible.port, user: cible.user, password: cible.password,
      width: rdpW, height: rdpH,
      // HiDPI (audit du 7 septembre 2026) : on négocie la taille en pixels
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
        // pour toute reprise (audit du 27 novembre 2026, SE-6).
        sansPressePapiers: !partageClipboard(),
      },
      partage: cible.partage ?? null,
    });
    // L'onglet a pu être fermé pendant la connexion (TLS + NLA prennent du
    // temps) : sans cette garde, l'affectation levait une exception, attrapée
    // plus bas et présentée comme un échec de connexion alors que l'utilisateur
    // venait simplement de fermer.
    const session = rdpSessions.get(id);
    if (!session) { void invoke("rdp_close", { id }).catch(() => {}); return; }
    const ws = new WebSocket(`ws://127.0.0.1:${conn.port}`);
    ws.binaryType = "arraybuffer";
    session.ws = ws;
    ws.onopen = () => {
      ws.send(new TextEncoder().encode(conn.token));
      // Partage du presse-papiers ET visibilité : un bureau masqué entre
      // `new WebSocket` et ici (restauration des onglets, qui enchaîne les
      // ouvertures) restait en flux plein jusqu'au prochain changement
      // d'onglet, `marquerVisibilite` ne pouvant rien envoyer avant
      // l'ouverture (audit du 27 novembre 2026, PF-3).
      annoncerEtat(session);
      // Annonce initiale du presse-papiers seulement en VNC (le sidecar le retient
      // jusqu'au collage explicite). En RDP, rien à la connexion : l'annoncer sans
      // geste ferait fuir le presse-papiers vers un serveur qu'on vient d'ouvrir.
      if (pousseAuGeste(cible.vnc === true, "connexion")) window.setTimeout(() => void pushLocalClipboard(), 600);
    };
    ws.onmessage = (ev) => {
      if (!rdpSessions.has(id)) return;
      const buf = ev.data as ArrayBuffer;
      // Le décodage est pur et testé (trames-bureau.ts) ; ici on n'applique
      // que le résultat. Un message de forme inattendue ne lève plus : il est
      // ignoré, et la trame suivante passe (audit du 12 septembre 2026, FS-8).
      const tr = decoderTrame(buf);
      switch (tr.type) {
        case "image": {
          // Une trame [13] porte plusieurs rectangles. Le sidecar n'accumulait
          // qu'une union englobante : deux petites zones aux coins opposés
          // donnaient un rectangle plein écran. Mesuré contre un vrai xrdp, 1,8
          // fois trop d'octets. Une seule trame, donc un seul accusé : le
          // cadencement reste exact. Vues sans copie sur le tampon reçu.
          try {
            for (const r of tr.rects) {
              ctx.putImageData(new ImageData(new Uint8ClampedArray(buf, r.decalage, r.largeur * r.hauteur * 4), r.largeur, r.hauteur), r.x, r.y);
            }
          } catch (err) {
            console.warn("trame RDP invalide", err);
          }
          if (!tr.complete) console.warn("trame RDP incomplète : une partie annoncée manquait");
          // ACK de rendu (même si la trame était invalide, pour ne pas figer le flux).
          if (ws.readyState === WebSocket.OPEN) ws.send(RDP_ACK);
          break;
        }
        case "qualite": {
          const q = tr.latence < 40 ? "q-ok" : tr.latence < 100 ? "q-mid" : "q-bad";
          const rate = debitLisible(tr.kbps, langue());
          hud.innerHTML = `<b>${tr.fps}</b> fps · ${rate} · <span class="${q}">${tr.latence} ms</span>`;
          break;
        }
        case "connecte": {
          // Changer la taille du canvas l'efface : on capture l'image courante et
          // on la réétire dans la nouvelle taille, le temps que le serveur renvoie
          // une image complète. Plus de flash noir pendant la renégociation.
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
          // en place (elle restait éteinte jusqu'au rendu suivant, signalé par
          // Adrien le 11 septembre 2026), titre : `poserEtat`.
          poserEtat(id, "live");
          // Un [1] suit aussi toute reprise (redirection d'un courtier RDS,
          // GNOME Remote Desktop, reprise avec le canal graphique), qui refait
          // la session distante par en dessous : partage du presse-papiers et
          // pause y repartaient à leur valeur par défaut, le partage actif
          // même coupé par l'utilisateur. On les redit à chaque fois (audit du
          // 27 novembre 2026, PF-3 et SE-6) ; le processus les garde aussi de
          // son côté, d'un tour à l'autre.
          { const s = rdpSessions.get(id); if (s) annoncerEtat(s); }
          // Aligner les verrous du bureau distant sur ceux du poste.
          void currentLocks().then((l) => { if (l !== null) send([10, l]); });
          // Renégociation terminée : si la fenêtre a encore bougé entre-temps, on
          // applique la taille finale (une seule fois, évite les cascades).
          resizeInFlight = false;
          window.clearTimeout(resizeGuard);
          window.clearTimeout(resizeTimer);
          resizeTimer = window.setTimeout(sendResize, 120);
          break;
        }
        case "securite-standard":
          marquerSecuriteStandard(tab);
          break;
        case "reprise":
          // Le processus refait toute la connexion (redirection d'un broker RDS
          // ou de GNOME Remote Desktop, reprise du canal graphique), jusqu'à
          // 35 s : l'onglet repasse « connexion » et le dit ; le [1] suivant le
          // remet « live » (audit du 12 septembre 2026, C-SIL-10, contrat K7).
          poserEtat(id, "connecting");
          montrerConnexion(id, t("rdp-reprise"));
          break;
        case "presse-papiers": {
          // Le bureau distant a copié du texte -> presse-papiers du poste. Le
          // réglage vaut dans les deux sens : sans cela, un bureau hostile
          // remplaçait en boucle le presse-papiers local — on copie une commande
          // depuis sa documentation, on colle dans son terminal, on exécute la
          // sienne — et ce, même après avoir explicitement coupé le partage.
          if (!partageClipboard()) return;
          // Et seulement pour le bureau qu'on regarde : en arrière-plan, il
          // écrasait ce qu'on venait de copier dans un onglet SSH, juste avant
          // qu'on le colle. Le texte attend son prochain focus (audit du
          // 12 septembre 2026, FS-4).
          const s = rdpSessions.get(id);
          if (s) s.texteDistant = tr.texte;
          if (state.active === id) appliquerPressePapiers(tr.texte);
          else if (s) s.presseEnAttente = tr.texte;
          break;
        }
        case "erreur":
          poserEtat(id, "closed");
          notifyErreur(`RDP : ${tr.texte}`);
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
          // Partage coupé, elle ne s'affiche pas plus que le texte : la pastille
          // « N fichiers copiés » apparaissait quand même, et la réception
          // restait possible (audit du 27 novembre 2026, PF-3).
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
          // effacer la pastille « ⬇︎ … » d'un transfert légitime. Trouvé par
          // l'audit du 7 septembre 2026.
          const s = rdpSessions.get(id);
          if (s && !s.reception) {
            s.fichiers = null;
            badge.hidden = true;
            badge.classList.remove("en-cours");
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
      // Onglet, pastille de l'hôte et titre passent « fermé » : la pastille
      // restait verte après une coupure du serveur (audit du 12 septembre 2026,
      // C-SIL-1).
      poserEtat(id, "closed");
      tab.classList.add("dead");
      // Le processus RDP, l'observateur de taille, les écouteurs d'invalidation
      // de rect (resize/scroll/visibilitychange) et le contexte audio (créé au
      // premier bloc de son, message [20]) survivaient à la coupure : le
      // premier restait dans la table côté Rust jusqu'à l'arrêt de
      // l'application, le deuxième continuait d'observer #terminal pour un
      // canvas mort, les troisièmes s'accumulaient, et le dernier gardait un
      // flux de sortie ouvert sur le périphérique — l'application restait
      // listée comme lisant du son — pour un onglet mort tant qu'il n'était pas
      // fermé ou reconnecté. On relâche donc les mêmes ressources locales qu'à
      // la fermeture explicite (`terminerSession`). L'onglet et le canvas
      // restent, eux — « Reconnecter » doit rester possible. Contexte audio et
      // écouteurs de rect ajoutés par l'audit du 7 septembre 2026.
      const s = rdpSessions.get(id);
      if (s) terminerSession(s);
      // Trouvé par l'audit du 7 septembre 2026 : `rdp_close` et `rdp_diagnostic`
      // sont des commandes synchrones, exécutées en ligne côté Rust dans l'ordre
      // d'émission. Appeler `rdp_close` (qui retire le journal) avant
      // `showRdpClosed` (qui lit `rdp_diagnostic`) faisait lire un journal déjà
      // effacé : l'incrustation « Connexion RDP fermée » restait muette. On
      // montre l'incrustation d'abord, sa lecture du diagnostic part donc avant
      // la fermeture et retrouve la raison de la coupure.
      // Et `rdp_close` n'attend plus que la lecture : il tuait le processus
      // avant qu'il n'écrive la raison d'une fin en erreur, qu'il écrit APRÈS
      // la fermeture de cette WebSocket (audit du 27 novembre 2026, FI-10).
      void showRdpClosed(id).finally(() => { void invoke("rdp_close", { id }).catch(() => {}); });
    };
    ws.onerror = () => { /* onclose suivra */ };
  } catch (e) {
    // Fermeture volontaire pendant la connexion : le back le signale par un
    // marqueur. Rien à afficher, l'onglet n'existe déjà plus.
    if (String(e).includes("[AVASH_RDP_ANNULE]")) return;
    if (!rdpSessions.has(id)) return;
    // Le serveur a coupé pendant la poignée TLS : il n'a aucune suite moderne
    // en commun avec rustls (Windows Server 2012 R2 et antérieurs). La pile du
    // système sait lui parler, mais c'est à l'utilisateur d'en décider.
    if (String(e).includes("[AVASH_RDP_TLS_HERITE]") && (await proposerTlsHerite(cible, String(e)))) {
      closeRdp(id);
      await openRdp({ ...cible, tlsHerite: true });
      return;
    }
    // Un serveur épinglé en sécurité RDP standard propose maintenant TLS : il
    // a probablement été réparé. Le processus RDP refuse (l'épingle ne se
    // remplace pas seule) ; on le dit dans la langue de l'interface, avec la
    // marche à suivre, plutôt que par sa phrase française (relecture du
    // 3 décembre 2026, N6).
    if (String(e).includes("[AVASH_RDP_TLS_APRES_STANDARD]")) {
      poserEtat(id, "closed");
      notify(tTexte("rdp-tls-apres-standard", { cle: `${cible.host}:${cible.port ?? 3389}` }), "erreur");
      void showRdpClosed(id);
      focusRdp(id);
      return;
    }
    // Le serveur ne propose que l'ancienne sécurité RDP : RC4, serveur non
    // authentifié. Jamais en silence, et jamais de ce côté-ci : la question
    // se pose dans une boîte NATIVE, que la page peut demander mais à laquelle
    // elle ne peut pas répondre, et l'accord reste côté natif (relecture
    // adverse du 3 décembre 2026, M1). On rouvre simplement : `rdp_open`
    // trouvera l'accord, ou refusera de nouveau.
    if (String(e).includes("[AVASH_RDP_SECURITE_STANDARD]")
      && (await invoke<boolean>("rdp_accord_securite_standard", { id, anglais: langue() === "en" }).catch(() => false))) {
      closeRdp(id);
      await openRdp(cible);
      return;
    }
    // Le serveur ne sait pas faire d'authentification réseau. Ce n'est pas
    // forcément une attaque — un xrdp dont le module PAM n'est pas configuré
    // est dans ce cas —, mais ce n'est pas à nous d'en décider en silence.
    if (String(e).includes("[AVASH_RDP_SANS_NLA]") && (await proposerSansNla(cible, String(e)))) {
      closeRdp(id);
      await openRdp({ ...cible, sansNla: true });
      return;
    }
    poserEtat(id, "closed");
    notify(tTexte("rdp-connexion-impossible", { e: String(e) }), "erreur");
    void showRdpClosed(id); // proposer de réessayer
  }
  focusRdp(id);
}

/** Demande s'il faut se connecter à un serveur qui ne propose pas NLA.
 *
 *  Le message doit dire ce qu'on perd, et ce qu'on garde. Sans NLA, le mot de
 *  passe part dans le canal TLS sans que le serveur se soit authentifié auprès
 *  de nous par CredSSP. Mais Avash épingle malgré tout l'empreinte du serveur,
 *  comme il le fait pour une clé d'hôte SSH : dès la deuxième connexion, un
 *  imposteur est refusé. Le risque se limite donc au premier contact — c'est
 *  exactement le compromis du TOFU, et il faut le dire tel quel plutôt que
 *  d'agiter un avertissement vague.
 */
async function proposerSansNla(cible: RdpTarget, erreur: string): Promise<boolean> {
  // Le processus RDP distingue deux cas — le serveur refuse NLA d'emblée, ou il
  // l'annonce sans mener l'échange à terme. On reprend SA phrase plutôt que
  // d'en inventer une générique qui serait fausse dans l'un des deux cas.
  // Nettoyée : reprise du serveur, elle portait des retours à la ligne qui
  // repoussaient les boutons hors de l'écran (audit du 12 septembre 2026,
  // C-front-13), comme la connexion directe le fait déjà.
  const raison = nettoyerPourTerminal(erreur.replace(/^.*\[AVASH_RDP_SANS_NLA\]\s*/s, ""));
  const ok = await askConfirm(
    `${cible.name ?? cible.host} — ${raison}\n\n` + t("rdp-sans-nla-explication"),
    { ok: t("rdp-se-connecter-sans-nla") },
  );
  if (!ok) return false;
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
  notify(tTexte("rdp-securite-standard-marque"), "erreur");
  // Un accord « toujours pour cet hôte » vient d'être inscrit dans la fiche,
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
 *  forcer une suite plus faible que celles du serveur — la négociation est
 *  authentifiée —, le risque est donc celui du serveur lui-même, et il faut le
 *  nommer plutôt que d'agiter un avertissement vague.
 */
async function proposerTlsHerite(cible: RdpTarget, erreur: string): Promise<boolean> {
  const raison = nettoyerPourTerminal(erreur.replace(/^.*\[AVASH_RDP_TLS_HERITE\]\s*/s, "")); // cf. proposerSansNla
  const ok = await askConfirm(
    `${cible.name ?? cible.host} — ${raison}\n\n` + t("rdp-tls-herite-explication"),
    { ok: t("rdp-se-connecter-tls-herite") },
  );
  if (!ok) return false;
  tlsHeriteAccepte.add(`${cible.host}:${cible.port ?? 3389}`);
  if (cible.hostId) {
    await invoke("rdp_host_set_tls_herite", { id: cible.hostId, valeur: true }).catch(() => {});
  }
  return true;
}

/** Dit au sidecar si son bureau est visible. Message [11], 1 = en pause.
 *
 *  Un onglet masqué continuait d'accuser réception de chaque trame : le sidecar
 *  y voyait la voie libre et poussait sans relâche des images entières — 8 Mo
 *  par trame en 1080p — vers un canvas invisible. Deux bureaux ouverts
 *  doublaient donc le travail utile sans rien afficher de plus. */
/** Annonce au sidecar si le partage de presse-papiers est autorisé. Message [12].
 *
 *  Sans cela le sidecar réclamait au serveur le contenu de son presse-papiers à
 *  chaque annonce de copie, même quand l'interface n'avait plus le droit de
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
 *  Trouvé par l'audit du 27 novembre 2026 (PR-5, PF-2) : la pause ne suivait
 *  que l'onglet affiché dans la fenêtre. Avash réduit avec un bureau au premier
 *  plan (« je réduis pour lire mes courriels ») continuait de recevoir, de
 *  peindre et d'accuser chaque image, et le processus RDP de les décoder ; sous
 *  Windows, WebView2 ne passe même pas `document.hidden` à vrai à la réduction
 *  (wry n'appelle pas `SetIsVisible(false)`), d'où l'événement de la fenêtre. */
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
 *  WebSocket et après toute reprise (PF-3). */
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

/** Donne le focus clavier au bureau, et s'assure qu'il l'a bien pris.
 *
 *  Le canvas vient de passer de `display: none` à visible. Un `focus()` posé
 *  dans la même tâche que ce changement n'aboutit pas toujours — le moteur n'a
 *  pas encore calculé la disposition, et un élément sans boîte n'est pas
 *  focalisable. Le symptôme : le bureau réapparaît après la fermeture d'un
 *  autre onglet, mais les frappes ne partent nulle part.
 *
 *  On réessaie donc à l'image suivante si le focus n'a pas pris. Deux
 *  tentatives suffisent : au-delà, c'est que quelque chose d'autre le retient
 *  (une boîte de dialogue ouverte, par exemple), et le lui arracher serait pire.
 */
function donnerLeFocusAuBureau(canvas: HTMLCanvasElement): void {
  canvas.focus();
  if (document.activeElement === canvas) return;
  requestAnimationFrame(() => {
    if (canvas.isConnected && document.activeElement !== canvas) canvas.focus();
  });
}

export function focusRdp(id: number) {
  const precedent = state.active === null ? null
    : rdpSessions.has(state.active) ? { kind: "rdp" as const, id: state.active } : { kind: "ssh" as const, id: state.active };
  state.active = id;
  surFocus({ kind: "rdp", id }, precedent);
  // Ce que ce bureau a copié pendant qu'il était en arrière-plan (FS-4).
  const enAttente = rdpSessions.get(id)?.presseEnAttente;
  if (enAttente != null) {
    rdpSessions.get(id)!.presseEnAttente = null;
    if (partageClipboard()) appliquerPressePapiers(enAttente);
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
      // WebKitGTK) : on redemande alors l'image entière (message [9]). Sinon —
      // canvas déjà affiché et non reparenté, p. ex. clic sur l'onglet déjà
      // actif — rien n'a été perdu et on économise 8,3 Mo (1080p) à 33 Mo (4K)
      // de trame hors cadencement. Trouvé par l'audit du 7 septembre 2026.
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
  // canvas. Trouvé par l'audit du 7 septembre 2026.
  if (pousseAuGeste(rdpSessions.get(id)?.target?.vnc === true, "bascule")) void pushLocalClipboard(true);
  // Un bureau distant n'a pas de système de fichiers : on grise le bouton
  // « Fichiers (SFTP) » et on masque le panneau, hérités de l'onglet SSH
  // précédent. `sftp.open` reste la préférence, restaurée au retour sur le SSH.
  // Trouvé par l'audit du 7 septembre 2026.
  sftpAppliquerVue();
  // Plus de `renderHosts()` : un clic d'onglet ne change pas la liste (audit
  // du 12 septembre 2026, C-front-1).
}

/** Relâche les ressources locales d'une session de bureau — observateur de
 *  taille, écouteurs d'invalidation de rect (resize/scroll/visibilitychange) et
 *  contexte audio — sans retirer l'onglet ni le canvas, qui doivent survivre
 *  pour « Reconnecter ». Partagé par la coupure serveur (`ws.onclose`) et la
 *  fermeture explicite (`closeRdp`).
 *
 *  Trouvé par l'audit du 7 septembre 2026 : `ws.onclose` ne coupait que
 *  l'observateur de taille ; le contexte WebAudio (créé au premier bloc de son)
 *  et les écouteurs de rect survivaient à la coupure, gardant un flux de sortie
 *  audio réservé sur le périphérique pour un onglet mort. `fermer()` étant
 *  idempotent, le second appel depuis `closeRdp` après une coupure ne coûte
 *  rien. */
export function terminerSession(s: { ro?: ResizeObserver; detachRect?: () => void; audio?: LecteurAudio }): void {
  s.ro?.disconnect();
  s.detachRect?.();
  s.audio?.fermer();
}

export function closeRdp(id: number) {
  const s = rdpSessions.get(id);
  if (!s) return;
  surFermeture({ kind: "rdp", id });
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
  majMemoireOnglets();
  if (state.active === id) {
    // Même défaut en miroir : `focusRdp` masque tous les terminaux SSH, et
    // fermer le bureau actif laissait la zone centrale vide alors qu'une
    // session SSH restait ouverte dans la barre d'onglets.
    const suivant = orderedTabs().find((t) => !(t.kind === "rdp" && t.id === id));
    state.active = null;
    if (suivant) {
      focusTab(suivant);
    } else {
      $("terminal-empty").style.display = "flex";
      // Pendant de `closeSession` : sans plus aucun onglet, le panneau SFTP n'a
      // rien à montrer. `closeRdp` l'oubliait, si bien qu'après être passé sur un
      // bureau RDP puis avoir fermé l'onglet SSH (state.active vaut alors l'id
      // RDP, la branche de closeSession ne s'exécute pas) puis le bureau, on
      // affichait « Aucune session » à côté d'un panneau resté ouvert. Trouvé par
      // l'audit du 7 septembre 2026.
      sftp.open = false;
      sftpAppliquerVue();
      setTitlebar();
    }
  }
  // Éteint le voyant de l'hôte fermé, en place (C-front-1).
  if (s.hostId) rafraichirLignes([`rdp:${s.hostId}`]);
}

/** Bureau RDP fermé (serveur/réseau) : propose de reconnecter ou fermer l'onglet
 *  — équivalent du message « Entrée : reconnecter · Ctrl+W : fermer » du SSH. */
/** Lit le diagnostic d'un bureau fermé, en relançant tant que la réponse est vide.
 *
 *  Trouvé par l'audit du 7 septembre 2026 : la dernière ligne « Error: … »
 *  d'anyhow est écrite par le sidecar APRÈS la fermeture de la WebSocket (le
 *  poste est libéré au retour d'`executer`), donc une lecture unique et immédiate
 *  est une course perdue d'avance et rend souvent une chaîne vide. On relit
 *  quelques fois à 300 ms pour attraper cette dernière ligne.
 *
 *  `lire` et `pause` sont injectables pour les tests (invoke moqué, sans délai).
 */
export async function lireDiagnosticRdp(
  id: number,
  // `attendreFin` : le processus écrit sa raison au moment de sortir, après la
  // fermeture de la WebSocket ; la première lecture, jamais vide (« connecté :
  // WxH »), la manquait sans relancer (audit du 27 novembre 2026, FI-10).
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
  let password = rep.password;
  if (rep.remember && password) {
    const memorise = await invoke("rdp_password_save", { host: cible.host, port: cible.port, user, password, protocole })
      .then(() => true, (e) => {
        notifyErreur(tTexte("memorisation-impossible", { e: String(e) }));
        return false;
      });
    // Comme dans `connectRdpSaved` : une fois au trousseau, `rdp_open` le
    // relit côté natif et il ne séjourne plus dans la cible de l'onglet.
    if (memorise) password = "";
  }
  return { ...cible, user, password };
}

/** Rend la lecture du diagnostic, que `ws.onclose` attend avant `rdp_close`. */
function showRdpClosed(id: number): Promise<void> {
  const s = rdpSessions.get(id);
  if (!s) return Promise.resolve(); // fermeture volontaire (l'onglet est déjà retiré)
  const wrap = s.canvas.parentElement as HTMLElement | null;
  if (!wrap || wrap.querySelector(".rdp-closed")) return Promise.resolve();
  const ov = document.createElement("div");
  ov.className = "rdp-closed";
  ov.innerHTML =
    `<div class="rdp-closed-box"><p>${t("rdp-connexion-fermee")}</p>` +
    `<pre class="rdp-closed-diag" hidden></pre>` +
    `<div class="rdp-closed-actions">` +
    `<button type="button" class="btn-primary" data-act="reconnect">${t("rdp-reconnecter")}</button>` +
    `<button type="button" class="btn-ghost" data-act="identifiants">${t("rdp-autres-identifiants")}</button>` +
    `<button type="button" class="btn-ghost" data-act="close">${t("fermer-l-onglet-maj")}</button>` +
    `</div></div>`;
  // « Connexion RDP fermée » sans un mot de plus ne dit pas si le serveur a
  // redémarré, si le réseau a lâché ou si le processus a échoué. Le sidecar
  // écrit ses raisons ; on les montre (avec relances, cf. `lireDiagnosticRdp`).
  const lecture = lireDiagnosticRdp(id).then((diag) => {
    const zone = ov.querySelector(".rdp-closed-diag") as HTMLElement | null;
    // L'utilisateur a pu reconnecter ou fermer l'onglet pendant les relances :
    // ne rien écrire dans une incrustation déjà retirée du document.
    if (!zone || !zone.isConnected || !diag) return;
    zone.textContent = diag.split("\n").slice(-4).join("\n");
    zone.hidden = false;
  }).catch(() => { /* pas de diagnostic : l'incrustation reste sobre */ });
  ov.querySelector('[data-act="reconnect"]')!.addEventListener("click", () => {
    const t = s.target;
    closeRdp(id);
    if (t) void openRdp(t);
  });
  // Un mot de passe refusé (saisi de travers, ou périmé au trousseau) ne se
  // rattrapait pas d'ici : « Reconnecter » renvoie le même, et il fallait
  // trouver « Oublier le mot de passe » dans le menu du bureau. L'onglet reste
  // en place tant que la demande n'est pas validée : annuler ne perd rien.
  ov.querySelector('[data-act="identifiants"]')!.addEventListener("click", () => {
    const t = s.target;
    if (!t) return;
    void autresIdentifiants(t).then((cible) => {
      if (!cible || !rdpSessions.has(id)) return;
      closeRdp(id);
      void openRdp(cible);
    });
  });
  ov.querySelector('[data-act="close"]')!.addEventListener("click", () => closeRdp(id));
  wrap.appendChild(ov);
  return lecture;
}

/** Connexion à un bureau RDP enregistré (mot de passe du trousseau, sinon demandé). */
export async function connectRdpSaved(h: RdpHostT) {
  // On demande au cœur s'il connaît ce compte, sans jamais rapatrier le secret :
  // un mot de passe vide indique à `rdp_open` de le lire lui-même dans le
  // trousseau. Il ne traverse donc pas l'IPC et ne séjourne pas dans le tas de
  // la webview pour toute la durée de l'onglet.
  const protocole = protocoleDe(h);
  const connu = await invoke<boolean>("rdp_password_known", { host: h.host, port: h.port, user: h.user, protocole }).catch(() => false);
  let pw = "";
  if (!connu) {
    // Port toujours dit : c'est ici que l'utilisateur vérifie à qui part son
    // mot de passe (#185).
    const rep = await askPassword(cibleIdentifiants(h, protocole));
    if (!rep) return;
    pw = rep.password;
    if (rep.remember && pw) {
      // L'échec se dit : la connexion aboutit avec le mot de passe en mémoire,
      // et sans message il était redemandé « sans raison » à la suivante
      // (audit du 12 septembre 2026, C-SIL-6).
      const memorise = await invoke("rdp_password_save", { host: h.host, port: h.port, user: h.user, password: pw, protocole })
        .then(() => true, (e) => {
          notifyErreur(tTexte("memorisation-impossible", { e: String(e) }));
          return false;
        });
      // Une fois au trousseau, le secret n'a plus aucune raison de continuer sa
      // route : `rdp_open` le relira côté natif. Il séjournait sinon dans
      // `rdpSessions[id].target.password` toute la vie de l'onglet — le
      // confinement ne valait donc que pour un bureau déjà mémorisé, pas pour
      // la connexion où l'on coche « mémoriser ».
      if (memorise) pw = "";
    }
  }
  await openRdp({
    host: h.host, port: h.port, user: h.user, password: pw,
    hostId: h.id, name: h.name,
    // Choix déjà donné pour ce bureau : on ne le redemande pas à chaque fois.
    sansNla: h.sans_nla === true,
    tlsHerite: h.tls_herite === true,
    vnc: protocole === "vnc",
    partage: h.partage,
  });
}

export function openRdpMenu(h: RdpHostT, e: MouseEvent) {
  closeAllContextMenus();
  const m = $("rdp-context");
  m.dataset.id = h.id;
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
  else if (act === "move") openMoveModal("rdp", h.id);
  else if (act === "forget") {
    // cf. le volet SSH : une action muette ne se distingue pas d'un clic raté.
    await invoke("rdp_password_forget", { host: h.host, port: h.port, user: h.user, protocole: protocoleDe(h) })
      .then(() => notify(tTexte("hote-mdp-oublie", { alias: h.name }), "succes"))
      .catch((err) => notifyErreur(tTexte("hote-mdp-non-oublie", { e: String(err) })));
  } else if (act === "delete") {
    if (!(await askConfirm(tTexte("rdp-supprimer-question", { nom: h.name })))) return;
    await invoke("rdp_host_delete", { id: h.id }).catch((err) => notifyErreur(tTexte("suppression-impossible", { e: String(err) })));
    await loadHosts();
  }
});

/** Ouvre la modale d'édition d'un bureau RDP enregistré, pré-remplie. */
function openEditRdp(h: RdpHostT) {
  $("re-error").hidden = true;
  const f = $("rdp-edit-form") as HTMLFormElement;
  f.dataset.oldHost = h.host;
  f.dataset.oldPort = String(h.port);
  f.dataset.oldUser = h.user;
  f.dataset.oldProto = protocoleDe(h);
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
  ($("rdp-edit-form") as HTMLFormElement).dataset.folder = h.folder ?? "";
  $("rdp-edit-modal").classList.add("open");
  setTimeout(() => ($("re-name") as HTMLInputElement).focus(), 30);
}

export function closeEditRdp() {
  $("rdp-edit-modal").classList.remove("open");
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
 *  Contrat K12 (audit du 12 septembre 2026, C-ipc-1) : le champ était libre et
 *  la boîte venait du greffon JavaScript, si bien que la page choisissait quel
 *  dossier du poste servir au bureau distant (un script de la webview pouvait
 *  y mettre `~`). La boîte est désormais native : le chemin qu'elle rend est
 *  désigné côté Rust, et `rdp_open` comme `rdp_host_save` refusent un dossier
 *  qui ne l'a pas été (sauf celui déjà enregistré pour le bureau). Le champ est
 *  en lecture seule ; « Retirer » le vide. */
export async function choisirDossierPartage(champ: HTMLInputElement) {
  let choix: string[];
  try {
    choix = await invoke<string[]>("choisir_fichiers_locaux", { titre: t("dossier-partage-titre"), dossiers: true });
  } catch (e) {
    notifyErreur(tTexte("selecteur-indisponible", { e: String(e) }));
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
    await invoke("rdp_host_save", { id: val("re-id"), name, host, port, user, width: 0, height: 0, folder: ($("rdp-edit-form") as HTMLFormElement).dataset.folder ?? null, protocole, partage: protocole === "vnc" ? null : (val("re-partage") || null) });
    // Accord de sécurité RDP standard décoché : il se retire, après la fiche
    // (qui le garde tant que le serveur et le compte ne changent pas).
    if (!$("re-securite-standard-row").hidden && !($("re-securite-standard") as HTMLInputElement).checked) {
      await invoke("rdp_host_retirer_securite_standard", { id: val("re-id") })
        .catch((ex) => notifyErreur(tTexte("memorisation-impossible", { e: String(ex) })));
    }
    // Le compte du trousseau dépend de host/port/user et du protocole : si
    // l'un change, on migre (ou remplace) le mot de passe mémorisé vers le
    // nouveau compte.
    const oldHost = f.dataset.oldHost ?? host;
    const oldPort = Number(f.dataset.oldPort ?? String(port));
    const oldUser = f.dataset.oldUser ?? user;
    const oldProtocole = f.dataset.oldProto ?? protocole;
    const accountChanged = oldHost !== host || oldPort !== port || oldUser !== user || oldProtocole !== protocole;
    // Trouvé par l'audit du 7 septembre 2026 : ces trois `.catch(() => {})`
    // avalaient l'échec du trousseau (Secret Service absent, session verrouillée,
    // écriture refusée). La fiche se fermait « bureau enregistré » alors que le
    // mot de passe n'était pas mémorisé, ou restait sous l'ancien compte après un
    // changement d'hôte/port/utilisateur : la connexion suivante le redemandait
    // sans que l'utilisateur sache pourquoi. On notifie désormais chaque échec.
    // La fiche peut rester fermée : le bureau, lui, est bien sauvé.
    if (pw) {
      await invoke("rdp_password_save", { host, port, user, password: pw, protocole })
        .catch((ex) => notifyErreur(tTexte("memorisation-impossible", { e: String(ex) })));
      if (accountChanged) {
        await invoke("rdp_password_forget", { host: oldHost, port: oldPort, user: oldUser, protocole: oldProtocole })
          .catch((ex) => notifyErreur(tTexte("hote-mdp-non-oublie", { e: String(ex) })));
      }
    } else if (accountChanged) {
      // Migration confiée au cœur : le secret n'a aucune raison de faire
      // l'aller-retour par l'interface pour changer de clé de trousseau. En cas
      // d'échec le mot de passe reste sous l'ancien compte — on le dit.
      await invoke("rdp_password_move", { oldHost, oldPort, oldUser, host, port, user, oldProtocole, protocole })
        .catch((ex) => notifyErreur(tTexte("rdp-mdp-non-deplace", { e: String(ex) })));
    }
    closeEditRdp();
    await loadHosts();
  } catch (ex) {
    err.textContent = String(ex);
    err.hidden = false;
  } finally {
    submit.disabled = false;
  }
});

/** Plein écran du bureau RDP : fenêtre en plein écran + châssis masqué. */
async function toggleRdpFullscreen() {
  // N'a de sens que sur un onglet RDP.
  if (state.active === null || !rdpSessions.has(state.active)) return;
  const full = !document.body.classList.contains("rdp-full");
  document.body.classList.toggle("rdp-full", full);
  try { await getCurrentWindow().setFullscreen(full); } catch { /* */ }
  const s = state.active !== null ? rdpSessions.get(state.active) : null;
  s?.canvas.focus();
}
window.addEventListener("keydown", (e) => {
  if (e.key === "F11") { e.preventDefault(); void toggleRdpFullscreen(); }
});

// ----- Glisser-déposer sur le bureau distant -----
//
// Des fichiers déposés depuis le poste sur un bureau actif lui sont offerts
// par le presse-papiers : ils se collent ensuite dans son Explorateur. Le
// panneau SFTP a son propre écouteur, qui ne réagit que sur un onglet SSH.
getCurrentWebview()
  .onDragDropEvent((ev) => {
    if (ev.payload.type !== "drop") return;
    const id = bureauActif();
    if (id === null) return;
    offrirFichiers(id, ev.payload.paths);
  })
  .catch(() => { /* hors Tauri (tests) : pas de glisser-déposer */ });

/** Table minimale code clavier → scancode PC (set 1). Suffisant pour saisir. */
