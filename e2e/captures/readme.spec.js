// Les vues du README : accueil, terminal SSH, bureau RDP, et les cadres de la
// démonstration animée, pris aux moments clés le long du même parcours. Voir
// wdio.captures.conf.js et scripts/captures-readme.sh.
import { writeFileSync } from "node:fs";
import { attendreBureauConnecte, doubleCliquer, doubleCliquerHote } from "../specs/helpers.js";

const DOSSIER = process.env.CAPTURES_DOSSIER;
const CADRES = process.env.CAPTURES_CADRES;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

let numero = 0;
// Un cadre de la démonstration ; `fois` copies pour tenir la vue à l'écran
// (le montage joue les cadres à cadence fixe).
async function cadre(fois = 1) {
  if (!CADRES) return;
  await cacherCompteur();
  const png = await browser.saveScreenshot(`${CADRES}/${String(++numero).padStart(3, "0")}.png`);
  for (let i = 1; i < fois; i++) {
    writeFileSync(`${CADRES}/${String(++numero).padStart(3, "0")}.png`, png);
  }
}

// Option des captures : le compteur de session du bureau distant (images par
// seconde, débit, latence) est un outil de mesure, pas une vue du produit ; il
// reste caché dans les images. Reposé avant chaque prise : la page peut avoir
// été rechargée depuis.
async function cacherCompteur() {
  await browser.execute(() => {
    if (!window.__capturesSansCompteur) {
      // Une feuille construite : la CSP refuse un <style> en ligne.
      const feuille = new CSSStyleSheet();
      feuille.replaceSync(".rdp-hud { display: none !important; }");
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, feuille];
      window.__capturesSansCompteur = true;
    }
    for (const el of document.querySelectorAll(".rdp-hud")) el.style.setProperty("display", "none", "important");
  });
}

async function theme(voulu) {
  for (let i = 0; i < 3; i++) {
    const actuel = await browser.execute(() => document.documentElement.getAttribute("data-theme"));
    if (actuel === voulu) return;
    await $("#theme-toggle").click();
  }
}

