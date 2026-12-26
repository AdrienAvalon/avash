// État partagé du front : hôtes, sessions, bureaux RDP, réglages, thèmes du terminal et l'accès au DOM (`$`).

// Types seulement : xterm.js se charge à part, au premier terminal (xterm-charge.ts).
import type { Terminal } from "@xterm/xterm";
import type { FitAddon } from "@xterm/addon-fit";
import type { SearchAddon } from "@xterm/addon-search";
import type { SerializeAddon } from "@xterm/addon-serialize";
import { type Host, type OsInfo } from "./filters";

// ---------- Systeme distant par hote ----------
//
// Detecte a chaque ouverture de session (evenement `host-os`), memorise
// dans localStorage pour afficher le logo des le lancement suivant, avant
// meme de se connecter.

const OS_CACHE_KEY = "avash.os.v1";
export const osByHost = new Map<string, OsInfo>();
try {
  const raw = localStorage.getItem(OS_CACHE_KEY);
  if (raw) for (const [k, v] of Object.entries(JSON.parse(raw) as Record<string, OsInfo>)) osByHost.set(k, v);
} catch { /* cache absent ou corrompu : on repart de zero */ }

export function rememberOs(label: string, os: OsInfo) {
  osByHost.set(label, os);
  enregistrerOs();
}

/** Un hôte renommé (ou supprimé, `nouveau` nul) : son logo le suit. */
export function deplacerOs(ancien: string, nouveau: string | null) {
  const os = osByHost.get(ancien);
  if (os === undefined || nouveau === ancien) return;
  osByHost.delete(ancien);
  if (nouveau !== null) osByHost.set(nouveau, os);
  enregistrerOs();
}

function enregistrerOs() {
  try {
    localStorage.setItem(OS_CACHE_KEY, JSON.stringify(Object.fromEntries(osByHost)));
  } catch { /* stockage indisponible : le logo vivra le temps de la session */ }
}

export type Session = {
  id: number;
  alias: string;
  term: Terminal;
  fit: FitAddon;
  tab: HTMLElement;
  search: SearchAddon;
  /** Sérialise l'écran (séquences comprises) : état initial d'un enregistrement. */
  serialiser: SerializeAddon;
  /** Session terminee cote serveur : le clavier ne part plus au shell. */
  closed: boolean;
  /** Où en est la session, tel que l'onglet l'affiche. La barre latérale et la
   *  confirmation de fermeture le lisent ici, pas dans les classes CSS de
   *  l'onglet. */
  etat: "connecting" | "live" | "closed";
  /** Fermée par une coupure, pas par la fin du shell. */
  coupee?: boolean;
  /** Rouvre la meme cible dans ce meme onglet (Entree apres deconnexion). */
  reconnect: (() => Promise<void>) | null;
  /** Dossier distant courant du panneau SFTP, propre a chaque onglet. */
  sftpPath: string;
  /** Cible d'une connexion directe, pour la mémoire des onglets :
   *  hôte, port, utilisateur, jamais le mot de passe. */
  directe?: import("./onglets-memoire").ConnexionDirecte;
  /** Le dossier de l'hôte à l'ouverture, s'il en avait un (voir `protection.ts`). */
  dossier?: string;
  /** Port série du poste : ni SFTP, ni sonde d'OS, ni copie vers un hôte. */
  serie?: boolean;
  /** Shell du poste : ni SFTP, ni barre de sécurité, ni copie vers un hôte,
   *  mais un vrai terminal, redimensionné et relevé comme une session SSH. */
  local?: boolean;
  /** Ce que la poignée de main SSH a établi, relevé quand la session devient
   *  vivante (voir `securite-session.ts`). Absent avant, et pour une console
   *  série. */
  securite?: import("./securite-session").SecuriteSession | null;
  /** Relève les commandes passées pour le journal (voir `journal-capteur.ts`).
   *  Posé sur chaque terminal ; il ne note rien tant que le journal est coupé
   *  pour l'onglet. */
  capteur?: import("./journal-capteur").CapteurCommandes;
  /** Envoie au shell, dans l'ordre (voir `ecriture-ordonnee.ts`). Tout ce qui
   *  part au PTY de l'onglet passe par là, frappes comme commandes du panneau
   *  SFTP, sans quoi les deux pourraient se doubler. `secret` marque un secret
   *  que l'application injecte elle-même (mot de passe), pour le journal de
   *  session ; aucun chemin du front n'en injecte aujourd'hui. */
  ecrire: (data: string, secret?: boolean) => void;
  /** La taille que le cœur connaît : celle donnée à l'ouverture, puis chaque
   *  redimensionnement qu'il a accepté (voir `setSessionState`). */
  tailleCoeur?: { cols: number; rows: number };
  /** Ce que l'onglet doit arrêter de son côté quand il se ferme : un onglet
   *  sans connexion au cœur n'a pas de `pty_close` pour le faire. */
  aLaFermeture?: () => void;
};

