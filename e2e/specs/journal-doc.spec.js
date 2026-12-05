// « Générer une doc » (journal de session, phase 2, 28 novembre 2026) sur la
// session SSH réelle : une commande, une faute de frappe suivie de sa
// correction, un mot de passe tapé sans écho à l'invite de `read -s`, un
// repère posé par Ctrl+Maj+M, puis la procédure et la doc client tirées du
// journal. Depuis les décisions du 30 novembre 2026, la procédure garde par
// défaut tout, dans l'ordre (faute comprise) et le mot de passe en clair ;
// la doc client reste nettoyée et sans mot de passe ; aucune mention par
// défaut (le premier scénario choisit la Diffusion Restreinte pour voir son
// timbre). La matrice des shells, en fin de fichier, rejoue l'intervention
// sous bash, zsh et fish.
//
// La boîte native du dossier, qu'aucun pilote ne conduit, est remplacée par
// le dossier du bac à sable que désigne AVASH_E2E_DOSSIER_DOC (wdio.conf.js,
// SECURITY.md) ; l'audit, qui passe toujours par sa boîte, n'est pas joué
// ici (ses garanties sont celles des tests de commands/journal_doc.rs).
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { EMBARQUE } from "../wdio.conf.js";
import { attendreSessionLive, attendreShellCalme, doubleCliquerHote, ecouterSortiePty, fermerOngletActif, sortiePty, taperDansLeTerminal } from "./helpers.js";
import { aRenduLaMain, lignesDe } from "./retour-shell.js";

const DOCUMENTS = join(process.env.AVASH_E2E_SANDBOX, "documents-e2e");
// Un marqueur unique, sans deux caractères identiques consécutifs : la frappe
// synthétique en perd parfois un (voir enregistrement.spec.js). Tout ce qui
// est tapé dans ce scénario suit la même règle.
const marqueur = (base) => `${base}-${String(Date.now()).replace(/(.)(?=\1)/g, "$1x")}`;
// Le titre du repère, saisi dans un champ ordinaire.
const TITRE_REPERE = "Étape de contrôle";

/** Les lignes telles qu'un terminal les montre (voir journal-commandes.spec.js),
 *  écrites depuis le caractère `depuis` de ce que les terminaux ont écrit. */
async function lignesAffichees(depuis = 0) {
  return lignesDe(await browser.execute((d) => (window.__sortiePty ?? "").slice(d), depuis));
}

/** Attend que le shell ait rendu la main après une ligne tapée à partir du
 *  caractère `depuis` de la sortie (relevé AVANT la frappe) : il a annoncé
 *  la fin de la commande (OSC 133) ou affiché son invite (retour-shell.js),
 *  et plus rien n'arrive. Rend le temps attendu, en millisecondes.
 *
 *  Ticket #181 : les scénarios attendaient « la sortie a grandi de plus que
 *  la ligne tapée, puis ne bouge plus pendant 800 ms ». Or l'écho de la
 *  ligne (coloré par fish ou PSReadLine) dépasse à lui seul cette longueur :
 *  l'attente n'exigeait rien de la commande, et tout silence de 800 ms avant
 *  sa réponse passait pour le calme. Après la faute `ehco …`, la ligne
 *  suivante (`echo juste-…`, puis Entrée) partait donc parfois pendant que
 *  le shell cherchait encore la commande (`command-not-found` d'Ubuntu sous
 *  fish, les modules du poste sous PowerShell 5.1). Tapée en avance, elle
 *  sortait des documents : rangée dans « Secrets saisis » comme saisie sans
 *  écho, ou fondue dans la sortie de la commande précédente (rejoué en
 *  local en ralentissant la commande introuvable). Dix échecs relevés du
 *  2 au 3 décembre 2026, tous sur cette ligne : sept sous PowerShell, trois
 *  sous fish. */
async function attendreRetourDuShell(depuis, quoi) {
  const debut = Date.now();
  let avant = -1;
  try {
    await browser.waitUntil(async () => {
      const brut = String(await browser.execute((d) => (window.__sortiePty ?? "").slice(d), depuis));
      const calme = brut.length === avant;
      avant = brut.length;
      return calme && aRenduLaMain(brut);
      // Le même calme qu'avant (800 ms) : la condition s'y ajoute, elle ne
      // le raccourcit pas.
    }, { timeout: 30000, interval: 800 });
  } catch {
    throw new Error(`« ${quoi} » : le shell n'a pas rendu la main ; le terminal montre : ${JSON.stringify((await lignesAffichees(depuis)).slice(-8))}`);
  }
  return Date.now() - debut;
}

/** Tape une ligne entière et l'envoie ; quand `attendu` est donné, vérifie
 *  que le terminal l'affiche seul sur une ligne ; puis attend que le shell
 *  ait rendu la main. Rend le temps de cette dernière attente. */
async function executer(ligne, attendu) {
  const depuis = await browser.execute(() => (window.__sortiePty ?? "").length);
  if (attendu === undefined) {
    await taperSansDoublon(ligne);
    await browser.keys("Enter");
  } else {
    await commande(ligne, attendu);
  }
  return attendreRetourDuShell(depuis, ligne);
}

/** Tape une ligne, l'envoie, et attend que le terminal affiche `attendu`
 *  seul sur une ligne (le résultat, pas l'écho de la commande). */
async function commande(ligne, attendu) {
  // Seulement ce qui s'affiche après la frappe : la sortie de tous les
  // onglets s'accumule, et le « pret » de la session du premier scénario
  // satisfaisait aussitôt l'attente du second. La commande suivante partait
  // alors avant la fin de celle-ci, en avance sur son écho, et le repérage
  // des secrets la retirait à juste titre (fermé par défaut ; PR #136,
  // bout en bout Windows, diagnostiqué par la sortie brute de l'onglet).
  const depuis = await browser.execute(() => (window.__sortiePty ?? "").length);
  await taperDansLeTerminal(ligne);
  await browser.keys("Enter");
  try {
    await browser.waitUntil(async () => (await lignesAffichees(depuis)).includes(attendu), { timeout: 10000 });
  } catch {
    throw new Error(`« ${ligne} » n'a pas affiché « ${attendu} » ; le terminal montre : ${JSON.stringify((await lignesAffichees(depuis)).slice(-8))}`);
  }
}

/** Le contenu d'un fichier, ou `null` s'il n'existe pas (encore) : lu
 *  directement, sans test d'existence préalable entre lequel et la lecture
 *  l'application pourrait écrire (CodeQL, js/file-system-race). */
function lireSiPresent(p) {
  try {
    return readFileSync(p, "utf8");
  } catch (e) {
    if (e.code === "ENOENT") return null;
    throw e;
  }
}

/** Tous les fichiers sous `dir`, chemin et contenu. */
function fichiersSous(dir) {
  let entrees;
  try {
    entrees = readdirSync(dir, { withFileTypes: true });
  } catch (e) {
    if (e.code === "ENOENT") return [];
    throw e;
  }
  return entrees.flatMap((e) => {
    const p = join(dir, e.name);
    return e.isDirectory() ? fichiersSous(p) : [{ chemin: p, contenu: lireSiPresent(p) ?? "" }];
  });
}

