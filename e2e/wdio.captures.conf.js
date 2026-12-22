// Captures d'écran du README (docs/captures/), prises sur l'application
// compilée par le même harnais que la suite bout en bout : bac à sable semé,
// sshd et bureau XFCE en conteneur (e2e/captures/Containerfile.*), que
// `scripts/captures-readme.sh` démarre avant de lancer ce fichier sous Xvfb.
//
// Ce n'est pas un test : rien n'est comparé, et ce fichier n'est pas dans la
// liste des spécifications de la suite.
import { appendFileSync, chmodSync, copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { ENV_APP, config as base } from "./wdio.conf.js";

// CAPTURES_LANGUE=en : le jeu anglais des captures (README.en.md, site/en).
if (process.env.CAPTURES_LANGUE === "en") {
  Object.assign(ENV_APP, { AVASH_LANGUE: "en", LANGUAGE: "en_US:en", LANG: "en_US.UTF-8", LC_ALL: "en_US.UTF-8" });
}

export const config = {
  ...base,
  specs: ["./captures/readme.spec.js"],
  beforeSession: async (...args) => {
    await base.beforeSession(...args);
    const sandbox = process.env.AVASH_E2E_SANDBOX;
    // La clé autorisée sur le sshd de démonstration, copiée dans le bac à
    // sable comme le serait celle d'un compte.
    const cle = join(sandbox, ".ssh", "id_app");
    copyFileSync(process.env.CAPTURES_SSH_CLE, cle);
    chmodSync(cle, 0o600);
    // Des hôtes plausibles en plus de ceux du bac à sable, pour que la barre
    // latérale paraisse habitée. Adresses documentaires (RFC 5737, 1918).
    // « app » est le seul joignable : le sshd en conteneur.
    appendFileSync(
      join(sandbox, ".ssh", "config"),
      [
        "Host bastion", "    HostName 203.0.113.10", "    User ops", "    #Folder: prod", "",
        "Host api-1", "    HostName 10.0.0.3", "    User deploy", "    #Folder: prod", "",
        "Host build", "    HostName 198.51.100.7", "    User ci", "    #Folder: lab", "",
        "Host app", `    HostName ${process.env.CAPTURES_SSH_HOTE}`, `    Port ${process.env.CAPTURES_SSH_PORT}`,
        `    User ${process.env.CAPTURES_SSH_UTILISATEUR}`, `    IdentityFile ${cle}`, "    #Folder: prod", "",
        ...[
          ["api-2", "10.0.0.4", "deploy", "prod"], ["pg-primaire", "10.0.4.10", "postgres", "prod/bases"],
          ["pg-replica", "10.0.4.11", "postgres", "prod/bases"], ["cache-1", "10.0.0.8", "ops", "prod"],
          ["pre-web-1", "10.20.0.2", "deploy", "preprod"], ["pre-api-1", "10.20.0.3", "deploy", "preprod"],
          ["fw-siege", "192.0.2.1", "netadmin", "reseau"], ["sw-coeur-1", "192.0.2.10", "netadmin", "reseau"],
          ["nas", "198.51.100.20", "ada", "lab"], ["runner-1", "198.51.100.8", "ci", "lab"],
        ].flatMap(([nom, adresse, compte, dossier]) =>
          [`Host ${nom}`, `    HostName ${adresse}`, `    User ${compte}`, `    #Folder: ${dossier}`, ""]),
      ].join("\n") + "\n",
    );
    // Un bureau RDP dans la liste : le fichier des hôtes RDP de l'application.
    const conf = join(sandbox, ".config", "avash");
    mkdirSync(conf, { recursive: true, mode: 0o700 });
    writeFileSync(
      join(conf, "rdp.yaml"),
      [
        "- id: rdp-win-01",
        "  name: win-01",
        "  host: 10.0.0.20",
        "  port: 3389",
        "  user: 'LAB\\admin'",
        "  width: 1280",
        "  height: 800",
        "  folder: lab",
        "",
      ].join("\n"),
      { mode: 0o600 },
    );
  },
};
