// Serveur qui ne parle que l'ancienne sécurité RDP (chiffrement RC4, serveur
// non authentifié) : le cas signalé par Adrien le 2 décembre 2026 (ticket
// #212), un xrdp Debian en `security_layer=negotiate` dont le service ne peut
// pas lire sa clé privée, et qu'il ne peut pas reconfigurer. L'application
// refusait sans issue. Elle doit désormais expliquer ce que ce mode coûte,
// proposer de continuer, respecter le refus, et ne retenir l'accord que si
// on le lui demande (« toujours pour cet hôte »).
//
// Un faux serveur suffit pour le dialogue : il répond à toute négociation
// X.224 par une sélection vide (PROTOCOL_RDP), comme le vrai, y compris quand
// TLS lui est offert (la sonde du processus RDP). À la requête MCS, il annonce
// un chiffrement RC4 à 40 bits : même avec l'accord de l'utilisateur, celui-là
// reste refusé, et le dire est la fin de chaîne vérifiable ici. La session
// complète (RC4 à 128 bits, écran, renouvellement des clés) se joue contre un
// vrai xrdp, dans la conformité (`scripts/conformite.sh standard`).
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createServer } from "node:net";
import { waitForPort } from "./helpers.js";

const PORT = 33904;
let srv;

/** Connection Confirm X.224 avec RDP_NEG_RSP, protocole retenu : 0 (standard). */
const SECURITE_STANDARD_RETENUE = Buffer.from("030000130ed000001234000200080000000000", "hex");

/** Réponse MCS (Connect-Response) d'un serveur en sécurité standard : aléa,
 *  certificat propriétaire (clé RSA d'exemple de MS-RDPBCGR §4.8), méthode de
 *  chiffrement 40 bits, niveau « bas ». Fabriquée par les tests du processus
 *  RDP (`reponse_mcs`), méthode et niveau ramenés à 1. */
const REPONSE_MCS_40_BITS = Buffer.from(
  "0300014a02f0807f6682013e0a0100020100301a020122020102020100020101020100020101020300ffff02010204820118" +
  "000500147c0001810e14000101010001c0004d63446e8100010c080004000800030c0c00eb030100ec030000020cec000100" +
  "00000100000020000000b8000000808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f01000000" +
  "010000000100000006005c005253413148000000000200003f0000000100010037a870fe9ab9a854cb9879447ab9eb3806ea" +
  "26a147ea19705df352887021b59e50b4e1f51ad82d514d1aad797c8946b0cc667402d8285d9dd7cafc600f38f9b300000000" +
  "0000000008004800000000000000000000000000000000000000000000000000000000000000000000000000000000000000" +
  "000000000000000000000000000000000000000000000000000000000000",
  "hex",
);

function demarrerFauxServeur(port) {
  const s = createServer((sock) => {
    // On accumule les octets et l'on répond par TPKT complet (longueur aux
    // octets 2-3) : TCP peut livrer une requête en plusieurs morceaux (vu sur
    // le job macOS de la chaîne, voir rdp-tls-herite.spec.js).
    let tampon = Buffer.alloc(0);
    let recus = 0;
    sock.on("data", (bloc) => {
      tampon = Buffer.concat([tampon, bloc]);
      while (tampon.length >= 4 && tampon.length >= tampon.readUInt16BE(2)) {
        tampon = tampon.subarray(tampon.readUInt16BE(2));
        recus += 1;
        // 1 : la négociation. 2 : la requête MCS. Le reste ne compte plus.
        if (recus === 1) sock.write(SECURITE_STANDARD_RETENUE);
        else if (recus === 2) sock.write(REPONSE_MCS_40_BITS);
      }
    });
    sock.on("error", () => {});
  });
  s.listen(port, "127.0.0.1");
  return s;
}

