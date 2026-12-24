// Thème de l'interface : système (défaut), clair ou sombre.

import { ic } from "./icons";
import { allTags } from "./filters";
import { $, THEME_CONSOLE_DARK, THEME_CONSOLE_LIGHT, THEME_DARK, THEME_LIGHT, state } from "./etat";
import { renderHosts } from "./main";
import { t, tTexte } from "./i18n";

// --- Thème de l'interface : système (défaut), clair, ou sombre ---

export type ThemePref = "system" | "light" | "dark";
const THEME_KEY = "avash.theme";
const systemDark = window.matchMedia("(prefers-color-scheme: dark)");

function readThemePref(): ThemePref {
  try {
    const v = localStorage.getItem(THEME_KEY);
    if (v === "light" || v === "dark" || v === "system") return v;
  } catch { /* stockage indispo */ }
  return "system";
}
let themePref: ThemePref = readThemePref();

/** Sombre effectif, une fois la préférence système résolue. */
function isDark(): boolean {
  return themePref === "dark" || (themePref === "system" && systemDark.matches);
}

/** L'habillage de l'interface : « Console » d'office, « Encre » au choix. */
export type Habillage = "console" | "encre";
const HABILLAGE_KEY = "avash.habillage";
let habillage: Habillage = (() => {
  try { return localStorage.getItem(HABILLAGE_KEY) === "encre" ? "encre" : "console"; } catch { return "console"; }
})();

export const habillageChoisi = (): Habillage => habillage;

export function choisirHabillage(h: Habillage): void {
  habillage = h;
  try { localStorage.setItem(HABILLAGE_KEY, h); } catch { /* stockage indispo */ }
  applyTheme();
}

export function terminalTheme() {
  if (habillage === "encre") return isDark() ? THEME_DARK : THEME_LIGHT;
  return isDark() ? THEME_CONSOLE_DARK : THEME_CONSOLE_LIGHT;
}