/** L'onglet n'a pas d'hôte distant derrière lui : un port série ou un shell
 *  du poste. Ni système de fichiers distant, ni poignée de main à montrer, ni
 *  dossier d'hôte à protéger. */
export function sansHoteDistant(s: Pick<Session, "serie" | "local">): boolean {
  return s.serie === true || s.local === true;
}

/**
 * Onglets pouvant recevoir une copie SFTP « vers un autre hôte » : toute
 * session vivante dotée d'un système de fichiers, sauf `s` elle-même. Un
 * port série ou un terminal local (sans SFTP), ou un onglet mort (`closed`, resté dans le magasin)
 * ne ferait échouer la copie qu'après son lancement.
 */
export function ciblesDeCopie(s: Session, sessions: Map<number, Session>): Session[] {
  return [...sessions.values()].filter((x) => x !== s && !sansHoteDistant(x) && !x.closed);
}

/** Bureau RDP enregistré (`~/.config/avash/rdp.yaml`). */
export type RdpHostT = { id: string; name: string; host: string; port: number; user: string; width: number; height: number; folder: string; sans_nla?: boolean; tls_herite?: boolean; securite_standard?: boolean; vnc_clair?: boolean; protocole?: "rdp" | "vnc"; partage?: string };

export const FONT_MIN = 9;
export const FONT_MAX = 28;

export const state = {
  hosts: [] as Host[],
  /** Bureaux RDP enregistrés, rechargés avec les hôtes SSH. */
  rdpHosts: [] as RdpHostT[],
  /** Taille de police partagée par tous les terminaux (Ctrl +/−). */
  terminalFontSize: 14,
  nextId: 1,
  active: null as number | null,
  sessions: new Map<number, Session>(),
  /** Hote surligne par un simple clic (sans connexion). */
  pickedAlias: null as string | null,
  /** Bureau RDP surligné par un simple clic (id). */
  pickedRdp: null as string | null,
  /** Filtre par tag actif (null = tous). */
  tagFilter: null as string | null,
  /** Dossiers connus (registre + dérivés des hôtes), triés. */
  folders: [] as string[],
  /** Dernière sonde de santé, par clé de ligne (`ssh:alias`, `rdp:id`). */
  sante: new Map<string, Sante>(),
  /** Moteur de rendu des terminaux, `null` avant le premier (diagnostic). */
  rendu: null as "webgl" | "dom" | null,
};

/** Ce qu'une sonde de santé a vu d'un hôte (voir `hosts_health`), et quand :
 *  `quand` (ms depuis l'époque) est posé par le front à la réception, absent
 *  d'une sonde mémorisée sans lui. */
export type Sante = (
  | { etat: "joignable"; latence_ms: number }
  | { etat: "injoignable"; raison: string }
  | { etat: "inconnu"; raison: string }
) & { quand?: number };

