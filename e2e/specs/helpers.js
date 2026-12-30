/** Cherche une ligne par son libellé, en tolérant un rendu concurrent.
 *
 *  `$$()` rend des références qui deviennent caduques dès que la liste est
 *  reconstruite (tick des tunnels, logo d'OS, état de session). Interroger une
 *  référence caduque lève, ce qui avorte un `waitUntil` au lieu de le faire
 *  réessayer : on rend `null`, et l'appelant réessaie.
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
 *  La liste des tunnels est reconstruite toutes les 1,5 s : en deux commandes
 *  WebDriver, le clic peut tomber sur un bouton déjà retiré, ce que le serveur
 *  WebDriver embarqué (Windows) perd sans rien dire. */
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
// Les lignes affichées, pour qu'un échec dise ce qu'il y avait.
async function listeLignes() {
  try {
    return await browser.execute(() =>
      [...document.querySelectorAll("#host-list [data-cle]")].map((l) => l.dataset.cle));
  } catch {
    return ["(liste illisible)"];
  }
}
export async function findHostRow(alias, timeout = 8000) {
  let trouve = null;
  try {
    await browser.waitUntil(async () => {
      trouve = await chercheHote(alias);
      return trouve !== null;
    }, { timeout });
  } catch (e) {
    throw new Error(
      `hôte « ${alias} » introuvable après ${timeout} ms ; lignes : ${JSON.stringify(await listeLignes())}`,
      { cause: e },
    );
  }
  return trouve;
}

// Double-clic sur un élément. Sous le serveur WebDriver embarqué (Windows,
// macOS, ou E2E_EMBARQUE=1), l'action « doubleClick » du protocole n'arrive
// jamais au DOM : on émet l'événement `dblclick` nous-mêmes. Ailleurs, l'action
// WebDriver garde sa valeur (elle traverse le pilote).
import { exigerAtteignable } from "../clics.js";
import { EMBARQUE } from "../wdio.conf.js";
export async function doubleCliquer(el) {
  if (!EMBARQUE) {
    await el.doubleClick();
    return;
  }
  await exigerAtteignable(el);
  await browser.execute((e) => {
    e.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true, view: window, detail: 2, button: 0 }));
  }, el);
}

/** Ouvre un hôte de la barre latérale par double-clic sur sa ligne.
 *
 *  `renderHosts` refait tout le `#host-list` à chaque changement d'état de
 *  session, de logo d'OS ou d'onglet actif. Sous WebKitWebDriver, un
 *  double-clic sur une ligne détachée par un de ces rendus tombe dans le vide
 *  sans erreur. On vérifie donc l'effet (un onglet de plus) et, sinon, on
 *  retrouve la ligne et on recommence. */
export async function doubleCliquerHote(alias) {
  // Le serveur embarqué rend un identifiant neuf à chaque recherche, même
  // pour le même nœud : l'attente de stabilité n'y aboutirait jamais. Là,
  // l'événement est émis sur l'élément tout juste trouvé ; une référence
  // caduque fait lever `execute`, et on recommence.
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
    // 2. Vérifier l'effet : un onglet de plus prouve que `openSession` a été
    //    appelé. Il apparaît dès `newSessionShell`, avant la connexion : ce
    //    délai est large.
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
 *  Fermer une session ouverte (croix, Ctrl+W) demande confirmation ; un onglet
 *  fermé ou en connexion se ferme sans question. Échoue en le disant si la
 *  question ne vient pas. */
export async function confirmerFermeture() {
  const modale = await $("#confirm-modal");
  await modale.waitForDisplayed({ timeout: 5000, timeoutMsg: "fermer un onglet vivant n'a pas demandé confirmation" });
  await $("#confirm-ok").click();
  await modale.waitForDisplayed({ reverse: true, timeout: 5000 });
}

/** Ferme l'onglet actif par sa croix ; `vivant` : la session est ouverte, la
 *  fermeture se confirme. Le clic est émis sur l'élément : la croix n'est pas
 *  toujours sous le pointeur du pilote. */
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

/** Ctrl+Tab dans l'élément actif. Le serveur WebDriver embarqué synthétise les
 *  touches spéciales (Tab, Entrée, flèches) sans l'état des modificateurs :
 *  son Ctrl+Tab est une tabulation nue. On y forge l'événement complet. */
export async function ctrlTab() {
  if (!EMBARQUE) return browser.keys(["Control", "Tab"]);
  await browser.execute(() => {
    const cible = document.activeElement ?? document.body;
    for (const type of ["keydown", "keyup"]) {
      cible.dispatchEvent(new KeyboardEvent(type, { key: "Tab", code: "Tab", keyCode: 9, which: 9, ctrlKey: true, bubbles: true, cancelable: true }));
    }
  });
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
// Attend qu'un dossier apparaisse après sa création par la modale ; l'échec
// nomme les dossiers présents.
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
 *  l'échec d'une connexion dise ce que l'onglet affichait (le rendu WebGL n'a
 *  pas de texte dans le DOM). À poser avant le geste qui connecte. */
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

/** Écrit dans le presse-papiers du système, ou le relit, par le plugin Tauri
 *  de l'application. Sans geste de l'utilisateur, le moteur refuse
 *  navigator.clipboard, et les événements synthétiques ne copient rien : ce
 *  chemin vaut sur les trois systèmes. */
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
  // La sortie d'erreur et la fin du processus entrent au journal elles aussi :
  // un serveur qui n'écoute pas (adresse prise, certificat illisible,
  // plantage) doit dire pourquoi.
  p.stderr.setEncoding("utf8");
  p.stderr.on("data", (d) => surLigne?.(`[stderr] ${String(d)}`));
  p.once("exit", (code, signal) => surLigne?.(`[fin du serveur VNC : code ${code}, signal ${signal}]\n`));
  return p;
}