/** Le dossier d'un document (`…-procedure`, `…-client`) et son `.md`. */
function documentEcrit(suffixe) {
  const dossier = readdirSync(DOCUMENTS).find((n) => n.endsWith(`-${suffixe}`));
  if (!dossier) return null;
  return { dossier: join(DOCUMENTS, dossier), md: lireSiPresent(join(DOCUMENTS, dossier, `${dossier}.md`)) };
}

// Les notifications, gardées après leur disparition : une génération refusée
// le dit par l'une d'elles et par l'état de la fenêtre.
async function retenirLesNotifications() {
  await browser.execute(() => {
    if (window.__toastsVus) return;
    window.__toastsVus = [];
    const zone = document.getElementById("toasts");
    new MutationObserver(() => {
      for (const t of zone.querySelectorAll(".toast")) {
        if (!window.__toastsVus.includes(t.textContent)) window.__toastsVus.push(t.textContent);
      }
    }).observe(zone, { childList: true, subtree: true, characterData: true });
  });
}
async function constat() {
  const toasts = await browser.execute(() => window.__toastsVus ?? []);
  const etat = await browser.execute(() => document.getElementById("jdoc-etat")?.textContent ?? "");
  return `notifications : ${JSON.stringify(toasts)} ; état de la fenêtre : ${JSON.stringify(etat)} ; `
    + `documents : ${JSON.stringify(fichiersSous(DOCUMENTS).map((f) => f.chemin))}`;
}

/** Choisit la mention de protection. Le serveur WebDriver embarqué (Windows,
 *  macOS) ne transmet pas le choix d'une option d'un `<select>` : la valeur
 *  restait « aucune », et la procédure sortait sans le timbre choisi
 *  (premier passage Windows de la 0.18.1). La page lit la valeur au moment
 *  de générer ; l'événement `change` est celui d'un choix à la souris. */
async function choisirProtection(valeur) {
  await browser.execute((v) => {
    const liste = document.getElementById("jdoc-protection");
    liste.value = v;
    liste.dispatchEvent(new Event("change", { bubbles: true }));
  }, valeur);
  const lue = await browser.execute(() => document.getElementById("jdoc-protection").value);
  if (lue !== valeur) throw new Error(`mention « ${valeur} » non choisie : ${lue}`);
}

async function palette(recherche) {
  await browser.keys(["Control", "Shift", "k"]);
  const input = await $("#palette-input");
  await input.waitForDisplayed({ timeout: 5000 });
  await input.setValue(recherche);
  await browser.waitUntil(async () => (await $$("#palette-results .item")).length > 0, { timeout: 5000 });
  const [premier] = await $$("#palette-results .item");
  const nom = await premier.getText();
  if (!nom.toLowerCase().includes(recherche.toLowerCase())) {
    throw new Error(`palette : « ${recherche} » donne d'abord « ${nom} »`);
  }
  await premier.click();
}

/** Écarte les avis empilés en bas à droite (« Repère posé », document
 *  écrit…), là où sont les boutons « Générer » et « Générer la doc client » :
 *  sur une machine lente (la chaîne Linux, PR #136), ils y sont encore au
 *  clic, qui tombait dessus (« element click intercepted »). Un utilisateur
 *  les écarte d'un clic ; le scénario les retire, ils restent comptés par
 *  retenirLesNotifications. */
async function ecarterLesAvis() {
  await browser.execute(() => document.querySelectorAll("#toasts .toast").forEach((t) => t.remove()));
}

/** Clique un bouton du bas de la fenêtre une fois les avis écartés. */
async function cliquerEnBas(selecteur) {
  await ecarterLesAvis();
  await $(selecteur).click();
}

