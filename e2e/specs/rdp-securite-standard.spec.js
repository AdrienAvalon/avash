// Serveur qui ne parle que l'ancienne sécurité RDP (chiffrement RC4, serveur
// non authentifié), par exemple un xrdp Debian en `security_layer=negotiate`
// dont le service ne peut pas lire sa clé privée.
//
// La question se pose dans une boîte native, qu'aucun pilote WebDriver ne
// conduit : c'est voulu, la page ne doit pas pouvoir y répondre. Ses textes,
// ses issues et l'accord qu'elle donne sont éprouvés côté Rust (`rdp_standard`,
// `tests_sidecar_factice`), la session complète contre un xrdp
// (`scripts/conformite.sh standard`). Ici, les trois refus qui ne doivent
// ouvrir AUCUNE boîte :
//
// 1. un serveur qu'Avash refuserait de toute façon (RC4 à 40 bits) : le refus
//    et son explication sortent avant toute question ;
// 2. un hôte qu'Avash connaît en TLS et qui se dit soudain « standard
//    seule » : la signature d'un abaissement par interception ;
// 3. la page elle-même : elle ne peut ni passer l'accord à `rdp_open`, ni
//    l'inscrire dans une fiche, ni faire ouvrir la boîte pour un bureau qui
//    n'a pas été refusé.
//
// Deux faux serveurs suffisent : ils répondent à toute négociation X.224 par
// une sélection vide (PROTOCOL_RDP), y compris quand TLS leur est offert (la
// sonde du processus RDP), puis à la requête MCS par une réponse fabriquée
// par les tests du processus RDP (aléa, certificat propriétaire, clé RSA
// d'exemple de MS-RDPBCGR §4.8), l'un en RC4 à 40 bits, l'autre à 128 bits.
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { dirname, join } from "node:path";
import { waitForPort } from "./helpers.js";

const PORT = 33904;
const PORT_128 = 33905;
let srv;
let srv128;

/** Connection Confirm X.224 avec RDP_NEG_RSP, protocole retenu : 0 (standard). */
const SECURITE_STANDARD_RETENUE = Buffer.from("030000130ed000001234000200080000000000", "hex");

/** Réponse MCS d'un serveur en sécurité standard, RC4 à 40 bits, niveau « bas ». */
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

/** La même, RC4 à 128 bits : celle qu'Avash accepterait, sur accord. */
const REPONSE_MCS_128_BITS = Buffer.from(
  "0300014a02f0807f6682013e0a0100020100301a020122020102020100020101020100020101020300ffff02010204820118" +
  "000500147c0001810e14000101010001c0004d63446e8100010c080004000800030c0c00eb030100ec030000020cec000200" +
  "00000300000020000000b8000000808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f01000000" +
  "010000000100000006005c005253413148000000000200003f0000000100010037a870fe9ab9a854cb9879447ab9eb3806ea" +
  "26a147ea19705df352887021b59e50b4e1f51ad82d514d1aad797c8946b0cc667402d8285d9dd7cafc600f38f9b300000000" +
  "0000000008004800000000000000000000000000000000000000000000000000000000000000000000000000000000000000" +
  "000000000000000000000000000000000000000000000000000000000000",
  "hex",
);

/** Empreinte d'un certificat TLS, telle qu'Avash l'épingle : sans préfixe. */
const EMPREINTE_TLS = "3f5a9c0d17e2b4a68895c1d2e3f405162738495a6b7c8d9e0f1a2b3c4d5e6f70";

function demarrerFauxServeur(port, reponseMcs) {
  const s = createServer((sock) => {
    // On accumule les octets et l'on répond par TPKT complet (longueur aux
    // octets 2-3) : TCP peut livrer une requête en plusieurs morceaux.
    let tampon = Buffer.alloc(0);
    let recus = 0;
    sock.on("data", (bloc) => {
      tampon = Buffer.concat([tampon, bloc]);
      while (tampon.length >= 4 && tampon.length >= tampon.readUInt16BE(2)) {
        tampon = tampon.subarray(tampon.readUInt16BE(2));
        recus += 1;
        // 1 : la négociation. 2 : la requête MCS. Le reste ne compte plus.
        if (recus === 1) sock.write(SECURITE_STANDARD_RETENUE);
        else if (recus === 2) sock.write(reponseMcs);
      }
    });
    sock.on("error", () => {});
  });
  s.listen(port, "127.0.0.1");
  return s;
}

/** Le fichier de confiance du bac à sable (voir wdio.conf.js, AVASH_HOME). */
function fichierDeConfiance() {
  return join(process.env.AVASH_E2E_SANDBOX, ".config", "avash", "rdp_known_hosts");
}

async function ouvrirConnexionDirecte(port) {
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
  await $("#m-submit").click();
}

async function texteAffiche() {
  return browser.execute(() =>
    [...document.querySelectorAll(".toast, .rdp-closed")].map((e) => e.textContent).join(" | "));
}

/** Attend qu'un refus s'affiche, et dit ce qu'il y avait à l'écran sinon. */
async function attendreRefus(fragment) {
  let texte = "";
  try {
    await browser.waitUntil(async () => {
      texte = await texteAffiche();
      return texte.includes(fragment);
    }, { timeout: 30000, timeoutMsg: `le refus « ${fragment} » ne s'est pas affiché` });
  } catch (cause) {
    throw new Error(`le refus « ${fragment} » ne s'est pas affiché ; à l'écran : ${texte}`, { cause });
  }
  return texte;
}

