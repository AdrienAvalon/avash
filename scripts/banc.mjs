#!/usr/bin/env node
// Lanceur du banc de mesures : construit une ou deux références d'Avash, les
// fait tourner en alternance sur la même machine avec le harnais de l'arbre
// courant, puis compare.
//
// Usage :
//   node scripts/banc.mjs [--base <ref>] [--tete <ref>] [--jeu rapide|complet|endurance]
//                         [--repetitions N] [--sortie <dossier>] [--cache <dossier>]
//                         [--latence-ms N] [--informatif] [--forcer] [--garder]
//
//   --tete        référence mesurée (HEAD par défaut) ;
//   --base        référence de comparaison ; sans elle, une seule référence
//                 est mesurée (ligne de base) ;
//   --jeu         rapide (démarrage, frappe, flot, charge à 10 sessions, mire RDP, comme en PR),
//                 complet (tout sauf l'endurance, paliers 10/20/30, SFTP et
//                 micro-bancs Rust), endurance ;
//   --latence-ms  Linux : une passe SFTP de plus, avec cette latence
//                 aller-retour injectée sur la boucle locale (netem, sudo) ;
//   --informatif  publie la comparaison sans jamais échouer ;
//   --forcer      mesure même sur une machine chargée (chiffres douteux) ;
//   --garder      garde les worktrees de construction ;
//   --specs       remplace les scénarios du jeu (liste séparée par des
//                 virgules, chemins relatifs à e2e/), pour compléter un
//                 résultat existant dans la même --sortie.
//
// Variables passées aux scénarios : BANC_XRDP, BANC_XRDP_MDP, BANC_RDP_WINDOWS,
// BANC_RDP_WINDOWS_MDP (voir e2e/banc/sessions.spec.js).
//
// Les binaires construits restent dans le cache de la machine (jamais publiés :
// sous Windows ils portent la fonctionnalité `webdriver`). Le profil est celui
// de la publication (`--release`) : on mesure ce qui est livré.
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const WINDOWS = process.platform === "win32";
const RACINE = resolve(import.meta.dirname, "..");
const exe = (nom) => (WINDOWS ? `${nom}.exe` : nom);

/** Ordre des passes : base puis tête, puis tête puis base, etc. Alterner
 *  répartit la dérive de la machine (chauffe, tâches de fond) entre les deux. */
export function ordreAlterne(n, avecBase = true) {
  return Array.from({ length: n }, (_, i) => (!avecBase ? ["tete"] : i % 2 === 0 ? ["base", "tete"] : ["tete", "base"]));
}

/** Un nom de dossier sûr sur les trois systèmes, tiré d'une référence git. */
export function refSure(ref) {
  return ref.replace(/~/g, "-").replace(/[^A-Za-z0-9._-]/g, "-");
}

/** Les lignes `BANC {json}` qu'impriment les micro-bancs Rust. */
export function lignesBanc(texte) {
  const out = [];
  for (const l of texte.split(/\r?\n/)) {
    if (!l.startsWith("BANC ")) continue;
    try { out.push(JSON.parse(l.slice(5))); } catch { /* ligne tronquée : ignorée */ }
  }
  return out;
}

function options(argv) {
  const o = { specs: null, tete: "HEAD", base: null, jeu: "rapide", repetitions: 3, sortie: null, cache: null, latenceMs: null, informatif: false, forcer: false, garder: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const valeur = () => { const v = argv[++i]; if (v === undefined) throw new Error(`${a} attend une valeur`); return v; };
    if (a === "--tete") o.tete = valeur();
    else if (a === "--base") o.base = valeur();
    else if (a === "--jeu") o.jeu = valeur();
    else if (a === "--repetitions") o.repetitions = Number(valeur());
    else if (a === "--sortie") o.sortie = valeur();
    else if (a === "--cache") o.cache = valeur();
    else if (a === "--latence-ms") o.latenceMs = Number(valeur());
    else if (a === "--informatif") o.informatif = true;
    else if (a === "--forcer") o.forcer = true;
    else if (a === "--garder") o.garder = true;
    else if (a === "--specs") o.specs = valeur();
    else throw new Error(`option inconnue : ${a}`);
  }
  if (!["rapide", "complet", "endurance"].includes(o.jeu)) throw new Error(`jeu inconnu : ${o.jeu}`);
  if (!(o.repetitions >= 1)) throw new Error("--repetitions attend un entier positif");
  return o;
}

