// Logique pure du front, extraite de main.ts pour etre testable sans DOM.

import type { Sante } from "./etat";

export type Host = {
  alias: string;
  hostname: string | null;
  user: string | null;
  port: number | null;
  identity_file: string | null;
  proxy_jump: string | null;
  tags: string[];
  folder: string;
};

/** Les unités binaires, octet compris, dans chaque langue de l'interface. */
const UNITES_BINAIRES = {
  fr: ["o", "Kio", "Mio", "Gio", "Tio", "Pio"],
  en: ["B", "KiB", "MiB", "GiB", "TiB", "PiB"],
} as const;

/**
 * Taille lisible : 1536 -> « 1,5 Kio » (en anglais « 1.5 KiB »).
 *
 * La seule fonction de l'interface qui écrit une taille : SFTP, tunnels,
 * enregistrements, fichiers RDP, Paramètres du journal des sessions. Les
 * multiples de 1024 portent leur nom binaire (« Kio », pas « Ko »), avec une
 * décimale fixe (la largeur ne danse pas pendant un
 * transfert) et le séparateur de la langue, sans groupement des milliers.
 */
export function humanSize(n: number, langue: "fr" | "en" = "fr"): string {
  if (!Number.isFinite(n) || n < 0) return "—";
  const unites = UNITES_BINAIRES[langue];
  if (n < 1024) return `${n} ${unites[0]}`;
  let i = 0;
  let v = n;
  do {
    v /= 1024;
    i++;
  } while (v >= 1024 && i < unites.length - 1);
  const nombre = new Intl.NumberFormat(langue, { minimumFractionDigits: 1, maximumFractionDigits: 1, useGrouping: false }).format(v);
  return `${nombre} ${unites[i]}`;
}

/** Débit du bandeau de qualité d'un bureau : le sidecar l'envoie en Kio/s,
 *  il s'écrit comme toute autre taille. */
export function debitLisible(kioParSeconde: number, langue: "fr" | "en" = "fr"): string {
  return `${humanSize(kioParSeconde * 1024, langue)}/s`;
}

/**
 * Un hote correspond-il a la recherche ?
 *
 * Meme regle pour la barre laterale et la palette : une adresse IP tapee
 * dans l'une doit trouver l'hote comme dans l'autre.
 */
export function matchHost(h: Host, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return (
    h.alias.toLowerCase().includes(q) ||
    (h.hostname ?? "").toLowerCase().includes(q) ||
    (h.user ?? "").toLowerCase().includes(q) ||
    h.tags.some((t) => t.toLowerCase().includes(q))
  );
}

/** Tous les tags presents, dedupliques, tries. */
export function allTags(hosts: Host[]): string[] {
  const set = new Set<string>();
  for (const h of hosts) for (const t of h.tags) set.add(t);
  return [...set].sort((a, b) => a.localeCompare(b));
}

export function filterHosts(hosts: Host[], query: string, tag: string | null = null): Host[] {
  return hosts.filter((h) => matchHost(h, query) && (!tag || h.tags.includes(tag)));
}

/**
 * Assemble un chemin distant. Une seule version evite que les appelants
 * divergent.
 */
export function remoteJoin(path: string, name: string): string {
  const base = path.endsWith("/") ? path.slice(0, -1) : path;
  return `${base}/${name}`;
}

/**
 * Répertoire parent d'un chemin distant, pour la remontée « .. » du SFTP.
 *
 * Les cas limites (racine, slash final, chemin à un seul segment) sont
 * exactement là où ce genre de code casse : ils sont testés.
 */
export function parentDir(path: string): string {
  if (path === "/" || path === "") return "/";
  const trimmed = path.endsWith("/") ? path.slice(0, -1) : path;
  const cut = trimmed.lastIndexOf("/");
  if (cut <= 0) return "/";
  return trimmed.slice(0, cut);
}

/** Marqueur pose par le backend quand seul le mot de passe manque. */
const PASSWORD_REQUIRED = "[AVASH_PASSWORD_REQUIRED]";

/** La clé d'hôte a-t-elle changé (serveur réinstallé, usurpation possible) ? */
export function isHostKeyChanged(errorMessage: string): boolean {
  return errorMessage.includes("[AVASH_HOST_KEY_CHANGED]");
}

/** L'échec d'une ouverture, avec le numéro de l'onglet qui l'a tentée : la
 *  question d'une clé d'hôte changée est retenue côté natif pour cet onglet
 *  (`ssh_accord_cle_changee`), même une fois l'onglet refermé. */
export class EchecOuverture extends Error {
  constructor(message: string, readonly onglet: number) {
    super(message);
  }
}

/** L'echec de connexion tient-il seulement a un mot de passe manquant ? */
export function isPasswordRequired(errorMessage: string): boolean {
  return errorMessage.includes(PASSWORD_REQUIRED);
}

/** Le mot de passe essayé (saisi ou mémorisé) a-t-il été refusé par un serveur
 *  qui en accepte encore un ? Le cœur ne pose ce marqueur que dans ce cas : une
 *  nouvelle saisie a alors un sens, bornée par l'appelant. */
function isPasswordRefused(errorMessage: string): boolean {
  return errorMessage.includes("[AVASH_PASSWORD_REFUSED]");
}

/**
 * Ce que dit la boîte de mot de passe quand une connexion le réclame, et si sa
 * case « mémoriser » arrive cochée. `saisi` : le dernier essai portait un mot
 * de passe tapé ; sans lui, c'était le trousseau (ou rien).
 *
 * Un mot de passe mémorisé refusé (le serveur a changé le sien) laisse place à
 * la saisie, case cochée : la nouvelle saisie, si elle aboutit, remplace
 * l'ancienne au trousseau, qui ne resservirait sinon qu'à échouer. `null` :
 * aucune saisie n'a de sens (le message ne porte aucun des deux marqueurs).
 */
