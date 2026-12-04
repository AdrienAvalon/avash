/** Cherche une ligne par son libellé, en tolérant un rendu concurrent.
 *
 *  `$$()` rend des références d'éléments qui deviennent CADUQUES dès que la
 *  liste est reconstruite — ce qui arrive tout seul : le tick des tunnels
 *  toutes les cinq secondes, l'arrivée d'un logo d'OS, un changement d'état de
 *  session. Interroger une référence caduque **lève** une erreur, et à
 *  l'intérieur d'un `waitUntil` cette erreur avorte l'attente au lieu de la
 *  faire réessayer.
 *
 *  C'est la cause d'une famille entière d'échecs qui ne se manifestaient que
 *  sur une machine occupée — là où la fenêtre entre les deux appels s'élargit
 *  assez pour qu'un rendu s'y glisse. On rend `null`, et l'appelant réessaie.
 */
export async function trouverLigne(selecteurLigne, selecteurNom, texte) {
  try {
    for (const r of await $$(selecteurLigne)) {
      if ((await r.$(selecteurNom).getProperty("textContent")) === texte) return r;
    }
  } catch {
    return null; // liste reconstruite pendant le parcours : on réessaiera
  }
  return null;
}

/** Clique le bouton `data-act` de la ligne nommée `texte`, en UNE exécution
 *  dans la page : la ligne est trouvée et le bouton cliqué sans qu'un rendu
 *  puisse s'intercaler. Réessaie tant que la ligne manque ou que le bouton est
 *  désactivé (ligne gelée pendant un démarrage).
 *
 *  Pourquoi : la liste des tunnels est reconstruite toutes les 1,5 s. Trouver
 *  la ligne puis cliquer en deux commandes WebDriver laissait le clic tomber
 *  sur un bouton déjà retiré de la page. WebKitWebDriver (Linux) le signale
 *  par une erreur d'élément périmé ; le serveur WebDriver embarqué (Windows)
 *  perdait le clic sans rien dire. Vu deux fois en CI Windows le 16 octobre
 *  2026 : « le tunnel ne s'est pas arrêté », puis une suppression jamais
 *  faite dans le nettoyage de tunnels.spec.js. */
export async function cliquerDansLigne(selecteurLigne, selecteurNom, texte, act, timeout = 8000) {
  await browser.waitUntil(
    () => browser.execute((sl, sn, tx, a) => {
      for (const r of document.querySelectorAll(sl)) {
        if (r.querySelector(sn)?.textContent !== tx) continue;
        const b = r.querySelector(`[data-act="${a}"]`);
        if (!b || b.disabled) return false;
        b.click();
        return true;
      }
      return false;
    }, selecteurLigne, selecteurNom, texte, act),
    { timeout, timeoutMsg: `bouton « ${act} » de la ligne « ${texte} » introuvable ou désactivé` },
  );
}

// Localise une ligne d'hôte par son alias (SSH) ou une ligne de dossier par son nom.
// La liste est peuplée de façon asynchrone au démarrage : on patiente au lieu de
// conclure à l'absence sur la toute première interrogation.
async function chercheHote(alias) {
  return trouverLigne("#host-list .host", ".alias", alias);
}
export async function findHostRow(alias, timeout = 8000) {
  let trouve = null;
  await browser.waitUntil(
    async () => {
      trouve = await chercheHote(alias);
      return trouve !== null;
    },
    { timeout, timeoutMsg: `hôte « ${alias} » introuvable` },
  );
  return trouve;
}

// Double-clic sur un élément. Sous le serveur WebDriver embarqué (Windows,
// macOS, ou E2E_EMBARQUE=1), l'action « doubleClick » du protocole n'arrive
// jamais au DOM : les quatre passages Windows de la suite complète montraient
// des sessions SSH « jamais live » sans qu'un seul appel n'atteigne le cœur,
// alors que la connexion directe, ouverte par un clic simple, passait. On émet
// donc l'événement `dblclick` nous-mêmes, comme la souris l'aurait fait ;
// ailleurs, la vraie action garde toute sa valeur (elle traverse le pilote).
import { EMBARQUE } from "../wdio.conf.js";
export async function doubleCliquer(el) {
  if (!EMBARQUE) {
    await el.doubleClick();
    return;
  }
  await browser.execute((e) => {
    e.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true, view: window, detail: 2, button: 0 }));
  }, el);
}

