// Harnais E2E : pilote l'application compilée via WebdriverIO. Seul niveau qui
// voit les écarts du moteur web (ex. confirm() / prompt() inopérants sous
// WebKitGTK) et les parcours complets.
//
// Deux chemins. Sous Linux, tauri-driver et WebKitWebDriver lancent
// l'application. Sous Windows (ou avec E2E_EMBARQUE=1), le harnais lance une
// application compilée avec la fonctionnalité `webdriver`, qui embarque un
// serveur WebDriver (port 4445) : Edge WebDriver ne lance plus une application
// WebView2 depuis sa version 133, et macOS n'a aucun pilote. Une application
// par fichier de scénarios dans les deux cas.
//
// Bac à sable : HOME et XDG_* temporaires, avec une config SSH de test. Serveurs
// locaux : un serveur RDP de test et un sshd dédié (non-root, clé, port 2223).
import { spawn, execSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, appendFileSync, chmodSync, rmSync, copyFileSync, existsSync, readFileSync, readdirSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { join } from "node:path";
import { surveillerLesClics } from "./clics.js";
// Vérifie au démarrage que le sshd de test écoute (cf. onPrepare).
import { waitForPort, supprimerDossier } from "./specs/helpers.js";

let tauriDriver;
let sshd;
let appEmbarquee;
// Le lanceur crée le bac à sable et le publie dans l'environnement : les
// processus fils doivent remettre à zéro le même chemin que l'application.
// Un bac à sable fourni par l'appelant (AVASH_E2E_SANDBOX) n'est pas supprimé.
const SANDBOX_FOURNI = !!process.env.AVASH_E2E_SANDBOX;
const sandbox = process.env.AVASH_E2E_SANDBOX ?? mkdtempSync(join(tmpdir(), "avash-e2e-"));
const sshDir = join(sandbox, "sshtest");
export const WINDOWS = process.platform === "win32";
export const RDP_PORT = 33899;
// Sous Windows, le sshd est le service OpenSSH Server du système (voir
// preparerSshdWindows) : il écoute sur le port 22, on ne choisit pas.
export const SSH_PORT = WINDOWS ? 22 : 2223;
// Serveurs locaux (RDP, VNC, sshd) : actifs partout, intégration continue
// comprise. `E2E_NO_RDP=1` les saute sur une machine sans sshd ni serveur de
// test.
export const LOCAL_SERVERS = !process.env.E2E_NO_RDP;
// Un chemin tel que le sshd et l'application le lisent : sous Windows, les
// barres obliques évitent qu'un `\t` ou un `\n` de C:\temp ne soit pris pour
// une séquence d'échappement par un parseur de configuration.
const chemin = (p) => (WINDOWS ? p.replace(/\\/g, "/") : p);
// Serveur WebDriver embarqué dans l'application (cf. en-tête) : d'office sous
// Windows, sur demande ailleurs.
export const EMBARQUE = WINDOWS || !!process.env.E2E_EMBARQUE;
const PORT_EMBARQUE = 4445;
// Le binaire piloté : celui de l'arbre, ou AVASH_E2E_APP (chemin absolu), que
// le banc de mesures (scripts/banc.mjs) utilise pour comparer deux versions.
// Le processus RDP se cherche à côté du binaire.
export const APP = process.env.AVASH_E2E_APP
  ?? join(import.meta.dirname, "..", "target", "release", WINDOWS ? "avash-ui.exe" : "avash-ui");

// L'environnement de l'application pilotée. AVASH_HOME en plus de
// HOME/XDG_CONFIG_HOME : sous Windows, l'API du répertoire de configuration
// ignore ces deux variables, et la suite écrirait sinon dans la config SSH et
// le fichier de confiance RDP du compte.
export const ENV_APP = {
  ...process.env,
  HOME: sandbox,
  AVASH_HOME: sandbox,
  // Les scénarios affirment des textes français : la webview suit la locale
  // au premier lancement (WebKit lit ces variables sans locale installée).
  LANGUAGE: "fr_FR:fr",
  LANG: "fr_FR.UTF-8",
  LC_ALL: "fr_FR.UTF-8",
  // Sans locale installée, la webview démarre en anglais : le cœur impose
  // alors la langue avant le premier script.
  AVASH_LANGUE: "fr",
  XDG_CONFIG_HOME: join(sandbox, ".config"),
  // Le stockage web de la webview (avash.langue, qui prime sur AVASH_LANGUE,
  // thème, avash.sante…) vit sous XDG_DATA_HOME, sinon $HOME/.local/share.
  // Sans ces trois redirections, la suite écrirait dans les données de
  // l'application installée (même identifiant dev.avash.app).
  XDG_DATA_HOME: join(sandbox, ".local", "share"),
  XDG_CACHE_HOME: join(sandbox, ".cache"),
  XDG_STATE_HOME: join(sandbox, ".local", "state"),
  // La boîte native de « Générer un document » ne se pilote pas : la suite la
  // remplace par ce dossier du bac à sable, vidé par seedSandbox. Jamais hors
  // de la suite (SECURITY.md).
  AVASH_E2E_DOSSIER_DOC: join(sandbox, "documents-e2e"),
  // Jamais le trousseau du système : la suite y écrirait les clés du journal
  // des sessions sous le service « avash » de l'application installée. Un
  // fichier qui veut un autre mode simulé le déclare dans TROUSSEAU_DES_SPECS ;
  // garde : scripts/tests/e2e-trousseau-isole.mjs.
  AVASH_TROUSSEAU: "memoire",
  // Windows : sans cela, WebView2 range son profil (stockage local compris)
  // sous le compte, où il survit à la passe et se confond avec celui de
  // l'application installée. La variable prime sur le dossier que l'application
  // demande. seedSandbox la repointe sur un profil neuf à chaque fichier de
  // scénarios.
  WEBVIEW2_USER_DATA_FOLDER: join(sandbox, "webview2", "profil-initial"),
  // Pas de WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS : l'application retire toute
  // valeur héritée, et le serveur embarqué n'ouvre aucun port de débogage.
};
// Jamais le bureau Wayland : GTK le préfère au DISPLAY de Xvfb, et
// WebKitWebDriver n'y simule pas la souris (chaque geste de pointeur attend
// jusqu'au délai de 60 s).
delete ENV_APP.WAYLAND_DISPLAY;
// L'accord au terminal local ne vient jamais de l'environnement du lanceur :
// seulement d'ACCORD_LOCAL_DES_SPECS, plus bas.
delete ENV_APP.AVASH_E2E_TERMINAL_LOCAL;

// Fichiers qui exigent un autre trousseau simulé. `parametres.spec.js` pose la
// phrase de passe du journal, proposée seulement sans trousseau : la panne
// simulée le garantit partout. Seuls les modes simulés de secrets.rs sont admis.
export const TROUSSEAU_DES_SPECS = { "parametres.spec.js": "panne" };
const TROUSSEAUX_SIMULES = new Set(["memoire", "panne", "oublieux"]);

// Fichiers qui ouvrent un shell de l'ordinateur. L'accord se donne dans une
// boîte native, qu'aucun pilote ne conduit : pour eux seuls, la suite le pose
// par AVASH_E2E_TERMINAL_LOCAL. Partout ailleurs l'application tourne sans
// lui, et `terminal-sans-accord.spec.js` y vérifie le refus (SECURITY.md).
export const ACCORD_LOCAL_DES_SPECS = new Set(["terminal-local.spec.js"]);

/** Ce qui distingue deux environnements d'application : le pilote se relance
 *  quand le fichier suivant en veut un autre. */
export const signatureEnv = (env) => `${env.AVASH_TROUSSEAU}|${env.AVASH_E2E_TERMINAL_LOCAL ?? ""}`;

/** L'environnement de l'application pour ces fichiers de scénarios : celui de
 *  la suite, trousseau en mémoire, sauf dérogation de TROUSSEAU_DES_SPECS ;
 *  l'accord au terminal local pour ceux d'ACCORD_LOCAL_DES_SPECS seulement. */
export function envAppPour(specs = []) {
  const modes = new Set(
    specs.map((s) => TROUSSEAU_DES_SPECS[s.split(/[\\/]/).pop()]).filter(Boolean),
  );
  if (modes.size > 1) throw new Error(`e2e : trousseaux contradictoires pour ${specs.join(", ")}`);
  const mode = [...modes][0] ?? ENV_APP.AVASH_TROUSSEAU;
  if (!TROUSSEAUX_SIMULES.has(mode)) throw new Error(`e2e : trousseau « ${mode} » non simulé`);
  const env = { ...ENV_APP, AVASH_TROUSSEAU: mode };
  if (specs.some((s) => ACCORD_LOCAL_DES_SPECS.has(s.split(/[\\/]/).pop()))) env.AVASH_E2E_TERMINAL_LOCAL = "1";
  return env;
}

/** Lance l'application compilée avec son serveur WebDriver, et attend qu'il réponde. */
async function lancerAppEmbarquee(specs) {
  const app = spawn(APP, [], {
    env: { ...envAppPour(specs), TAURI_WEBDRIVER_PORT: String(PORT_EMBARQUE) },
    stdio: ["ignore", "inherit", "inherit"],
  });
  let sortie = null;
  app.on("exit", (code, signal) => { sortie = { code, signal }; });
  const echeance = Date.now() + 60000;
  while (Date.now() < echeance) {
    if (sortie) throw new Error(`l'application s'est arrêtée avant d'être pilotable (code ${sortie.code}, signal ${sortie.signal})`);
    try {
      // nosemgrep: typescript.react.security.react-insecure-request.react-insecure-request -- pilote local, boucle locale seulement
      const r = await fetch(`http://127.0.0.1:${PORT_EMBARQUE}/status`, { signal: AbortSignal.timeout(2000) });
      if (r.ok && (await r.json()).value?.ready) return app;
    } catch { /* pas encore à l'écoute */ }
    await new Promise((res) => setTimeout(res, 250));
  }
  app.kill();
  throw new Error("le serveur WebDriver embarqué n'a jamais répondu (60 s)");
}

/** PID de l'application lancée par le harnais (chemin embarqué), ou null :
 *  le banc de mesures en relève la mémoire et le processeur, page comprise. */
export function pidAppEmbarquee() {
  return appEmbarquee?.pid ?? null;
}

/** Arrête l'application lancée par le harnais, et attend sa sortie. */
function arreterAppEmbarquee(app) {
  if (!app || app.exitCode !== null) return Promise.resolve();
  return new Promise((res) => {
    const force = setTimeout(() => { try { app.kill("SIGKILL"); } catch { /* déjà partie */ } }, 5000);
    app.once("exit", () => { clearTimeout(force); res(); });
    app.kill();
  });
}

// Chemin de la clé cliente semée, pour les scénarios de « Connexion directe ».
// Hôtes semés, selon les serveurs locaux : les specs lisent cette liste au lieu
// de la réénoncer (`test-ssh` n'existe pas sans serveur local).
export const CLE_CLIENTE = join(sandbox, ".ssh", "test_client");

export const HOTES_SEMES = LOCAL_SERVERS ? ["db-1", "test-ssh", "web-1"] : ["db-1", "web-1"];

/** Donne à l'application un profil WebView2 neuf et vide. Le moteur peut tenir
 *  les fichiers de l'ancien profil après la fin de l'application, sans délai
 *  borné : sa suppression n'est donc qu'un ménage, retenté à chaque remise à
 *  zéro, et son échec ne compte pas. Le bac à sable entier part en fin de
 *  suite. Garde : scripts/tests/e2e-isolation-stockage-web.mjs. */
function renouvelerProfilWebview2() {
  const profils = join(sandbox, "webview2");
  mkdirSync(profils, { recursive: true, mode: 0o700 });
  for (const ancien of readdirSync(profils)) {
    try { rmSync(join(profils, ancien), { recursive: true, force: true }); } catch { /* encore tenu */ }
  }
  ENV_APP.WEBVIEW2_USER_DATA_FOLDER = mkdtempSync(join(profils, "profil-"));
}

export function seedSandbox() {
  const ssh = join(sandbox, ".ssh");
  mkdirSync(ssh, { recursive: true, mode: 0o700 });
  const lines = [
    "Host web-1", "    HostName 10.0.0.1", "    User deploy", "    #Folder: prod", "",
    "Host db-1", "    HostName 10.0.0.2", "    User admin", "",
  ];
  if (LOCAL_SERVERS) {
    // Hôte réellement joignable, servi par le sshd local ci-dessous.
    lines.push(
      "Host test-ssh", "    HostName 127.0.0.1", `    Port ${SSH_PORT}`,
      `    User ${userInfo().username}`, `    IdentityFile ${chemin(join(ssh, "test_client"))}`, "");
  }
  writeFileSync(join(ssh, "config"), lines.join("\n"), { mode: 0o600 });

  // Sessions PuTTY, telles que l'outil les range sous Unix : de quoi exercer
  // l'import sans dépendre d'un PuTTY installé. « Default Settings » n'est pas
  // une session et doit être ignorée ; la session série n'est pas du SSH.
  const putty = join(sandbox, ".putty", "sessions");
  rmSync(putty, { recursive: true, force: true });
  mkdirSync(putty, { recursive: true, mode: 0o700 });
  writeFileSync(join(putty, "Default%20Settings"), "HostName=\nProtocol=ssh\n");
  writeFileSync(join(putty, "prod%20web"), "HostName=10.0.0.7\nPortNumber=2222\nUserName=alice\nProtocol=ssh\nPublicKeyFile=/home/a/cle.ppk\n");
  writeFileSync(join(putty, "console%20serie"), "Protocol=serial\nSerialLine=/dev/ttyUSB0\n");

  // État applicatif (dossiers, bureaux RDP, snippets, tunnels) : on le supprime
  // pour que chaque fichier de tests reparte du même point. Du dossier .ssh, on
  // ne garde que la configuration semée et la clé cliente du sshd (générée une
  // seule fois) : `known_hosts` et les clés créées par un scénario passeraient
  // sinon au fichier suivant, et un premier contact ne le serait plus.
  rmSync(join(sandbox, ".config", "avash"), { recursive: true, force: true });
  // Le journal des sessions est coupé par défaut : la suite l'active comme le
  // ferait l'utilisateur, ses scénarios (voyant, documents, journal des
  // commandes) lisant des sessions enregistrées.
  const journalSessions = join(sandbox, ".config", "avash", "journal-sessions");
  mkdirSync(journalSessions, { recursive: true, mode: 0o700 });
  writeFileSync(join(journalSessions, "journal.yaml"), "retention_days: 365\nrecord_sessions: true\n", { mode: 0o600 });
  for (const n of readdirSync(ssh)) {
    if (n !== "config" && !n.startsWith("test_client")) rmSync(join(ssh, n), { recursive: true, force: true });
  }
  // Le stockage web vit sous les répertoires XDG de données, de cache et
  // d'état (cf. ENV_APP) : sans les effacer, avash.sante ou avash.langue
  // passeraient d'un fichier de scénarios au suivant.
  rmSync(join(sandbox, ".local", "share"), { recursive: true, force: true });
  rmSync(join(sandbox, ".local", "state"), { recursive: true, force: true });
  rmSync(join(sandbox, ".cache"), { recursive: true, force: true });
  // Windows : même remise à zéro pour le profil WebView2.
  renouvelerProfilWebview2();
  // Le dossier doit exister, vide : certains pilotes graphiques n'y créent
  // leur cache de shaders que si le parent est là, sans quoi chaque lancement
  // recompile les shaders et fausse les mesures du démarrage.
  mkdirSync(join(sandbox, ".cache"), { recursive: true, mode: 0o700 });
  // AVASH_E2E_DOSSIER_DOC doit désigner un dossier existant.
  rmSync(join(sandbox, "documents-e2e"), { recursive: true, force: true });
  mkdirSync(join(sandbox, "documents-e2e"), { recursive: true, mode: 0o700 });
}

function startSshd() {
  mkdirSync(sshDir, { recursive: true, mode: 0o700 });
  const ssh = join(sandbox, ".ssh");
  const host = join(sshDir, "hostkey");
  const client = join(ssh, "test_client");
  const authKeys = join(sshDir, "authorized_keys");
  const cfg = join(sshDir, "sshd_config");
  execSync(`ssh-keygen -t ed25519 -f "${client}" -N "" -q`);
  if (WINDOWS) return preparerSshdWindows(`${client}.pub`);
  execSync(`ssh-keygen -t ed25519 -f "${host}" -N "" -q`);
  copyFileSync(`${client}.pub`, authKeys);
  chmodSync(authKeys, 0o600); chmodSync(host, 0o600);
  writeFileSync(cfg, [
    `Port ${SSH_PORT}`, "ListenAddress 127.0.0.1", `HostKey ${host}`,
    `PidFile ${join(sshDir, "sshd.pid")}`, `AuthorizedKeysFile ${authKeys}`,
    "UsePAM no", "PasswordAuthentication no", "PubkeyAuthentication yes",
    "StrictModes no", "Subsystem sftp internal-sftp", "",
  ].join("\n"));
  // `sshd` vit dans /usr/sbin, qui n'est pas toujours sur le PATH d'un
  // exécuteur d'intégration continue : on le cherche là aussi.
  const sshdBin = execSync(
    "command -v sshd || ls /usr/sbin/sshd 2>/dev/null || echo /usr/bin/sshd",
  ).toString().trim();
  // -D : reste au premier plan pour qu'on tienne le processus et qu'on le tue à la fin.
  return spawn(sshdBin, ["-D", "-f", cfg, "-E", join(sshDir, "sshd.log")], { stdio: "ignore" });
}

// PowerShell non interactif, guillemets échappés pour `-Command`.
const powershell = (script) => execSync(`powershell -NoProfile -NonInteractive -Command "${script.replace(/"/g, '\\"')}"`, { stdio: "pipe" }).toString();

// Droits qu'OpenSSH pour Windows exige sur administrators_authorized_keys :
// SYSTEM et le groupe des administrateurs, rien d'autre. Par SID et non par
// nom, le nom du groupe changeant avec la langue du système : S-1-5-18 est
// SYSTEM, S-1-5-32-544 le groupe BUILTIN des administrateurs.
const ACL_SSHD_ADMIN = "/inheritance:r /grant '*S-1-5-18:F' /grant '*S-1-5-32-544:F'";

// État de restauration du sshd système, partagé par onPrepare et onComplete
// (même processus lanceur ; les processus fils ne le voient pas).
let sshdWindowsARestaurer = false;
let cheminAutorisees = null;
let sauvegardeAutorisees = null; // .bak si le fichier préexistait ; null si créé par nous

// Sous Windows, l'authentification par clé d'OpenSSH passe par une ouverture
// de session S4U que seul SYSTEM peut faire : on passe donc par le service
// « sshd » du système. Le harnais ajoute la clé cliente à
// administrators_authorized_keys avec les droits exigés, puis le redémarre.
// Le shell de connexion est posé dans le registre par la chaîne, avant.
export function preparerSshdWindows(clePublique) {
  // Ce chemin modifie le sshd du système (port 22), pas un serveur isolé : il
  // exige la CI ou un accord explicite, avant tout démarrage de service.
  if (!process.env.CI && !process.env.E2E_SSHD_SYSTEME) {
    throw new Error("le sshd système n'est modifié qu'en CI ; poser E2E_SSHD_SYSTEME=1 en connaissance de cause, ou E2E_NO_RDP=1 pour sauter les serveurs locaux");
  }
  const programData = process.env.ProgramData ?? "C:\\ProgramData";
  const autorisees = join(programData, "ssh", "administrators_authorized_keys");
  // Un premier démarrage crée C:\ProgramData\ssh (clés d'hôte, sshd_config).
  powershell("Start-Service sshd");
  cheminAutorisees = autorisees;
  sauvegardeAutorisees = ecrireCleDeTest(autorisees, copierCle(clePublique));
  sshdWindowsARestaurer = true;
  // Une suite interrompue (Ctrl+C, processus tué proprement) restaure aussi :
  // sans quoi la clé de test resterait autorisée sur le port 22.
  for (const signal of ["SIGINT", "SIGTERM"]) {
    process.once(signal, () => { restaurerSshdWindows(); process.exit(130); });
  }
  process.once("exit", restaurerSshdWindows);
  powershell(`icacls '${autorisees}' ${ACL_SSHD_ADMIN}`);
  powershell("Restart-Service sshd");
  return null;
}

// Marque des lignes ajoutées par la suite dans administrators_authorized_keys :
// tout ce qui suit la clé est un commentaire pour OpenSSH.
const MARQUE_E2E = "avash-e2e";

// Ajoute la clé de test à `autorisees`, marquée, et rend le chemin de la
// sauvegarde de l'état d'origine (null si le fichier n'existait pas).
// Une sauvegarde déjà présente vient d'une suite interrompue : elle est
// l'état d'origine, on la restaure d'abord au lieu de l'écraser par le
// fichier pollué. Toute ligne marquée qui resterait est retirée avant
// l'ajout. Exportée pour scripts/tests/sshd-windows-garde.mjs.
export function ecrireCleDeTest(autorisees, ligneCle) {
  const sauvegarde = `${autorisees}.avash-e2e.bak`;
  if (existsSync(sauvegarde)) copyFileSync(sauvegarde, autorisees);
  const ligne = `${ligneCle.trim()} ${MARQUE_E2E}\n`;
  if (!existsSync(autorisees)) {
    writeFileSync(autorisees, ligne);
    return null;
  }
  const propres = readFileSync(autorisees, "utf8").split(/\r?\n/)
    .filter((l) => l !== "" && !l.trimEnd().endsWith(` ${MARQUE_E2E}`));
  writeFileSync(sauvegarde, propres.length ? `${propres.join("\n")}\n` : "");
  writeFileSync(autorisees, (propres.length ? `${propres.join("\n")}\n` : "") + ligne);
  return sauvegarde;
}

// Rend au sshd système l'état d'avant la suite (fichier de clés d'admin et ACL),
// sans quoi la clé de test resterait autorisée sur le port 22.
function restaurerSshdWindows() {
  if (!sshdWindowsARestaurer) return;
  if (sauvegardeAutorisees && existsSync(sauvegardeAutorisees)) {
    copyFileSync(sauvegardeAutorisees, cheminAutorisees);
    rmSync(sauvegardeAutorisees, { force: true });
  } else if (cheminAutorisees) {
    rmSync(cheminAutorisees, { force: true });
  }
  if (cheminAutorisees && existsSync(cheminAutorisees)) {
    powershell(`icacls '${cheminAutorisees}' ${ACL_SSHD_ADMIN}`);
  }
  powershell("Restart-Service sshd");
  sshdWindowsARestaurer = false;
}

function copierCle(fichier) {
  return execSync(WINDOWS ? `type "${fichier}"` : `cat "${fichier}"`).toString().trim();
}

// Le pilote natif (WebKitWebDriver) peut mourir en pleine suite. Avant chaque
// fichier, on vérifie qu'il répond ; sinon on relance tauri-driver sur un port
// natif neuf, au cas où l'ancien processus tiendrait encore le sien. La
// relance vit dans `onWorkerStart` (lanceur), seul endroit où la poignée
// `tauriDriver` et le compteur `relances` existent.
const PORT_NATIF = 4445;
let relances = 0;
// Le trousseau simulé du tauri-driver en cours : l'application hérite de son
// environnement, onWorkerStart le relance quand un fichier en veut un autre.
let envDuPilote = signatureEnv(ENV_APP);

function lancerTauriDriver(env = ENV_APP) {
  const args = relances ? ["--native-port", String(PORT_NATIF + relances)] : [];
  envDuPilote = signatureEnv(env);
  tauriDriver = spawn("tauri-driver", args, {
    stdio: [null, process.stdout, process.stderr],
    env,
  });
  // Pilote introuvable (pas sur le PATH) : le dire, plutôt qu'une exception
  // non gérée du lanceur.
  tauriDriver.once("error", (e) => {
    console.error(`e2e : tauri-driver ne se lance pas (${e.code ?? e}) ; est-il installé et sur le PATH ?`);
    process.exit(1);
  });
}

async function pilotePret() {
  try {
    // nosemgrep: typescript.react.security.react-insecure-request.react-insecure-request -- pilote local, boucle locale seulement
    const r = await fetch("http://127.0.0.1:4444/status", { signal: AbortSignal.timeout(3000) });
    return r.ok;
  } catch {
    return false;
  }
}

// Tue un tauri-driver et ATTEND sa sortie. tauri-driver ne libère le port 4444
// qu'en s'arrêtant (sa boucle `accept` tourne tant qu'il vit) et ne tue son
// natif que sur SIGTERM (server.rs) : relancer sans attendre ferait échouer le
// nouveau pilote sur `TcpListener::bind(4444)` (« can not listen to address »),
// qui sortirait en laissant son natif orphelin.
function arreterTauriDriver(proc) {
  if (!proc || proc.exitCode !== null) return Promise.resolve();
  return new Promise((res) => {
    const force = setTimeout(() => { try { proc.kill("SIGKILL"); } catch { /* déjà parti */ } }, 5000);
    proc.once("exit", () => { clearTimeout(force); res(); });
    proc.kill();
  });
}

export async function relancerPiloteSiMort() {
  // Petite tolérance avant de conclure à la mort : onWorkerStart tourne tôt
  // après onPrepare, et sur une machine chargée tauri-driver peut n'avoir pas
  // encore ouvert 4444, sans quoi on relancerait le pilote fraîchement lancé.
  for (let i = 0; i < 10; i++) {
    if (await pilotePret()) return;
    await new Promise((r) => setTimeout(r, 200));
  }
  relances += 1;
  console.warn(`e2e : le pilote WebDriver ne répond plus, relance de tauri-driver (${relances})`);
  await arreterTauriDriver(tauriDriver);
  lancerTauriDriver();
  for (let i = 0; i < 100; i++) {
    if (await pilotePret()) return;
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error("e2e : tauri-driver ne répond pas vingt secondes après sa relance");
}

export const config = {
  runner: "local",
  specs: ["./specs/**/*.spec.js"],
  // On désigne ce qui exige un serveur local : une nouvelle spec sans serveur
  // tourne ainsi partout d'office.
  exclude: LOCAL_SERVERS
    ? []
    : [
        "./specs/ssh.spec.js", "./specs/ssh-mot-de-passe.spec.js", "./specs/ssh-cle-changee.spec.js",
        "./specs/sftp.spec.js",
        "./specs/rdp.spec.js", "./specs/rdp-reconnect.spec.js",
        "./specs/rdp-clipboard.spec.js", "./specs/rdp-fichiers.spec.js", "./specs/rdp-audio.spec.js", "./specs/rdp-lecteur.spec.js", "./specs/vnc.spec.js", "./specs/vnc-tls.spec.js", "./specs/vnc-fin.spec.js",
        "./specs/onglets-mixtes.spec.js", "./specs/enregistrer-et-connecter.spec.js",
        "./specs/enregistrement.spec.js", "./specs/journal-commandes.spec.js", "./specs/journal-doc.spec.js", "./specs/sante.spec.js",
        "./specs/restauration.spec.js", "./specs/vue-partagee.spec.js", "./specs/serie.spec.js",
        "./specs/collage.spec.js", "./specs/protection.spec.js", "./specs/reglages-dossier.spec.js", "./specs/parametres.spec.js",
      ],
  maxInstances: 1,
  // Régression visuelle, chargée seulement avec VISUEL=1 (elle multiplie par
  // vingt la durée de chaque fichier). Les références du dépôt sont celles de
  // la chaîne (ubuntu-latest) ; en local, les polices diffèrent et les
  // captures vont dans un dossier ignoré par git.
  services: !process.env.VISUEL ? [] : [
    ["visual", {
      baselineFolder: join(import.meta.dirname, process.env.CI ? "visuel/reference" : ".tmp/visuel-local/reference"),
      screenshotPath: join(import.meta.dirname, ".tmp/visuel"),
      formatImageName: "{tag}",
      // En CI, une référence absente doit faire échouer l'étape au lieu d'être
      // refabriquée (le test passerait sans rien comparer). VISUEL_INIT=1
      // amorce volontairement ; hors CI, les références locales se créent au
      // premier passage.
      autoSaveBaseline: !process.env.CI || !!process.env.VISUEL_INIT,
      // Toujours écrire la capture obtenue : sans référence, c'est le PNG à
      // copier dans e2e/visuel/reference.
      alwaysSaveActualImage: true,
      savePerInstance: false,
      blockOutStatusBar: false,
      blockOutToolBar: false,
    }],
  ],
  capabilities: [
    { "tauri:options": { application: APP }, "wdio:maxInstances": 1 },
  ],
  logLevel: "error",
  framework: "mocha",
  reporters: ["spec"],
  hostname: "127.0.0.1",
  port: EMBARQUE ? PORT_EMBARQUE : 4444,
  path: "/",
  // csp-violations.mjs : chaque scénario échoue s'il provoque une violation
  // de la politique de sécurité du contenu (refus silencieux sinon).
  mochaOpts: { ui: "bdd", timeout: 60000, require: ["./csp-violations.mjs"] },
  // Le défaut de WebdriverIO (3 s) est court pour une application native qui
  // démarre sur une machine occupée ; il vaut pour toute attente sans échéance.
  waitforTimeout: 10000,
  onPrepare: async () => {
    process.env.AVASH_E2E_SANDBOX = sandbox; // hérité par les workers
    seedSandbox(); // crée ~/.ssh + config (référence la clé cliente)
    if (LOCAL_SERVERS) {
      sshd = startSshd(); // génère cette clé dans ~/.ssh, démarre le sshd
      // Le lanceur peut mourir avant onComplete (pilote introuvable, panne) :
      // le sshd ne doit pas lui survivre, sans quoi il tient le port 2223 et
      // refuse la clé du passage suivant.
      if (sshd) process.once("exit", () => { try { sshd.kill(); } catch { /* déjà parti */ } });
      // Un sshd orphelin d'un passage précédent peut tenir le port 2223 : le
      // nôtre meurt alors sur le bind et l'orphelin refuse la nouvelle clé.
      // sshd n'écrit son fichier PID qu'après un bind réussi : son absence
      // trahit l'orphelin. (Sous Windows, startSshd rend null.)
      if (sshd) {
        let sortieSshd = null;
        sshd.once("exit", (code) => { sortieSshd = code; });
        // Le port peut ne jamais répondre (bind échoué, aucun orphelin) : on
        // laisse le contrôle du PID ci-dessous lever avec le journal.
        await waitForPort(SSH_PORT).catch(() => {});
        if (!existsSync(join(sshDir, "sshd.pid"))) {
          const chemLog = join(sshDir, "sshd.log");
          const journal = existsSync(chemLog)
            ? readFileSync(chemLog, "utf8").split("\n").slice(-10).join("\n")
            : "(pas de sshd.log)";
          throw new Error(
            `le sshd de test n'a pas démarré (sortie ${sortieSshd}) ; port ${SSH_PORT} déjà occupé par un sshd orphelin d'un run précédent ?\n--- fin de sshd.log ---\n${journal}`,
          );
        }
      }
    }
    // Les serveurs RDP de test sont démarrés PAR CHAQUE spec RDP (serveur dédié,
    // cf. rdp.spec/rdp-reconnect.spec) : pas de serveur partagé à coupler.
    // Avec le serveur embarqué, c'est `beforeSession` qui lance l'application.
    if (EMBARQUE) return;
    // Si 4444 répond déjà, un tauri-driver orphelin (lié à un ancien bac à
    // sable) piloterait la suite à la place du nouveau : on lève.
    if (await pilotePret()) {
      throw new Error("port 4444 déjà occupé : un tauri-driver orphelin d'un run précédent répond ; le tuer avant de relancer la suite");
    }
    lancerTauriDriver();
  },
  // Avant chaque processus fils, dans le lanceur (où vit `tauriDriver`) : on
  // relance le pilote s'il ne répond plus. Rien à faire en chemin embarqué.
  onWorkerStart: async (_cid, _caps, specs) => {
    if (EMBARQUE) return;
    await relancerPiloteSiMort();
    // Un fichier qui veut un autre trousseau simulé (TROUSSEAU_DES_SPECS) ou
    // l'accord au terminal local, puis le fichier suivant qui ne les veut
    // plus : l'application hérite de l'environnement du pilote, on relance
    // celui-ci avec le bon, sur un port natif neuf comme après une panne.
    const env = envAppPour(specs);
    if (signatureEnv(env) !== envDuPilote) {
      await arreterTauriDriver(tauriDriver);
      relances += 1;
      lancerTauriDriver(env);
      for (let i = 0; i < 100 && !(await pilotePret()); i++) await new Promise((r) => setTimeout(r, 200));
    }
  },
  // Avant CHAQUE fichier de spécifications : on remet le bac à sable dans son
  // état semé. L'application démarre ensuite et lit un état déterministe, quel
  // que soit ce qu'ont fait les fichiers précédents (spécification isolation).
  beforeSession: async (_config, _caps, specs) => {
    seedSandbox();
    if (EMBARQUE) appEmbarquee = await lancerAppEmbarquee(specs);
  },
  afterSession: async () => {
    if (EMBARQUE) { await arreterAppEmbarquee(appEmbarquee); appEmbarquee = null; }
  },
  // On attend que l'application soit prête avant le premier geste : avant le
  // premier rendu (front chargé, configuration lue), un clic frappe un DOM à
  // moitié câblé. `#host-list` reçoit toujours au moins un enfant à la fin du
  // rendu (une ligne d'hôte ou le message d'accueil).
  before: async () => {
    surveillerLesClics();
    await browser.waitUntil(
      async () =>
        browser.execute(() => {
          const l = document.getElementById("host-list");
          return document.readyState === "complete" && !!l && l.children.length > 0;
        }),
      { timeout: 30000, timeoutMsg: "l'application n'a jamais fini de démarrer" },
    );
    // Sans trousseau ni fichier de clés, rien ne couvre l'accueil : la phrase
    // de passe du journal n'est plus demandée au lancement, le bac à sable
    // neuf n'ayant aucun `keys.avk` à ouvrir (voir parametres.spec.js).
  },
  onComplete: async () => {
    if (tauriDriver) tauriDriver.kill();
    if (sshd) sshd.kill();
    // Sous Windows, on rend au sshd du système son fichier de clés d'admin.
    if (WINDOWS) restaurerSshdWindows();
    // Le bac à sable porte des clés privées de test : on le supprime, sauf
    // E2E_GARDER_SANDBOX (inspection après échec) ou bac fourni par l'appelant.
    if (!process.env.E2E_GARDER_SANDBOX && !SANDBOX_FOURNI) {
      // Un processus du moteur web peut encore écrire dans le bac à sable un
      // instant après la fin de l'application : on réessaie, puis on le dit
      // sans faire échouer une suite dont tous les scénarios ont passé.
      try {
        await supprimerDossier(sandbox, "le bac à sable");
      } catch (e) {
        console.warn(`bac à sable non supprimé (${e.message ?? e}) : il porte des clés de test, à effacer`);
      }
    }
  },
};