describe("Générer une doc (SSH)", () => {
  // Un scénario qui échoue fenêtre ouverte ne doit pas faire échouer le
  // suivant sur la liste des hôtes qu'elle couvre (PR #136 : le second
  // scénario ne trouvait plus « test-ssh » à double-cliquer).
  afterEach(async () => {
    for (const id of ["jdoc-relecture-modal", "jdoc-modal", "journal-modal"]) {
      if (await browser.execute((i) => document.getElementById(i)?.classList.contains("open") ?? false, id)) {
        await browser.keys("Escape");
        await browser.waitUntil(
          () => browser.execute((i) => !document.getElementById(i)?.classList.contains("open"), id),
          { timeout: 5000, timeoutMsg: `${id} reste ouverte après Échap` },
        );
      }
    }
    await ecarterLesAvis();
  });

  it("tire du journal une procédure et une doc client sans mot de passe ni faute, avec le repère et le timbre", async () => {
    await ecouterSortiePty();
    await retenirLesNotifications();
    await doubleCliquerHote("test-ssh");
    await attendreSessionLive();
    await attendreShellCalme();

    // Un bash sans fichier de démarrage, le même partout (fish en local, bash
    // sur la chaîne Linux, bash de Git sous Windows) : `HOME=/` écarte le
    // ~/.bashrc de l'utilisateur sans `--norc`, dont les deux tirets se
    // perdraient à la frappe. Les marqueurs OSC 133 donnent le code de
    // retour, sans lequel le nettoyage ne sait pas qu'une commande a échoué
    // ni qu'elle est une faute corrigée : `C` (PS0, bash 4.4 et plus) quand la
    // commande part, `D;code` à l'invite suivante. Sans `C`, le code arrivait
    // avant que le capteur n'ait lu la commande et se perdait (vu au premier
    // essai de ce scénario). `$[7*19]` écrit 133 sans deux chiffres
    // identiques à la suite.
    await taperDansLeTerminal("exec env HOME=/ bash");
    await browser.keys("Enter");
    await attendreShellCalme();
    await commande("PS0='\\e]$[7*19];C\\a'; PS1='\\[\\e]$[7*19];D;$?\\a\\]> '; echo pret", "pret");

    const vue = marqueur("vue");
    await commande(`echo ${vue}`, vue);

    // Le repère ouvre l'étape suivante.
    await browser.keys(["Control", "Shift", "m"]);
    const titre = await $("#ask-input");
    await titre.waitForDisplayed({ timeout: 5000 });
    await titre.setValue(TITRE_REPERE);
    await $("#ask-submit").click();
    await $("#ask-modal").waitForDisplayed({ reverse: true, timeout: 5000 });
    await browser.waitUntil(
      () => browser.execute(() => (window.__toastsVus ?? []).some((t) => t.includes("Repère posé"))),
      { timeout: 5000, timeoutMsg: "le repère n'a pas été posé" },
    );

    // Une faute de frappe (127), puis la commande juste : distance 2.
    const juste = marqueur("juste");
    await executer(`ehco ${juste}`);
    await commande(`echo ${juste}`, juste);

    // Un mot de passe tapé sans écho, à une invite « Password: ». Les deux
    // « s » de l'invite sont tapés séparés par un guillemet (règle de frappe
    // ci-dessus) ; bash les recolle. La longueur relue dit que rien ne s'est
    // perdu : un témoin amputé rendrait le contrôle d'absence sans objet.
    const temoin = marqueur("Temoin-Mdp");
    const avantInvite = await browser.execute(() => (window.__sortiePty ?? "").length);
    await taperDansLeTerminal("read -s -p Pas\"sword: \" x");
    await browser.keys("Enter");
    try {
      await browser.waitUntil(async () => (await lignesAffichees(avantInvite)).some((l) => l.endsWith("Password:")), { timeout: 10000 });
    } catch {
      throw new Error(`l'invite « Password: » n'est pas venue ; le terminal montre : ${JSON.stringify((await lignesAffichees(avantInvite)).slice(-8))}`);
    }
    await browser.pause(300);
    await taperDansLeTerminal(temoin);
    await browser.keys("Enter");
    await commande("echo lu-${#x}", `lu-${temoin.length}`);
    expect(await sortiePty()).not.toContain(temoin);

    // L'onglet fermé, la session finit « intacte », verdicts écrits.
    await fermerOngletActif({ vivant: true });

    // La faute est bien dans le journal, hors de toute plage secrète : le
    // journal des commandes, qui lit les mêmes sessions, la montre. Son
    // absence des documents tient donc au nettoyage, et à rien d'autre.
    await palette("Journal des commandes");
    let journalLu = "";
    try {
      await browser.waitUntil(async () => {
        journalLu = await browser.execute(() => document.getElementById("journal-liste").textContent);
        return journalLu.includes(`ehco ${juste}`) && journalLu.includes(`echo ${juste}`);
      }, { timeout: 10000 });
    } catch {
      throw new Error(`la faute et sa correction ne sont pas dans le journal des commandes : ${JSON.stringify(journalLu)}`);
    }
    expect(journalLu).not.toContain(temoin);
    await browser.keys("Escape");
    await browser.waitUntil(
      () => browser.execute(() => !document.getElementById("journal-modal").classList.contains("open")),
      { timeout: 5000, timeoutMsg: "Échap n'a pas fermé le journal des commandes" },
    );

    await palette("Générer une doc");
    await $("#jdoc-modal.open").waitForDisplayed({ timeout: 5000 });
    await browser.waitUntil(async () => (await $$("#jdoc-sessions input[type=checkbox]")).length > 0,
      { timeout: 10000, timeoutMsg: `aucune session du jour dans la fenêtre ; ${await constat()}` });
    const cocher = async (id, oui) => {
      const c = await $(`#${id}`);
      if ((await c.isSelected()) !== oui) await c.click();
    };
    await cocher("jdoc-procedure", true);
    await cocher("jdoc-client", true);
    await cocher("jdoc-audit", false);
    // La Diffusion Restreinte, choisie : plus posée par défaut.
    await choisirProtection("diffusion_restreinte");
    await cliquerEnBas("#jdoc-generer");

    // La relecture de la doc client : secrets déjà masqués, repère compris.
    await $("#jdoc-relecture-modal.open").waitForDisplayed({ timeout: 15000, timeoutMsg: `la relecture n'est pas venue ; ${await constat()}` });
    const relu = await browser.execute(() => document.getElementById("jdoc-relecture-liste").textContent);
    expect(relu).not.toContain(temoin);
    expect(relu).toContain(TITRE_REPERE);
    await cliquerEnBas("#jdoc-relecture-ok");

    try {
      await browser.waitUntil(() => documentEcrit("procedure")?.md && documentEcrit("client")?.md, { timeout: 15000 });
    } catch {
      throw new Error(`les deux documents ne sont pas écrits ; ${await constat()}`);
    }
    const procedure = documentEcrit("procedure");
    const client = documentEcrit("client");

    // Aucun fichier de la doc client ne porte le mot de passe, images
    // comprises ; la procédure, par défaut, l'a en clair (30 novembre 2026).
    for (const f of fichiersSous(client.dossier)) expect(f.contenu).not.toContain(temoin);
    expect(procedure.md).toContain(temoin);
    expect(client.md).not.toContain(`ehco ${juste}`);
    // La procédure n'est pas nettoyée par défaut : la faute reste, à sa place.
    expect(procedure.md).toContain(`ehco ${juste}`);
    for (const md of [procedure.md, client.md]) {
      expect(md).toContain(`echo ${juste}`);
      expect(md).toContain(TITRE_REPERE);
    }
    expect(procedure.md).toContain(`echo ${vue}`);
    // Le timbre Diffusion Restreinte, image SVG référencée par la procédure.
    expect(procedure.md).toContain("](images/timbre-1.svg)");
    const timbre = join(procedure.dossier, "images", "timbre-1.svg");
    const svg = lireSiPresent(timbre);
    expect(svg).not.toBeNull();
    expect(svg).toContain("DIFFUSION RESTREINTE");
    // Rendue à sa valeur par défaut pour les scénarios suivants (la fenêtre,
    // encore ouverte, garde ses choix d'une ouverture à l'autre).
    await choisirProtection("aucune");

    await browser.keys("Escape");
  });

  // Revue finale de la phase 2 : une session encore ouverte se relisait sans
  // ce que la file de son onglet tenait encore, et se disait « tronquée ».
  // La fenêtre la dit « en cours », la génération vide sa file d'abord, et
  // le document le dit.
  it("génère depuis une session encore ouverte : dite « en cours », sa dernière commande comprise", async () => {
    for (const n of readdirSync(DOCUMENTS)) rmSync(join(DOCUMENTS, n), { recursive: true, force: true });
    // Où commence, dans ce que les terminaux ont écrit, la sortie de cette
    // session (diagnostic d'échec ci-dessous).
    const debutSortie = await browser.execute(() => (window.__sortiePty ?? "").length);
    await doubleCliquerHote("test-ssh");
    await attendreSessionLive();
    await attendreShellCalme();
    await taperDansLeTerminal("exec env HOME=/ bash");
    await browser.keys("Enter");
    await attendreShellCalme();
    await commande("PS0='\\e]$[7*19];C\\a'; PS1='\\[\\e]$[7*19];D;$?\\a\\]> '; echo pret", "pret");
    const ouverte = marqueur("ouverte");
    await commande(`echo ${ouverte}`, ouverte);

    // L'onglet reste ouvert.
    await palette("Générer une doc");
    await $("#jdoc-modal.open").waitForDisplayed({ timeout: 5000 });
    try {
      await browser.waitUntil(
        () => browser.execute(() => [...document.querySelectorAll("#jdoc-sessions .jdoc-session-etat")].some((e) => e.textContent === "en cours")),
        { timeout: 10000 },
      );
    } catch {
      const etats = await browser.execute(() => [...document.querySelectorAll("#jdoc-sessions .jdoc-session-etat")].map((e) => e.textContent));
      throw new Error(`aucune session « en cours » dans la fenêtre : ${JSON.stringify(etats)} ; ${await constat()}`);
    }
    const cocher = async (id, oui) => {
      const c = await $(`#${id}`);
      if ((await c.isSelected()) !== oui) await c.click();
    };
    await cocher("jdoc-procedure", true);
    await cocher("jdoc-client", false);
    await cocher("jdoc-audit", false);
    await cliquerEnBas("#jdoc-generer");
    try {
      await browser.waitUntil(() => documentEcrit("procedure")?.md, { timeout: 15000 });
    } catch {
      throw new Error(`la procédure n'est pas écrite ; ${await constat()}`);
    }
    const { md } = documentEcrit("procedure");
    if (!md.includes(`echo ${ouverte}`)) {
      // De quoi comprendre un échec sur une autre plateforme (PR #136,
      // Windows) : les capteurs des onglets et la liste des sessions.
      const capteurs = await browser.execute(() => window.__journalDiagnostic?.() ?? "absent");
      const liste = await browser.execute(() => [...document.querySelectorAll("#jdoc-sessions li")].map((l) => l.textContent));
      // Ce que le cœur relit, déjà masqué : l'aperçu de la seule session en
      // cours (ses étapes retenues), et le journal des commandes (les `cmd`
      // présentes dans les fichiers, sans vidage). L'un sans l'autre dit si
      // la commande manque au fichier ou si le modèle l'écarte.
      const coeur = await browser.execute(async () => {
        const inv = window.__TAURI_INTERNALS__.invoke;
        const de = new Date(); de.setHours(0, 0, 0, 0);
        const l = await inv("journal_doc_sessions", { deMs: de.getTime(), aMs: Date.now() + 3600000 });
        const enCours = l.sessions.filter((x) => x.etat === "en_cours").map((x) => x.id);
        const options = { profil: "procedure", langue: "fr", protection: "aucune" };
        const a = await inv("journal_doc_apercu", { ids: enCours, options }).catch((e) => String(e));
        const j = await inv("journal_lister", { jours: 1 }).catch((e) => String(e));
        // Le numéro de session d'une entrée du journal des commandes
        // (FNV-1a de l'identifiant, commandes.rs) : sépare les commandes lues
        // dans le fichier de la session en cours de celles de l'ancien
        // journal en clair.
        const fnv = (id) => {
          let h = 0xcbf29ce484222325n;
          for (const c of new TextEncoder().encode(id)) h = ((h ^ BigInt(c)) * 0x100000001b3n) & 0xffffffffffffffffn;
          return h;
        };
        // Le numéro arrive en nombre JSON, arrondi au double : on compare
        // l'arrondi.
        const numeros = enCours.map((id) => Number(fnv(id)));
        return {
          enCours,
          apercu: typeof a === "string" ? a : a.elements.map((e) => `${e.genre}:${e.commande}`),
          journal: typeof j === "string" ? j : j.entrees.map((e) => `${numeros.includes(e.s) ? "EN-COURS" : e.s}:${e.code ?? "-"}:${e.commande}`),
          sessions: l.sessions.map((x) => `${x.id}:${x.etat}:${x.fin_ms ?? "-"}`),
          ancienJournal: Object.keys(localStorage).filter((k) => k.includes("journal")).map((k) => `${k}=${localStorage.getItem(k)}`),
        };
      });
      // La sortie brute de la session ouverte, séquences comprises : ce que
      // le repérage des secrets a vu (ConPTY repeint l'écran à sa façon).
      const sortie = await browser.execute((d) => (window.__sortiePty ?? "").slice(d).slice(-12000), debutSortie);
      throw new Error(`« echo ${ouverte} » absente de la procédure ; capteurs : ${JSON.stringify(capteurs)} ; sessions : ${JSON.stringify(liste)} ; cœur : ${JSON.stringify(coeur)} ; sortie : ${JSON.stringify(sortie)} ; procédure : ${md}`);
    }
    expect(md).toContain("Session en cours (ouverte à");
    // Aucune mention par défaut (30 novembre 2026).
    expect(md).not.toContain("](images/timbre");
    await browser.keys("Escape");
    await fermerOngletActif({ vivant: true });
  });
});