/** Ouvre un hôte de la barre latérale par double-clic sur sa ligne.
 *
 *  `renderHosts` refait tout le `#host-list` (`innerHTML = ""`) à chaque
 *  changement d'état d'une session, à l'arrivée du logo d'OS distant et au
 *  changement d'onglet actif : trois rendus se pressent autour d'une ouverture.
 *  Une référence de ligne prise juste avant un de ces rendus est détachée, et un
 *  double-clic dessus tombe dans le vide SANS erreur sous WebKitWebDriver — le
 *  gestionnaire n'est jamais appelé, aucune session ne s'ouvre. Vu dans
 *  vue-partagee sur l'exécuteur chargé : le second double-clic suivait le
 *  premier « live » (donc un `renderHosts`), « session 2 jamais live », sans
 *  onglet mort ni sortie. Confirmé le 10 septembre 2026 par une trace
 *  instrumentée du binaire : dans l'instance en échec, `openSession` ne part
 *  qu'une fois, jamais pour la seconde session.
 *
 *  Attendre une ligne « stable » avant de cliquer laissait une fenêtre entre le
 *  contrôle et le clic. On vérifie donc l'EFFET du double-clic — un onglet de
 *  plus — et, s'il est tombé dans le vide, on re-trouve la ligne et on
 *  recommence, exactement comme le fait déjà le chemin embarqué. Tous les
 *  appelants ouvrent une session SSH, donc un onglet supplémentaire est le
 *  signe fiable et commun que le clic a porté. */
export async function doubleCliquerHote(alias) {
  // Le serveur embarqué rend un identifiant neuf à chaque recherche, même
  // pour le même nœud : l'attente de stabilité n'y aboutirait jamais (vu sur
  // la chaîne Windows). Là, l'événement est émis sur l'élément tout juste
  // trouvé ; une référence caduque fait lever `execute`, et on recommence.
  if (EMBARQUE) {
    for (let essai = 0; ; essai++) {
      try {
        await doubleCliquer(await findHostRow(alias));
        return;
      } catch (e) {
        if (essai >= 3) throw e;
      }
    }
  }
  const onglets = async () => (await $$(".tab")).length;
  const avant = await onglets();
  for (let essai = 0; essai < 6; essai++) {
    // 1. Cliquer sur une ligne posée. On attend qu'une même ligne soit rendue
    //    deux fois de suite (elementId stable) : on vise un moment sans rendu
    //    en cours, pour ne pas cliquer un nœud qu'on détache dans la foulée.
    let ligne = await findHostRow(alias);
    try {
      await browser.waitUntil(async () => {
        const encore = await findHostRow(alias);
        const stable = encore.elementId === ligne.elementId;
        ligne = encore;
        return stable;
      }, { timeout: 3000, interval: 120 });
    } catch {
      /* la ligne ne cesse de se reconstruire : on clique la dernière vue */
    }
    try {
      await doubleCliquer(ligne);
    } catch {
      /* ligne devenue caduque juste avant le clic : on refait un tour */
    }
    // 2. Vérifier l'EFFET, pas seulement le geste : un onglet de plus prouve que
    //    `openSession` a bien été appelé. Sous WebKitWebDriver, un double-clic
    //    sur un nœud détaché par un rendu concurrent ne lève pas et n'ouvre
    //    rien ; sans ce contrôle, l'appelant attendait une session qui ne
    //    venait jamais (« session … jamais live »). Un onglet apparaît dès
    //    `newSessionShell`, avant la connexion : ce délai est large.
    try {
      await browser.waitUntil(async () => (await onglets()) > avant, { timeout: 4000, interval: 100 });
      return;
    } catch {
      /* rien ne s'est ouvert : le clic est tombé dans le vide, on recommence */
    }
  }
  throw new Error(`double-clic sur « ${alias} » : aucun onglet ouvert après plusieurs essais (liste sans cesse reconstruite ?)`);
}
/** Confirme la fermeture d'un onglet vivant.
 *
 *  Audit du 12 septembre 2026 (C-front-6) : fermer une session ouverte (croix,
 *  Ctrl+W) demande désormais confirmation ; un onglet fermé ou en connexion se
 *  ferme sans question. Les scénarios qui ferment un onglet vivant passent par
 *  ici, et échouent en le disant si la question ne vient pas. */
export async function confirmerFermeture() {
  const modale = await $("#confirm-modal");
  await modale.waitForDisplayed({ timeout: 5000, timeoutMsg: "fermer un onglet vivant n'a pas demandé confirmation" });
  await $("#confirm-ok").click();
  await modale.waitForDisplayed({ reverse: true, timeout: 5000 });
}