/** Sous Windows, seuls npm et npx sont des scripts (.cmd) qu'il faut lancer
 *  par le shell. Tout le reste s'exécute sans lui : cmd.exe prend `^` pour un
 *  caractère d'échappement, et « HEAD^{commit} » arriverait à git amputé
 *  (« git rev-parse : code 128 »). */
const parShell = (cmd) => WINDOWS && (cmd === "npm" || cmd === "npx");

function lancer(cmd, args, opts = {}) {
  console.log(`\n$ ${cmd} ${args.join(" ")}${opts.cwd ? `   (dans ${opts.cwd})` : ""}`);
  const r = spawnSync(cmd, args, { stdio: "inherit", shell: parShell(cmd), ...opts });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} : code ${r.status}`);
}

function capturer(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { encoding: "utf8", shell: parShell(cmd), maxBuffer: 64 * 1024 * 1024, ...opts });
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} : code ${r.status}\n${r.stderr}`);
  return r.stdout;
}

function tripletHote() {
  return /host: (\S+)/.exec(capturer("rustc", ["-vV"]))[1];
}

/** L'outillage de mesure vient de l'arbre courant : une référence plus
 *  ancienne ne l'a pas (exemple SFTP, micro-bancs), ou dans une version qui
 *  n'imprime pas de ligne BANC. Ce ne sont que des programmes de mesure : ils
 *  ne changent rien au binaire mesuré. */
function apporterOutillage(arbre) {
  for (const f of ["crates/avash/examples/banc_sftp.rs", "crates/avash/benches/config_ssh.rs", "crates/avash-ui/benches/utf8.rs", "rdp-sidecar/benches/rlgr.rs", "rdp-sidecar/benches/tuile.rs"]) {
    mkdirSync(join(arbre, f, ".."), { recursive: true });
    copyFileSync(join(RACINE, f), join(arbre, f));
  }
  const manifeste = join(arbre, "crates/avash/Cargo.toml");
  const s = readFileSync(manifeste, "utf8");
  if (!s.includes('name = "config_ssh"')) writeFileSync(manifeste, `${s.trimEnd()}\n\n[[bench]]\nname = "config_ssh"\nharness = false\n`);
  const sidecar = join(arbre, "rdp-sidecar/Cargo.toml");
  for (const nom of ["rlgr", "tuile"]) {
    const t = readFileSync(sidecar, "utf8");
    if (!t.includes(`name = "${nom}"`)) writeFileSync(sidecar, `${t.trimEnd()}\n\n[[bench]]\nname = "${nom}"\nharness = false\n`);
  }
}

/** Le worktree d'une référence, prêt à compiler avash-ui : outillage de
 *  mesure apporté, front construit (le binaire l'embarque) et processus RDP
 *  posé dans binaries/ (ressource embarquée, exigée avant la compilation,
 *  comme dans ci.yml). Idempotent. */
function preparerArbre(info, o) {
  const { arbre, commit } = info;
  if (!existsSync(arbre)) lancer("git", ["worktree", "add", "--detach", arbre, commit], { cwd: RACINE });
  apporterOutillage(arbre);
  const cibleSidecar = { ...process.env, CARGO_TARGET_DIR: join(o.cache, "cible-sidecar") };
  if (!existsSync(join(arbre, "web", "dist", "index.html"))) {
    lancer("npm", ["ci", "--no-audit", "--no-fund"], { cwd: join(arbre, "web") });
    lancer("npx", ["vite", "build"], { cwd: join(arbre, "web") });
  }
  lancer("cargo", ["build", "--locked", "--release", "--manifest-path", join(arbre, "rdp-sidecar", "Cargo.toml")], { env: cibleSidecar });
  mkdirSync(join(arbre, "crates/avash-ui/binaries"), { recursive: true });
  copyFileSync(join(o.cache, "cible-sidecar", "release", exe("avash-rdp")),
    join(arbre, "crates/avash-ui/binaries", `avash-rdp-${tripletHote()}${WINDOWS ? ".exe" : ""}`));
  // Sous Windows, le paquet embarque aussi le shell (tauri.windows.conf.json) :
  // le banc ne s'en sert pas, un fichier vide suffit à la compilation.
  if (WINDOWS) writeFileSync(join(arbre, "crates/avash-ui/binaries", `avash-shell-${tripletHote()}.exe`), "");
}