async function fermerOnglets() {
  await browser.execute(() => document.querySelectorAll(".tab .close").forEach((c) => c.click()));
  await browser.waitUntil(async () => (await $$(".rdp-container")).length === 0, { timeout: 5000 });
}

describe("RDP : serveur qui ne parle que l'ancienne sécurité RDP", () => {
  before(async () => {
    srv = demarrerFauxServeur(PORT, REPONSE_MCS_40_BITS);
    srv128 = demarrerFauxServeur(PORT_128, REPONSE_MCS_128_BITS);
    await waitForPort(PORT);
    await waitForPort(PORT_128);
  });
  after(() => { srv?.close(); srv128?.close(); });
  afterEach(async () => {
    rmSync(fichierDeConfiance(), { force: true });
    await fermerOnglets();
  });

  it("refuse d'emblée un chiffrement RC4 à 40 bits, avec son explication et sans poser de question", async () => {
    await ouvrirConnexionDirecte(PORT);
    const texte = await attendreRefus("40 bits");
    // Le message nomme le réglage à changer côté serveur.
    expect(texte).toMatch(/crypt_level=high/);
    // Aucune boîte de la page, aucune marque de session dégradée, et rien
    // n'a été épinglé pour un serveur que l'on refuse.
    expect(await $("#confirm-modal").isDisplayed()).toBe(false);
    expect(await $$(".rdp-securite-faible")).toHaveLength(0);
    expect(existsSync(fichierDeConfiance())).toBe(false);
  });

  it("refuse sans question un hôte connu en TLS qui se dit soudain « standard seule »", async () => {
    // Avash a déjà rejoint cet hôte en TLS : son certificat est épinglé.
    const confiance = `127.0.0.1:${PORT_128} ${EMPREINTE_TLS}\n`;
    mkdirSync(dirname(fichierDeConfiance()), { recursive: true });
    writeFileSync(fichierDeConfiance(), confiance);
    await ouvrirConnexionDirecte(PORT_128);
    const texte = await attendreRefus("certificat TLS");
    // Ce que cela peut signifier, et pas d'invitation à retirer la ligne.
    expect(texte).toMatch(/intercepte/);
    expect(texte).toMatch(/ne proposera pas de continuer/);
    expect(texte).not.toMatch(/retirez la ligne/);
    expect(await $("#confirm-modal").isDisplayed()).toBe(false);
    expect(await $$(".rdp-securite-faible")).toHaveLength(0);
    // Le fichier de confiance n'a pas bougé.
    expect(readFileSync(fichierDeConfiance(), "utf8")).toBe(confiance);
  });

  it("la page ne peut ni passer l'accord, ni l'inscrire, ni faire ouvrir la boîte à sa guise", async () => {
    // Un script de la webview tente tout ce qu'il peut, contre le serveur à
    // 128 bits (celui qu'un accord permettrait de rejoindre).
    const issue = await browser.execute(async (port) => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      const essai = (cmd, args) => invoke(cmd, args).then((v) => ({ ok: true, v }), (e) => ({ ok: false, e: String(e) }));
      const id = 987654;
      const ouverture = await essai("rdp_open", {
        id, host: "127.0.0.1", port, user: "test", password: "test", width: 800, height: 600,
        desktopScaleFactor: 100,
        options: { sansNla: false, tlsHerite: false, vnc: false, sansSon: true, securiteStandard: true, securiteStandardMemorisee: true },
        partage: null,
      });
      // La seule écriture de fiche ouverte à la page, `rdp_host_save`, reçoit
      // l'accord sous toutes ses graphies : il ne doit atteindre rdp.yaml sous
      // aucune. La boîte ne s'ouvre pas pour un onglet qui n'a essuyé aucun
      // refus.
      const inscription = await essai("rdp_host_save", {
        id: "e2e-securite-standard", name: "e2e-securite-standard", host: "127.0.0.1", port,
        user: "test", width: 0, height: 0, folder: "", protocole: "rdp", partage: null,
        securiteStandard: true, securite_standard: true, vncClair: true, vnc_clair: true,
      });
      const boite = await essai("rdp_accord_securite_standard", { id: 123456, anglais: false });
      await essai("rdp_close", { id });
      return { ouverture, inscription, boite };
    }, PORT_128);
    // L'ouverture est refusée comme pour tout le monde : le marqueur, et la
    // clé du serveur lue pour la question (512 bits ici), pas une session.
    expect(issue.ouverture.ok).toBe(false);
    expect(issue.ouverture.e).toMatch(/\[AVASH_RDP_SECURITE_STANDARD\] cle=512 empreinte=rsa:[0-9a-f]{64} /);
    // La fiche s'enregistre (sans quoi la relecture ne prouverait rien), et
    // sans aucun accord.
    expect(issue.inscription.ok).toBe(true);
    const fiches = readFileSync(join(process.env.AVASH_E2E_SANDBOX, ".config", "avash", "rdp.yaml"), "utf8");
    expect(fiches).toMatch(/e2e-securite-standard/);
    expect(fiches).not.toMatch(/securite_standard:\s*true/);
    expect(fiches).not.toMatch(/vnc_clair:\s*true/);
    expect(issue.boite.ok).toBe(false);
    expect(issue.boite.e).toMatch(/Aucune question/);
    // Et rien n'a été épinglé sans accord.
    expect(existsSync(fichierDeConfiance())).toBe(false);
  });
});