/** Ferme l'onglet actif par sa croix ; `vivant` : la session est ouverte, la
 *  fermeture se confirme. Le clic est émis sur l'élément, comme avant : la croix
 *  n'est pas toujours sous le pointeur du pilote. */
export async function fermerOngletActif({ vivant }) {
  await browser.execute(() => document.querySelector(".tab.active .close")?.dispatchEvent(new MouseEvent("click", { bubbles: true })));
  if (vivant) await confirmerFermeture();
}

/** Tape dans le terminal affiché, comme `taper` d'enregistrement.spec.js :
 *  xterm écoute sur son textarea caché, qu'on focalise ; le serveur WebDriver
 *  embarqué ne synthétisant que keydown et keyup, le texte y passe par un
 *  événement `input` (le chemin d'une saisie IME), les touches nommées par
 *  `browser.keys`. */
export async function taperDansLeTerminal(texte) {
  await browser.execute(() => {
    const visibles = [...document.querySelectorAll("#terminal .xterm-container")].filter((c) => getComputedStyle(c).display !== "none");
    (visibles.at(-1) ?? document).querySelector(".xterm-helper-textarea")?.focus();
  });
  if (EMBARQUE) {
    await browser.execute((t) => {
      document.activeElement?.dispatchEvent(new InputEvent("input", { data: t, inputType: "insertText", bubbles: true }));
    }, texte);
  } else {
    await browser.keys(texte);
  }
}

export async function findFolderRow(name) {
  const r = await trouverLigne("#host-list .folder-row", ".fname", name);
  if (!r) throw new Error(`dossier « ${name} » introuvable`);
  return r;
}
export async function folderExists(name) {
  try { await findFolderRow(name); return true; } catch { return false; }
}
// Les noms des dossiers affichés, pour qu'un échec dise ce qu'il y avait.
async function listeDossiers() {
  try {
    return await Promise.all((await $$("#host-list .folder-row .fname")).map((e) => e.getProperty("textContent")));
  } catch {
    return ["(liste en reconstruction)"];
  }
}
// Attend qu'un dossier apparaisse après sa création par la modale.
//
// Vu une fois sur l'exécuteur Windows (2026-09-03) : « clients » absent après
// 8 s, sans qu'on sache si la création traînait ou si le nom saisi différait.
// On attend plus longtemps, et l'échec nomme les dossiers présents.
export async function attendreDossier(name, timeout = 15000) {
  try {
    await browser.waitUntil(async () => folderExists(name), { timeout });
  } catch (e) {
    throw new Error(
      `dossier « ${name} » absent après ${timeout} ms ; présents : ${JSON.stringify(await listeDossiers())}`,
      { cause: e },
    );
  }
}
// Le clic droit de WebdriverIO ne génère pas d'event `contextmenu` sous WebKitGTK :
// on le dispatche directement sur la ligne.
export async function openCtx(row) {
  await browser.execute((el) => {
    el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 120, clientY: 120 }));
  }, row);
}

/** Écoute ce que les sessions de terminal écrivent (`pty-output`), pour que
 *  l'échec d'une connexion dise ce que l'onglet affichait — la seule trace de
 *  la raison (clé introuvable, refus, hôte injoignable) est dans le terminal,
 *  et son rendu WebGL n'a pas de texte à lire dans le DOM. À poser AVANT le
 *  geste qui connecte. */
export async function ecouterSortiePty() {
  await browser.execute(() => {
    if (window.__sortiePty !== undefined) return;
    window.__sortiePty = "";
    const i = window.__TAURI_INTERNALS__;
    return i.invoke("plugin:event|listen", {
      event: "pty-output",
      target: { kind: "Any" },
      handler: i.transformCallback((ev) => {
        window.__sortiePty += ev.payload?.data ?? "";
        if (typeof ev.payload?.id === "number") window.__idPty = ev.payload.id;
      }),
    });
  });
}

/** Ce que les terminaux ont écrit depuis `ecouterSortiePty`, sans les séquences d'échappement. */
export async function sortiePty() {
  const brut = await browser.execute(() => window.__sortiePty ?? "");
  // eslint-disable-next-line no-control-regex
  return String(brut).replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "").replace(/\r/g, "").trim();
}

