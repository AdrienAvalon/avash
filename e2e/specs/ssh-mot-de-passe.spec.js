// Mot de passe SSH refusé : la saisie est redemandée en disant le refus, trois
// fois au plus, au lieu de fermer l'onglet au premier échec. Un mot de passe
// mémorisé périmé, essayé d'office, laisse place à la saisie.
//
// Un sshd dédié, lancé par ce fichier, n'offre que `password`. Non root, il ne
// peut lire aucun mot de passe système : il refuse tout. C'est ce qu'il faut
// pour le refus ; l'acceptation d'une nouvelle saisie (et la mise à jour du
// trousseau) est couverte par les tests du cœur et de l'interface.
import { spawn, execFileSync, execSync } from "node:child_process";
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { userInfo } from "node:os";
import { doubleCliquerHote, findHostRow, waitForPort } from "./helpers.js";
import { LOCAL_SERVERS, WINDOWS } from "../wdio.conf.js";

const PORT = 2225;
const ALIAS = "mdp-refuse";
// Saisies factices, en constantes : une valeur écrite à côté de « password »
// passe pour un secret aux yeux des détecteurs de secrets.
const SAISIE_REFUSEE = "saisie-refusee";
const MEMORISE_PERIME = "memorise-perime";

/** Lance un sshd qui n'accepte que le mot de passe, sur 127.0.0.1:PORT. */
function lancerSshdMotDePasse() {
  const dossier = join(process.env.AVASH_E2E_SANDBOX, "sshd-mdp");
  rmSync(dossier, { recursive: true, force: true });
  mkdirSync(dossier, { recursive: true, mode: 0o700 });
  const cleHote = join(dossier, "hostkey");
  execFileSync("ssh-keygen", ["-t", "ed25519", "-f", cleHote, "-N", "", "-q"]);
  const cfg = join(dossier, "sshd_config");
  const lignes = [
    `Port ${PORT}`, "ListenAddress 127.0.0.1", `HostKey ${cleHote}`,
    `PidFile ${join(dossier, "sshd.pid")}`,
    "UsePAM no", "PasswordAuthentication yes", "KbdInteractiveAuthentication no",
    "PubkeyAuthentication no", "StrictModes no",
    // Les clés d'un éventuel agent sont essayées avant le mot de passe.
    "MaxAuthTries 50",
  ];
  const sshdBin = execSync(
    "command -v sshd || ls /usr/sbin/sshd 2>/dev/null || echo /usr/bin/sshd",
  ).toString().trim();
  // Depuis OpenSSH 9.8, des échecs d'authentification répétés font refuser
  // la source quelques secondes : ce scénario les enchaîne exprès. Option
  // inconnue des versions antérieures, posée seulement si sshd l'accepte.
  writeFileSync(cfg, [...lignes, "PerSourcePenalties no", ""].join("\n"));
  try {
    execFileSync(sshdBin, ["-t", "-f", cfg], { stdio: "ignore" });
  } catch {
    writeFileSync(cfg, [...lignes, ""].join("\n"));
  }
  return spawn(sshdBin, ["-D", "-f", cfg, "-E", join(dossier, "sshd.log")], { stdio: "ignore" });
}

/** Compte les ouvertures de la boîte de mot de passe : entre deux essais, elle
 *  se ferme et se rouvre trop vite pour qu'une attente la voie fermée. */
async function compterOuverturesBoite() {
  await browser.execute(() => {
    window.__ouverturesPass = 0;
    const boite = document.getElementById("pass-modal");
    let ouverte = boite.classList.contains("open");
    new MutationObserver(() => {
      const maintenant = boite.classList.contains("open");
      if (maintenant && !ouverte) window.__ouverturesPass++;
      ouverte = maintenant;
    }).observe(boite, { attributes: true, attributeFilter: ["class"] });
  });
}

async function attendreOuverture(n) {
  await browser.waitUntil(
    () => browser.execute((k) => window.__ouverturesPass >= k
      && document.getElementById("pass-modal").classList.contains("open"), n),
    { timeout: 20000, timeoutMsg: `la boîte de mot de passe ne s'est pas ouverte une ${n}e fois` },
  );
}

