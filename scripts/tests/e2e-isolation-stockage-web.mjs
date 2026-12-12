// Contrôle reproductible de l'isolation du STOCKAGE WEB dans la suite E2E.
//
// La webview (WebKitGTK/wry, dont Tauri résout le répertoire par
// BaseDirectory::LocalData) range langue, partage de presse-papiers, santé,
// thème, largeurs, dossiers repliés et cache des logos dans son stockage web,
// sous les répertoires XDG de données/état/cache, jamais sous `.config`. Sans
// isolation, le stockage web fuirait d'un fichier à l'autre (avash.langue prime
// sur AVASH_LANGUE dans lireLangue : un fichier passé en anglais laisserait
// les suivants en anglais), et avec XDG_DATA_HOME exporté la suite écrirait
// dans les données de l'utilisateur (même identifiant dev.avash.app).
//
// Ce test rejoue le vrai harnais : il vérifie que ENV_APP redirige les trois
// variables XDG dans le bac à sable, que seedSandbox efface bien un fichier
// semé sous ces répertoires, et que le profil WebView2 est neuf à chaque
// fichier de scénarios.
import test from "node:test";
import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { join, sep } from "node:path";
import { mkdtempSync, mkdirSync, writeFileSync, existsSync, readdirSync, chmodSync } from "node:fs";

// On DÉSIGNE le bac à sable pour que l'import du harnais n'en crée pas un autre :
// les processus de travail retrouvent ainsi le même chemin, et notre test opère
// sur celui-là.
const sandbox = mkdtempSync(join(tmpdir(), "avash-e2e-stockage-"));
process.env.AVASH_E2E_SANDBOX = sandbox;

const { ENV_APP, envAppPour, seedSandbox } = await import("../../e2e/wdio.conf.js");

test("ENV_APP redirige le stockage web (XDG data/cache/state) dans le bac à sable", () => {
  // Sans ces redirections, avec XDG_DATA_HOME exporté, la webview écrirait dans
  // les données de l'utilisateur (même dev.avash.app).
  assert.equal(ENV_APP.XDG_DATA_HOME, join(sandbox, ".local", "share"),
    "XDG_DATA_HOME doit pointer dans le bac à sable, pas dans le répertoire de données réel");
  assert.equal(ENV_APP.XDG_CACHE_HOME, join(sandbox, ".cache"),
    "XDG_CACHE_HOME doit pointer dans le bac à sable");
  assert.equal(ENV_APP.XDG_STATE_HOME, join(sandbox, ".local", "state"),
    "XDG_STATE_HOME doit pointer dans le bac à sable");
});

test("seedSandbox efface le stockage web laissé par un fichier précédent", () => {
  // On simule les données que la webview écrit sous XDG_DATA_HOME (avash.langue,
  // avash.sante…) : un fichier quelconque sous le répertoire de l'application.
  const dossierWeb = join(sandbox, ".local", "share", "dev.avash.app");
  mkdirSync(dossierWeb, { recursive: true });
  const temoin = join(dossierWeb, "localstorage.sqlite");
  writeFileSync(temoin, "avash.langue=en\navash.sante=...");
  assert.ok(existsSync(temoin), "le témoin doit exister avant le semage");

  seedSandbox();

  assert.ok(!existsSync(temoin),
    "seedSandbox doit effacer le stockage web (XDG data) pour que chaque fichier reparte de l'état semé");
});

// Profil WebView2 (Windows) : le moteur peut tenir ses fichiers après la fin
// de l'application, et la suppression du profil échoue alors. Chaque fichier
// de scénarios reçoit donc un dossier de profil neuf ; les anciens sont
// supprimés quand ils se laissent supprimer.
const profilCourant = () => envAppPour().WEBVIEW2_USER_DATA_FOLDER;

test("seedSandbox donne un profil WebView2 neuf et vide, dans le bac à sable", () => {
  seedSandbox();
  const premier = profilCourant();
  assert.ok(premier.startsWith(sandbox + sep), "le profil WebView2 doit rester dans le bac à sable");
  writeFileSync(join(premier, "Local State"), "{}");

  seedSandbox();
  const second = profilCourant();
  assert.notEqual(second, premier, "chaque fichier de scénarios doit recevoir son propre profil");
  assert.ok(existsSync(second), "le profil neuf doit exister");
  assert.deepEqual(readdirSync(second), [], "le profil neuf doit être vide");
  assert.ok(!existsSync(premier), "un ancien profil libéré doit être supprimé");
});

test("un profil WebView2 encore tenu n'empêche pas le fichier suivant de démarrer", { skip: process.getuid?.() === 0 }, () => {
  seedSandbox();
  const tenu = profilCourant();
  // Un dossier en lecture seule refuse qu'on lui retire son contenu : même
  // effet qu'un profil tenu par un processus WebView2 qui tarde à finir.
  const verrou = join(tenu, "EBWebView", "Default");
  mkdirSync(verrou, { recursive: true });
  writeFileSync(join(verrou, "Cookies"), "x");
  chmodSync(verrou, 0o500);
  try {
    assert.doesNotThrow(() => seedSandbox(), "un ancien profil non supprimable ne doit pas faire échouer la remise à zéro");
    const neuf = profilCourant();
    assert.notEqual(neuf, tenu, "le fichier suivant ne doit pas reprendre le profil tenu");
    assert.deepEqual(readdirSync(neuf), [], "le profil neuf doit être vide");
  } finally {
    chmodSync(verrou, 0o700);
  }
  // Une fois libéré, l'ancien profil part à la remise à zéro suivante.
  seedSandbox();
  assert.ok(!existsSync(tenu), "l'ancien profil doit être supprimé dès qu'il est libéré");
});
