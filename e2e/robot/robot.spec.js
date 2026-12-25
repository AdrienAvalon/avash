// Un utilisateur imprévisible : des gestes tirés au hasard sur les hôtes, les
// dossiers et les fenêtres, joués par l'interface, et comparés après chacun à
// un modèle simple. Ce que l'essai affirme à chaque pas :
//   - `ssh -G` lit pour chaque hôte l'adresse, le port et le compte du modèle ;
//   - l'application et son tableau montrent ces hôtes, dans leurs dossiers, et
//     pas un de plus ;
//   - les lignes tenues à la main n'ont pas bougé d'un octet ;
//   - un geste refusé le dit et ne change rien ; un geste annulé rend le fichier
//     tel qu'il était ;
//   - aucune fenêtre ne reste ouverte, et l'écran reste cliquable.
// La graine et les derniers gestes paraissent dans l'échec : la même graine
// rejoue la même suite (ROBOT_GRAINE, ROBOT_GESTES).
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { userInfo } from "node:os";
import { exigerAtteignable } from "../clics.js";
import { findFolderRow, findHostRow, openCtx } from "../specs/helpers.js";
import { LIGNES_TEMOIN } from "./temoin.js";

const GRAINE = Number(process.env.ROBOT_GRAINE ?? Date.now() % 1_000_000);
const GESTES = Number(process.env.ROBOT_GESTES ?? 200);
const CONFIG = join(process.env.AVASH_E2E_SANDBOX, ".ssh", "config");
const TEMOINS = ["temoin-a", "temoin-b"];

/** Mulberry32 : assez pour tirer des gestes, et la même suite partout. */
let etat = GRAINE >>> 0;
function hasard() {
  etat = (etat + 0x6d2b79f5) >>> 0;
  let t = etat;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}
const entier = (n) => Math.floor(hasard() * n);
const tirer = (liste) => liste[entier(liste.length)];
const chance = (p) => hasard() < p;

// ---------- Le modèle ----------

/** alias → { addr, port, user, dossier } ; `user` null : le compte du poste. */
const hotes = new Map();
/** Les dossiers créés, que le registre garde même vides. */
const enregistres = new Set();
const journal = [];

const parents = (chemin) => chemin.split("/").map((_, i, t) => t.slice(0, i + 1).join("/"));
const ajouterDossier = (chemin) => { if (chemin) for (const p of parents(chemin)) enregistres.add(p); };
/** Ceux de l'écran : le registre, et ceux que seul un hôte cite. */
const tousLesDossiers = () => new Set([...enregistres, ...[...hotes.values()].filter((h) => h.dossier).flatMap((h) => parents(h.dossier))]);
const sousDossier = (d, racine) => d === racine || d.startsWith(`${racine}/`);

const NOMS = ["web", "db", "cache", "mail", "bastion", "API", "srv_1", "ns.exemple", "très-long-nom-d-hote-qui-deborde-de-sa-colonne", "été", "x"];
const DOSSIERS = ["prod", "labo", "Équipe réseau", "magasins", "a", "prod-bis"];
const COMPTES = ["root", "admin", "jean.dupont", "svc_app", null];
const nouvelAlias = () => `${tirer(NOMS)}-${entier(40)}`;
const nouvelleAdresse = () => tirer([`10.0.${entier(250)}.${1 + entier(250)}`, `h${entier(99)}.exemple.org`, `2001:db8::${1 + entier(99)}`]);
const nouveauPort = () => tirer([22, 22, 2222, 1 + entier(65535)]);

// ---------- Lire ce qui est ----------

const lire = () => readFileSync(CONFIG, "utf8");
const natif = (commande, args) => browser.execute((c, a) => window.__TAURI_INTERNALS__.invoke(c, a), commande, args);

function selonSsh(alias) {
  const sortie = execFileSync("ssh", ["-T", "-G", "-F", CONFIG, "--", alias], { encoding: "utf8" });
  const v = (cle) => sortie.match(new RegExp(`^${cle} (.*)$`, "m"))?.[1];
  return { addr: v("hostname"), port: Number(v("port")), user: v("user") };
}

const modele = () => Object.fromEntries([...hotes].sort(([a], [b]) => (a < b ? -1 : 1))
  .map(([alias, h]) => [alias, `${h.addr} ${h.port} ${h.user ?? "-"} [${h.dossier}]`]));

