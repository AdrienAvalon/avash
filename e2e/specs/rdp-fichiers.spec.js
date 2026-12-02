// Fichiers par le presse-papiers RDP, dans les deux sens.
//
// Comme `rdp-clipboard.spec.js`, ce scénario pilote le sidecar `avash-rdp`
// directement sur son WebSocket : la chaîne réelle (serveur de test CLIPRDR →
// IronRDP → sidecar → trames JSON du front, et retour) sans dépendre du
// presse-papiers du système ni d'un bureau. Les octets sont comparés de bout
// en bout, sur un fichier assez gros pour traverser plusieurs morceaux.
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { randomBytes } from "node:crypto";
import { waitForPort } from "./helpers.js";
import { envSidecarIsole } from "./sidecar-isole.js";

const PORT = 33896;
const MSG_CONNECTE = 1;
const MSG_PRESSE_PAPIERS = 8;
const MSG_FICHIERS_DISTANTS = 15;
const MSG_RECEVOIR = 16;
const MSG_PROGRESSION = 17;
const MSG_TERMINE = 18;
const MSG_OFFRIR = 19;
const DECLENCHEUR = "avash-offre-fichiers"; // cf. DECLENCHEUR_OFFRE du serveur de test

describe("RDP — fichiers par le presse-papiers", () => {
  let srv;
  let sidecar;
  let journal = "";
  const racine = mkdtempSync(join(tmpdir(), "avash-fichiers-"));
  const recuParLeServeur = join(racine, "serveur");
  const recuParLePoste = join(racine, "poste");
  // Le dossier qu'un script de la webview nommerait dans le message RECEVOIR :
  // rien ne doit s'y écrire (ticket #168).
  const choisiParLaPage = join(racine, "page");
  // Assez gros pour plusieurs morceaux d'un mégaoctet côté poste, et
  // plusieurs de 64 Kio côté serveur ; aléatoire pour qu'un décalage se voie.
  const offertParLeServeur = join(racine, "du-serveur.bin");
  const offertParLePoste = join(racine, "du-poste.bin");
  writeFileSync(offertParLeServeur, randomBytes(2_500_000 + 123));
  writeFileSync(offertParLePoste, randomBytes(300_000 + 7));

  before(async () => {
    srv = spawn("./target/release/test-rdp-server",
      ["--bind-addr", `127.0.0.1:${PORT}`, "--cert", "cert.pem", "--key", "key.pem",
       "--user", "test", "--pass", "test", "--sec", "hybrid",
       "--offrir", offertParLeServeur, "--recevoir-dans", recuParLeServeur],
      { cwd: resolve("../test-rdp-server"), stdio: ["ignore", "pipe", "ignore"] });
    srv.stdout.setEncoding("utf8");
    srv.stdout.on("data", (d) => { journal += String(d); });
    await waitForPort(PORT);
  });
  after(() => {
    if (sidecar) sidecar.kill();
    if (srv) srv.kill();
    // Trouvé par l'audit du 7 septembre 2026 : les fichiers offerts (2,5 Mo +
    // 0,3 Mo aléatoires) et leurs copies reçues des deux côtés (~5,6 Mo par run)
    // restaient dans /tmp. On efface la racine, comme rdp-lecteur.spec.js:after.
    rmSync(racine, { recursive: true, force: true });
  });

  it("le poste reçoit le fichier copié sur le distant, et le distant reçoit celui du poste", async () => {
    sidecar = spawn(
      resolve("../rdp-sidecar/target/release/avash-rdp"),
      ["--host", "127.0.0.1", "--port", String(PORT), "-u", "test", "--width", "1024", "--height", "768"],
      { stdio: ["pipe", "pipe", "ignore"], env: envSidecarIsole() },
    );
    sidecar.stdin.write("test\n");
    // La sortie standard, ligne à ligne : l'annonce « PORT JETON », puis les
    // lots de fichiers distants (« FICHIERS <json> ») que le parent Tauri
    // montre dans sa boîte native. Ici le test joue ce parent.
    const lignes = [];
    let reste = "";
    sidecar.stdout.setEncoding("utf8");
    sidecar.stdout.on("data", (d) => {
      reste += d;
      const morceaux = reste.split("\n");
      reste = morceaux.pop();
      lignes.push(...morceaux);
    });
    const ligneSortie = async (prefixe, delai, quoi) => {
      const debut = Date.now();
      for (;;) {
        const i = lignes.findIndex((l) => l.startsWith(prefixe));
        if (i >= 0) return lignes.splice(i, 1)[0];
        if (Date.now() - debut > delai) throw new Error(`${quoi} : rien sur la sortie du sidecar en ${delai} ms`);
        await new Promise((r) => setTimeout(r, 50));
      }
    };
    mkdirSync(recuParLePoste, { recursive: true });
    mkdirSync(choisiParLaPage, { recursive: true });
    const [wsPort, token] = await new Promise((ok, ko) => {
      const t = setTimeout(() => ko(new Error("le sidecar n'a rien annoncé")), 15000);
      const guetter = setInterval(() => {
        if (lignes.length === 0) return;
        clearInterval(guetter);
        clearTimeout(t);
        ok(lignes.shift().trim().split(/\s+/));
      }, 20);
    });

    const ws = new WebSocket(`ws://127.0.0.1:${wsPort}`);
    ws.binaryType = "arraybuffer";
    // Les trames reçues, par code, et des promesses qui attendent la prochaine.
    const attentes = new Map();
    const attendre = (code, delai, quoi) => new Promise((ok, ko) => {
      const t = setTimeout(() => ko(new Error(`${quoi} : rien reçu en ${delai} ms ; journal du serveur : ${journal.replace(/\n/g, " / ")}`)), delai);
      attentes.set(code, (payload) => { clearTimeout(t); ok(payload); });
    });
    const envoyerJson = (code, valeur) => {
      const corps = new TextEncoder().encode(JSON.stringify(valeur));
      const m = new Uint8Array(1 + corps.length);
      m[0] = code;
      m.set(corps, 1);
      ws.send(m);
    };
    ws.onmessage = (ev) => {
      const octets = new Uint8Array(ev.data);
      const code = octets[0];
      const suite = attentes.get(code);
      if (!suite) return;
      if (code === MSG_TERMINE || code === MSG_FICHIERS_DISTANTS || code === MSG_PROGRESSION) {
        attentes.delete(code);
        suite(JSON.parse(new TextDecoder().decode(octets.slice(1))));
      } else {
        attentes.delete(code);
        suite(octets);
      }
    };
    const connecte = attendre(MSG_CONNECTE, 25000, "connexion RDP");
    // Le texte initial du serveur passe d'abord : le canal est prêt. On
    // s'inscrit AVANT d'attendre la connexion, et non après : une trame que
    // personne n'attend est jetée (`if (!suite) return`), et sur un exécuteur
    // chargé le texte initial arrive dans le même paquet que l'annonce de
    // connexion, donc avant que `await connecte` n'ait rendu la main. Le test
    // tombait alors sur « presse-papiers initial : rien reçu », une fois sur
    // deux en intégration le 22 novembre 2026, jamais sur un poste rapide ;
    // reproduit à coup sûr en retardant l'inscription de deux secondes.
    const texteInitial = attendre(MSG_PRESSE_PAPIERS, 40000, "presse-papiers initial");
    ws.onopen = () => ws.send(new TextEncoder().encode(token));
    await connecte;
    await texteInitial;

    // 1) Distant → poste. Le poste « copie » le texte déclencheur : le serveur
    //    de test répond en copiant son fichier ; le sidecar en demande la liste
    //    (jamais le contenu) et la présente.
    const liste = attendre(MSG_FICHIERS_DISTANTS, 15000, "liste des fichiers distants");
    const corps = new TextEncoder().encode(DECLENCHEUR);
    const m8 = new Uint8Array(1 + corps.length);
    m8[0] = MSG_PRESSE_PAPIERS;
    m8.set(corps, 1);
    ws.send(m8);
    const annonce = await liste;
    expect(annonce.fichiers).toHaveLength(1);
    expect(annonce.fichiers[0].chemin).toBe(basename(offertParLeServeur));
    expect(annonce.fichiers[0].taille).toBe(2_500_000 + 123);
    expect(annonce.fichiers[0].dossier).toBe(false);
    // Le même lot, annoncé au parent sur la sortie standard.
    const lot = JSON.parse((await ligneSortie("FICHIERS ", 15000, "lot annoncé au parent")).slice("FICHIERS ".length));
    expect(lot.nombre).toBe(1);
    expect(lot.fichiers[0].chemin).toBe(basename(offertParLeServeur));

    // Relecture adverse du 2 décembre 2026, tour 1 : un RECEVOIR sans accord
    // du parent (un script de la page qui accepterait seul) est refusé, et
    // rien ne s'écrit.
    const refus = attendre(MSG_TERMINE, 15000, "refus d'une réception non accordée");
    envoyerJson(MSG_RECEVOIR, { dossier: choisiParLaPage });
    const sansAccord = await refus;
    expect(sansAccord.sens).toBe("reception");
    expect(sansAccord.fichiers).toBe(0);
    expect(sansAccord.erreurs.join(" ")).toContain("non accordée");
    expect(existsSync(join(recuParLePoste, basename(offertParLeServeur)))).toBe(false);
    expect(readdirSync(choisiParLaPage)).toEqual([]);

    // Le parent accorde ce lot (numéro et empreinte de la liste montrée),
    // dans le dossier qu'il a choisi ; le message
    // RECEVOIR qui nomme un autre dossier ne détourne pas l'écriture (#168).
    sidecar.stdin.write(`ACCORD ${lot.lot} ${lot.empreinte} ${recuParLePoste}\n`);
    const fin = attendre(MSG_TERMINE, 30000, "fin de réception");
    envoyerJson(MSG_RECEVOIR, { dossier: choisiParLaPage });
    const bilan = await fin;
    expect(bilan.sens).toBe("reception");
    expect(bilan.erreurs).toEqual([]);
    expect(bilan.fichiers).toBe(1);
    expect(bilan.octets).toBe(2_500_000 + 123);
    const recu = readFileSync(join(recuParLePoste, basename(offertParLeServeur)));
    expect(recu.equals(readFileSync(offertParLeServeur))).toBe(true);
    expect(existsSync(join(recuParLePoste, `${basename(offertParLeServeur)}.part`))).toBe(false);
    expect(readdirSync(choisiParLaPage)).toEqual([]);

    // 2) Poste → distant. Le poste offre un fichier ; le serveur de test, qui
    //    joue l'utilisateur distant, en demande la liste puis le contenu.
    //    Le parent Tauri annonce sur stdin les chemins que l'utilisateur a
    //    désignés ; le sidecar n'offre rien d'autre (audit du 9 septembre 2026).
    //    Ici le test joue ce parent.
    sidecar.stdin.write(`AUTORISE ${offertParLePoste}\n`);
    const offre = attendre(MSG_TERMINE, 15000, "accusé de l'offre");
    envoyerJson(MSG_OFFRIR, [offertParLePoste]);
    const accuse = await offre;
    expect(accuse.sens).toBe("offre");
    expect(accuse.erreurs).toEqual([]);
    expect(accuse.fichiers).toBe(1);
    expect(accuse.octets).toBe(300_000 + 7);
    const debut = Date.now();
    while (!journal.includes("réception terminée")) {
      if (Date.now() - debut > 30000) throw new Error(`le serveur n'a pas fini de recevoir ; journal : ${journal.replace(/\n/g, " / ")}`);
      await new Promise((r) => setTimeout(r, 100));
    }
    const chezLeServeur = readFileSync(join(recuParLeServeur, basename(offertParLePoste)));
    expect(chezLeServeur.equals(readFileSync(offertParLePoste))).toBe(true);
    ws.close();
  });
});
