// Règles de style de index.html.
//
// On lit le texte brut de la page, comme contraste-encre-teintes-clair.test.ts :
// ce qui est verrouillé ici, ce sont des décisions de style, pas un rendu.
//  - Les ascenseurs suivent les jetons du thème ; le HUD du bureau distant n'a
//    pas de `backdrop-filter`, recalculé à chaque trame RDP en logiciel sous
//    WebKitGTK sans compositing.
//  - La croix d'onglet et les pastilles de tag atteignent les 24 px de
//    WCAG 2.5.8.
//  - La police régulière est préchargée, sans `font-display: block` qui
//    masquerait le texte en --mono jusqu'à 3 s.
//  - Un voyant de sonde périmé se voit comme tel.
//  - L'incrustation « connexion en cours » d'un bureau a son style.
//  - L'encre sur fond rouge plein tient l'AA dans les deux thèmes ; le code
//    d'une boîte se détache de son fond ; un état vide de boîte a son style ;
//    un bouton indisponible n'affiche pas le curseur d'attente.
import { describe, it, expect } from "vitest";
import indexHtml from "./index.html?raw";

const css = indexHtml.slice(indexHtml.indexOf("<style>"), indexHtml.indexOf("</style>"));

/** Corps de la première règle dont le sélecteur est exactement `sel`. */
function regle(sel: string): string {
  const echappe = sel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const m = css.match(new RegExp(`(?:^|[}\\s])${echappe}\\s*\\{([^}]*)\\}`));
  expect(m, `règle « ${sel} » introuvable`).not.toBeNull();
  return m![1];
}
const px = (corps: string, prop: string): number => Number(new RegExp(`(?:^|[;\\s])${prop}\\s*:\\s*(\\d+(?:\\.\\d+)?)px`).exec(corps)?.[1] ?? NaN);

describe("thème et mouvement", () => {
  it("les_ascenseurs_suivent_le_theme", () => {
    const regles = [...css.matchAll(/([^{}]*::-webkit-scrollbar[^{}]*)\{([^}]*)\}/g)];
    expect(regles.length).toBeGreaterThan(0);
    for (const [, sel, corps] of regles) {
      expect(corps, `couleur codée en dur dans « ${sel.trim()} »`).not.toMatch(/background\s*:\s*#/);
    }
    // Le jeton existe en sombre et il est redéfini dans les deux blocs clairs.
    const definitions = css.match(/--scroll-thumb\s*:/g) ?? [];
    expect(definitions.length).toBeGreaterThanOrEqual(3);
  });

  it("le_hud_du_bureau_ne_floute_pas_a_chaque_trame", () => {
    expect(regle(".rdp-hud")).not.toMatch(/backdrop-filter/);
  });
});

describe("cibles de pointage (WCAG 2.5.8)", () => {
  it("la_croix_d_onglet_fait_au_moins_24_px_et_se_voit_au_repos", () => {
    const croix = regle(".tab .close");
    expect(px(croix, "width")).toBeGreaterThanOrEqual(24);
    expect(px(croix, "height")).toBeGreaterThanOrEqual(24);
    // Une encre du thème, dont contraste-console.test.ts mesure le contraste :
    // une opacité la ramènerait sous 3:1.
    expect(croix).toMatch(/(?:^|[;\s])color: var\(--text-dim\)/);
    expect(croix).not.toMatch(/opacity/);
  });

  it("les_pastilles_de_tag_font_au_moins_24_px_de_haut", () => {
    expect(px(regle(".tag-pill"), "min-height")).toBeGreaterThanOrEqual(24);
  });
});

describe("polices", () => {
  it("la_police_reguliere_est_prechargee", () => {
    const tete = indexHtml.slice(0, indexHtml.indexOf("<style>"));
    expect(tete).toMatch(/<link rel="preload" href="\/fonts\/avash-mono-regular\.woff2" as="font" type="font\/woff2" crossorigin>/);
  });

  it("aucune_face_ne_masque_le_texte_en_attendant_la_police", () => {
    const faces = [...css.matchAll(/@font-face\s*\{([^}]*)\}/g)].map((m) => m[1]);
    // Deux graisses de la police du terminal, et la police de titre.
    expect(faces.length).toBe(3);
    for (const f of faces) expect(f).toMatch(/font-display:\s*swap/);
  });
});

describe("états visibles", () => {
  it("un_voyant_de_sonde_perime_a_son_style", () => {
    expect(css).toMatch(/\.dot\.stale\s*[,{]/);
  });

  it("l_incrustation_de_connexion_d_un_bureau_a_son_style", () => {
    expect(css).toMatch(/\.rdp-connexion\s*[,{]/);
  });
});

/** Les jetons d'un bloc de thème : sombre (`:root {`), clair système, clair forcé. */
function blocsDeTheme(): [string, string][] {
  const bloc = (re: RegExp): string => {
    const m = css.match(re);
    expect(m, `bloc ${re} introuvable`).not.toBeNull();
    return m![1];
  };
  return [
    ["sombre", bloc(/:root\s*\{([^}]*)\}/)],
    ["clair (système)", bloc(/:root:not\(\[data-theme="dark"\]\)\s*\{([^}]*)\}/)],
    ["clair (forcé)", bloc(/:root\[data-theme="light"\]\s*\{([^}]*)\}/)],
  ];
}