async function selonAvash() {
  const lus = (await natif("list_hosts")).filter((h) => !TEMOINS.includes(h.alias));
  return Object.fromEntries(lus.sort((a, b) => (a.alias < b.alias ? -1 : 1))
    .map((h) => [h.alias, `${h.hostname ?? h.alias} ${h.port ?? 22} ${h.user ?? "-"} [${h.folder ?? ""}]`]));
}

const pageVue = () => browser.execute(() => ({
  tableau: [...document.querySelectorAll("#hotes-corps tr[data-cle^='ssh:']")].map((r) => r.dataset.cle.slice(4)).sort(),
  racines: [...document.querySelectorAll("#host-list [data-cle^='dossier:']")].map((r) => r.dataset.cle.slice(8)).filter((d) => !d.includes("/")).sort(),
  ouvertes: [...document.querySelectorAll(":is(.modal-backdrop, .palette-backdrop, .ctx-menu).open")].map((m) => m.id),
}));

/** Tout ce qui doit être vrai entre deux gestes. */
async function verifier() {
  const voulu = modele();
  const attendu = JSON.stringify(voulu);
  let lu = "";
  // La liste se relit après l'écriture : on lui laisse le temps, pas le choix.
  await browser.waitUntil(async () => (lu = JSON.stringify(await selonAvash())) === attendu, { timeout: 8000, interval: 100 })
    .catch(() => { throw new Error(`Avash lit autre chose que le modèle\n  voulu ${attendu}\n  lu    ${lu}`); });
  for (const [alias, h] of hotes) {
    const s = selonSsh(alias);
    if (s.addr !== h.addr || s.port !== h.port || s.user !== (h.user ?? userInfo().username)) {
      throw new Error(`ssh lit « ${alias} » autrement : ${JSON.stringify(s)} au lieu de ${JSON.stringify(h)}`);
    }
  }
  const lignes = lire().split("\n");
  let i = -1;
  for (const l of LIGNES_TEMOIN) {
    const j = lignes.indexOf(l, i + 1);
    if (j < 0) throw new Error(`ligne tenue à la main perdue, changée ou déplacée : ${JSON.stringify(l)}`);
    i = j;
  }
  const temoins = selonSsh("temoin-b");
  if (temoins.addr !== "10.99.0.1") throw new Error(`le bloc à deux noms ne se lit plus : ${JSON.stringify(temoins)}`);
  const rangement = JSON.stringify([...enregistres].sort());
  const connus = JSON.stringify((await natif("folders_list")).sort());
  if (connus !== rangement) throw new Error(`les dossiers ne sont pas ceux du modèle\n  voulu ${rangement}\n  lu    ${connus}`);
  const noms = JSON.stringify([...hotes.keys(), ...TEMOINS].sort());
  const racines = JSON.stringify([...tousLesDossiers()].filter((d) => !d.includes("/")).sort());
  let vue;
  await browser.waitUntil(async () => {
    vue = await pageVue();
    return vue.ouvertes.length === 0 && JSON.stringify(vue.tableau) === noms && JSON.stringify(vue.racines) === racines;
  }, { timeout: 8000, interval: 100 })
    .catch(() => { throw new Error(`l'écran ne suit pas\n  voulu ${noms} ${racines}\n  vu    ${JSON.stringify(vue)}`); });
  await exigerAtteignable(await $("#hotes-nouveau"));
}

// ---------- Agir ----------

const auMenu = async (menu, acte) => {
  const e = await $(`#${menu} [data-act="${acte}"]`);
  await e.waitForDisplayed({ timeout: 5000 });
  await e.click();
};
const saisir = (champs) => browser.execute((c) => {
  for (const [id, v] of Object.entries(c)) document.getElementById(id).value = v;
}, champs);
const fermee = (id, delai = 8000) => $(`#${id}`).waitForDisplayed({ reverse: true, timeout: delai });
const echap = () => browser.keys("Escape");
const retirerAvis = () => browser.execute(() => document.querySelectorAll("#toasts .toast").forEach((t) => t.click()));

/** Valide la fiche ; rend vrai si elle s'est fermée, faux si elle a dit non. */
async function validerFiche() {
  await $("#e-submit").click();
  let refus = "";
  await browser.waitUntil(async () => {
    const v = await browser.execute(() => ({
      ouverte: document.getElementById("edit-modal").classList.contains("open"),
      erreur: document.getElementById("e-error").hidden ? "" : document.getElementById("e-error").textContent,
    }));
    refus = v.erreur;
    return !v.ouverte || v.erreur !== "";
  }, { timeout: 10000, timeoutMsg: "la fiche ne se ferme pas et ne dit rien" });
  if (!refus) return true;
  journal.push(`  refusé : ${refus}`);
  await $("#e-cancel").click();
  await fermee("edit-modal");
  return false;
}