/** Écrit dans le presse-papiers du poste, ou le relit, par le plugin de
 *  Tauri que l'application emploie elle-même. Sans geste de l'utilisateur, le
 *  moteur refuse navigator.clipboard ; et le serveur WebDriver embarqué
 *  (Windows, macOS) ne synthétise que des événements, sur lesquels aucun
 *  navigateur ne fait de vraie copie : ce chemin vaut sur les trois systèmes. */
export async function ecrirePressePapiers(texte) {
  await browser.execute((t) => window.__TAURI_INTERNALS__.invoke("plugin:clipboard-manager|write_text", { text: t }), texte);
}

export async function lirePressePapiers() {
  return browser.execute(() => window.__TAURI_INTERNALS__.invoke("plugin:clipboard-manager|read_text"));
}

/** La sortie du terminal sans aucune séquence d'échappement : `sortiePty` ne
 *  retire que les CSI, et fish fait précéder le résultat d'une commande de
 *  séquences OSC (titre, marqueurs 133). */
export async function sortieSansSequences() {
  const brut = String(await browser.execute(() => window.__sortiePty ?? ""));
  return brut
    // eslint-disable-next-line no-control-regex
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "")
    // eslint-disable-next-line no-control-regex
    .replace(/\x1b\[[0-9;?>=]*[A-Za-z~]/g, "")
    // eslint-disable-next-line no-control-regex
    .replace(/\x1b[=>]/g, "")
    .replace(/\r/g, "");
}

/** Ce que le shell a reçu, lu dans le résultat d'un `echo <préfixe><collé>`
 *  qu'on valide ici : compter le texte collé dans la sortie brute ne dit rien,
 *  fish redessinant sa ligne de commande à chaque modification. Rend ce qui
 *  suit le préfixe, fait d'une ou plusieurs copies de `jeton`. */
export async function resultatDeEcho(prefixe, jeton) {
  await browser.keys(["Enter"]);
  const motif = new RegExp(`^${prefixe}((?:${jeton})+)$`, "m");
  let trouve = null;
  try {
    await browser.waitUntil(async () => {
      trouve = (await sortieSansSequences()).match(motif);
      return trouve !== null;
    }, { timeout: 5000 });
  } catch (e) {
    throw new Error(`aucun résultat de « echo ${prefixe}… » ; fin du terminal :\n${(await sortiePty()).slice(-600)}`, { cause: e });
  }
  return trouve[1];
}

/** Le shell a fini de démarrer quand plus rien n'arrive depuis un moment :
 *  fish tapé pendant ses requêtes au terminal brouillait la ligne. */
export async function attendreShellCalme() {
  let avant = -1;
  await browser.waitUntil(async () => {
    const n = await browser.execute(() => (window.__sortiePty ?? "").length);
    const calme = n > 0 && n === avant;
    avant = n;
    return calme;
  }, { timeout: 15000, interval: 700, timeoutMsg: "le shell n'a jamais fini de démarrer" });
}

/** Attend qu'une session de terminal soit live, et dit sinon ce que l'onglet affichait. */
export async function attendreSessionLive(quoi = "session SSH", minimum = 1) {
  try {
    await browser.waitUntil(async () => (await $$(".state.live")).length >= minimum,
      { timeout: 20000 });
  } catch (e) {
    // L'onglet mort porte la raison en infobulle (markClosed) : c'est le
    // message que le front a écrit, celui que pty-output ne transporte pas.
    const morts = await browser.execute(() => [...document.querySelectorAll(".tab.dead")].map((t) => t.title).join(" | "));
    throw new Error(`${quoi} jamais live ; onglet : ${morts || "(vivant, sans raison)"} ; le terminal disait :\n${await sortiePty()}`, { cause: e });
  }
}

// Démarre un serveur RDP de test dédié (identifiants test/test) sur `port`.
// Chaque spec RDP a le sien : aucun couplage entre specs.
import { spawn } from "node:child_process";
import { resolve } from "node:path";
// Le binaire d'un serveur de test, avec son suffixe sous Windows : libuv ne
// l'ajoute pas toujours quand le chemin porte un répertoire.
const EXE = process.platform === "win32" ? ".exe" : "";
// `surLigne`, s'il est donné, reçoit la sortie standard du serveur : c'est par
// elle que le scénario du lecteur partagé lit ce que le serveur a vu du dossier.
// `plus` ajoute des options au serveur (la mire du banc d'affichage).
export function startRdpServer(port, surLigne, plus = []) {
  const p = spawn(`./target/release/test-rdp-server${EXE}`,
    ["--bind-addr", `127.0.0.1:${port}`, "--cert", "cert.pem", "--key", "key.pem",
     "--user", "test", "--pass", "test", "--sec", "hybrid", ...plus],
    { cwd: resolve("../test-rdp-server"), stdio: surLigne ? ["ignore", "pipe", "ignore"] : "ignore" });
  if (surLigne) {
    p.stdout.setEncoding("utf8");
    p.stdout.on("data", (d) => surLigne(String(d)));
  }
  return p;
}