// ---------- Matrice des shells (correctif de la 0.18.1) ----------
//
// Signalé par le mainteneur sur la 0.18.0 : sous fish, `cd /var/log` et
// `ls -la` manquaient à la procédure. Les scénarios ci-dessus passent tous
// par `bash` : aucun ne voyait fish ni zsh. Chaque shell installé joue ici
// la même intervention : des commandes dans le répertoire de départ, `cd
// /var/log` et une longue liste, une sortie de 30 lignes, une faute de
// frappe et sa correction, une commande en échec, un mot de passe tapé sans
// écho, un repère ; puis la procédure par défaut (tout, dans l'ordre, en
// entier, mot de passe compris, sans timbre) onglet encore ouvert, et, onglet
// fermé, la procédure et la doc client (nettoyée, sans mot de passe).

/** Ce que chaque shell tape pour démarrer sans fichier de configuration,
 *  avec les marqueurs OSC 133 (codes de retour), et pour lire un mot de
 *  passe sans écho. Aucun caractère doublé (règle de frappe ci-dessus) :
 *  `$[7*19]` écrit 133, `${p}exec` écrit preexec. */
const SHELLS = {
  bash: {
    lancer: "exec env HOME=/ bash",
    preparer: "PS0='\\e]$[7*19];C\\a'; PS1='\\[\\e]$[7*19];D;$?\\a\\]> '; echo pret",
    lire: "read -s -p Pas\"sword: \" x",
    longueur: "echo lu-${#x}",
  },
  zsh: {
    lancer: "exec env HOME=/ zsh -f",
    preparer: "p=pre; eval \"${p}exec() { print -n '\\e]$[7*19];C\\a' }\"; precmd() { print -n \"\\e]$[7*19];D;$?\\a\" }; PS1='> '; echo pret",
    lire: "read -s 'x?Pas'\"sword: \"",
    longueur: "echo lu-${#x}",
  },
  // fish écrit ses marqueurs OSC 133 de lui-même (fish 4).
  fish: {
    // `-N -P` : `--no-config --private` sans tiret doublé (règle de frappe).
    lancer: "exec fish -N -P",
    preparer: "echo pret",
    lire: "read -s -P Pas\"sword: \" x",
    longueur: "echo lu-(string length $x)",
  },
};

/** Le shell est-il installé ? Le sshd de la suite est local (wdio.conf.js) :
 *  ce que la machine a, la session l'a. Windows : bash de Git seulement. */