/** Construit une référence (profil release) et rend le dossier de ses binaires. */
function construire(ref, o) {
  const commit = capturer("git", ["rev-parse", "--verify", `${ref}^{commit}`], { cwd: RACINE }).trim();
  const court = commit.slice(0, 9);
  const binDir = join(o.cache, "bin", court);
  const arbre = join(o.cache, "arbres", `${refSure(ref)}-${court}`);
  const info = { ref, commit, binDir, arbre };
  if (existsSync(join(binDir, exe("avash-ui"))) && existsSync(join(binDir, exe("banc_sftp")))) {
    console.log(`\n${ref} (${court}) : binaires déjà construits dans ${binDir}`);
    return info;
  }
  preparerArbre(info, o);
  const cible = { ...process.env, CARGO_TARGET_DIR: join(o.cache, "cible") };
  // Sous Windows, le harnais passe par le serveur WebDriver embarqué : c'est
  // la seule fois où cette fonctionnalité est posée, et ce binaire ne quitte
  // pas la machine (cache du banc, jamais publié).
  lancer("cargo", ["build", "--locked", "--release", "-p", "avash-ui", ...(WINDOWS ? ["--features", "webdriver"] : [])], { cwd: arbre, env: cible });
  lancer("cargo", ["build", "--locked", "--release", "--example", "banc_sftp", "-p", "avash"], { cwd: arbre, env: cible });
  mkdirSync(binDir, { recursive: true });
  copyFileSync(join(o.cache, "cible", "release", exe("avash-ui")), join(binDir, exe("avash-ui")));
  copyFileSync(join(o.cache, "cible-sidecar", "release", exe("avash-rdp")), join(binDir, exe("avash-rdp")));
  copyFileSync(join(o.cache, "cible", "release", "examples", exe("banc_sftp")), join(binDir, exe("banc_sftp")));
  return info;
}

/** Les serveurs de test du harnais (arbre courant). */
function serveursDeTest() {
  for (const s of ["test-rdp-server"]) {
    if (!existsSync(join(RACINE, s, "target", "release", exe(s)))) {
      lancer("cargo", ["build", "--locked", "--release", "--manifest-path", join(RACINE, s, "Cargo.toml")]);
    }
  }
  if (!existsSync(join(RACINE, "test-rdp-server", "cert.pem"))) {
    throw new Error("test-rdp-server/cert.pem absent : voir e2e/README.md (certificat du serveur RDP de test)");
  }
}

const SPECS = {
  rapide: { specs: ["./banc/terminal.spec.js", "./banc/sessions.spec.js", "./banc/rdp.spec.js"], paliers: "10" },
  complet: { specs: ["./banc/terminal.spec.js", "./banc/sessions.spec.js", "./banc/rdp.spec.js", "./banc/sftp.spec.js"], paliers: "10,20,30" },
  endurance: { specs: ["./banc/endurance.spec.js"], paliers: "10" },
};

async function charge() {
  const { chargeMachine } = await import("../e2e/banc/commun.js");
  return chargeMachine();
}

function chargeExcessive(c) {
  return c.type === "loadavg-1min" ? c.valeur > 4 : c.valeur > 50;
}

/** Une passe du harnais sur un binaire, échantillons versés dans `json`. Rend
 *  vrai si tous ses scénarios ont abouti. */