// Démarre le serveur VNC de test (mot de passe « test ») sur `port`. Sa sortie
// standard, une ligne par entrée reçue, va à `surLigne` : c'est par elle que
// le scénario lit ce que le serveur a compris d'une frappe.
export function startVncServer(port, surLigne, options = {}) {
  // VeNCrypt : un second port, TLS, relié au premier (test-vnc-server/src/vencrypt.rs).
  const tls = options.tlsPort
    ? ["--tls-port", String(options.tlsPort), "--cert", options.cert, "--key", options.key]
    : [];
  const p = spawn(`./target/release/test-vnc-server${EXE}`,
    ["--port", String(port), "--pass", "test", ...tls],
    { cwd: resolve("../test-vnc-server"), stdio: ["ignore", "pipe", "pipe"] });
  p.stdout.setEncoding("utf8");
  p.stdout.on("data", (d) => surLigne?.(String(d)));
  // La sortie d'erreur et la fin du processus entrent au journal elles aussi.
  // Le 22 novembre 2026, en intégration, « port 35904 pas prêt à temps » :
  // le serveur n'écoutait pas, et rien ne disait pourquoi (adresse déjà prise,
  // certificat illisible, plantage), sa sortie d'erreur étant jetée.
  p.stderr.setEncoding("utf8");
  p.stderr.on("data", (d) => surLigne?.(`[stderr] ${String(d)}`));
  p.once("exit", (code, signal) => surLigne?.(`[fin du serveur VNC : code ${code}, signal ${signal}]\n`));
  return p;
}

// Attend que `port` soit prêt à recevoir l'app.
//
// Le serveur de test traite ses clients l'un après l'autre — notre sonde en est
// un — et l'app, elle, ne réessaie pas si son handshake tombe dans l'intervalle.
// D'où des échecs intermittents, uniquement en suite complète, où la machine est
// chargée. On enchaîne donc DEUX connexions au lieu d'une : deux poignées de
// main réelles, plus le délai de re-tentative tant que le socket n'écoute pas.
//
// Attention : cela ne prouve PAS que la boucle d'acceptation a bouclé, ni que le
// serveur soit *revenu* écouter (trouvé par l'audit du 8 septembre 2026 : cette
// justification était fausse). L'événement `connect` d'un client TCP est émis
// dès que le noyau a terminé la poignée de main, ce qu'il fait pour toute
// connexion en file d'attente (backlog) SANS que le serveur ait appelé accept() ;
// les deux sondes réussissent donc sur n'importe quel socket en écoute. Rendre la
// sonde probante demanderait de lire les premiers octets du serveur (VNC émet
// « RFB 003.008 » dès accept ; RDP exige un échange X.224) — non fait ici : les
// deux connexions restent un simple délai supplémentaire. Le délai plafond, lui,
// a été vu dépassé une fois en suite complète (34 fichiers en parallèle,
// 05/09/2026 : « port 33898 pas prêt à temps » dans le before all de
// rdp-reconnect, qui passait seul) : il couvre le démarrage d'un serveur sur une
// machine chargée.
import { connect } from "node:net";

// `openssl` tel que le trouve un poste : dans le PATH, sinon celui de Git for
// Windows, qui l'embarque. Trouvé le 11 septembre 2026 dans une machine
// virtuelle Windows 11 : le scénario VNC du certificat qui change appelait
// `openssl` à cru ; sans OpenSSL dans le PATH (les exécuteurs GitHub l'ont,
// un poste ordinaire non), `execFileSync` levait une erreur ENOENT dont la
// propriété `error` se référence elle-même, que WebdriverIO n'arrivait pas à
// sérialiser : « Converting circular structure to JSON », sans jamais nommer
// la cause. Ici l'échec dit ce qui manque, et le poste Windows courant passe.
import { execFileSync as execFileSyncNode } from "node:child_process";
import { existsSync as existsSyncNode } from "node:fs";
export function openssl(args) {
  const candidats = [
    "openssl",
    ...(process.platform === "win32"
      ? ["C:\\Program Files\\Git\\usr\\bin\\openssl.exe", "C:\\Program Files\\Git\\mingw64\\bin\\openssl.exe"]
      : []),
  ];
  for (const bin of candidats) {
    if (bin !== "openssl" && !existsSyncNode(bin)) continue;
    try {
      return execFileSyncNode(bin, args, { stdio: "ignore" });
    } catch (e) {
      if (e?.code === "ENOENT") continue;
      throw new Error(`openssl ${args.slice(0, 2).join(" ")} a échoué (${bin}) : ${e?.message ?? e}`);
    }
  }
  throw new Error(`openssl introuvable : ni dans le PATH ni dans Git for Windows (${candidats.slice(1).join(", ") || "aucun repli sur ce système"})`);
}