/** Répond à la question : oui, ou non une fois sur cinq. */
async function repondre() {
  await $("#confirm-modal").waitForDisplayed({ timeout: 5000 });
  const oui = !chance(0.2);
  await $(oui ? "#confirm-ok" : "#confirm-cancel").click();
  await fermee("confirm-modal");
  if (!oui) journal.push("  annulé à la question");
  return oui;
}

/** Une fois sur trois, défait la dernière opération ; rend vrai si c'est fait. */
async function defaire(avant) {
  const bouton = await $("#toasts .avis-action");
  await bouton.waitForDisplayed({ timeout: 8000 });
  if (!chance(0.33)) return false;
  await bouton.click();
  await browser.waitUntil(async () => lire() === avant, { timeout: 8000, timeoutMsg: "« Annuler » n'a pas rendu le fichier à l'octet près" });
  journal.push("  défait");
  return true;
}

const ouvrirDossier = async (chemin) => {
  // Un dossier se vise par son dernier nom : deux homonymes se confondraient.
  await openCtx(await findFolderRow(chemin.split("/").pop()));
};
const visables = () => {
  const compte = new Map();
  const tous = tousLesDossiers();
  for (const d of tous) { const f = d.split("/").pop(); compte.set(f, (compte.get(f) ?? 0) + 1); }
  return [...tous].filter((d) => compte.get(d.split("/").pop()) === 1);
};