async function passe(info, json, o, extra = {}) {
  const { lireResultat, ecrireResultat } = await import("../e2e/banc/commun.js");
  const avant = await charge();
  const env = {
    ...process.env,
    AVASH_E2E_APP: join(info.binDir, exe("avash-ui")),
    BANC_SORTIE: json,
    BANC_REFERENCE: info.ref,
    BANC_COMMIT: info.commit,
    BANC_SPECS: o.specs ?? SPECS[o.jeu].specs.join(","),
    BANC_PALIERS: SPECS[o.jeu].paliers,
    BANC_SFTP_BIN: join(info.binDir, exe("banc_sftp")),
    // Chaque passe a un dossier personnel neuf. Sans carte graphique, elle
    // recompilerait les shaders de WebKitGTK : deux secondes qui cacheraient le
    // démarrage de l'application.
    MESA_SHADER_CACHE_DIR: join(o.cache, "shaders"),
    ...extra,
  };
  const args = ["wdio", "run", "wdio.banc.conf.js"];
  const r = WINDOWS
    ? spawnSync("npx", args, { cwd: join(RACINE, "e2e"), env, stdio: "inherit", shell: true })
    : spawnSync("xvfb-run", ["-a", "-s", "-screen 0 1440x900x24", "npx", ...args], { cwd: join(RACINE, "e2e"), env, stdio: "inherit" });
  if (r.status !== 0) console.warn(`\n⚠ passe ${info.ref} : le harnais a rendu ${r.status}, un scénario au moins a échoué`);
  if (existsSync(json)) {
    const res = lireResultat(json);
    res.machine.chargeDepart ??= avant;
    res.machine.chargeFin = await charge();
    ecrireResultat(res, json);
  }
  return r.status === 0;
}

/** Micro-bancs Rust (jeu complet), versés dans `json`. */
async function microBancs(info, json, o) {
  const { verser } = await import("../e2e/banc/commun.js");
  const env = { ...process.env, BANC_SORTIE: json, BANC_REFERENCE: info.ref, BANC_COMMIT: info.commit };
  const arbre = info.arbre;
  // Binaires repris du cache : le worktree a pu être retiré depuis, et
  // avash-ui ne compile pas sans son front ni son processus RDP.
  preparerArbre(info, o);
  const sorties = [];
  const cible = { ...process.env, CARGO_TARGET_DIR: join(o.cache, "cible") };
  const cibleSidecar = { ...process.env, CARGO_TARGET_DIR: join(o.cache, "cible-sidecar") };
  // Chacun à part : un micro-banc qui échoue ne prive pas les autres.
  for (const [args, cwd, env] of [
    [["bench", "--locked", "-p", "avash", "--bench", "config_ssh"], arbre, cible],
    [["bench", "--locked", "-p", "avash-ui", "--bench", "utf8"], arbre, cible],
    [["bench", "--locked", "--bench", "rlgr"], join(arbre, "rdp-sidecar"), cibleSidecar],
    [["bench", "--locked", "--bench", "tuile"], join(arbre, "rdp-sidecar"), cibleSidecar],
  ]) {
    try {
      sorties.push(capturer("cargo", args, { cwd, env }));
    } catch (e) {
      console.warn(`\n⚠ micro-banc ${info.ref} (cargo ${args.slice(0, 5).join(" ")}) : ${e.message.split("\n").slice(0, 3).join(" | ")}`);
    }
  }
  const ancien = process.env.BANC_SORTIE;
  Object.assign(process.env, env);
  for (const l of lignesBanc(sorties.join("\n"))) verser(l.cle, { unite: l.unite, sens: l.sens }, l.echantillons);
  if (ancien === undefined) delete process.env.BANC_SORTIE; else process.env.BANC_SORTIE = ancien;
}