// Trente secondes : un serveur de test démarre en une seconde sur un poste au
// repos, mais l'exécuteur GitLab partageait le processeur avec deux
// compilations release le 10 septembre 2026 et le port 33898 n'était pas prêt
// en quinze. Le délai ne coûte rien quand tout va bien : on résout dès la
// première connexion réussie.
export function waitForPort(port, timeout = 30000) {
  const deadline = Date.now() + timeout;
  const uneConnexion = () =>
    new Promise((ok, ko) => {
      const sock = connect(port, "127.0.0.1");
      sock.once("connect", () => { sock.end(); ok(); });
      sock.once("error", (e) => { sock.destroy(); ko(e); });
    });
  return new Promise((resolve, reject) => {
    const essayer = async () => {
      try {
        await uneConnexion();
        await uneConnexion(); // seconde poignée de main : simple délai, pas une preuve du retour à accept()
        resolve();
      } catch {
        if (Date.now() > deadline) reject(new Error(`port ${port} pas prêt à temps`));
        else setTimeout(() => void essayer(), 120);
      }
    };
    void essayer();
  });
}

/** Attend qu'un bureau RDP soit connecté, et EXPLIQUE l'échec le cas échéant.
 *
 *  « jamais connecté » ne dit rien : ni pourquoi, ni où. Le processus RDP écrit
 *  pourtant ses raisons, et l'interface les garde (`rdp_diagnostic`). On les
 *  joint au message plutôt que de laisser un échec muet — c'est ce qui manquait
 *  pour comprendre les rares échecs intermittents de ces scénarios.
 */
export async function attendreBureauConnecte(quoi = "le bureau RDP", libelle = null) {
  try {
    // L'onglet ACTIF doit être vivant, et quand le scénario connaît son nom,
    // c'est celui-là. Trouvé par la CI Windows du 12 septembre 2026
    // (enregistrer-et-connecter.spec.js) : la session SSH laissée vivante par
    // le scénario précédent satisfaisait l'attente sur-le-champ, y compris
    // « onglet actif vivant », tant que le bureau n'avait pas encore pris la
    // main sur un exécuteur plus lent ; le libellé lu ensuite était le sien.
    await browser.waitUntil(async () => browser.execute((attendu) => {
      const actif = document.querySelector(".tab.active");
      if (!actif?.querySelector(".state.live")) return false;
      return attendu === null || actif.querySelector(".label")?.textContent === attendu;
    }, libelle), {
      timeout: 20000,
      timeoutMsg: `${quoi} ne s'est jamais connecté`,
    });
  } catch (e) {
    const diag = await browser.execute(async () => {
      // L'application n'expose pas l'API Tauri globale (`window.__TAURI__`
      // est un objet vide) : ce diagnostic répondait toujours « interface non
      // instrumentée ». Les internes de la webview portent `invoke`, comme
      // pour `@tauri-apps/api` lui-même (vu en écrivant la sonde de mesure du
      // front, 2026-09-04).
      const invoke = window.__TAURI_INTERNALS__?.invoke;
      if (!invoke) return "(interface non instrumentée)";
      const ids = [...document.querySelectorAll(".tab")].map((_, i) => i + 1);
      const out = [];
      for (const id of ids) {
        try {
          const d = await invoke("rdp_diagnostic", { id });
          if (d) out.push(`onglet ${id} : ${d}`);
        } catch { /* pas une session RDP */ }
      }
      const err = document.querySelector(".rdp-closed-diag")?.textContent;
      if (err) out.push(`incrustation : ${err}`);
      return out.join("\n") || "(le processus RDP n'a rien écrit)";
    }).catch(() => "(diagnostic illisible)");
    throw new Error(`${e.message}\n--- diagnostic du processus RDP ---\n${diag}`);
  }
}