const GESTES_POSSIBLES = {
  async creer() {
    const dossier = chance(0.5) && visables().length ? tirer(visables()) : "";
    const alias = nouvelAlias();
    const h = { addr: nouvelleAdresse(), port: nouveauPort(), user: tirer(COMPTES), dossier };
    journal.push(`créer ${alias} ${JSON.stringify(h)}`);
    if (dossier) { await ouvrirDossier(dossier); await auMenu("folder-context", "host"); } else await $("#hotes-nouveau").click();
    await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
    await saisir({ "e-alias": alias, "e-addr": h.addr, "e-port": String(h.port), "e-user": h.user ?? "" });
    if (await validerFiche()) {
      if (hotes.has(alias)) throw new Error(`« ${alias} » existait déjà et a été accepté`);
      hotes.set(alias, h);
      ajouterDossier(dossier);
    } else if (!hotes.has(alias)) throw new Error("création refusée sans raison connue du modèle");
  },

  async modifier() {
    const ancien = tirer([...hotes.keys()]);
    const h = { ...hotes.get(ancien) };
    let alias = ancien;
    if (chance(0.4)) alias = nouvelAlias();
    if (chance(0.5)) h.addr = nouvelleAdresse();
    if (chance(0.5)) h.port = nouveauPort();
    if (chance(0.5)) h.user = tirer(COMPTES);
    journal.push(`modifier ${ancien} → ${alias} ${JSON.stringify(h)}`);
    await openCtx(await findHostRow(ancien));
    await auMenu("host-context", "edit");
    await $("#edit-modal").waitForDisplayed({ timeout: 5000 });
    expect(await $("#e-alias").getValue()).toBe(ancien);
    await saisir({ "e-alias": alias, "e-addr": h.addr, "e-port": String(h.port), "e-user": h.user ?? "" });
    const avant = lire();
    if (!(await validerFiche())) {
      if (alias === ancien || !hotes.has(alias)) throw new Error("modification refusée sans raison connue du modèle");
      return;
    }
    if (alias !== ancien && hotes.has(alias)) throw new Error(`« ${alias} » existait déjà et a été accepté`);
    if (alias !== ancien && await defaire(avant)) return;
    hotes.delete(ancien);
    hotes.set(alias, h);
  },

  async supprimer() {
    const alias = tirer([...hotes.keys()]);
    journal.push(`supprimer ${alias}`);
    const avant = lire();
    await openCtx(await findHostRow(alias));
    await auMenu("host-context", "delete");
    if (!(await repondre())) return;
    if (!(await defaire(avant))) hotes.delete(alias);
  },

  async ranger() {
    const alias = tirer([...hotes.keys()]);
    const neuf = chance(0.4);
    const vers = neuf ? `${tirer(DOSSIERS)}/${tirer(DOSSIERS)}` : tirer(["", ...tousLesDossiers()]);
    journal.push(`ranger ${alias} dans « ${vers} »`);
    const avant = lire();
    await openCtx(await findHostRow(alias));
    await auMenu("host-context", "move");
    await $("#move-modal").waitForDisplayed({ timeout: 5000 });
    if (neuf) {
      await $("#move-new").setValue(vers);
      await $("#move-submit").click();
    } else {
      const libelle = vers || "↖ Racine";
      const ligne = await $$("#move-list .move-row").find(async (r) => (await r.getProperty("textContent")) === libelle);
      if (!ligne) {
        // La place actuelle s'écrit autrement, et ne se choisit pas.
        if (hotes.get(alias).dossier !== vers) throw new Error(`« ${libelle} » n'est pas proposé`);
        journal.push("  déjà là");
        await $("#move-cancel").click();
        await fermee("move-modal");
        return;
      }
      await ligne.click();
    }
    await fermee("move-modal");
    if (hotes.get(alias).dossier === vers) return;
    if (await defaire(avant)) return;
    hotes.get(alias).dossier = vers;
    ajouterDossier(vers);
  },

  async creerDossier() {
    const nom = tirer(DOSSIERS);
    const parent = chance(0.5) && visables().length ? tirer(visables()) : "";
    const chemin = parent ? `${parent}/${nom}` : nom;
    if (chemin.split("/").length > 4) return;
    journal.push(`créer le dossier ${chemin}`);
    if (parent) { await ouvrirDossier(parent); await auMenu("folder-context", "new"); } else await $("#new-folder-btn").click();
    await $("#ask-modal").waitForDisplayed({ timeout: 5000 });
    if (chance(0.2)) { await echap(); await fermee("ask-modal"); journal.push("  Échap"); return; }
    await $("#ask-input").setValue(nom);
    await $("#ask-submit").click();
    await fermee("ask-modal");
    ajouterDossier(chemin);
  },

  async renommerDossier() {
    if (!visables().length) return;
    const de = tirer(visables());
    const parent = de.includes("/") ? `${de.slice(0, de.lastIndexOf("/"))}/` : "";
    const vers = `${parent}${tirer(DOSSIERS)}`;
    journal.push(`renommer le dossier ${de} en ${vers}`);
    await ouvrirDossier(de);
    await auMenu("folder-context", "rename");
    await $("#ask-modal").waitForDisplayed({ timeout: 5000 });
    await $("#ask-input").setValue(vers.split("/").pop());
    await $("#ask-submit").click();
    await fermee("ask-modal");
    if (vers === de) return;
    if (tousLesDossiers().has(vers)) {
      await browser.waitUntil(async () => (await $$("#toasts .toast.erreur").length) > 0, { timeout: 5000, timeoutMsg: "le nom pris ne se dit pas" });
      journal.push("  refusé : le nom est pris");
      return;
    }
    const suivre = (d) => (sousDossier(d, de) ? vers + d.slice(de.length) : d);
    for (const d of [...enregistres]) if (sousDossier(d, de)) { enregistres.delete(d); enregistres.add(suivre(d)); }
    ajouterDossier(vers);
    for (const h of hotes.values()) h.dossier = suivre(h.dossier);
  },

  async supprimerDossier() {
    if (!visables().length) return;
    const chemin = tirer(visables());
    const avecHotes = chance(0.4);
    journal.push(`supprimer le dossier ${chemin}${avecHotes ? " et ses hôtes" : ""}`);
    const avant = lire();
    await ouvrirDossier(chemin);
    await auMenu("folder-context", avecHotes ? "delete-all" : "delete");
    if (!(await repondre())) return;
    if (await defaire(avant)) return;
    for (const d of [...enregistres]) if (sousDossier(d, chemin)) enregistres.delete(d);
    for (const [alias, h] of [...hotes]) {
      if (!sousDossier(h.dossier, chemin)) continue;
      if (avecHotes) hotes.delete(alias);
      else h.dossier = "";
    }
  },

  async chercher() {
    const mot = tirer(["web", "zzz", "10.0", "été", "  "]);
    journal.push(`chercher « ${mot} »`);
    await $("#hotes-q").setValue(mot);
    await browser.pause(250);
    await $("#hotes-q").click();
    await echap();
    await browser.waitUntil(async () => (await $("#hotes-q").getValue()) === "", { timeout: 5000, timeoutMsg: "Échap ne vide pas la recherche" });
  },

  async fenetre() {
    const [bouton, id] = tirer([["keys-btn", "keys-modal"], ["tunnels-btn", "tunnels-modal"], ["snippets-btn", "snippets-modal"], ["import-btn", "import-modal"], ["parametres-btn", "parametres-modal"], ["palette-btn", "palette"], ["hotes-nouveau", "edit-modal"]]);
    journal.push(`ouvrir et refermer ${id}`);
    await $(`#${bouton}`).click();
    await $(`#${id}`).waitForDisplayed({ timeout: 5000 });
    await browser.pause(entier(120));
    await echap();
    await fermee(id);
  },

  async taille() {
    const [l, h] = tirer([[640, 480], [900, 600], [1180, 760], [1600, 1000]]);
    journal.push(`fenêtre à ${l}×${h}`);
    await browser.setWindowSize(l, h);
  },

  async theme() {
    journal.push("changer de thème");
    await $("#theme-toggle").click();
  },
};
const POIDS = { creer: 5, modifier: 5, supprimer: 2, ranger: 4, creerDossier: 3, renommerDossier: 2, supprimerDossier: 1, chercher: 2, fenetre: 3, taille: 1, theme: 1 };
// ROBOT_SEULEMENT=ranger,taille : insister sur quelques gestes.
const SEULEMENT = process.env.ROBOT_SEULEMENT?.split(",");
const URNE = Object.entries(POIDS).flatMap(([nom, n]) => (!SEULEMENT || SEULEMENT.includes(nom) ? Array(n).fill(nom) : []));

