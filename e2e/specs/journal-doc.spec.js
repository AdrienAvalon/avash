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
import { attendreSessionLive, attendreShellCalme, doubleCliquerHote, ecouterSortiePty, fermerOngletActif, sortiePty, taperDansLeTerminal } from "./helpers.js";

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
  const brut = String(await browser.execute((d) => (window.__sortiePty ?? "").slice(d), depuis));
  /* eslint-disable no-control-regex */
  const nu = brut
    .replace(/\x1b\][\s\S]*?(\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-9;?<>=]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[()][\s\S]|\x1b[=>78]/g, "");
  /* eslint-enable no-control-regex */
  return nu.split("\n").map((l) => l.split("\r").filter((m) => m.trim() !== "").at(-1)?.trim() ?? "");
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
    await taperDansLeTerminal(`ehco ${juste}`);
    await browser.keys("Enter");
    await attendreShellCalme();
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
    await $("#jdoc-protection").selectByAttribute("value", "diffusion_restreinte");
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
    await $("#jdoc-protection").selectByAttribute("value", "aucune");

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

/** Le bloc de sortie qui suit la commande `c` dans un document. */
function sortieDe(md, c) {
  const i = md.indexOf("```sh\n" + c + "\n```");
  if (i < 0) return null;
  const reste = md.slice(i + c.length + 12);
  const prochaine = reste.indexOf("```sh\n");
  const bloc = reste.indexOf("```text\n");
  if (bloc < 0 || (prochaine >= 0 && prochaine < bloc)) return [];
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

/** Tape une ligne qui n'affiche rien (ou trop pour l'attendre), l'envoie,
 *  et attend que le shell ait répondu puis se soit calmé. */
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
        await taperEtAttendre(s.lancer);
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

      const maison = marqueur("maison");
      await commande(`echo ${maison}`, maison);
      await taperEtAttendre("cd /var/log");
      await taperEtAttendre("ls -la");
      await commande("seq 30", "30");
      const juste = marqueur("juste");
      await taperEtAttendre(`ehco ${juste}`);
      await commande(`echo ${juste}`, juste);
      await taperEtAttendre("false");

      const temoin = marqueur("Temoin-Mdp");
      const avantInvite = await browser.execute(() => (window.__sortiePty ?? "").length);
      await taperDansLeTerminal(s.lire);
      await browser.keys("Enter");
      await browser.waitUntil(async () => (await lignesAffichees(avantInvite)).some((l) => l.endsWith("Password:")),
        { timeout: 10000, timeoutMsg: `${shell} : l'invite « Password: » n'est pas venue` });
      await browser.pause(300);
      await taperDansLeTerminal(temoin);
      await browser.keys("Enter");
      await commande(s.longueur, `lu-${temoin.length}`);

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
      expect(client).toContain(`echo ${juste}`);
      expect(client).not.toContain("](images/timbre");
      for (const f of fichiersSous(DOCUMENTS).filter((x) => x.chemin.includes("-client"))) expect(f.contenu).not.toContain(temoin);
    });
  }
});