/** Applique la préférence : attribut racine, terminaux ouverts, bouton. */
export function applyTheme() {
  const root = document.documentElement;
  root.dataset.look = habillage;
  if (themePref === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", themePref);
  const th = terminalTheme();
  for (const s of state.sessions.values()) s.term.options.theme = th;
  const btn = $("theme-toggle");
  const icon = themePref === "system" ? "monitor" : themePref === "light" ? "sun" : "moon";
  btn.innerHTML = ic(icon);
  btn.title = tTexte("theme-titre", { mode: t(themePref === "system" ? "theme-systeme" : themePref === "light" ? "theme-clair" : "theme-sombre") });
}

/** Le thème choisi : celui du système, clair ou sombre. */
export function themeChoisi(): ThemePref {
  return themePref;
}

/** Choisit un thème et l'applique (fenêtre des paramètres). */
export function choisirTheme(pref: ThemePref): void {
  themePref = pref;
  try { localStorage.setItem(THEME_KEY, themePref); } catch { /* stockage indispo */ }
  applyTheme();
}

export function cycleTheme() {
  themePref = themePref === "system" ? "light" : themePref === "light" ? "dark" : "system";
  try { localStorage.setItem(THEME_KEY, themePref); } catch { /* stockage indispo */ }
  applyTheme();
}

// Le système change (nuit/jour) : ne recolorer que si on le suit.
systemDark.addEventListener("change", () => { if (themePref === "system") applyTheme(); });

/**
 * Nerd Font en tete : l'invite d'un shell moderne (fish, starship, powerlevel)
 * utilise des glyphes que les polices classiques ne contiennent pas et
 * remplacent par des carres vides.
 */
export const FONT_STACK =
  '"Avash Mono", "MesloLGS Nerd Font Mono", "Hack", "Consolas", ' +
  '"DejaVu Sans Mono", ui-monospace, monospace';


/**
 * Attend que la police embarquee soit chargee.
 *
 * xterm.js mesure la largeur d'un caractere a l'initialisation. Si la police
 * arrive apres, il garde les metriques de la police de repli : colonnes
 * decalees, curseur mal place, cadres semi-graphiques disjoints. On attend
 * donc une fois, au demarrage, avant d'ouvrir le moindre terminal.
 *
 * Seule la graisse reguliere : l'accueil n'a pas a payer le decodage de la
 * grasse, que seul le terminal emploie. Elle vient avec le premier terminal
 * (`ensureGrasseChargee`).
 */
let fontReady: Promise<void> | null = null;
let grasseReady: Promise<void> | null = null;

export function ensureFontLoaded(): Promise<void> {
  fontReady ??= (async () => {
    try {
      await document.fonts.load('400 14px "Avash Mono"');
      await document.fonts.ready;
    } catch {
      // Police indisponible : on continue avec la pile de repli plutot
      // que de bloquer l'ouverture d'un terminal.
    }
  })();
  return fontReady;
}

/** La graisse grasse, attendue par le premier terminal avant de s'ouvrir : le
 *  rendu WebGL met les glyphes en cache, un gras dessine avec la police de
 *  repli le resterait. */
export function ensureGrasseChargee(): Promise<void> {
  grasseReady ??= document.fonts.load('600 14px "Avash Mono"').then(
    () => undefined,
    () => undefined, // repli : le gras sera synthetise, le terminal s'ouvre
  );
  return grasseReady;
}

/** État agrégé des sessions par hôte, pour les pastilles de la liste : `live`
 *  prime sur `connecting`, une session close ne compte pas. Calculé une fois
 *  par passage, depuis le champ `etat` des sessions, plutôt que de relire les
 *  classes CSS des onglets pour chaque ligne. */
export function etatsSessionsParHote(): Map<string, "live" | "connecting"> {
  const etats = new Map<string, "live" | "connecting">();
  for (const s of state.sessions.values()) {
    if (s.closed || s.etat === "closed") continue;
    if (s.etat === "live") etats.set(s.alias, "live");
    else if (etats.get(s.alias) !== "live") etats.set(s.alias, "connecting");
  }
  return etats;
}

/** L'étiquette qui filtrait au dernier rendu : « ✕ » lui rend le clavier. */
let dernierFiltre: string | null = null;

/** Barre de filtres par tag, sous l'en-tete « Hôtes ». */
export function renderTagBar() {
  const bar = $("tag-bar");
  // La barre est recréée : l'étiquette au clavier et le défilement se retrouvent.
  const auClavier = document.activeElement?.closest("#tag-bar .tag-pill");
  const visee = auClavier?.classList.contains("clear") ? dernierFiltre : auClavier?.textContent;
  dernierFiltre = state.tagFilter;
  const defilement = bar.scrollTop;
  const tags = allTags(state.hosts);
  if (tags.length === 0) { bar.hidden = true; return; }
  bar.hidden = false;
  bar.innerHTML = "";
  for (const tag of tags) {
    // La barre de filtres est devenue le seul endroit où consulter les tags :
    // les pastilles ont quitté les lignes d'hôte. Elle ne peut donc plus être
    // le seul contrôle hors d'atteinte au clavier.
    const c = document.createElement("button");
    c.type = "button";
    c.className = "tag-pill" + (tag === state.tagFilter ? " on" : "");
    c.textContent = tag;
    c.setAttribute("aria-pressed", String(tag === state.tagFilter));
    c.title = tTexte("theme-filtrer-par", { tag });
    c.addEventListener("click", () => {
      state.tagFilter = state.tagFilter === tag ? null : tag;
      renderHosts();
    });
    bar.appendChild(c);
  }
  if (state.tagFilter) {
    const clear = document.createElement("button");
    clear.type = "button";
    clear.className = "tag-pill clear";
    clear.textContent = "✕";
    clear.title = t("theme-effacer-filtre");
    clear.addEventListener("click", () => { state.tagFilter = null; renderHosts(); });
    bar.appendChild(clear);
  }
  bar.scrollTop = defilement;
  if (!auClavier) return;
  const pastilles = [...bar.querySelectorAll<HTMLElement>(".tag-pill")];
  (pastilles.find((c) => c.textContent === visee) ?? pastilles[0]).focus();
}
