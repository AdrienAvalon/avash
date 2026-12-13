// Clé d'hôte SSH changée : le cœur refuse la connexion, le dit à la page par
// le marqueur que le front reconnaît (`isHostKeyChanged`, web/filters.ts), et
// ne touche pas à known_hosts.
//
// La question « oublier l'ancienne clé et réessayer ? » se pose ensuite dans
// une boîte native, qu'aucun pilote WebDriver ne conduit : c'est voulu, la
// page ne doit pas pouvoir y répondre. Son texte et son accord sont éprouvés
// côté Rust (`cle_hote`), la reconnaissance du marqueur côté front
// (`terminal-session.dom.test.ts`). Ici, la jointure entre les deux, et ce qui
// ne passe par aucune boîte :
//
// 1. un sshd dont la clé n'est pas celle que known_hosts retient : refus avec
//    le marqueur, known_hosts identique octet pour octet ;
// 2. la page ne peut pas faire ouvrir la boîte pour un onglet sans question.
//
// La connexion part de la commande que la connexion directe appelle
// (`pty_open_manual`) et non du formulaire : le formulaire demanderait la
// boîte native aussitôt, et la suite resterait suspendue à une réponse.
import { spawn, execFileSync, execSync } from "node:child_process";
import { mkdirSync, writeFileSync, readFileSync, existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import { userInfo } from "node:os";
import { waitForPort } from "./helpers.js";
import { LOCAL_SERVERS, WINDOWS } from "../wdio.conf.js";

const PORT = 2226;
const MARQUEUR = "[AVASH_HOST_KEY_CHANGED]";

/** Le sshd de ce fichier, sa clé d'hôte, et une autre clé pour known_hosts. */
function preparer() {
  const dossier = join(process.env.AVASH_E2E_SANDBOX, "sshd-cle-changee");
  rmSync(dossier, { recursive: true, force: true });
  mkdirSync(dossier, { recursive: true, mode: 0o700 });
  const cleHote = join(dossier, "hostkey");
  const autre = join(dossier, "autre");
  execFileSync("ssh-keygen", ["-t", "ed25519", "-f", cleHote, "-N", "", "-q"]);
  execFileSync("ssh-keygen", ["-t", "ed25519", "-f", autre, "-N", "", "-q"]);
  const cfg = join(dossier, "sshd_config");
  writeFileSync(cfg, [
    `Port ${PORT}`, "ListenAddress 127.0.0.1", `HostKey ${cleHote}`,
    `PidFile ${join(dossier, "sshd.pid")}`,
    "UsePAM no", "PasswordAuthentication yes", "KbdInteractiveAuthentication no",
    "PubkeyAuthentication no", "StrictModes no", "",
  ].join("\n"));
  const sshdBin = execSync(
    "command -v sshd || ls /usr/sbin/sshd 2>/dev/null || echo /usr/bin/sshd",
  ).toString().trim();
  const sshd = spawn(sshdBin, ["-D", "-f", cfg, "-E", join(dossier, "sshd.log")], { stdio: "ignore" });
  // known_hosts retient pour [127.0.0.1]:PORT une clé qui n'est pas celle du
  // serveur : la connexion voit une clé « changée » dès le premier échange.
  const [type, cle] = readFileSync(`${autre}.pub`, "utf8").trim().split(/\s+/);
  const dossierSsh = join(process.env.AVASH_E2E_SANDBOX, ".ssh");
  mkdirSync(dossierSsh, { recursive: true, mode: 0o700 });
  const knownHosts = join(dossierSsh, "known_hosts");
  const avant = existsSync(knownHosts) ? readFileSync(knownHosts, "utf8") : "";
  writeFileSync(knownHosts, `${avant}${avant && !avant.endsWith("\n") ? "\n" : ""}[127.0.0.1]:${PORT} ${type} ${cle}\n`, { mode: 0o600 });
  return { sshd, knownHosts };
}

describe("SSH : clé d'hôte changée", () => {
  let sshd;
  let knownHosts;
  before(async function () {
    // Sous Windows, la suite passe par le sshd du système, dont la clé d'hôte
    // ne se change pas pour un essai.
    if (WINDOWS || !LOCAL_SERVERS) this.skip();
    ({ sshd, knownHosts } = preparer());
    await waitForPort(PORT);
  });
  after(() => {
    if (sshd && sshd.exitCode === null) sshd.kill();
  });

  it("la connexion est refusée avec le marqueur, et known_hosts n'est pas touché", async () => {
    const avant = readFileSync(knownHosts);
    const issue = await browser.execute(async (port, user) => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      return invoke("pty_open_manual", {
        id: 987654, addr: "127.0.0.1", port, user, password: "saisie-factice",
        keyPath: null, cols: 80, rows: 24,
      }).then((v) => ({ ok: true, v }), (e) => ({ ok: false, e: String(e) }));
    }, PORT, userInfo().username);
    expect(issue.ok).toBe(false);
    expect(issue.e).toContain(MARQUEUR);
    expect(readFileSync(knownHosts).equals(avant)).toBe(true);
  });

  it("la page ne peut pas faire ouvrir la boîte pour un onglet sans question", async () => {
    const issue = await browser.execute(async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      return invoke("ssh_accord_cle_changee", { id: 123456, anglais: false })
        .then((v) => ({ ok: true, v }), (e) => ({ ok: false, e: String(e) }));
    });
    expect(issue.ok).toBe(false);
    expect(issue.e).toMatch(/Aucune clé d'hôte changée/);
  });
});