async function etatBoite() {
  return browser.execute(() => ({
    erreur: document.getElementById("pass-error").hidden ? null : document.getElementById("pass-error").textContent,
    memoriser: document.getElementById("pass-remember").checked,
  }));
}

async function repondre(valeur) {
  await browser.execute((v) => {
    document.getElementById("pass-input").value = v;
    document.getElementById("pass-remember").checked = false;
    document.getElementById("pass-form").requestSubmit();
  }, valeur);
}

describe("SSH : mot de passe refusé", () => {
  let sshd;
  before(async function () {
    // Sous Windows, la suite passe par le sshd du système, à clé seule.
    if (WINDOWS || !LOCAL_SERVERS) this.skip();
    sshd = lancerSshdMotDePasse();
    await waitForPort(PORT);
  });
  after(() => {
    if (sshd && sshd.exitCode === null) sshd.kill();
  });

  it("la connexion directe dit le refus, sans marqueur interne, et l'hôte reste enregistré", async () => {
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await $("#m-addr").setValue("127.0.0.1");
    await $("#m-port").setValue(String(PORT));
    await $("#m-user").setValue(userInfo().username);
    await $("#m-password").setValue(SAISIE_REFUSEE);
    await browser.execute((a) => {
      const c = document.getElementById("m-save");
      c.checked = true;
      c.dispatchEvent(new Event("change", { bubbles: true }));
      document.getElementById("m-alias").value = a;
    }, ALIAS);
    await $("#m-submit").click();
    await browser.waitUntil(async () => (await $("#m-error").getAttribute("hidden")) === null,
      { timeout: 20000, timeoutMsg: "le refus n'est pas affiché dans le formulaire" });
    const texte = await $("#m-error").getText();
    expect(texte).toContain("Authentification échouée");
    expect(texte).not.toContain("[AVASH_");
    await $("#m-cancel").click();
    await findHostRow(ALIAS, 10000);
  });

  it("un mot de passe mémorisé refusé, puis trois saisies refusées : redemandé, puis l'échec est dit", async () => {
    // Un mot de passe périmé au trousseau simulé de la suite, sous l'identifiant
    // de l'hôte : il part d'office au premier essai.
    await browser.execute((port, user, mdp) => window.__TAURI_INTERNALS__.invoke("password_save", {
      addr: "127.0.0.1", port, user, password: mdp,
    }), PORT, userInfo().username, MEMORISE_PERIME);
    await compterOuverturesBoite();
    await doubleCliquerHote(ALIAS);

    // 1. Le mot de passe mémorisé est refusé : la saisie est proposée, case
    //    « mémoriser » cochée pour qu'une saisie acceptée le remplace.
    await attendreOuverture(1);
    const premiere = await etatBoite();
    expect(premiere.erreur).toBe("Le mot de passe mémorisé a été refusé : saisissez-le de nouveau.");
    expect(premiere.memoriser).toBe(true);
    await repondre(SAISIE_REFUSEE);

    // 2 et 3. Chaque saisie refusée est redemandée, en disant le refus.
    for (const n of [2, 3]) {
      await attendreOuverture(n);
      const boite = await etatBoite();
      expect(boite.erreur).toBe("Mot de passe refusé, nouvelle tentative.");
      expect(boite.memoriser).toBe(false);
      await repondre(SAISIE_REFUSEE);
    }

    // Troisième saisie refusée : plus de boîte, l'onglet dit pourquoi.
    const titre = () => browser.execute(() => document.querySelector(".tab.active")?.title ?? "");
    await browser.waitUntil(async () => (await titre()).includes("Trois tentatives"),
      { timeout: 20000, timeoutMsg: "l'onglet ne s'est pas fermé sur l'échec" });
    expect(await browser.execute(() => window.__ouverturesPass)).toBe(3);
    expect(await $("#pass-modal").getAttribute("class")).not.toContain("open");
  });
});