function installe(shell) {
  if (process.platform === "win32") return shell === "bash";
  try {
    execFileSync("sh", ["-c", "command -v \"$1\"", "sh", shell], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

/** Le bloc de sortie qui suit la commande `c` dans un document : un bloc de
 *  code, ou un `<pre>` coloré (option « Couleurs », 0.18.1), balises
 *  retirées et entités décodées. */
function sortieDe(md, c) {
  const i = md.indexOf("```sh\n" + c + "\n```");
  if (i < 0) return null;
  const reste = md.slice(i + c.length + 12);
  const prochaine = reste.indexOf("```sh\n");
  const avant = (j) => j >= 0 && (prochaine < 0 || j < prochaine);
  const bloc = reste.indexOf("```text\n");
  const pre = reste.indexOf("<pre>\n");
  if (avant(pre) && (!avant(bloc) || pre < bloc)) {
    return reste.slice(pre + 6, reste.indexOf("\n</pre>", pre)).split("\n").map((l) => l
      .replace(/<[^<>]*>/g, "").replaceAll("<", "").replaceAll(">", "").replaceAll("&lt;", "<").replaceAll("&gt;", ">")
      .replaceAll("&quot;", "\"").replaceAll("&#39;", "'").replaceAll("&amp;", "&"));
  }
  if (!avant(bloc)) return [];
  return reste.slice(bloc + 8, reste.indexOf("\n```", bloc + 8)).split("\n");
}

/** Attend que la sortie ait grandi depuis `depuis`, puis qu'elle se calme :
 *  la sortie de tous les onglets s'accumule, et un `attendreShellCalme`
 *  seul se contente du calme des scénarios précédents, avant même que le
 *  shell de ce nouvel onglet n'ait écrit son invite (fish perd alors ce
 *  qu'on tape pendant son démarrage, vu au premier essai de cette matrice). */
async function attendreNouvelleInvite(depuis) {
  let avant = -1;
  await browser.waitUntil(async () => {
    const n = await browser.execute(() => (window.__sortiePty ?? "").length);
    const calme = n > depuis && n === avant;
    avant = n;
    return calme;
  }, { timeout: 20000, interval: 800, timeoutMsg: "le shell n'a rien écrit de nouveau" });
}

/** Tape la ligne qui lance le shell du scénario, l'envoie, et attend que la
 *  sortie ait grandi puis se soit calmée : le shell lancé n'a encore ni
 *  marqueurs ni invite connue. Les lignes suivantes passent par `executer`. */
async function taperEtAttendre(ligne) {
  const depuis = await browser.execute(() => (window.__sortiePty ?? "").length);
  await taperDansLeTerminal(ligne);
  await browser.keys("Enter");
  await attendreNouvelleInvite(depuis + ligne.length);
}

async function genererDocuments(profils) {
  await palette("Générer une doc");
  await $("#jdoc-modal.open").waitForDisplayed({ timeout: 5000 });
  await browser.waitUntil(async () => (await $$("#jdoc-sessions input[type=checkbox]")).length > 0,
    { timeout: 10000, timeoutMsg: `aucune session du jour dans la fenêtre ; ${await constat()}` });
  // Seule la dernière session : celle du scénario.
  await browser.execute(() => {
    const cases = [...document.querySelectorAll("#jdoc-sessions input[type=checkbox]")];
    cases.forEach((c, i) => { c.checked = i === cases.length - 1; });
  });
  for (const p of ["procedure", "client", "audit"]) {
    const c = await $(`#jdoc-${p}`);
    if ((await c.isSelected()) !== profils.includes(p)) await c.click();
  }
  await cliquerEnBas("#jdoc-generer");
  if (profils.includes("client")) {
    await $("#jdoc-relecture-modal.open").waitForDisplayed({ timeout: 15000, timeoutMsg: `la relecture n'est pas venue ; ${await constat()}` });
    await cliquerEnBas("#jdoc-relecture-ok");
  }
  try {
    await browser.waitUntil(() => profils.every((p) => documentEcrit(p)?.md), { timeout: 20000 });
  } catch {
    throw new Error(`documents ${profils.join(", ")} non écrits ; ${await constat()}`);
  }
  const docs = Object.fromEntries(profils.map((p) => [p, documentEcrit(p).md]));
  await browser.keys("Escape");
  return docs;
}

/** Vide le dossier des documents, ouvre un onglet sur le sshd de la suite
 *  et y lance le shell `shell` préparé (marqueurs OSC 133). */
async function ouvrirLeShell(shell, s) {
  for (const n of readdirSync(DOCUMENTS)) rmSync(join(DOCUMENTS, n), { recursive: true, force: true });
  await ecouterSortiePty();
  await retenirLesNotifications();
  const avantOnglet = await browser.execute(() => (window.__sortiePty ?? "").length);
  await doubleCliquerHote("test-ssh");
  await attendreSessionLive();
  await attendreNouvelleInvite(avantOnglet);
  // Le shell de connexion peut encore s'afficher (fastfetch d'un fish de
  // poste) quand on tape : ce qui part avant son invite se perd. On
  // relance, au plus trois fois ; un `exec` de trop ne fait que
  // redémarrer le même shell.
  for (let essai = 1; ; essai++) {
    const avantLancer = await browser.execute(() => (window.__sortiePty ?? "").length);
    if (s.lancer) await taperEtAttendre(s.lancer);
    // fish 4 annonce son invite (OSC 133 B) : on l'attend, son démarrage
    // pouvant durer plus que le calme mesuré (fish de poste et son
    // fastfetch, qui vient même sans configuration). Un fish plus ancien
    // n'en écrit pas : le calme suffit alors.
    if (shell === "fish") {
      await browser.waitUntil(
        () => browser.execute((d) => (window.__sortiePty ?? "").slice(d).includes("\x1b]133;B"), avantLancer),
        { timeout: 15000 },
      ).catch(() => {});
      await attendreShellCalme();
    }
    try {
      await commande(s.preparer, "pret");
      break;
    } catch (e) {
      if (essai >= 3) throw e;
    }
  }
  // L'invite qui suit « pret » est écrite avant la première ligne du
  // scénario : sa fin de commande ne doit pas compter pour celle-ci
  // (attendreRetourDuShell lit la sortie depuis la frappe).
  await attendreShellCalme();
}

/** Tape `texte` en coupant entre deux caractères identiques : la frappe
 *  synthétique perd l'un des deux quand ils se suivent dans un même envoi
 *  (`<<` d'un here-doc). */
async function taperSansDoublon(texte) {
  let morceau = "";
  for (const c of texte) {
    if (morceau.endsWith(c)) {
      await taperDansLeTerminal(morceau);
      await browser.pause(80);
      morceau = "";
    }
    morceau += c;
  }
  if (morceau) await taperDansLeTerminal(morceau);
}

/** Tape les lignes d'une commande (une seule, ou une suite), chacune suivie
 *  d'Entrée. Après une ligne de continuation, le shell n'affiche que son
 *  invite secondaire : on attend le calme ; après la dernière, qu'il ait
 *  rendu la main. */
async function lignesEtAttendre(lignes) {
  for (const [k, l] of lignes.entries()) {
    if (k === lignes.length - 1) {
      await executer(l);
      break;
    }
    const depuis = await browser.execute(() => (window.__sortiePty ?? "").length);
    await taperSansDoublon(l);
    await browser.keys("Enter");
    await attendreNouvelleInvite(depuis + l.length);
  }
}

describe("Générer une doc : matrice des shells", () => {
  afterEach(async () => {
    for (const id of ["jdoc-relecture-modal", "jdoc-modal", "journal-modal"]) {
      if (await browser.execute((i) => document.getElementById(i)?.classList.contains("open") ?? false, id)) {
        await browser.keys("Escape");
      }
    }
    await ecarterLesAvis();
  });

  for (const [shell, s] of Object.entries(SHELLS)) {
    it(`${shell} : procédure par défaut complète onglet ouvert, puis procédure et doc client onglet fermé`, async function () {
      if (!installe(shell)) this.skip();
      await ouvrirLeShell(shell, s);

      // Chaque ligne attend que le shell ait rendu la main avant la
      // suivante (attendreRetourDuShell).
      const maison = marqueur("maison");
      await executer(`echo ${maison}`, maison);
      await executer("cd /var/log");
      await executer("ls -la");
      await executer("seq 30", "30");
      const juste = marqueur("juste");
      // De quoi comprendre, si la commande juste sort de la doc client :
      // la sortie brute depuis la faute, et ce que chaque ligne a attendu.
      const avantLaFaute = await browser.execute(() => (window.__sortiePty ?? "").length);
      const attentes = { faute: await executer(`ehco ${juste}`) };
      attentes.juste = await executer(`echo ${juste}`, juste);
      attentes.echec = await executer("false");
      const brutDeLaFaute = String(await browser.execute((d) => (window.__sortiePty ?? "").slice(d), avantLaFaute));

      const temoin = marqueur("Temoin-Mdp");
      const avantInvite = await browser.execute(() => (window.__sortiePty ?? "").length);
      await taperDansLeTerminal(s.lire);
      await browser.keys("Enter");
      await browser.waitUntil(async () => (await lignesAffichees(avantInvite)).some((l) => l.endsWith("Password:")),
        { timeout: 10000, timeoutMsg: `${shell} : l'invite « Password: » n'est pas venue` });
      await browser.pause(300);
      await taperDansLeTerminal(temoin);
      await browser.keys("Enter");
      await attendreRetourDuShell(avantInvite, "le mot de passe");
      await executer(s.longueur, `lu-${temoin.length}`);

      await browser.keys(["Control", "Shift", "m"]);
      const titre = await $("#ask-input");
      await titre.waitForDisplayed({ timeout: 5000 });
      await titre.setValue(TITRE_REPERE);
      await $("#ask-submit").click();
      await $("#ask-modal").waitForDisplayed({ reverse: true, timeout: 5000 });
      await commande("echo fin", "fin");

      const verifierProcedure = (md, quand) => {
        const dire = (quoi) => `${shell}, ${quand} : ${quoi}\n${md}`;
        // Tout, dans l'ordre : le cas du mainteneur (`cd /var/log`, `ls
        // -la`), la faute de frappe et l'échec, gardés sans nettoyage.
        let depuis = 0;
        for (const c of [`echo ${maison}`, "cd /var/log", "ls -la", "seq 30", `ehco ${juste}`, `echo ${juste}`, "false", "echo fin"]) {
          const i = md.indexOf("```sh\n" + c + "\n```", depuis);
          if (i < 0) throw new Error(dire(`« ${c} » absente ou déplacée`));
          depuis = i;
        }
        // Sorties entières : les 30 lignes de `seq`, la longue liste.
        const seq = sortieDe(md, "seq 30");
        expect(seq).toEqual(Array.from({ length: 30 }, (_, k) => String(k + 1)));
        expect(sortieDe(md, "ls -la").length).toBeGreaterThan(5);
        expect(md).not.toContain("lignes omises");
        // Le mot de passe, en clair par défaut, sous l'avertissement.
        if (!md.includes(temoin)) throw new Error(dire("mot de passe absent"));
        expect(md).toContain("cette procédure contient des mots de passe en clair");
        // Aucun timbre par défaut.
        expect(md).not.toContain("](images/timbre");
        expect(md).toContain(TITRE_REPERE);
      };

      // Onglet encore ouvert.
      const ouvert = await genererDocuments(["procedure"]);
      verifierProcedure(ouvert.procedure, "onglet ouvert");
      expect(ouvert.procedure).toContain("Session en cours (ouverte à");

      // Onglet fermé : la procédure et la doc client.
      await fermerOngletActif({ vivant: true });
      for (const n of readdirSync(DOCUMENTS)) rmSync(join(DOCUMENTS, n), { recursive: true, force: true });
      const ferme = await genererDocuments(["procedure", "client"]);
      verifierProcedure(ferme.procedure, "onglet fermé");
      const client = ferme.client;
      expect(client).not.toContain(temoin);
      // La faute reprise sort de la doc client quand le shell dit son code
      // (OSC 133 : bash et zsh tels que préparés ici, fish 4) ; un fish plus
      // ancien ne le dit pas, et rien ne prouve alors qu'elle a échoué.
      const codeDeLaFaute = /```sh\nehco [^\n]*\n```\n/.test(ferme.procedure)
        && ferme.procedure.includes("code de retour 127");
      if (codeDeLaFaute) expect(client).not.toContain(`ehco ${juste}`);
      if (!client.includes(`echo ${juste}`)) {
        // Vu une fois sous fish 3 (exécuteur de GitHub, 5 décembre 2026) :
        // la procédure a la commande, la doc client la compte parmi les
        // étapes « qui touchent un secret ». Non rejoué en local : l'échec
        // porte ses pièces.
        throw new Error(`${shell} : « echo ${juste} » absente de la doc client\nattentes (ms) : ${JSON.stringify(attentes)}\nsortie brute depuis la faute : ${JSON.stringify(brutDeLaFaute)}\n${client}`);
      }
      expect(client).not.toContain("](images/timbre");
      for (const f of fichiersSous(DOCUMENTS).filter((x) => x.chemin.includes("-client"))) expect(f.contenu).not.toContain(temoin);
    });
  }

  // Le corpus des commandes de base (0.18.1), en partie : celles qui ont
  // trouvé un défaut dans les rejeux enregistrés (crates/avash, tests du
  // corpus), jouées ici sur la vraie application. Chacune doit être dans la
  // procédure par défaut, avec son code et sa sortie entière ; une
  // application plein écran y est résumée ; les couleurs y sont en HTML.
  for (const [shell, s] of Object.entries(SHELLS)) {
    it(`${shell} : corpus des commandes de base dans la procédure (plusieurs lignes, Ctrl+C, plein écran, couleurs)`, async function () {
      if (!installe(shell)) this.skip();
      await ouvrirLeShell(shell, s);
      const fish = shell === "fish";
      const debutSortie = await browser.execute(() => (window.__sortiePty ?? "").length);
      // Chaque cas : les lignes tapées, la commande attendue dans le
      // document, son code, sa sortie (null : on ne la compare pas).
      const cas = [
        { lignes: ["seq 5 | wc -l"], sortie: ["5"] },
        // Le message dépend de la langue du serveur : on y cherche le chemin.
        { lignes: ["ls /absent-avash 2>&1"], code: 2, contient: "/absent-avash" },
        { lignes: ["printf 'alpha\\n' | grep zeta"], code: 1, sortie: [] },
        { lignes: ["false || echo repris-ok"], sortie: ["repris-ok"] },
        { lignes: ["echo debut \\", "suite"], sortie: ["debut suite"] },
        ...(fish ? [] : [{ lignes: ["cat <<FIN", "ligne du document", "FIN"], sortie: ["ligne du document"] }]),
        // Pas de `top` dans le bash de Git pour Windows.
        ...(process.platform === "win32" ? [] : [{ lignes: ["top -n 1"], plein: true }]),
        // ConPTY réécrit les séquences SGR à sa façon (Windows) : la couleur
        // y est vérifiée sans sa valeur exacte.
        { lignes: ["printf '\\e[1;31mrouge\\e[0m\\n'"], couleur: process.platform === "win32" ? '<span style="color:#' : '<span style="color:#cd0000;font-weight:bold">rouge</span>' },
      ];
      for (const c of cas) await lignesEtAttendre(c.lignes);
      // Interrompue par Ctrl+C : 130.
      const avantSleep = await browser.execute(() => (window.__sortiePty ?? "").length);
      await taperSansDoublon("sleep 30");
      await browser.keys("Enter");
      await attendreNouvelleInvite(avantSleep + 8);
      // Le serveur WebDriver embarqué (Windows, macOS) ne transmet pas les
      // touches à modificateur : Ctrl+C part comme le caractère qu'il tape.
      if (EMBARQUE) await taperDansLeTerminal("\x03");
      else await browser.keys(["Control", "c"]);
      await attendreNouvelleInvite(avantSleep + 9);
      await commande("echo fin", "fin");

      // Un shell sans intégration OSC 133 (fish 3, celui d'Ubuntu 24.04 en
      // CI ; fish 4 l'émet de lui-même) ne dit pas les codes de retour : le
      // document n'en porte aucun, c'est la limite écrite dans SECURITY.md.
      // Vu en CI le 30/11/2026 (fish 3.7.0) : on ne les exige que si le
      // shell les a émis.
      const avecCodes = await browser.execute((d) => (window.__sortiePty ?? "").slice(d).includes("\x1b]133;D;"), debutSortie);
      // Ce que le terminal a reçu pendant ce scénario, pour qu'un échec
      // dise l'ordre réel des écritures (ticket #181).
      const sortieBrute = await browser.execute((d) => (window.__sortiePty ?? "").slice(d).slice(-20000), debutSortie);
      const { procedure } = await genererDocuments(["procedure"]);
      const dire = (quoi) => `${shell} : ${quoi}\n${procedure}\nsortie brute : ${JSON.stringify(sortieBrute)}`;
      let depuis = 0;
      for (const c of [...cas, { lignes: ["sleep 30"], code: 130 }, { lignes: ["echo fin"], sortie: ["fin"] }]) {
        // Sans OSC 133 (fish 3 en CI), une commande sur plusieurs lignes est
        // notée ligne par ligne : limite écrite dans SECURITY.md, vue en CI
        // le 30/11/2026. Seules les commandes d'une ligne s'y comparent.
        if (!avecCodes && c.lignes.length > 1) continue;
        const ligne = c.lignes.join("\n");
        const i = procedure.indexOf("```sh\n" + ligne + "\n```", depuis);
        if (i < 0) throw new Error(dire(`« ${ligne} » absente ou déplacée`));
        depuis = i;
        const tete = procedure.slice(procedure.lastIndexOf("**Étape ", i), i);
        if (c.code && !avecCodes) {
          // Sans OSC 133, aucun code : seule l'absence de faux échec compte.
        } else if (c.code) {
          if (!tete.includes(`code de retour ${c.code}`)) throw new Error(dire(`« ${ligne} » sans son code ${c.code}`));
        } else if (tete.includes("code de retour")) {
          throw new Error(dire(`« ${ligne} » dite en échec`));
        }
        const suite = procedure.slice(i + ligne.length + 12).split("```sh\n")[0];
        if (c.sortie) expect(sortieDe(procedure, ligne) ?? []).toEqual(c.sortie);
        if (c.contient && !suite.includes(c.contient)) throw new Error(dire(`« ${ligne} » sans « ${c.contient} »`));
        if (c.plein && !suite.includes("*Application plein écran : affichage non reproduit.*")) throw new Error(dire(`« ${ligne} » non résumée`));
        const enPre = process.platform === "win32" ? suite.includes(`<pre>\n${c.couleur}`) && suite.includes("rouge</span>") : suite.includes(`<pre>\n${c.couleur}\n</pre>`);
        if (c.couleur && !enPre) throw new Error(dire(`« ${ligne} » sans ses couleurs`));
      }
      expect(procedure).not.toContain("\x1b");
      await fermerOngletActif({ vivant: true });
    });
  }

  // Ticket #221 (3 décembre 2026) : une commande tapée pendant que la
  // précédente tourne encore n'était dans aucun document, et rien ne le
  // disait. Les autres scénarios attendent le retour du shell avant chaque
  // ligne (ticket #181) ; celui-ci tape en avance exprès.
  for (const [shell, s] of Object.entries(SHELLS)) {
    it(`${shell} : une commande tapée en avance est une étape de la procédure, avec sa sortie`, async function () {
      // ConPTY (bash de Git sous Windows) ne renvoie pas l'écho des frappes
      // en avance comme un pty : non vérifié, le scénario ne s'y joue pas.
      if (!installe(shell) || process.platform === "win32") this.skip();
      await ouvrirLeShell(shell, s);
      const debutSortie = await browser.execute(() => (window.__sortiePty ?? "").length);
      await taperSansDoublon("sleep 3; echo termine");
      await browser.keys("Enter");
      await browser.pause(700);
      await taperSansDoublon("echo avance");
      await browser.keys("Enter");
      try {
        await browser.waitUntil(async () => (await lignesAffichees(debutSortie)).includes("avance"), { timeout: 15000 });
      } catch {
        throw new Error(`${shell} : « echo avance » n'a rien affiché ; le terminal montre : ${JSON.stringify((await lignesAffichees(debutSortie)).slice(-8))}`);
      }
      await attendreShellCalme();
      await commande("echo fin", "fin");
      const avecCodes = await browser.execute((d) => (window.__sortiePty ?? "").slice(d).includes("\x1b]133;D;"), debutSortie);
      const sortieBrute = await browser.execute((d) => (window.__sortiePty ?? "").slice(d).slice(-20000), debutSortie);
      const { procedure } = await genererDocuments(["procedure"]);
      const dire = (quoi) => `${shell} : ${quoi}\n${procedure}\nsortie brute : ${JSON.stringify(sortieBrute)}`;
      const places = ["sleep 3; echo termine", "echo avance", "echo fin"].map((c) => procedure.indexOf("```sh\n" + c + "\n```"));
      if (places.some((i) => i < 0) || places[0] > places[1] || places[1] > places[2]) throw new Error(dire("étapes absentes ou déplacées"));
      if (procedure.includes("sans relevé")) throw new Error(dire("une commande est dite sans relevé"));
      if (procedure.includes("Étapes omises")) throw new Error(dire("une étape est omise"));
      if (avecCodes) {
        // Avec les marqueurs du shell, chaque étape a sa sortie, et elle
        // seule : ni la fin de la précédente, ni l'écho de la suivante.
        if (JSON.stringify(sortieDe(procedure, "sleep 3; echo termine")) !== JSON.stringify(["termine"])) throw new Error(dire("« sleep 3; echo termine » sans sa sortie exacte"));
        if (JSON.stringify(sortieDe(procedure, "echo avance")) !== JSON.stringify(["avance"])) throw new Error(dire("« echo avance » sans sa sortie exacte"));
      } else if (!(sortieDe(procedure, "echo avance") ?? []).includes("avance")) {
        // Sans marqueur (fish 3), rien ne sépare les sorties : celle de la
        // commande en cours passe à l'étape suivante, rien n'est perdu.
        throw new Error(dire("« echo avance » sans sa sortie"));
      }
      await fermerOngletActif({ vivant: true });
    });
  }
});

// ---------- Windows : PowerShell et cmd.exe comme shell du sshd ----------
//
// Sous Windows, le sshd de la suite est OpenSSH Server du système
// (wdio.conf.js) ; son shell de connexion se choisit dans le registre
// (`HKLM\SOFTWARE\OpenSSH`, `DefaultShell`), que la chaîne pose sur le bash de
// Git. Ces scénarios le changent pour PowerShell 5.1 puis cmd.exe le temps
// d'ouvrir l'onglet, et le rendent ensuite : ConPTY, qui repeint chaque
// ligne par positionnement, est ce que voient les serveurs Windows. Sans
// intégration OSC 133 : ni code de retour ni nettoyage par code.

/** Le `DefaultShell` d'OpenSSH Server ; `null` s'il n'est pas posé. */
function shellWindows() {
  const v = execFileSync("powershell.exe", ["-NoProfile", "-Command",
    "(Get-ItemProperty -Path HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell -ErrorAction SilentlyContinue).DefaultShell"]).toString().trim();
  return v === "" ? null : v;
}
function poserShellWindows(chemin) {
  const commande = chemin === null
    ? "Remove-ItemProperty -Path HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell -ErrorAction SilentlyContinue"
    : `New-Item -Path HKLM:\\SOFTWARE\\OpenSSH -Force | Out-Null; New-ItemProperty -Path HKLM:\\SOFTWARE\\OpenSSH -Name DefaultShell -Value '${chemin}' -PropertyType String -Force | Out-Null`;
  execFileSync("powershell.exe", ["-NoProfile", "-Command", commande]);
}

const SHELLS_WINDOWS = {
  powershell: {
    chemin: "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
    liste: { lignes: ["cd C:\\Windows", "Get-ChildItem -Name win.ini"], commande: "Get-ChildItem -Name win.ini" },
    trente: "1..30",
    lire: "$x = Read-Host -AsSecureString -Prompt Password",
  },
  cmd: {
    chemin: "C:\\Windows\\System32\\cmd.exe",
    liste: { lignes: ["cd C:\\Windows", "dir /b win.ini"], commande: "dir /b win.ini" },
    trente: "for /l %i in (1,1,30) do @echo %i",
    lire: "set /p x=Password: ",
  },
};

describe("Générer une doc : PowerShell et cmd.exe (Windows)", () => {
  afterEach(async () => {
    for (const id of ["jdoc-relecture-modal", "jdoc-modal", "journal-modal"]) {
      if (await browser.execute((i) => document.getElementById(i)?.classList.contains("open") ?? false, id)) {
        await browser.keys("Escape");
      }
    }
    await ecarterLesAvis();
  });

  for (const [shell, s] of Object.entries(SHELLS_WINDOWS)) {
    it(`${shell} : procédure par défaut entière, doc client sans mot de passe`, async function () {
      if (process.platform !== "win32") this.skip();
      for (const n of readdirSync(DOCUMENTS)) rmSync(join(DOCUMENTS, n), { recursive: true, force: true });
      const avant = shellWindows();
      poserShellWindows(s.chemin);
      try {
        await ecouterSortiePty();
        await retenirLesNotifications();
        const avantOnglet = await browser.execute(() => (window.__sortiePty ?? "").length);
        await doubleCliquerHote("test-ssh");
        await attendreSessionLive();
        await attendreNouvelleInvite(avantOnglet);
      } finally {
        // L'onglet ouvert garde son shell : le registre est rendu tout de suite.
        poserShellWindows(avant);
      }
      await attendreShellCalme();
      const debutSortie = await browser.execute(() => (window.__sortiePty ?? "").length);
      // Chaque ligne attend que le shell ait rendu la main avant la
      // suivante (attendreRetourDuShell). Les temps relevés sont écrits
      // dans le journal de la chaîne, échec ou non.
      const attentes = [];
      const ligne = async (l, attendu) => {
        attentes.push(`${l} : ${await executer(l, attendu)} ms`);
      };
      await ligne("echo pret", "pret");
      const maison = marqueur("maison");
      await ligne(`echo ${maison}`, maison);
      for (const l of s.liste.lignes) await ligne(l);
      await ligne(s.trente);
      const juste = marqueur("juste");
      await ligne(`ehco ${juste}`);
      await ligne(`echo ${juste}`, juste);
      const temoin = marqueur("Temoin-Mdp");
      const avantInvite = await browser.execute(() => (window.__sortiePty ?? "").length);
      await taperSansDoublon(s.lire);
      await browser.keys("Enter");
      await browser.waitUntil(async () => (await lignesAffichees(avantInvite)).some((l) => l.endsWith("Password:")),
        { timeout: 10000, timeoutMsg: `${shell} : l'invite « Password: » n'est pas venue` });
      await browser.pause(300);
      await taperSansDoublon(temoin);
      await browser.keys("Enter");
      attentes.push(`mot de passe : ${await attendreRetourDuShell(avantInvite, "le mot de passe")} ms`);
      await ligne("echo fin", "fin");
      console.log(`${shell} : invite revenue après ${attentes.join(" ; ")}`);
      // Ce que le terminal a reçu pendant ce scénario, pour qu'un échec
      // dise l'ordre réel des écritures (ticket #181).
      const sortieBrute = await browser.execute((d) => (window.__sortiePty ?? "").slice(d).slice(-20000), debutSortie);
      const constatTerminal = `attentes : ${attentes.join(" ; ")} ; sortie brute : ${JSON.stringify(sortieBrute)}`;
      await fermerOngletActif({ vivant: true });

      const { procedure, client } = await genererDocuments(["procedure", "client"]);
      const dire = (quoi) => `${shell} : ${quoi}\n${procedure}\n${constatTerminal}`;
      let depuis = 0;
      for (const c of [`echo ${maison}`, "cd C:\\Windows", s.liste.commande, s.trente, `ehco ${juste}`, `echo ${juste}`, s.lire.trimEnd(), "echo fin"]) {
        const i = procedure.indexOf("```sh\n" + c + "\n```", depuis);
        if (i < 0) throw new Error(dire(`« ${c} » absente ou déplacée`));
        depuis = i;
      }
      const egal = (c, voulu) => {
        const lu = sortieDe(procedure, c) ?? [];
        if (JSON.stringify(lu) !== JSON.stringify(voulu)) {
          throw new Error(dire(`sortie de « ${c} » : ${JSON.stringify(lu)} au lieu de ${JSON.stringify(voulu)}`));
        }
      };
      egal(`echo ${maison}`, [maison]);
      egal(s.liste.commande, ["win.ini"]);
      egal(s.trente, Array.from({ length: 30 }, (_, k) => String(k + 1)));
      if (!procedure.includes(temoin)) throw new Error(dire("mot de passe absent de la procédure par défaut"));
      expect(procedure).not.toContain("\x1b");
      for (const f of fichiersSous(DOCUMENTS).filter((x) => x.chemin.includes("-client"))) expect(f.contenu).not.toContain(temoin);
      expect(client).not.toContain(temoin);
      // Relecture de la 0.18.1 : la doc client perdait presque toutes les
      // commandes sous Windows (ConPTY repeint la ligne par positionnement,
      // le repérage les prenait pour des mots de passe). Elle les garde.
      for (const c of [`echo ${maison}`, s.trente, `echo ${juste}`, "echo fin"]) {
        if (!client.includes("```sh\n" + c + "\n```")) throw new Error(`${shell} : « ${c} » absente de la doc client\n${client}\n${constatTerminal}`);
      }
    });
  }
});