describe("Robot", () => {
  it(`joue ${GESTES} gestes au hasard sans rien perdre (graine ${GRAINE})`, async () => {
    console.log(`robot : graine ${GRAINE}, ${GESTES} gestes`);
    for (const h of await natif("list_hosts")) {
      if (!TEMOINS.includes(h.alias)) hotes.set(h.alias, { addr: h.hostname, port: h.port ?? 22, user: h.user, dossier: h.folder ?? "" });
    }
    for (const d of await natif("folders_list")) ajouterDossier(d);
    // Ce que la page reçoit vraiment, pour qu'un geste sans effet s'explique.
    await browser.execute(() => {
      window.__recus = [];
      const nommer = (c) => (c instanceof Element ? `${c.tagName.toLowerCase()}${c.id ? `#${c.id}` : ""} « ${(c.textContent ?? "").slice(0, 24)} »` : "document");
      const noter = (quoi) => {
        const m = document.querySelector(".modal-backdrop.open .modal");
        const ou = m ? ` [fenêtre ${m.scrollTop}/${m.scrollHeight}/${m.clientHeight}, haut ${Math.round(m.getBoundingClientRect().top)}, avis ${document.documentElement.style.getPropertyValue("--avis") || 0}]` : "";
        window.__recus.push(`${Math.round(performance.now())} ${quoi}${ou}`);
        if (window.__recus.length > 24) window.__recus.shift();
      };
      for (const type of ["pointerdown", "pointerup", "click", "submit", "scroll", "focusin", "resize"]) {
        window.addEventListener(type, (e) => noter(`${type} ${nommer(e.target)}${e.clientX === undefined ? "" : ` (${e.clientX},${e.clientY})`}`), true);
      }
      new MutationObserver((l) => noter(`avis ${l.map((x) => `+${x.addedNodes.length} -${x.removedNodes.length}`).join(" ")}`)).observe(document.getElementById("toasts"), { childList: true });
    });
    const joues = {};
    for (let n = 1; n <= GESTES; n++) {
      let nom = tirer(URNE);
      if (hotes.size < 3) nom = "creer";
      journal.push(`${n}. ${nom}`);
      try {
        await verifier();
        await GESTES_POSSIBLES[nom]();
        await verifier();
        if (chance(0.5)) await retirerAvis();
      } catch (e) {
        const vue = await pageVue().catch(() => null);
        const avis = await browser.execute(() => document.getElementById("toasts").textContent).catch(() => "");
        const recus = await browser.execute(() => window.__recus).catch(() => []);
        throw new Error(`geste ${n} (${nom}), graine ${GRAINE} : ${e.message}\nderniers gestes :\n${journal.slice(-24).join("\n")}\npage : ${JSON.stringify(vue)}\navis : ${avis}\nreçus par la page :\n${recus.join("\n")}\n--- ~/.ssh/config\n${lire()}`, { cause: e });
      }
      joues[nom] = (joues[nom] ?? 0) + 1;
    }
    console.log(`robot : ${GESTES} gestes sans écart, ${hotes.size} hôtes et ${tousLesDossiers().size} dossiers à la fin ; ${JSON.stringify(joues)}`);
  });
});