/** Dossiers repliés (persisté par machine). */
export const collapsedFolders = new Set<string>(
  (() => {
    try {
      return JSON.parse(localStorage.getItem("avash.folders.collapsed") ?? "[]") as string[];
    } catch {
      return [];
    }
  })(),
);
export function saveCollapsed() {
  try {
    localStorage.setItem("avash.folders.collapsed", JSON.stringify([...collapsedFolders]));
  } catch {
    /* stockage indispo */
  }
}

export const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

// ⚠️ `fontFamily` n'appartient PAS au theme : c'est une option du Terminal.
// Place ici, il etait purement ignore et xterm.js retombait sur son defaut
// (courier-new), d'ou un rendu tres laid.
export const THEME_DARK = {
  background: "#0c0f14",
  foreground: "#dfe3ee",
  cursor: "#4ade9f",
  cursorAccent: "#0c0f14",
  selectionBackground: "rgba(74, 222, 159, .28)",
  selectionForeground: "#ffffff",
  // Palette ANSI : contrastee sur fond sombre, sans saturation criarde.
  black: "#1b1e29", red: "#ef6b73", green: "#4ad295", yellow: "#e8b765",
  blue: "#6e9df8", magenta: "#b98cf7", cyan: "#5fd0e8", white: "#c8cddb",
  brightBlack: "#7a839e", brightRed: "#ff8a91", brightGreen: "#71e6ae",
  brightYellow: "#ffd083", brightBlue: "#97bcff", brightMagenta: "#d5adff",
  brightCyan: "#8ce4f7", brightWhite: "#ffffff",
};

/** Thème clair du terminal : fond clair, ANSI assombris pour rester lisibles. */
export const THEME_LIGHT = {
  background: "#f6f7f9",
  foreground: "#1f2430",
  cursor: "#0f7a52",
  cursorAccent: "#f6f7f9",
  selectionBackground: "rgba(15,122,82,.2)",
  selectionForeground: "#0b0d14",
  black: "#2c3140", red: "#c8353d", green: "#1f9d57", yellow: "#9a6a15",
  blue: "#3059c8", magenta: "#8043c8", cyan: "#0d7d97", white: "#5a6478",
  brightBlack: "#666e82", brightRed: "#e0555d", brightGreen: "#28b26a",
  brightYellow: "#b3841f", brightBlue: "#4a76e8", brightMagenta: "#9a5fe0",
  brightCyan: "#1596b0", brightWhite: "#1f2430",
};

/** Terminal de l'habillage « Console » : la palette Tango, celle du terminal
 *  GNOME, éclaircie là où elle manquait de contraste sur ce fond. */
export const THEME_CONSOLE_DARK = {
  background: "#14171a", foreground: "#e6e8e3", cursor: "#8ae234", cursorAccent: "#14171a",
  selectionBackground: "rgba(130, 180, 238, .35)", selectionForeground: "#ffffff",
  black: "#2e3436", red: "#ff6b63", green: "#8ae234", yellow: "#e9c62b",
  blue: "#82b4ee", magenta: "#c49fd8", cyan: "#4fd0d0", white: "#d3d7cf",
  brightBlack: "#8a9088", brightRed: "#ff8f88", brightGreen: "#a5ec60",
  brightYellow: "#fce94f", brightBlue: "#a5cbf5", brightMagenta: "#d9bbe8",
  brightCyan: "#7ee6e6", brightWhite: "#ffffff",
};

export const THEME_CONSOLE_LIGHT = {
  background: "#fdfdfb", foreground: "#1d2023", cursor: "#3a6b0a", cursorAccent: "#fdfdfb",
  selectionBackground: "rgba(31, 85, 145, .22)", selectionForeground: "#0b0d0e",
  black: "#2e3436", red: "#b3261e", green: "#3a6b0a", yellow: "#7a5600",
  blue: "#1f5591", magenta: "#75507b", cyan: "#056668", white: "#51574f",
  brightBlack: "#5b6158", brightRed: "#c83a31", brightGreen: "#46800d",
  brightYellow: "#8f6500", brightBlue: "#2a69ae", brightMagenta: "#8a5f91",
  brightCyan: "#067779", brightWhite: "#1d2023",
};