export function relanceMotDePasse(
  errorMessage: string,
  saisi: boolean,
): { message: "mdp-refuse-nouvelle-tentative" | "mdp-memorise-refuse" | null; memoriser: boolean } | null {
  const refuse = isPasswordRefused(errorMessage);
  if (!refuse && !isPasswordRequired(errorMessage)) return null;
  if (saisi) return { message: "mdp-refuse-nouvelle-tentative", memoriser: false };
  if (refuse) return { message: "mdp-memorise-refuse", memoriser: true };
  return { message: null, memoriser: false };
}

/** Pourquoi les clés n'ont pas servi, telle que le cœur la met entre parenthèses
 *  en fin d'erreur. Sans elle, la boîte « Mot de passe » passerait pour une
 *  demande de phrase de passe, et la phrase tapée partirait au serveur.
 *  Reconnue dans le message d'origine, elle s'affiche par `dire`
 *  (`messageCoeur`). */
export function raisonDesCles(errorMessage: string, dire: (raison: string) => string): string | null {
  const m = /\((la clé [\s\S]*)\)\s*$/.exec(errorMessage);
  if (!m) return null;
  const raison = dire(m[1]);
  return raison.charAt(0).toUpperCase() + raison.slice(1);
}

/**
 * Retire les marqueurs internes `[AVASH_…]` d'un message avant de le montrer.
 *
 * Le cœur préfixe certaines erreurs d'un marqueur destiné à l'interface, pas à
 * l'utilisateur : `[AVASH_HOST_KEY_CHANGED]`, `[AVASH_PASSWORD_REQUIRED]`,
 * `[AVASH_ANNULE]`. Un nettoyage générique du préfixe couvre les trois d'un
 * coup, quel que soit le marqueur ajouté ensuite.
 */
export function nettoyerMarqueurs(errorMessage: string): string {
  return errorMessage.replace(/\[AVASH_[A-Z_]+\]/g, "").trim();
}

/**
 * Neutralise un texte avant de l'écrire dans un terminal xterm.js.
 *
 * Un message d'échec de connexion peut contenir du texte venu du serveur
 * (l'invite `keyboard-interactive` que le cœur recopie pour dire à quoi il ne
 * sait pas répondre). Écrit tel quel dans le terminal, ce texte y injecterait
 * ses propres séquences ANSI : effacer
 * l'écran, remonter le curseur sur l'alerte affichée juste au-dessus, imiter
 * une invite locale de mot de passe. Le cœur neutralise déjà à la source
 * (`texte_distant_sur`, crates/avash/src/ssh.rs) ; ce filtre est la seconde
 * barrière, du côté qui écrit.
 *
 * À n'appliquer QUE sur des messages : le flux du PTY, lui, doit garder ses
 * séquences, c'est du terminal légitime.
 */