describe("captures du README", () => {
  before(async () => {
    if (!DOSSIER) throw new Error("CAPTURES_DOSSIER absent : passer par scripts/captures-readme.sh");
    try { await browser.setWindowSize(1280, 800); } catch { /* pilote sans redimensionnement */ }
    // Une interface qui a déjà servi : des hôtes épinglés, d'autres ouverts
    // récemment. Des durées relatives, donc aucune date dans l'image.
    await browser.execute(() => {
      const ilYA = (minutes) => Date.now() - minutes * 60_000;
      localStorage.setItem("avash.epingles", JSON.stringify(["ssh:bastion", "ssh:pg-primaire", "ssh:fw-siege"]));
      localStorage.setItem("avash.usages", JSON.stringify([
        ["ssh:app", ilYA(5)], ["ssh:pg-primaire", ilYA(62)], ["ssh:web-1", ilYA(185)],
        ["rdp:rdp-win-01", ilYA(1500)], ["ssh:sw-coeur-1", ilYA(1560)], ["ssh:build", ilYA(5900)],
      ]));
      location.reload();
    });
    await pause(1500);
    await browser.waitUntil(async () => (await $$("#hotes-corps tr")).length > 10, { timeout: 10000 });
    await theme("dark");
    await pause(600);
  });

  it("accueil", async () => {
    // Le thème clair d'abord, pour le README seulement : la démonstration
    // reste en sombre d'un bout à l'autre.
    await theme("light");
    await pause(600);
    await browser.saveScreenshot(`${DOSSIER}/accueil-clair.png`);
    await theme("dark");
    await pause(600);
    await browser.saveScreenshot(`${DOSSIER}/accueil.png`);
    await cadre(4);
  });

  it("terminal SSH", async () => {
    await doubleCliquerHote("app");
    await browser.waitUntil(async () => (await $$(".state.live")).length > 0,
      { timeout: 20000, timeoutMsg: "session SSH jamais live" });
    await pause(1000);
    // Aucun cadre avant le « clear » ci-dessous : le shell de connexion peut
    // afficher une bannière. Les commandes ne montrent que le conteneur, et
    // rien qui porte une date ou une heure (ni `uptime`, ni `ls -l`) ; le
    // noyau, partagé avec la machine qui lance les captures, reste caché.
    // Frappe touche par touche : envoyées d'un bloc, des lettres se perdent.
    const taper = async (texte) => {
      for (const c of texte) {
        await browser.keys(c);
        await pause(12);
      }
      await browser.keys("Enter");
    };
    for (const commande of [
      "clear",
      "grep PRETTY_NAME /etc/os-release",
      "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub",
      "tree -F /srv/app",
      "cat /srv/app/config/nginx.conf",
    ]) {
      await taper(commande);
      await pause(600);
      await cadre();
    }
    await pause(800);
    await browser.saveScreenshot(`${DOSSIER}/terminal-ssh.png`);
    await cadre(3);
  });

  it("panneau SFTP", async () => {
    // L'arborescence de déploiement que porte l'image du sshd de
    // démonstration (e2e/captures/Containerfile.ssh).
    const site = "/srv/app";
    await $("#sftp-toggle").click();
    await browser.waitUntil(async () => (await $("#sftp-panel").getAttribute("class")).includes("open"),
      { timeout: 5000, timeoutMsg: "panneau SFTP jamais ouvert" });
    // La première liste (le dossier personnel) remplit aussi la barre de
    // chemin : taper avant qu'elle n'arrive, c'est se faire écraser.
    await browser.waitUntil(async () => (await $$("#sftp-list .sftp-entry")).length > 0,
      { timeout: 15000, timeoutMsg: "première liste SFTP jamais arrivée" });
    const barre = $("#sftp-path");
    // Valeur posée puis Entrée dispatchée : tapé touche par touche, un long
    // chemin perd des lettres sur une machine chargée.
    await browser.execute((c) => {
      const el = document.getElementById("sftp-path");
      el.focus();
      el.value = c;
      el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    }, site);
    await browser.waitUntil(async () => (await $$("#sftp-list .sftp-entry")).length >= 5,
      { timeout: 10000, timeoutMsg: "le panneau n'a pas listé l'arbre" });
    await pause(500);
    await cadre(2);
    // Une sauvegarde téléchargée : la file des transferts apparaît sous la
    // liste, avec sa ligne, sa progression et sa vitesse.
    const lignes = await $$("#sftp-list .sftp-entry");
    for (const el of lignes) {
      if ((await el.$(".nm").getProperty("textContent")) !== "backups") continue;
      await doubleCliquer(el);
      break;
    }
    await browser.waitUntil(async () => (await $$("#sftp-list .sftp-entry")).length >= 2 && (await barre.getValue()).endsWith("backups"),
      { timeout: 10000, timeoutMsg: "le panneau n'est pas entré dans backups" });
    for (const el of await $$("#sftp-list .sftp-entry")) {
      if ((await el.$(".nm").getProperty("textContent")) !== "db-weekly.sql.gz") continue;
      await browser.execute((e) => {
        e.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 200, clientY: 200 }));
      }, el);
      await $("#sftp-context").waitForDisplayed({ timeout: 3000 });
      await $('#sftp-context [data-act="download"]').click();
      break;
    }
    await browser.waitUntil(async () => (await $$("#sftp-transferts .sftp-transfert")).length > 0,
      { timeout: 10000, timeoutMsg: "aucune ligne de transfert" });
    await pause(700);
    await browser.saveScreenshot(`${DOSSIER}/sftp.png`);
    await cadre(3);
    await $("#sftp-toggle").click();
    await pause(300);
  });

  it("bureau RDP", async function () {
    const hote = process.env.CAPTURES_RDP_HOTE;
    if (!hote) return this.skip();
    await $("#manual-btn").click();
    await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
    await pause(400);
    await cadre(2);
    await browser.execute(() => {
      const r = document.querySelector('input[name="proto"][value="rdp"]');
      r.checked = true;
      r.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await pause(300);
    // Le formulaire RDP vide : pas de cadre une fois rempli, l'adresse et le
    // compte n'ont rien à faire dans la démonstration.
    await cadre(2);
    await $("#m-addr").setValue(hote);
    await $("#m-port").setValue(process.env.CAPTURES_RDP_PORT || "3389");
    await $("#m-user").setValue(process.env.CAPTURES_RDP_UTILISATEUR);
    await $("#m-password").setValue(process.env.CAPTURES_RDP_MDP);
    // Enregistré sous un nom, comme les autres hôtes : l'onglet porte ce nom.
    await browser.execute(() => {
      const c = document.getElementById("m-rdp-save");
      if (!c.checked) {
        c.checked = true;
        c.dispatchEvent(new Event("change", { bubbles: true }));
      }
    });
    await $("#m-rdp-name").setValue("bureau-xfce");
    await $("#m-submit").click();
    await pause(800);
    // Premier contact : l'application demande d'épingler le certificat du
    // serveur avant le moindre identifiant (et, pour un serveur sans NLA, de
    // s'en passer). Ces questions de premier contact ne sont pas le sujet de
    // la démonstration : on les accepte sans cadre.
    for (let i = 0; i < 3; i++) {
      const question = await $("#confirm-modal");
      if (!(await question.waitForDisplayed({ timeout: 8000 }).then(() => true, () => false))) break;
      await $("#confirm-ok").click();
      await pause(800);
    }
    const canvas = await $(".rdp-container canvas");
    await canvas.waitForExist({ timeout: 30000, timeoutMsg: "aucun canvas RDP" });
    await attendreBureauConnecte();
    // L'écran d'accueil de xrdp ne demande plus rien (compte fixé dans
    // l'image, e2e/captures/Containerfile.bureau) : Entrée ouvre la session,
    // puis on laisse le bureau et son tableau finir de se dessiner.
    await pause(1500);
    await canvas.click();
    await browser.keys("Enter");
    await pause(8000);
    await cadre(2);
    await pause(6000);
    await cacherCompteur();
    await pause(300);
    await browser.saveScreenshot(`${DOSSIER}/bureau-rdp.png`);
    await cadre(6);
  });
});