/** Valeur d'un jeton dans un bloc clair, sinon dans le sombre (base). */
function jeton(bloc: string, nom: string): string {
  const lire = (b: string) => new RegExp(`--${nom}\\s*:\\s*([^;]+);`).exec(b)?.[1].trim();
  const v = lire(bloc) ?? lire(blocsDeTheme()[0][1]);
  expect(v, `jeton --${nom} absent`).toBeDefined();
  return v!;
}

function luminance(hex: string): number {
  const h = hex.replace("#", "");
  const n = h.length === 3 ? [...h].map((c) => c + c).join("") : h;
  const [r, g, b] = [0, 2, 4].map((i) => {
    const c = parseInt(n.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contraste(a: string, b: string): number {
  const [l1, l2] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (l1 + 0.05) / (l2 + 0.05);
}

describe("encre sur fond rouge plein", () => {
  it("les_boutons_et_croix_destructifs_ecrivent_en_err_ink_sur_err", () => {
    for (const sel of [".btn-danger", ".ctx-item.danger:is(:hover, :focus-visible)", ".tab .close:hover", ".tb-close:hover"]) {
      const corps = regle(sel);
      expect(corps, sel).toMatch(/background\s*:\s*var\(--err\)/);
      expect(corps, sel).toMatch(/(?:^|[;\s])color\s*:\s*var\(--err-ink\)/);
    }
  });

  it("l_encre_sur_rouge_tient_4_5_pour_1_dans_chaque_theme", () => {
    for (const [nom, bloc] of blocsDeTheme()) {
      const ratio = contraste(jeton(bloc, "err-ink"), jeton(bloc, "err"));
      expect(ratio, `thème ${nom} : ${ratio.toFixed(2)}:1`).toBeGreaterThanOrEqual(4.5);
    }
  });
});

describe("boîtes", () => {
  it("le_code_d_une_boite_se_detache_du_fond_de_la_boite", () => {
    const fond = /background\s*:\s*var\(--([\w-]+)\)/.exec(regle(".modal code"))?.[1];
    expect(fond).toBeDefined();
    for (const [nom, bloc] of blocsDeTheme()) {
      expect(jeton(bloc, fond!), `thème ${nom}`).not.toBe(jeton(bloc, "panel"));
    }
  });

  it("l_etat_vide_d_une_liste_de_boite_a_le_style_des_autres", () => {
    const corps = regle(".modal .empty");
    expect(corps).toMatch(/color\s*:\s*var\(--text-dim\)/);
    expect(px(corps, "font-size")).toBe(12);
  });

  it("un_bouton_indisponible_n_affiche_pas_le_curseur_d_attente", () => {
    for (const [, sel, corps] of css.matchAll(/([^{}]*:disabled[^{}]*)\{([^}]*)\}/g)) {
      expect(corps, sel.trim()).not.toMatch(/cursor\s*:\s*progress/);
    }
    expect(regle(".btn-primary:disabled")).toMatch(/cursor\s*:\s*not-allowed/);
    expect(regle('.btn-primary[aria-busy="true"]')).toMatch(/cursor\s*:\s*progress/);
  });
});

// Ces mises en page se mesurent dans un vrai moteur ; ici, on garde les règles qui
// les tiennent.
describe("place comptée", () => {
  it("les_etiquettes_defilent_et_laissent_la_place_aux_dossiers", () => {
    const barre = regle(".tag-bar");
    expect(barre).toMatch(/max-height:/);
    expect(barre).toMatch(/overflow-y: auto/);
    expect(barre).toMatch(/flex: 0 1 auto/);
    expect(px(regle(".host-list"), "min-height")).toBeGreaterThanOrEqual(84);
  });

  it("le_chemin_cede_avant_le_nom_de_la_cible_et_jamais_protege", () => {
    const cede = (sel: string) => Number(/flex-shrink:\s*(\d+)/.exec(regle(sel))?.[1]);
    const base = cede(".chemin > :not(.fleche, .protege)");
    // Une fraction de pixel prise au nom y met des points de suspension.
    expect(cede(".chemin .badge") / base).toBeGreaterThanOrEqual(10000);
    // Une clé connue cède avant une mention à vérifier, celle d'un rebond comprise.
    expect(cede(".chemin .badge.connu") / cede(".chemin .badge")).toBeGreaterThanOrEqual(10000);
    expect(cede(".chemin :is(.depart, .maillon.rebond, .connu.rebond)") / cede(".chemin .badge.connu")).toBeGreaterThanOrEqual(10000);
    expect(regle(":is(.chemin, .send-targets) .protege")).toMatch(/flex: none/);
  });
});