async function ouvrirConnexionDirecte(port, nomEnregistre = null) {
  await $("#manual-btn").click();
  await $("#manual-modal").waitForDisplayed({ timeout: 5000 });
  await browser.execute(() => {
    const r = document.querySelector('input[name="proto"][value="rdp"]');
    r.checked = true;
    r.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await $("#m-addr").setValue("127.0.0.1");
  await $("#m-port").setValue(String(port));
  await $("#m-user").setValue("test");
  await $("#m-password").setValue("test");
  if (nomEnregistre) {
    await browser.execute((nom) => {
      const c = document.getElementById("m-rdp-save");
      c.checked = true;
      c.dispatchEvent(new Event("change", { bubbles: true }));
      document.getElementById("m-rdp-name").value = nom;
    }, nomEnregistre);
  }
  await $("#m-submit").click();
}

async function texteAffiche() {
  return browser.execute(() =>
    [...document.querySelectorAll(".toast, .rdp-closed")].map((e) => e.textContent).join(" | "));
}

/** Attend que la fin de chaîne s'affiche, et dit ce qu'il y avait à l'écran sinon. */
async function attendreRefus40Bits() {
  let texte = "";
  try {
    await browser.waitUntil(async () => {
      texte = await texteAffiche();
      return texte.includes("40 bits");
    }, { timeout: 25000, timeoutMsg: "le refus du chiffrement à 40 bits ne s'est pas affiché" });
  } catch (cause) {
    throw new Error(`le refus du chiffrement à 40 bits ne s'est pas affiché ; à l'écran : ${texte}`, { cause });
  }
  return texte;
}

async function fermerOnglets() {
  await browser.execute(() => document.querySelectorAll(".tab .close").forEach((c) => c.click()));
  await browser.waitUntil(async () => (await $$(".rdp-container")).length === 0, { timeout: 5000 });
}

/** Audit axe-core d'une zone, comme axe.spec.js : les violations, lisibles. */
async function violationsAxe(selecteur) {
  const require = createRequire(import.meta.url);
  await browser.execute(readFileSync(require.resolve("axe-core/axe.min.js"), "utf8"));
  return browser.executeAsyncScript(
    `const done = arguments[arguments.length - 1];
     window.axe.run(arguments[0], { resultTypes: ["violations"] })
       .then((r) => done(r.violations.map((v) => v.id + " : " + v.help + " (" + v.nodes.map((n) => n.target.join(" ")).join(", ") + ")")))
       .catch((e) => done(["axe-erreur : " + String(e)]));`,
    [selecteur],
  );
}

describe("RDP — serveur qui ne parle que l'ancienne sécurité RDP (ticket #212)", () => {
  before(async () => { srv = demarrerFauxServeur(PORT); await waitForPort(PORT); });
  after(() => { srv?.close(); });
  afterEach(async () => {
    // Une boîte restée ouverte par un échec ne doit pas emporter la suite.
    if (await $("#confirm-modal").isDisplayed()) await $("#confirm-cancel").click();
    await fermerOnglets();
  });

  it("explique ce que la sécurité standard coûte, propose de continuer, et respecte le refus", async () => {
    await ouvrirConnexionDirecte(PORT);
    await $("#confirm-modal").waitForDisplayed({ timeout: 25000, timeoutMsg: "aucune proposition de sécurité RDP standard" });
    const texte = await $("#confirm-modal").getText();
    // Les trois faits, dits sans détour.
    expect(texte).toMatch(/chiffrement faible \(RC4\)|weak encryption \(RC4\)/);
    expect(texte).toMatch(/serveur non authentifié|unauthenticated server/);
    expect(texte).toMatch(/lire le mot de passe et toute la session|read the password and the whole session/);
    // Le vrai remède, côté serveur, vient du processus RDP.
    expect(texte).toMatch(/adduser xrdp ssl-cert/);
    // Connexion directe : pas de fiche où inscrire un accord durable.
    expect(await $("#confirm-autre").isDisplayed()).toBe(false);
    // Le renoncement est le bouton focalisé : Entrée par réflexe ne consent pas.
    await browser.waitUntil(async () => browser.execute(() => document.activeElement?.id === "confirm-cancel"),
      { timeout: 3000, timeoutMsg: "le focus n'est pas sur « Annuler »" });
    expect(await violationsAxe("#confirm-box")).toEqual([]);
    await browser.keys("Enter");
    await browser.waitUntil(async () => (await $$(".rdp-closed")).length > 0,
      { timeout: 10000, timeoutMsg: "le refus n'a pas laissé l'onglet fermé" });
    // Refusé : aucune marque de session dégradée, aucune seconde question.
    expect(await $$(".rdp-securite-faible")).toHaveLength(0);
    expect(await $("#confirm-modal").isDisplayed()).toBe(false);
  });

  it("« pour cette fois » réessaie, et un chiffrement à 40 bits reste refusé avec son explication", async () => {
    await ouvrirConnexionDirecte(PORT);
    await $("#confirm-modal").waitForDisplayed({ timeout: 25000, timeoutMsg: "aucune proposition de sécurité RDP standard" });
    await $("#confirm-ok").click();
    const texte = await attendreRefus40Bits();
    // Le message nomme le réglage à changer, et la question ne revient pas.
    expect(texte).toMatch(/crypt_level=high/);
    expect(await $("#confirm-modal").isDisplayed()).toBe(false);
    expect(await $$(".rdp-securite-faible")).toHaveLength(0);
  });

  it("« toujours pour cet hôte » inscrit l'accord dans la fiche du bureau, et seulement là", async () => {
    const NOM = "xrdp-ancienne-securite";
    const fiche = () => browser.execute(async (nom) => {
      const hotes = await window.__TAURI_INTERNALS__.invoke("rdp_hosts");
      const h = hotes.find((x) => x.name === nom);
      return h ? { connu: true, accord: h.securite_standard === true, sansNla: h.sans_nla === true } : { connu: false };
    }, NOM);

    await ouvrirConnexionDirecte(PORT, NOM);
    await $("#confirm-modal").waitForDisplayed({ timeout: 25000, timeoutMsg: "aucune proposition de sécurité RDP standard" });
    // Bureau enregistré : les deux acceptations sont proposées, distinctes.
    expect(await $("#confirm-autre").isDisplayed()).toBe(true);
    expect(await $("#confirm-autre").getText()).toMatch(/Toujours pour cet hôte|Always for this host/);
    expect(await $("#confirm-ok").getText()).toMatch(/Continuer pour cette fois|Continue this time/);
    expect(await violationsAxe("#confirm-box")).toEqual([]);
    // Tant que rien n'est accepté, rien n'est inscrit.
    expect(await fiche()).toEqual({ connu: true, accord: false, sansNla: false });
    await $("#confirm-autre").click();
    await attendreRefus40Bits();
    // L'accord est dans la fiche, et n'en a entraîné aucun autre.
    expect(await fiche()).toEqual({ connu: true, accord: true, sansNla: false });
  });
});