export function nettoyerPourTerminal(text: string): string {
  // C0 (dont ESC, BEL, CR, LF), DEL et C1 : remplacés par une espace pour ne
  // pas coller les mots, puis les blancs répétés sont réduits.
  return text
    .replace(/[\u0000-\u001f\u007f-\u009f]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * Étiquette « utilisateur@hôte:port » d'un hôte, prête à être affichée.
 *
 * Les champs de `~/.ssh/config` sont écrits dans xterm.js : un
 * `HostName srv\x1b]0;PWNED\x07` posé par un autre outil (import maison,
 * éditeur, dotfiles partagés) rejouerait sa séquence à chaque ouverture
 * d'onglet. Le cœur refuse d'écrire un caractère de contrôle, mais rien ne
 * garantit que le fichier lu vienne de lui.
 *
 * La composition vit ici, en un seul endroit, parce que la même étiquette sert
 * au terminal et à la modale de mot de passe : le nettoyage ne peut donc plus
 * être oublié sur l'un des deux. C'est une cible d'identifiant : le port y
 * reste toujours.
 */
export function etiquetteHote(h: Pick<Host, "alias" | "hostname" | "user" | "port">): string {
  return cibleIdentifiants({ user: h.user ?? "?", host: h.hostname ?? h.alias, port: h.port }, "ssh");
}

/** Protocole d'une connexion, pour son port par défaut. */
export type ProtocoleConnexion = "ssh" | "rdp" | "vnc";

/** Le port qu'un client prend quand on n'en dit pas : 22, 3389, 5900. */
const PORT_PAR_DEFAUT: Record<ProtocoleConnexion, number> = { ssh: 22, rdp: 3389, vnc: 5900 };

/** Ce qui désigne une machine : utilisateur (facultatif en VNC), adresse, port. */
export type CibleConnexion = { user?: string | null; host: string; port?: number | null };

/** « utilisateur@adresse:port », adresse IPv6 entre crochets quand un port la suit. */
function composerCible(c: CibleConnexion, port: number | null): string {
  const hote = port !== null && c.host.includes(":") ? `[${c.host}]` : c.host;
  return `${c.user ? `${c.user}@` : ""}${hote}${port !== null ? `:${port}` : ""}`;
}

/**
 * La cible d'un identifiant : ce que montre la boîte de mot de passe, ce que
 * l'utilisateur relit avant d'envoyer son secret. Le port y est TOUJOURS, par
 * défaut compris : c'est la seule façon de voir
 * qu'un mot de passe part au 2222 d'une machine plutôt qu'à son 22. Ni
 * contrôle ni inversion de sens (`libelleSur`) : un U+202E y retournerait
 * l'adresse lue.
 */
export function cibleIdentifiants(c: CibleConnexion, protocole: ProtocoleConnexion): string {
  return libelleSur(composerCible(c, c.port ?? PORT_PAR_DEFAUT[protocole]));
}

/**
 * Le titre d'onglet d'une connexion directe : le port par défaut du protocole
 * n'y apporte rien et se tait, un autre port se garde : deux bureaux sur la
 * même adresse se distinguent. Jamais pour une boîte de mot
 * de passe : c'est `cibleIdentifiants`.
 */
export function libelleOnglet(c: CibleConnexion, protocole: ProtocoleConnexion): string {
  const port = c.port ?? PORT_PAR_DEFAUT[protocole];
  return libelleSur(composerCible(c, port === PORT_PAR_DEFAUT[protocole] ? null : port));
}

/**
 * Échappe un texte pour l'insérer dans du HTML, contenu comme attribut.
 *
 * Le seul échappeur de l'interface : guillemets compris, pour protéger aussi
 * un attribut. Là où c'est possible, `textContent` vaut encore mieux.
 */
export function escapeHtml(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

/**
 * Libellé d'onglet ou de barre de titre, sans rien qui ment sur ce qu'on lit.
 *
 * Un alias de `~/.ssh/config` ou un nom de bureau portant un contrôle de
 * direction (U+202A à U+202E, U+2066 à U+2069) réordonnerait l'affichage :
 * « prod[U+202E]bd » se lirait « proddb ». Les marques de
 * direction (U+200E, U+200F, U+061C) partent avec, et les caractères de
 * contrôle comme pour un message écrit dans le terminal.
 */
export function libelleSur(s: string): string {
  return nettoyerPourTerminal(s).replace(/[\u202a-\u202e\u2066-\u2069\u200e\u200f\u061c]/g, "");
}

// ---------- Raccourcis clavier dans un terminal ----------

/** Ce que les décisions de raccourci lisent d'un `KeyboardEvent`. */
export type Touche = { key: string; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean };

/** Le rang d'onglet que demande Ctrl+chiffre, ou `null`. Par le caractère, puis
 *  par la touche : en AZERTY les chiffres veulent Maj, et Ctrl+4 donne « ' ».
 *  Sans cela il partait au shell, où il vaut Ctrl+\\ et tue le programme. */
export function rangOnglet(e: Touche & { code?: string }): number | null {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return null;
  const chiffre = /^[1-9]$/.test(e.key) ? e.key : e.shiftKey ? undefined : /^Digit([1-9])$/.exec(e.code ?? "")?.[1];
  return chiffre ? Number(chiffre) - 1 : null;
}

/** La touche Tab. Sous WebKitGTK, Maj+Tab arrive sans nom (`Unidentified`) :
 *  seule sa place la dit. */
export function estTab(e: { key: string; code?: string }): boolean {
  return e.key === "Tab" || (e.key === "Unidentified" && e.code === "Tab");
}

/**
 * Cette touche, pressée dans un terminal, appartient-elle à l'application ?
 * Vrai : xterm ne doit pas l'envoyer au shell, elle remonte aux écouteurs de la
 * fenêtre (raccourcis.ts, sftp.ts, palette).
 *
 * xterm voit la touche avant l'application et la consomme : Ctrl+Tab
 * partirait en complétion du shell, Ctrl+W effacerait un mot. À l'inverse
 * Ctrl+B, préfixe de tmux, et Ctrl+K, kill-line de readline, emacs, zsh et
 * fish, appartiennent au shell. Dans un terminal, le panneau SFTP et la
 * palette passent à Ctrl+Maj+B et Ctrl+Maj+K (comme Tabby et WezTerm réservent Ctrl+Maj+lettre),
 * Ctrl+B et Ctrl+K vont au shell.
 */
export function estRaccourciApplicatif(e: Touche & { code?: string }): boolean {
  if (!(e.ctrlKey || e.metaKey) || e.altKey) return false;
  if (estTab(e)) return true;
  const k = e.key.toLowerCase();
  if (k === "w") return true;
  if (rangOnglet(e) !== null) return true;
  return e.shiftKey && (k === "b" || k === "k");
}

/** Ce que fait Ctrl+C ou Ctrl+V dans un terminal, quand l'option « comme
 *  Windows Terminal » est active : copier la sélection, coller, ou rien de
 *  particulier (`null` : la touche part au shell). */
export type GesteCtrl = "copier" | "coller" | null;

/**
 * Ctrl+C copie quand du texte est sélectionné, et sinon part au shell
 * (interruption) ; Ctrl+V colle. Sous Windows, c'est ce que fait Windows
 * Terminal, et ce qu'on y attend d'un terminal. Option : `ctrlCopierColler` (prefs.ts), d'office sous
 * Windows, à activer ailleurs ; sans elle, Ctrl+V reste au shell et à vim.
 * Ctrl+Maj+C / Ctrl+Maj+V copient et collent dans tous les cas.
 *
 * Par le code de la touche, comme Ctrl+Maj+C : la même touche physique sur
 * toutes les dispositions. Alt exclu : Ctrl+Alt est AltGr sous Windows.
 */
export function gesteCopierCollerCtrl(e: Touche & { code: string }, actif: boolean, selection: boolean): GesteCtrl {
  if (!actif || !e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return null;
  if (e.code === "KeyC") return selection ? "copier" : null;
  if (e.code === "KeyV") return "coller";
  return null;
}

/**
 * Ctrl+K (palette) ou Ctrl+B (panneau SFTP) doit-il agir ? Hors terminal, oui ;
 * dans un terminal, seulement avec Maj : sans elle, la touche est au shell.
 * Voir `estRaccourciApplicatif`.
 */
export function ouvrePaletteOuPanneau(e: { shiftKey: boolean }, dansUnTerminal: boolean): boolean {
  return e.shiftKey || !dansUnTerminal;
}

// ---------- Santé des hôtes ----------

/** Au-delà, un voyant de sonde est montré grisé et daté : ce n'est plus l'état actuel. */
export const SANTE_PERIMEE_MS = 3_600_000;
/** Au-delà, une sonde mémorisée n'est plus restaurée au lancement. */
export const SANTE_OUBLIEE_MS = 7 * 86_400_000;

/**
 * Classe du voyant d'un hôte d'après sa dernière sonde : `up`, `down`, avec
 * `stale` si elle a plus d'une heure (ou pas de date), rien sans sonde.
 *
 * La sonde au démarrage est coupée par défaut : sans date, un hôte vu
 * joignable une semaine plus tôt resterait vert.
 */
export function classeSante(s: Sante | undefined, maintenant: number): string {
  if (!s) return "";
  const base = s.etat === "joignable" ? "up" : "down";
  return santePerimee(s, maintenant) ? `${base} stale` : base;
}

/** La sonde a-t-elle plus d'une heure, ou aucune date ? */
export function santePerimee(s: Sante, maintenant: number): boolean {
  return typeof s.quand !== "number" || maintenant - s.quand > SANTE_PERIMEE_MS;
}

/** « il y a 3 jours », « 2 hours ago » : l'unité la plus grande qui tienne. */
export function ilYA(ms: number, langue: "fr" | "en"): string {
  const f = new Intl.RelativeTimeFormat(langue, { numeric: "auto" });
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return f.format(-s, "second");
  if (s < 3600) return f.format(-Math.floor(s / 60), "minute");
  if (s < 86_400) return f.format(-Math.floor(s / 3600), "hour");
  return f.format(-Math.floor(s / 86_400), "day");
}

/** Les sondes mémorisées qui méritent encore d'être montrées : datées, de moins
 *  de sept jours, et de la forme attendue (le stockage a pu être altéré). */
export function santesARestaurer(entrees: [string, unknown][], maintenant: number): [string, Sante][] {
  const out: [string, Sante][] = [];
  for (const [cle, v] of entrees) {
    if (typeof cle !== "string" || !v || typeof v !== "object") continue;
    const s = v as Sante;
    if (s.etat !== "joignable" && s.etat !== "injoignable" && s.etat !== "inconnu") continue;
    if (typeof s.quand !== "number" || maintenant - s.quand > SANTE_OUBLIEE_MS) continue;
    out.push([cle, s]);
  }
  return out;
}

// ---------- Tunnels ----------

export type TunnelKind = "local" | "remote" | "dynamic";

export type TunnelDef = {
  id: string;
  alias: string;
  kind: TunnelKind;
  bind_port: number;
  target_host: string;
  target_port: number;
  name: string;
};

export type TunnelStatus = {
  id: string;
  bound_port: number;
  active: number;
  total: number;
  bytes_up: number;
  bytes_down: number;
  alive: boolean;
  last_error: string | null;
};

/** Lettre `ssh` correspondante : repere familier pour qui connait la ligne de commande. */
export function tunnelFlag(kind: TunnelKind): string {
  return { local: "-L", remote: "-R", dynamic: "-D" }[kind];
}

/** Resume dans le sens du trafic, identique a `TunnelDef::describe` cote Rust. */
export function describeTunnel(d: TunnelDef): string {
  switch (d.kind) {
    case "local":
      return `localhost:${d.bind_port} → ${d.alias} → ${d.target_host}:${d.target_port}`;
    case "remote":
      return `${d.alias}:${d.bind_port} → localhost → ${d.target_host}:${d.target_port}`;
    case "dynamic":
      return `SOCKS5 localhost:${d.bind_port} → ${d.alias}`;
  }
}

/** « 2 connexions · ↑1,0 Kio ↓3,4 Kio » : compact, pour une ligne de liste.
 *  Les mots suivent la langue. */
export function tunnelTraffic(s: TunnelStatus, langue: "fr" | "en" = "fr"): string {
  const mots = langue === "en"
    ? { une: "connection", plusieurs: "connections", total: "in total" }
    : { une: "connexion", plusieurs: "connexions", total: "au total" };
  const conn = s.active > 0 ? `${s.active} ${s.active === 1 ? mots.une : mots.plusieurs}` : `${s.total} ${mots.total}`;
  return `${conn} · ↑${humanSize(s.bytes_up, langue)} ↓${humanSize(s.bytes_down, langue)}`;
}

/** Nombre de tunnels vivants par hote, pour le badge de la barre laterale. */
export function activeTunnelsByHost(defs: TunnelDef[], status: Map<string, TunnelStatus>): Map<string, number> {
  const out = new Map<string, number>();
  for (const d of defs) {
    if (status.get(d.id)?.alive) out.set(d.alias, (out.get(d.alias) ?? 0) + 1);
  }
  return out;
}

// ---------- Avatar d'hote ----------

/** Deux caracteres pour l'avatar : « prod-web » → « PW », « 10.0.0.7 » → « 10 ». */
export function hostInitials(alias: string): string {
  const parts = alias.split(/[^a-z0-9]+/i).filter(Boolean);
  if (parts.length >= 2 && /[a-z]/i.test(parts[0]) && /[a-z]/i.test(parts[1])) {
    return (parts[0][0] + parts[1][0]).toUpperCase();
  }
  return alias.replace(/[^a-z0-9]/gi, "").slice(0, 2).toUpperCase() || "?";
}

/** Couleur stable par nom : le meme hote garde la meme teinte a chaque lancement. */
export function hostHue(alias: string): string {
  let h = 0;
  for (const c of alias) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `hsl(${h % 360} 60% 62%)`;
}

// ---------- Logo de distribution ----------

export type OsInfo = { id: string; like: string[]; pretty: string };

/**
 * Glyphes « Font Logos » de la Nerd Font embarquee (U+F300…), couleur de
 * marque a cote. Une distribution inconnue retombe sur sa famille (ID_LIKE),
 * puis sur Tux.
 */
const OS_BADGES: Record<string, { glyph: string; color: string }> = {
  alpine: { glyph: "", color: "#0d597f" },
  darwin: { glyph: "", color: "#c9ced6" },
  macos: { glyph: "", color: "#c9ced6" },
  arch: { glyph: "", color: "#1793d1" },
  archlinux: { glyph: "", color: "#1793d1" },
  centos: { glyph: "", color: "#9ccd2a" },
  debian: { glyph: "", color: "#d70a53" },
  deepin: { glyph: "", color: "#2ca7f8" },
  devuan: { glyph: "", color: "#7f8fa6" },
  elementary: { glyph: "", color: "#64baff" },
  fedora: { glyph: "", color: "#51a2da" },
  freebsd: { glyph: "", color: "#ab2b28" },
  gentoo: { glyph: "", color: "#a79cd0" },
  linuxmint: { glyph: "", color: "#87cf3e" },
  mageia: { glyph: "", color: "#2397d4" },
  manjaro: { glyph: "", color: "#35bf5c" },
  nixos: { glyph: "", color: "#7ebae4" },
  opensuse: { glyph: "", color: "#73ba25" },
  "opensuse-leap": { glyph: "", color: "#73ba25" },
  "opensuse-tumbleweed": { glyph: "", color: "#73ba25" },
  suse: { glyph: "", color: "#73ba25" },
  raspbian: { glyph: "", color: "#c51a4a" },
  rhel: { glyph: "", color: "#ee0000" },
  redhat: { glyph: "", color: "#ee0000" },
  slackware: { glyph: "", color: "#4a90d9" },
  ubuntu: { glyph: "", color: "#e95420" },
  almalinux: { glyph: "", color: "#4cb4e3" },
  artix: { glyph: "", color: "#10a0cc" },
  endeavouros: { glyph: "", color: "#7f7fff" },
  kali: { glyph: "", color: "#6ea0c8" },
  openbsd: { glyph: "", color: "#f2ca30" },
  pop: { glyph: "", color: "#48b9c7" },
  rocky: { glyph: "", color: "#10b981" },
  void: { glyph: "", color: "#478061" },
  windows: { glyph: "", color: "#0078d4" },
  linux: { glyph: "", color: "#e8b765" },
  bsd: { glyph: "", color: "#ab2b28" },
};

export function osBadge(os: OsInfo): { glyph: string; color: string } {
  for (const key of [os.id, ...os.like]) {
    // `Object.hasOwn` : la clé vient de /etc/os-release du serveur, et
    // `ID=constructor` rendrait `Object` (propriété héritée), donc un avatar
    // vide mis en cache.
    if (Object.hasOwn(OS_BADGES, key)) return OS_BADGES[key];
  }
  return OS_BADGES.linux;
}


// ---------- SFTP ----------

export type SftpEntry = { name: string; is_dir: boolean; size: number; modified: number | null; mode?: number | null };

/** Les droits comme `ls -l` les écrit (`drwxr-xr-x`) ; vide si le serveur ne
 *  les donne pas. */
export function droitsLs(mode: number | null | undefined): string {
  if (mode === null || mode === undefined) return "";
  const types: Record<number, string> = { 0o4: "d", 0o12: "l", 0o14: "s", 0o1: "p", 0o2: "c", 0o6: "b" };
  const rwx = [..."rwxrwxrwx"].map((c, i) => (mode & (0o400 >> i) ? c : "-"));
  // setuid, setgid et « sticky » remplacent le x ; la majuscule dit qu'il manque.
  for (const [bit, place, lettre] of [[0o4000, 2, "s"], [0o2000, 5, "s"], [0o1000, 8, "t"]] as const) {
    if (mode & bit) rwx[place] = rwx[place] === "x" ? lettre : lettre.toUpperCase();
  }
  return (types[(mode >> 12) & 0o17] ?? "-") + rwx.join("");
}

/** La taille comme `ls -h` l'écrit : `812`, `2,1K`, `239M`. */
export function tailleLs(octets: number, langue: "fr" | "en" = "fr"): string {
  let v = octets;
  let rang = 0;
  while (v >= 1024 && rang < 5) {
    v /= 1024;
    rang++;
  }
  // `ls -h` arrondit au-dessus : 1023,5K passe à l'unité suivante.
  if (rang > 0 && rang < 5 && Math.ceil(v) >= 1024) {
    v = 1;
    rang++;
  }
  if (rang === 0) return String(v);
  const nombre = v < 9.95 ? (Math.ceil(v * 10) / 10).toFixed(1) : String(Math.ceil(v));
  return (langue === "fr" ? nombre.replace(".", ",") : nombre) + "KMGTP"[rang - 1];
}

/** La date comme `ls` l'abrège : l'heure le jour même, le jour et le mois
 *  dans l'année, l'année au-delà. */
export function dateLs(epochSec: number | null, maintenant: Date, jourMois: Intl.DateTimeFormat): string {
  if (!epochSec) return "";
  const d = new Date(epochSec * 1000);
  if (d.toDateString() === maintenant.toDateString()) return shortDate(epochSec, maintenant);
  return d.getFullYear() === maintenant.getFullYear() ? jourMois.format(d) : String(d.getFullYear());
}

/** Comparateur de noms réutilisé : `localeCompare` reconstruit ses règles à
 *  chaque comparaison (~130 000 fois pour trier 10 000 entrées) ; `numeric`
 *  range `file2` avant `file10`. */
const COLLATEUR = new Intl.Collator(undefined, { numeric: true });

/** Tri d'affichage : dossiers d'abord, puis ordre alphabétique (numéros compris). */
export function sortSftpEntries(entries: SftpEntry[]): SftpEntry[] {
  return [...entries].sort(
    (a, b) => (b.is_dir ? 1 : 0) - (a.is_dir ? 1 : 0) || COLLATEUR.compare(a.name, b.name),
  );
}

/** Date courte : aujourd'hui → « 14:07 », sinon « 12/03/2030 » (en anglais,
 *  « 2030-03-12 »). L'année a quatre chiffres, comme partout ailleurs dans
 *  l'interface. */
export function shortDate(epochSec: number | null, now = new Date(), langue: "fr" | "en" = "fr"): string {
  if (!epochSec) return "";
  const d = new Date(epochSec * 1000);
  const sameDay = d.toDateString() === now.toDateString();
  const two = (n: number) => String(n).padStart(2, "0");
  if (sameDay) return `${two(d.getHours())}:${two(d.getMinutes())}`;
  // En anglais, la forme ISO : « 03/12 » se lirait dans les deux sens.
  if (langue === "en") return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
  return `${two(d.getDate())}/${two(d.getMonth() + 1)}/${d.getFullYear()}`;
}

/** Cite un chemin pour un shell POSIX : `'a b'`. Apostrophe et barre inverse
 *  sortent des guillemets : fish, lui, lit `\\'` à l'intérieur comme une
 *  apostrophe, et la suite du nom s'exécuterait. */
export function shellQuote(path: string): string {
  return "'" + path.replace(/['\\]/g, "'\\$&'") + "'";
}

/** Caractères de contrôle C0, DEL et C1. Tapés dans un terminal, ce sont des
 *  touches (Ctrl+C, Entrée, Échap…), pas du texte. */
const CONTROLES = /[\u0000-\u001f\u007f-\u009f]/;
/** Ce qu'un shell Windows (cmd.exe, PowerShell) interprète même derrière une
 *  apostrophe, qui n'y cite rien ou pas de la même façon. */
const META_WINDOWS = /[&|<>^%!"'`$();]/;
/** Ce que `PowerShell` lit comme une apostrophe, sous Linux aussi : elle y ferme
 *  la citation, et la suite du nom s'exécuterait. */
const APOSTROPHES = /['\u2018-\u201b]/;
/** Ce qu'un shell ou un autre interprète entre guillemets doubles. */
const META_GUILLEMETS = /["\u201c-\u201e$`\\!]/;

/** La ligne que « Aller ici dans le terminal » tape dans le PTY, ou `null`
 *  si le chemin ne peut pas y être tapé sans risque. Le chemin vient du
 *  serveur : un nom de dossier créé par un tiers peut porter un Ctrl+C suivi
 *  d'une commande et d'un retour chariot, que la discipline de ligne
 *  exécuterait comme des frappes, apostrophes ou non. `windows` : le système
 *  distant est Windows, où l'apostrophe ne protège pas.
 *
 *  Le shell n'est pas connu. Une apostrophe se cite à la manière POSIX, que ni
 *  `pwsh` ni `nu` ne lisent ainsi : un tel nom va entre guillemets doubles, que
 *  tous lisent de même quand rien ne s'y interprète, et se refuse sinon. */
export function commandeCd(chemin: string, windows: boolean): string | null {
  if (CONTROLES.test(chemin)) return null;
  // `/C:/…` ne vient que d'un serveur Windows, même quand sa sonde a échoué ou
  // que l'onglet porte un autre nom que celui qu'elle a retenu.
  if ((windows || /^\/?[A-Za-z]:/.test(chemin)) && META_WINDOWS.test(chemin)) return null;
  if (APOSTROPHES.test(chemin)) return META_GUILLEMETS.test(chemin) ? null : `cd "${chemin}"\r`;
  return `cd ${shellQuote(chemin)}\r`;
}

/** Refuse les noms qui sortiraient du dossier ou seraient invalides. */
export function validFileName(name: string): boolean {
  return name.length > 0 && name !== "." && name !== ".." && !name.includes("/") && !name.includes("\0");
}

// ---------- Snippets ----------

export type Snippet = { id: string; name: string; command: string; run: boolean; category: string };

/** Apercu sur une ligne : saut de ligne visible, tronque proprement. */
export function snippetPreview(command: string, max = 60): string {
  const oneLine = command.replace(/\r?\n/g, " ⏎ ").trim();
  return oneLine.length > max ? oneLine.slice(0, max - 1) + "…" : oneLine;
}

/** Un nom de variable entre doubles accolades : lettres (accents compris),
 *  chiffres, `_` et `-`, espaces autour ignorés. Tout autre `{{…}}` (gabarit
 *  Go de `docker --format '{{.Names}}'`, Jinja) n'est pas une variable et
 *  reste littéral. Même règle que `est_un_nom` du cœur (`snippet.rs`). */
const VARIABLE = /\{\{\s*([\p{Alphabetic}\p{N}_-]+)\s*\}\}/gu;

/** Variables {{nom}} d'une commande, sans doublon, dans l'ordre, miroir du
 *  Rust pour un apercu instantane cote formulaire. */
export function snippetVars(command: string): string[] {
  const out: string[] = [];
  for (const m of command.matchAll(VARIABLE)) {
    if (!out.includes(m[1])) out.push(m[1]);
  }
  return out;
}

/** Substitue {{nom}} par sa valeur ; variable absente → chaine vide ; un
 *  `{{…}}` qui n'est pas un nom reste tel quel. */
export function renderSnippet(command: string, vars: Record<string, string>): string {
  // `hasOwn` : une variable nommée `constructor` ne lit pas le prototype.
  return command.replace(VARIABLE, (_, name: string) => (Object.hasOwn(vars, name) ? vars[name] : ""));
}

/** Verdict d'un envoi de snippet multi-cibles. */
export type EnvoiResultat =
  | { etat: "aucune" }
  | { etat: "partiel"; n: number; total: number }
  | { etat: "complet" };

/**
 * Décide de l'issue d'un envoi à partir du nombre de sessions réellement
 * atteintes (`n`, rendu par `snippet_send`) et du nombre visé (`total`).
 * Isolé du DOM et de l'i18n pour être testable seul.
 *
 * `snippet_send` ignore sans erreur une session fermée entre-temps et rend le
 * compte atteint : un envoi à 0 session ne doit pas passer pour réussi, ni un
 * envoi partiel (0 < n < total) pour complet.
 */
export function resultatEnvoi(n: number, total: number): EnvoiResultat {
  if (n <= 0) return { etat: "aucune" };
  if (n < total) return { etat: "partiel", n, total };
  return { etat: "complet" };
}

// ---------- Arborescence des hôtes (dossiers unifiés SSH + RDP) ----------

/**
 * Un nœud de l'arbre des hôtes : un dossier, ses sous-dossiers, et les éléments
 * qu'il contient directement. Le type des éléments (`T`) est libre (côté UI ce
 * sont des hôtes SSH ou des bureaux RDP), ce qui rend cette logique testable
 * sans dépendre du DOM ni de l'état global.
 */
export type FolderNode<T> = {
  name: string;
  path: string;
  children: Map<string, FolderNode<T>>;
  items: T[];
};

function newFolderNode<T>(name: string, path: string): FolderNode<T> {
  return { name, path, children: new Map(), items: [] };
}

/**
 * Descend dans l'arbre jusqu'au nœud du chemin `a/b/c`, en créant les nœuds
 * manquants au passage. `""` (ou un chemin vide) renvoie la racine.
 */
export function ensureFolderNode<T>(root: FolderNode<T>, path: string): FolderNode<T> {
  let node = root;
  let acc = "";
  for (const seg of (path || "").split("/").filter(Boolean)) {
    acc = acc ? `${acc}/${seg}` : seg;
    let child = node.children.get(seg);
    if (!child) {
      child = newFolderNode<T>(seg, acc);
      node.children.set(seg, child);
    }
    node = child;
  }
  return node;
}

/**
 * Construit l'arbre à partir des dossiers connus (le registre, qui retient
 * aussi les dossiers VIDES) et des éléments rangés (chacun avec son chemin de
 * dossier). L'arbre est l'union des dossiers du registre et de ceux référencés
 * par les éléments : un dossier peut donc apparaître même si le registre l'ignore.
 */
export function buildFolderTree<T>(
  folders: string[],
  items: { folder: string; item: T }[],
): FolderNode<T> {
  const root = newFolderNode<T>("", "");
  for (const f of folders) ensureFolderNode(root, f);
  for (const { folder, item } of items) ensureFolderNode(root, folder || "").items.push(item);
  return root;
}

/** Nombre total d'éléments dans un nœud et tous ses descendants (récursif). */
/** Tous les chemins de dossiers à proposer : ceux du registre, plus chaque
 *  préfixe des dossiers réellement portés par des hôtes (`a/b/c` ⇒ `a`, `a/b`,
 *  `a/b/c`), sans doublon, triés. Un hôte rangé dans un dossier que le
 *  registre ignore doit tout de même le faire apparaître. */
export function allFolderPaths(registered: string[], used: string[]): string[] {
  const set = new Set<string>(registered);
  for (const f of used) {
    let acc = "";
    for (const seg of (f || "").split("/").filter(Boolean)) {
      acc = acc ? `${acc}/${seg}` : seg;
      set.add(acc);
    }
  }
  return [...set].filter(Boolean).sort();
}

export function folderNodeCount<T>(node: FolderNode<T>): number {
  let n = node.items.length;
  for (const c of node.children.values()) n += folderNodeCount(c);
  return n;
}

// ---------- Entrées RDP (scancodes clavier, mappage souris) ----------

/**
 * Traduit un `KeyboardEvent.code` en scancode PC/XT (set 1), attendu par le
 * protocole RDP. Renvoie `null` pour une touche non prise en charge.
 */
export function rdpScancode(code: string): number | null {
  const map: Record<string, number> = {
    // --- Bloc alphanumérique et modificateurs (jeu de scancodes 1) ---
    Escape: 0x01, Digit1: 0x02, Digit2: 0x03, Digit3: 0x04, Digit4: 0x05, Digit5: 0x06,
    Digit6: 0x07, Digit7: 0x08, Digit8: 0x09, Digit9: 0x0a, Digit0: 0x0b, Minus: 0x0c, Equal: 0x0d,
    Backspace: 0x0e, Tab: 0x0f, KeyQ: 0x10, KeyW: 0x11, KeyE: 0x12, KeyR: 0x13, KeyT: 0x14,
    KeyY: 0x15, KeyU: 0x16, KeyI: 0x17, KeyO: 0x18, KeyP: 0x19, BracketLeft: 0x1a, BracketRight: 0x1b,
    Enter: 0x1c, ControlLeft: 0x1d, KeyA: 0x1e, KeyS: 0x1f, KeyD: 0x20, KeyF: 0x21, KeyG: 0x22,
    KeyH: 0x23, KeyJ: 0x24, KeyK: 0x25, KeyL: 0x26, Semicolon: 0x27, Quote: 0x28, Backquote: 0x29,
    ShiftLeft: 0x2a, Backslash: 0x2b, KeyZ: 0x2c, KeyX: 0x2d, KeyC: 0x2e, KeyV: 0x2f, KeyB: 0x30,
    KeyN: 0x31, KeyM: 0x32, Comma: 0x33, Period: 0x34, Slash: 0x35, ShiftRight: 0x36,
    AltLeft: 0x38, Space: 0x39, CapsLock: 0x3a,
    // Touche à gauche de Maj sur les claviers européens (« < > » en AZERTY).
    IntlBackslash: 0x56,
    // Touches propres aux claviers brésiliens et japonais.
    IntlRo: 0x73, IntlYen: 0x7d, NumpadComma: 0x7e,

    // --- Touches de fonction ---
    F1: 0x3b, F2: 0x3c, F3: 0x3d, F4: 0x3e, F5: 0x3f, F6: 0x40,
    F7: 0x41, F8: 0x42, F9: 0x43, F10: 0x44, F11: 0x57, F12: 0x58,

    // --- Pavé numérique (verrou compris) ---
    NumLock: 0x45, ScrollLock: 0x46,
    NumpadMultiply: 0x37, NumpadSubtract: 0x4a, NumpadAdd: 0x4e,
    Numpad7: 0x47, Numpad8: 0x48, Numpad9: 0x49,
    Numpad4: 0x4b, Numpad5: 0x4c, Numpad6: 0x4d,
    Numpad1: 0x4f, Numpad2: 0x50, Numpad3: 0x51,
    Numpad0: 0x52, NumpadDecimal: 0x53,

    // --- Touches « étendues » : préfixe 0xE0, décodé par le sidecar ---
    // AltGr en fait partie. Sans elle, tous les caractères de troisième niveau
    // d'un clavier français sont inaccessibles, dont l'antislash (AltGr+8).
    AltRight: 0xe038, ControlRight: 0xe01d,
    NumpadEnter: 0xe01c, NumpadDivide: 0xe035,
    Home: 0xe047, ArrowUp: 0xe048, PageUp: 0xe049,
    ArrowLeft: 0xe04b, ArrowRight: 0xe04d,
    End: 0xe04f, ArrowDown: 0xe050, PageDown: 0xe051,
    Insert: 0xe052, Delete: 0xe053, PrintScreen: 0xe037,
    MetaLeft: 0xe05b, MetaRight: 0xe05c, ContextMenu: 0xe05d,
  };
  return map[code] ?? null;
}

/** Encode un entier 16 bits en petit-boutiste (2 octets), pour les messages WS. */
export function le16(n: number): [number, number] {
  return [n & 0xff, (n >> 8) & 0xff];
}

/**
 * Mappe la position d'un clic (coordonnées écran) vers un pixel du bureau RDP.
 * Le canvas est affiché en `object-fit: contain` : l'image est mise à l'échelle
 * pour tenir dans l'élément en gardant son ratio, donc letterboxée (bandes). On
 * retrouve le rectangle réellement peint pour un mappage exact, borné au bureau.
 */
export function rdpMousePos(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
  w: number,
  h: number,
): [number, number] {
  const scale = Math.min(rect.width / w, rect.height / h);
  const dispW = w * scale;
  const dispH = h * scale;
  const offX = (rect.width - dispW) / 2;
  const offY = (rect.height - dispH) / 2;
  const x = Math.max(0, Math.min(w - 1, Math.round(((clientX - rect.left - offX) / dispW) * w)));
  const y = Math.max(0, Math.min(h - 1, Math.round(((clientY - rect.top - offY) / dispH) * h)));
  return [x, y];
}

/**
 * Taille du bureau à négocier, en pixels PHYSIQUES, à partir d'un rectangle
 * mesuré en pixels CSS. Rend `[largeur, hauteur]` bornée (largeur paire,
 * 200..8192).
 *
 * HiDPI : `getBoundingClientRect()` rend des pixels CSS. Sans le DPR, un écran
 * 4K à 200 % négocierait 960×540 au lieu de 1920×1080, étiré et flou.
 *
 * Le facteur est plafonné par `8192 / plus grand côté` : ainsi un 4K à 200 %
 * (3840 px CSS de large) reste sous la borne 8192 au lieu de sortir à 7680 puis
 * d'être coupé, et un écran plus grand encore ne dépasse jamais. Le bornage
 * 200..8192 et la parité (largeur seule, comme le veut RDP) s'appliquent APRÈS
 * la multiplication.
 *
 * Le DPR est un paramètre (défaut : celui de la fenêtre) pour rester testable
 * sans toucher `window`. Un DPR nul ou absent retombe sur 1.
 */
export function tailleBureau(
  rect: { width: number; height: number },
  dpr: number = window.devicePixelRatio,
): [number, number] {
  const pair = (n: number) => n - (n % 2); // RDP : largeur paire
  const maxCote = Math.max(rect.width, rect.height) || 1;
  const facteur = Math.min(dpr > 0 ? dpr : 1, 8192 / maxCote);
  const w = Math.max(200, Math.min(8192, pair(Math.round(rect.width * facteur))));
  const h = Math.max(200, Math.min(8192, Math.round(rect.height * facteur)));
  return [w, h];
}

/**
 * Choisit l'état des verrous clavier à imposer au bureau distant.
 *
 * Le système est prioritaire quand il sait répondre (diodes du clavier sous
 * Linux, état des touches sous Windows). Les événements clavier ne sont qu'un
 * secours : **WebKitGTK ne renseigne pas `getModifierState("NumLock")`** : il
 * répond toujours faux, verrou allumé ou non. Les laisser primer éteindrait le
 * pavé numérique du distant dès la première frappe.
 *
 * `null` signifie « je ne sais pas » : mieux vaut ne rien imposer au distant
 * que de lui affirmer un état faux.
 */
export function choisirVerrous(systeme: number | null, evenements: number | null): number | null {
  return systeme ?? evenements;
}