// Attend que `port` soit prêt à recevoir l'app.
//
// Le serveur de test traite ses clients l'un après l'autre (notre sonde en est
// un), et l'app ne réessaie pas si sa poignée de main tombe dans l'intervalle.
// On enchaîne donc deux connexions au lieu d'une.
//
// Cela ne prouve PAS que la boucle d'acceptation a bouclé : le noyau termine la
// poignée de main TCP pour toute connexion en file d'attente (backlog) sans que
// le serveur ait appelé accept(). La seconde connexion n'est qu'un délai
// supplémentaire ; une sonde probante lirait les premiers octets du serveur.
import { connect } from "node:net";
import { rm } from "node:fs/promises";

// `openssl` dans le PATH, sinon celui de Git for Windows. Une erreur ENOENT
// brute d'`execFileSync` se référence elle-même et WebdriverIO ne sait pas la
// sérialiser : l'échec dit ici ce qui manque.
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

/** Supprime un dossier qu'un processus qui se termine peut encore tenir.
 *
 *  Sous Windows, un dossier ouvert par un autre processus (le processus RDP
 *  qui le partageait, le moteur web) refuse d'être retiré (`EBUSY`) tant que
 *  ce processus n'est pas sorti. `rmSync` ne réessaie pas sur `EBUSY` : sa
 *  boucle ne vaut que pour `ENOTEMPTY`, `EEXIST` et `EPERM` (Node 22,
 *  internal/fs/rimraf.js), et l'erreur part dès le premier essai. La version
 *  asynchrone, elle, réessaie sur `EBUSY` avec une attente croissante : vingt
 *  essais, quarante secondes au plus. */
export async function supprimerDossier(chemin, quoi = "le dossier") {
  try {
    await rm(chemin, { recursive: true, force: true, maxRetries: 20, retryDelay: 200 });
  } catch (e) {
    throw new Error(`${quoi} est resté verrouillé (${e.code ?? e}) : un processus le tient encore ouvert ; ${chemin}`);
  }
}

// Trente secondes : un serveur de test démarre en une seconde au repos, bien
// plus sur une machine chargée. Le délai ne coûte rien quand tout va bien.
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
 *  Le processus RDP écrit ses raisons, et l'interface les garde
 *  (`rdp_diagnostic`) : on les joint au message d'échec.
 */
export async function attendreBureauConnecte(quoi = "le bureau RDP", libelle = null) {
  try {
    // L'onglet ACTIF doit être vivant, et quand le scénario connaît son nom,
    // c'est celui-là : une session laissée vivante par un scénario précédent
    // satisferait sinon l'attente avant que le bureau ne prenne la main.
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
      // est vide) : `invoke` se trouve dans les internes de la webview, comme
      // pour `@tauri-apps/api` lui-même.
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