async function principal() {
  const o = options(process.argv.slice(2));
  o.cache ??= WINDOWS ? join(process.env.LOCALAPPDATA ?? homedir(), "avash-banc") : join(homedir(), ".cache", "avash-banc");
  o.sortie ??= join(RACINE, "e2e", "banc", "resultats", new Date().toISOString().replace(/[:.]/g, "-"));
  // Chemins absolus : le harnais tourne depuis e2e/, où un chemin relatif
  // désignerait un autre dossier.
  o.sortie = resolve(o.sortie);
  o.cache = resolve(o.cache);
  mkdirSync(o.sortie, { recursive: true });

  const depart = await charge();
  if (chargeExcessive(depart) && !o.forcer) {
    console.error(`machine chargée (${depart.valeur} ${depart.type}) : les chiffres seraient faux. Attendre, ou --forcer.`);
    return 1;
  }

  serveursDeTest();
  const refs = { tete: construire(o.tete, o) };
  if (o.base) refs.base = construire(o.base, o);
  const json = (role) => join(o.sortie, `${role}.json`);

  let abouties = 0;
  for (const [i, ordre] of ordreAlterne(o.repetitions, !!o.base).entries()) {
    for (const role of ordre) {
      console.log(`\n══ répétition ${i + 1}/${o.repetitions} : ${role} (${refs[role].ref}) ══`);
      if (await passe(refs[role], json(role), o) && role === "tete") abouties++;
    }
  }
  // Un incident sur une passe se compense ; un scénario qui échoue à toutes ne
  // laisse aucune ligne dans le tableau, surtout s'il échoue aussi sur la base.
  const enPanne = abouties === 0;
  if (enPanne) console.error("✗ aucune passe de la tête n'a abouti : voir les scénarios en échec plus haut");
  if (o.jeu === "complet") {
    for (const role of Object.keys(refs)) await microBancs(refs[role], json(role), o);
    if (o.latenceMs && !WINDOWS) {
      const delai = `${o.latenceMs / 2}ms`;
      lancer("sudo", ["tc", "qdisc", "add", "dev", "lo", "root", "netem", "delay", delai]);
      try {
        for (const role of Object.keys(refs)) {
          await passe(refs[role], json(role), o, { BANC_SPECS: "./banc/sftp.spec.js", BANC_LATENCE_MS: String(o.latenceMs) });
        }
      } finally {
        lancer("sudo", ["tc", "qdisc", "del", "dev", "lo", "root"]);
      }
    }
  }

  if (!o.garder) {
    for (const r of Object.values(refs)) {
      if (existsSync(r.arbre)) spawnSync("git", ["worktree", "remove", "--force", r.arbre], { cwd: RACINE, stdio: "inherit" });
    }
  }

  if (!o.base) {
    const { lireResultat, stats, mesuresPerdues } = await import("../e2e/banc/commun.js");
    const r = lireResultat(json("tete"));
    console.log(`\nLigne de base ${r.reference} (${r.commit.slice(0, 9)}), ${r.plateforme} :`);
    for (const [cle, m] of Object.entries(r.metriques)) {
      const s = stats(m.echantillons);
      console.log(`  ${cle.padEnd(34)} ${s ? `médiane ${s.mediane.toFixed(1)} ${m.unite}, p95 ${s.p95.toFixed(1)}, n=${s.n}` : "aucun échantillon"}`);
    }
    if (r.absents.length) console.log(`  non mesurés : ${r.absents.join(" ; ")}`);
    console.log(`\nRésultat : ${json("tete")}`);
    // Une référence seule se juge sur les plafonds absolus (fuite de mémoire
    // en endurance) : rien à comparer, mais une pente trop forte échoue.
    const { depassementsAbsolus } = await import("../e2e/banc/comparer.js");
    const seuils = JSON.parse(readFileSync(join(RACINE, "e2e", "banc", "seuils.json"), "utf8"));
    const d = depassementsAbsolus(r, seuils, o.jeu === "endurance");
    for (const x of d) console.error(`✗ plafond : ${x}`);
    const perdues = mesuresPerdues(r);
    for (const x of perdues) console.error(`✗ ${x} : mesure perdue`);
    return (d.length || perdues.length || enPanne) && !o.informatif ? 1 : 0;
  }
  const args = [join(RACINE, "e2e", "banc", "comparer.js"), json("base"), json("tete"), "--markdown", join(o.sortie, "comparaison.md")];
  if (o.informatif) args.push("--informatif");
  const r = spawnSync(process.execPath, args, { stdio: "inherit" });
  console.log(`\nComparaison : ${join(o.sortie, "comparaison.md")}`);
  if (enPanne && !o.informatif) return 1;
  return r.status ?? 1;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  principal().then((code) => { process.exitCode = code; }, (e) => { console.error(e.message); process.exitCode = 1; });
}

