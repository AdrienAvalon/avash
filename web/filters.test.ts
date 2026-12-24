import { describe, it, expect } from "vitest";
import { allFolderPaths, debitLisible, humanSize, matchHost, filterHosts, remoteJoin, type Host } from "./filters";

const host = (o: Partial<Host>): Host => ({
  alias: "srv", hostname: null, user: null, port: null,
  identity_file: null, proxy_jump: null, tags: [], folder: "", ...o,
});

describe("humanSize", () => {
  it("affiche les octets bruts sous 1 Kio", () => {
    expect(humanSize(0)).toBe("0 o");
    expect(humanSize(1023)).toBe("1023 o");
  });

  it("bascule sur l'unite superieure a 1024, en unités binaires", () => {
    // Les multiples de 1024 portent leur nom binaire (« Kio »), partout dans
    // l'interface.
    expect(humanSize(1024)).toBe("1,0 Kio");
    expect(humanSize(1536)).toBe("1,5 Kio");
    expect(humanSize(1024 ** 2)).toBe("1,0 Mio");
    expect(humanSize(1024 ** 3)).toBe("1,0 Gio");
    expect(humanSize(1024 ** 4)).toBe("1,0 Tio");
    expect(humanSize(1024 ** 5)).toBe("1,0 Pio");
  });

  it("ne deborde pas au-dela du dernier prefixe", () => {
    // Sans le garde-fou, l'index sortirait du tableau et afficherait "undefined".
    expect(humanSize(1024 ** 6)).not.toContain("undefined");
  });

  it("refuse les valeurs absurdes plutot que d'afficher NaN", () => {
    expect(humanSize(-1)).toBe("—");
    expect(humanSize(NaN)).toBe("—");
    expect(humanSize(Infinity)).toBe("—");
  });
});

describe("matchHost", () => {
  const h = host({ alias: "prod-web", hostname: "10.0.0.42", user: "deploy" });

  it("accepte tout quand la recherche est vide", () => {
    expect(matchHost(h, "")).toBe(true);
    expect(matchHost(h, "   ")).toBe(true);
  });

  it("trouve par alias, sans tenir compte de la casse", () => {
    expect(matchHost(h, "PROD")).toBe(true);
    expect(matchHost(h, "web")).toBe(true);
  });

  it("trouve aussi par adresse, comme la barre latérale", () => {
    expect(matchHost(h, "10.0.0")).toBe(true);
  });

  it("trouve par utilisateur", () => {
    expect(matchHost(h, "deploy")).toBe(true);
  });

  it("ne trouve rien qui ne corresponde pas", () => {
    expect(matchHost(h, "staging")).toBe(false);
  });

  it("supporte un hostname absent sans planter", () => {
    expect(matchHost(host({ alias: "local" }), "local")).toBe(true);
    expect(matchHost(host({ alias: "local" }), "10.0")).toBe(false);
  });
});

describe("filterHosts", () => {
  const hosts = [
    host({ alias: "prod", hostname: "10.0.0.1" }),
    host({ alias: "staging", hostname: "10.0.0.2" }),
    host({ alias: "backup", hostname: "192.168.1.9" }),
  ];

  it("conserve l'ordre d'origine", () => {
    expect(filterHosts(hosts, "10.0.0").map((h) => h.alias)).toEqual(["prod", "staging"]);
  });

  it("rend la liste complete sans filtre", () => {
    expect(filterHosts(hosts, "")).toHaveLength(3);
  });
});

describe("remoteJoin", () => {
  it("ne double pas le separateur a la racine", () => {
    expect(remoteJoin("/", "rapport.md")).toBe("/rapport.md");
  });

  it("assemble un sous-repertoire", () => {
    expect(remoteJoin("/srv/data", "rapport.md")).toBe("/srv/data/rapport.md");
  });

  it("tolere un chemin deja termine par un slash", () => {
    // Cas limite : slash final.
    expect(remoteJoin("/srv/data/", "rapport.md")).toBe("/srv/data/rapport.md");
  });
});

import { parentDir, isPasswordRequired, escapeHtml } from "./filters";

describe("parentDir", () => {
  it("remonte d'un niveau", () => {
    expect(parentDir("/srv/data")).toBe("/srv");
    expect(parentDir("/srv/data/logs")).toBe("/srv/data");
  });
  it("s'arrête à la racine", () => {
    expect(parentDir("/srv")).toBe("/");
    expect(parentDir("/")).toBe("/");
    expect(parentDir("")).toBe("/");
  });
  it("tolère un slash final", () => {
    expect(parentDir("/srv/data/")).toBe("/srv");
    expect(parentDir("/srv/")).toBe("/");
  });
  it("ne remonte jamais au-dessus de la racine", () => {
    // Cas piège : quel que soit le chemin, on reste dans l'arborescence.
    for (const p of ["/", "//", "/a", "/a/", "a"]) {
      const r = parentDir(p);
      expect(r.startsWith("/")).toBe(true);
      expect(r).not.toContain("..");
    }
  });
});

describe("isPasswordRequired", () => {
  it("reconnaît le marqueur du backend", () => {
    expect(isPasswordRequired("[AVASH_PASSWORD_REQUIRED] blabla")).toBe(true);
  });
  it("ignore les autres erreurs", () => {
    expect(isPasswordRequired("Connection refused")).toBe(false);
    expect(isPasswordRequired("host key changed")).toBe(false);
  });
});

import { isHostKeyChanged, nettoyerMarqueurs, relanceMotDePasse } from "./filters";

describe("relanceMotDePasse", () => {
  const REFUS = "[AVASH_PASSWORD_REFUSED] Authentification échouée pour moi. Le serveur propose encore : password.";
  it("un mot de passe saisi puis refusé redemande la saisie en disant le refus", () => {
    expect(relanceMotDePasse(REFUS, true)).toEqual({ message: "mdp-refuse-nouvelle-tentative", memoriser: false });
  });
  it("un mot de passe mémorisé refusé laisse place à la saisie, case « mémoriser » cochée", () => {
    expect(relanceMotDePasse(REFUS, false)).toEqual({ message: "mdp-memorise-refuse", memoriser: true });
  });
  it("un mot de passe manquant se demande sans message d'erreur", () => {
    expect(relanceMotDePasse("[AVASH_PASSWORD_REQUIRED] requis", false)).toEqual({ message: null, memoriser: false });
  });
  it("un échec sans marqueur ne redemande rien", () => {
    expect(relanceMotDePasse("Authentification échouée pour moi. Le serveur propose encore : publickey.", true)).toBeNull();
    expect(relanceMotDePasse("Connection refused (os error 111)", false)).toBeNull();
  });
});

describe("isHostKeyChanged", () => {
  it("reconnaît le marqueur du backend", () => {
    expect(isHostKeyChanged("[AVASH_HOST_KEY_CHANGED] LA CLÉ D'HÔTE A CHANGÉ pour 10.0.0.7:22.")).toBe(true);
  });
  it("ignore les autres erreurs", () => {
    expect(isHostKeyChanged("Connection refused")).toBe(false);
    expect(isHostKeyChanged("[AVASH_PASSWORD_REQUIRED] blabla")).toBe(false);
  });
});

describe("nettoyerMarqueurs", () => {
  it("retire les trois marqueurs internes, quel que soit le préfixe", () => {
    // Ces marqueurs sont destinés à l'interface, jamais affichés bruts.
    expect(nettoyerMarqueurs("[AVASH_HOST_KEY_CHANGED] la clé a changé"))
      .toBe("la clé a changé");
    expect(nettoyerMarqueurs("[AVASH_PASSWORD_REQUIRED] mot de passe requis"))
      .toBe("mot de passe requis");
    expect(nettoyerMarqueurs("[AVASH_ANNULE]")).toBe("");
  });
  it("laisse intact un message sans marqueur", () => {
    expect(nettoyerMarqueurs("Connection refused")).toBe("Connection refused");
  });
});

import { nettoyerPourTerminal } from "./filters";

describe("nettoyerPourTerminal", () => {
  // Le message d'échec de `markClosed` peut porter du texte du serveur (invite
  // keyboard-interactive) : non nettoyé, un serveur hostile repeindrait l'écran
  // ou imiterait une invite locale. Les échappements sont écrits `\x1b`
  // et non en octets bruts : un ESC littéral dans un fichier source ne survit
  // pas à un copier-coller ni à un formateur.
  it("retire les séquences d'échappement ANSI", () => {
    expect(nettoyerPourTerminal("\x1b[2J\x1b[HConnexion sûre")).toBe("[2J [HConnexion sûre");
    expect(nettoyerPourTerminal("avant\x1b[31mrouge")).toBe("avant [31mrouge");
  });
  it("retire les autres caractères de contrôle, cloche et C1 compris", () => {
    expect(nettoyerPourTerminal("ding\x07dong")).toBe("ding dong");
    expect(nettoyerPourTerminal("a\x00b")).toBe("a b");
    expect(nettoyerPourTerminal("a\u009bb")).toBe("a b");
  });
  it("empêche le texte distant de fabriquer ses propres lignes", () => {
    expect(nettoyerPourTerminal("ligne1\r\nligne2")).toBe("ligne1 ligne2");
  });
  it("laisse intact un message ordinaire, accents et ponctuation compris", () => {
    expect(nettoyerPourTerminal("Échec de la connexion : hôte injoignable (10.0.0.7:22)"))
      .toBe("Échec de la connexion : hôte injoignable (10.0.0.7:22)");
  });
});

import { etiquetteHote } from "./filters";

describe("etiquetteHote", () => {
  // `connectByAlias` écrit « utilisateur@hôte:port », tiré de ~/.ssh/config,
  // dans xterm.js et la modale de mot de passe : un `HostName
  // srv\x1b]0;PWNED\x07` réécrirait le titre ou le presse-papiers (OSC 52).
  // L'étiquette est composée et nettoyée ici, une seule fois.
  const hote = (p: Partial<Host>): Host => ({
    alias: "prod", hostname: null, user: null, port: null,
    identity_file: null, proxy_jump: null, tags: [], folder: "", ...p,
  });

  it("neutralise une séquence ANSI venue de ~/.ssh/config", () => {
    const etiquette = etiquetteHote(hote({ hostname: "srv\x1b]0;PWNED\x07", user: "root", port: 2222 }));
    expect(/[\u0000-\u001f\u007f-\u009f]/.test(etiquette)).toBe(false);
    // On neutralise, on ne censure pas : l'utilisateur doit voir que le champ
    // est piégé plutôt que de lire une étiquette amputée.
    expect(etiquette).toContain("PWNED");
  });

  it("neutralise aussi l'alias, l'utilisateur et un C1", () => {
    expect(etiquetteHote(hote({ alias: "prod\x1b[2J", user: "root\x7f" })))
      .toBe("root @prod [2J:22");
    expect(etiquetteHote(hote({ hostname: "srv\u009b" }))).toBe("?@srv :22");
  });

  it("laisse intacte l'étiquette d'un hôte ordinaire", () => {
    expect(etiquetteHote(hote({ hostname: "prod.example.com", user: "alice", port: 2222 })))
      .toBe("alice@prod.example.com:2222");
    // Sans utilisateur ni port : « ? » et 22.
    expect(etiquetteHote(hote({ alias: "relais-été" }))).toBe("?@relais-été:22");
  });
});

// Échapper plutôt que supprimer `<`, `>` et `&` (« a&b » reste lisible), et
// les guillemets aussi pour protéger un attribut. Un seul échappeur pour tout
// le front.
describe("escapeHtml", () => {
  it("echapper_html_conserve_l_esperluette", () => {
    expect(escapeHtml("a&b")).toBe("a&amp;b");
    expect(escapeHtml("a & b < c > d")).toBe("a &amp; b &lt; c &gt; d");
  });
  it("laisse le texte normal intact", () => {
    expect(escapeHtml("prod-web 10.0.0.1")).toBe("prod-web 10.0.0.1");
  });
  it("neutralise une tentative de script, y compris dans un attribut", () => {
    const propre = escapeHtml(`"><script>window.invoke('rm')</script>`);
    expect(propre).not.toMatch(/[<>"']/);
    expect(propre).toBe("&quot;&gt;&lt;script&gt;window.invoke(&#39;rm&#39;)&lt;/script&gt;");
  });
});

import {
  describeTunnel, tunnelFlag, tunnelTraffic, activeTunnelsByHost,
  type TunnelDef, type TunnelStatus,
} from "./filters";

const tdef = (o: Partial<TunnelDef>): TunnelDef => ({
  id: "t-1", alias: "prod", kind: "local", bind_port: 8080,
  target_host: "db.interne", target_port: 5432, name: "", ...o,
});
const tstatus = (o: Partial<TunnelStatus>): TunnelStatus => ({
  id: "t-1", bound_port: 8080, active: 0, total: 0, bytes_up: 0, bytes_down: 0,
  alive: true, last_error: null, ...o,
});

describe("describeTunnel", () => {
  it("suit le sens du trafic pour les trois types", () => {
    expect(describeTunnel(tdef({}))).toBe("localhost:8080 → prod → db.interne:5432");
    expect(describeTunnel(tdef({ kind: "remote" }))).toBe("prod:8080 → localhost → db.interne:5432");
    expect(describeTunnel(tdef({ kind: "dynamic" }))).toBe("SOCKS5 localhost:8080 → prod");
  });
  it("donne la lettre ssh", () => {
    expect(tunnelFlag("local")).toBe("-L");
    expect(tunnelFlag("remote")).toBe("-R");
    expect(tunnelFlag("dynamic")).toBe("-D");
  });
});

describe("tunnelTraffic", () => {
  it("montre les connexions en cours quand il y en a, sinon le cumul", () => {
    expect(tunnelTraffic(tstatus({ active: 2, total: 5, bytes_up: 1024, bytes_down: 3481 })))
      .toBe("2 connexions · ↑1,0 Kio ↓3,4 Kio");
    expect(tunnelTraffic(tstatus({ total: 5 }))).toBe("5 au total · ↑0 o ↓0 o");
  });

  it("écrit le trafic dans la langue de l'interface, en unités binaires", () => {
    // Sans la langue en paramètre, le trafic resterait en « Ko » français.
    expect(tunnelTraffic(tstatus({ active: 1, total: 1, bytes_up: 1024, bytes_down: 0 }), "en"))
      .toBe("1 connection · ↑1.0 KiB ↓0 B");
  });

  it("les mots aussi suivent la langue, singulier et pluriel", () => {
    // « conn » et « au total » ne doivent pas rester en français dans
    // l'interface anglaise.
    expect(tunnelTraffic(tstatus({ active: 1, total: 3 }))).toBe("1 connexion · ↑0 o ↓0 o");
    expect(tunnelTraffic(tstatus({ active: 3, total: 3 }), "en")).toBe("3 connections · ↑0 B ↓0 B");
    expect(tunnelTraffic(tstatus({ total: 5 }), "en")).toBe("5 in total · ↑0 B ↓0 B");
  });
});

describe("activeTunnelsByHost", () => {
  it("ne compte que les tunnels vivants", () => {
    const defs = [tdef({ id: "a" }), tdef({ id: "b" }), tdef({ id: "c", alias: "dev" })];
    const status = new Map([
      ["a", tstatus({ id: "a" })],
      ["b", tstatus({ id: "b", alive: false })],
    ]);
    const m = activeTunnelsByHost(defs, status);
    expect(m.get("prod")).toBe(1);
    expect(m.has("dev")).toBe(false);
  });
});

import { hostInitials, hostHue } from "./filters";

describe("hostInitials", () => {
  it("prend une lettre par mot quand le nom en a plusieurs", () => {
    expect(hostInitials("prod-web")).toBe("PW");
    expect(hostInitials("nas_bureau")).toBe("NB");
  });
  it("sinon les deux premiers caracteres", () => {
    expect(hostInitials("192.168.2.40")).toBe("19");
    expect(hostInitials("abc")).toBe("AB");
    expect(hostInitials("")).toBe("?");
  });
});

describe("hostHue", () => {
  it("est stable et differe entre deux noms", () => {
    expect(hostHue("prod")).toBe(hostHue("prod"));
    expect(hostHue("prod")).not.toBe(hostHue("dev"));
    expect(hostHue("x")).toMatch(/^hsl\(\d+ 60% 62%\)$/);
  });
});

import { osBadge } from "./filters";

describe("osBadge", () => {
  it("connait les distributions courantes", () => {
    expect(osBadge({ id: "debian", like: [], pretty: "" }).glyph).toBe("");
    expect(osBadge({ id: "ubuntu", like: ["debian"], pretty: "" }).glyph).toBe("");
  });
  it("retombe sur la famille pour une derivee inconnue", () => {
    expect(osBadge({ id: "derivee-arch", like: ["arch"], pretty: "" }).glyph).toBe("");
    expect(osBadge({ id: "inconnue", like: ["rhel", "fedora"], pretty: "" }).glyph).toBe("");
  });
  it("sinon Tux", () => {
    expect(osBadge({ id: "mystere", like: [], pretty: "" }).glyph).toBe("");
  });
  // La clé vient de /etc/os-release du serveur : `ID=constructor` ne doit pas
  // atteindre une propriété héritée d'`Object`.
  it("une clé héritée d'Object ne passe pas pour une distribution", () => {
    const tux = osBadge({ id: "mystere", like: [], pretty: "" });
    expect(osBadge({ id: "constructor", like: ["__proto__"], pretty: "" })).toEqual(tux);
    expect(osBadge({ id: "toString", like: [], pretty: "" })).toEqual(tux);
  });
});


import { shortDate, shellQuote, commandeCd, validFileName, rangOnglet, raisonDesCles } from "./filters";
import { fileIconName } from "./icons";

describe("fileIconName", () => {
  it("distingue dossier, image, archive, code, cle", () => {
    expect(fileIconName("x", true)).toBe("folder");
    expect(fileIconName("photo.JPG", false)).toBe("image");
    expect(fileIconName("site.tar.gz", false)).toBe("fileArchive");
    expect(fileIconName("deploy.sh", false)).toBe("fileCode");
    expect(fileIconName("id_ed25519", false)).toBe("key");
    expect(fileIconName("notes", false)).toBe("file");
  });
});

describe("shortDate", () => {
  it("heure le jour meme, date sinon, rien sans valeur", () => {
    const now = new Date(2030, 5, 21, 15, 0);
    const today = new Date(2030, 5, 21, 14, 7).getTime() / 1000;
    expect(shortDate(today, now)).toBe("14:07");
    const old = new Date(2030, 2, 12, 9, 0).getTime() / 1000;
    expect(shortDate(old, now)).toBe("12/03/2030");
    expect(shortDate(null, now)).toBe("");
  });
});

describe("shellQuote", () => {
  it("protege espaces et apostrophes", () => {
    expect(shellQuote("/srv/mon dossier")).toBe("'/srv/mon dossier'");
    expect(shellQuote("/srv/l'ami")).toBe("'/srv/l'\\''ami'");
  });
});

// « Aller ici dans le terminal » tape la commande dans le PTY : le shell ne
// la reçoit pas comme une chaîne, la discipline de ligne traite chaque octet
// de contrôle comme une touche (Ctrl+C abandonne la ligne, CR la valide). Un
// nom de dossier choisi par un tiers ne doit donc jamais y porter de contrôle.
describe("rangOnglet", () => {
  const e = (key: string, code: string, m = {}) => ({ key, code, ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, ...m });
  it("suit la touche en AZERTY, où le chiffre veut Maj", () => {
    expect(rangOnglet(e("'", "Digit4"))).toBe(3);
    expect(estRaccourciApplicatif(e("'", "Digit4"))).toBe(true);
    expect(rangOnglet(e("4", "Digit4"))).toBe(3);
    expect(rangOnglet(e("4", "Digit4", { shiftKey: true }))).toBe(3);
  });
  it("laisse au shell Ctrl+Maj+2 en QWERTY, AltGr+4 et le 0", () => {
    expect(rangOnglet(e("@", "Digit2", { shiftKey: true }))).toBeNull();
    expect(rangOnglet(e("{", "Digit4", { altKey: true }))).toBeNull();
    expect(rangOnglet(e("à", "Digit0"))).toBeNull();
    expect(rangOnglet(e("'", "Digit4", { ctrlKey: false }))).toBeNull();
  });
});

describe("commandeCd", () => {
  it("sort la barre inverse des guillemets, que fish y interprète", () => {
    expect(commandeCd("/srv/x\\y", false)).toBe("cd '/srv/x'\\\\'y'\r");
  });
  // `pwsh` et `nu` tournent aussi sous Linux : `'\\''` n'y cite rien, et l'apostrophe
  // typographique y ferme une chaîne.
  it("cite entre guillemets doubles un nom à apostrophe, et refuse ce qui s'y interpréterait", () => {
    expect(commandeCd("/srv/a'; id; '", false)).toBe("cd \"/srv/a'; id; '\"\r");
    expect(commandeCd("/srv/L\u2019\u00e9t\u00e9", false)).toBe("cd \"/srv/L\u2019\u00e9t\u00e9\"\r");
    for (const c of ['"', "$(id)", "`id`", "\\", "!!", "\u201d; id"]) expect(commandeCd(`/srv/a'${c}`, false), c).toBeNull();
    expect(commandeCd("/srv/$HOME", false)).toBe("cd '/srv/$HOME'\r");
  });
  it("refuse un chemin Windows piégé même quand le système est inconnu", () => {
    expect(commandeCd("/C:/Partage/x&calc&", false)).toBeNull();
    expect(commandeCd("C:/Partage/x&calc&", false)).toBeNull();
    expect(commandeCd("/C:/Partage/x", false)).toBe("cd '/C:/Partage/x'\r");
  });
  it("cite le chemin et valide la ligne", () => {
    expect(commandeCd("/srv/mon dossier", false)).toBe("cd '/srv/mon dossier'\r");
    expect(commandeCd("/srv/l'ami", false)).toBe("cd \"/srv/l'ami\"\r");
    expect(commandeCd("/srv/données/été", false)).toBe("cd '/srv/données/été'\r");
  });

  it("refuse tout caractère de contrôle : la commande n'est pas tapée", () => {
    const pieges = ["/tmp/a\u0003id\r#", "/tmp/a\nb", "/tmp/a\rb", "/tmp/a\tb", "/tmp/a\u001b[2Jb", "/tmp/a\u0015b", "/tmp/a\u007fb", "/tmp/a\u0085b", "/tmp/a\u009bb", "/tmp/a\u0000b"];
    for (const p of pieges) expect(commandeCd(p, false), JSON.stringify(p)).toBeNull();
  });

  it("sous Windows, l'apostrophe ne cite rien : un chemin à métacaractère est refusé", () => {
    for (const p of ["/C:/tmp/x'&calc&'", "/C:/tmp/a&b", "/C:/tmp/a|b", "/C:/tmp/%PATH%", "/C:/tmp/a^b", "/C:/tmp/a;b", "/C:/tmp/$(x)", "/C:/tmp/a`b", '/C:/tmp/a"b', "/C:/tmp/a<b", "/C:/tmp/a!b"]) {
      expect(commandeCd(p, true), p).toBeNull();
    }
    expect(commandeCd("/C:/Users/ada/Mes documents", true)).toBe("cd '/C:/Users/ada/Mes documents'\r");
    // Hors Windows, ces caractères sont inertes entre apostrophes.
    expect(commandeCd("/tmp/a&b;c|d", false)).toBe("cd '/tmp/a&b;c|d'\r");
  });
});

describe("validFileName", () => {
  it("refuse vide, ., .. et les slashs", () => {
    expect(validFileName("ok.txt")).toBe(true);
    for (const bad of ["", ".", "..", "a/b", "../x"]) expect(validFileName(bad)).toBe(false);
  });
});

import { snippetPreview, snippetVars, renderSnippet } from "./filters";

describe("snippetVars / renderSnippet", () => {
  it("liste les variables sans doublon et dans l'ordre", () => {
    expect(snippetVars("systemctl {{action}} {{svc}} && journalctl -u {{svc}}"))
      .toEqual(["action", "svc"]);
    expect(snippetVars("echo {{ hote }}")).toEqual(["hote"]);
    expect(snippetVars("rien ici")).toEqual([]);
  });
  it("substitue, l'inconnue devient vide", () => {
    expect(renderSnippet("ssh {{user}}@{{host}}", { user: "root", host: "srv" })).toBe("ssh root@srv");
    expect(renderSnippet("a {{x}} b", {})).toBe("a  b");
  });
  it("un gabarit qui n'est pas une variable reste littéral, comme dans le cœur", () => {
    // Même vecteur que `un_gabarit_qui_n_est_pas_une_variable_reste_litteral`
    // (crates/avash/src/snippet.rs).
    const commande = "docker ps --format '{{.Names}}' {{ json .State }} {{hote}}";
    expect(snippetVars(commande)).toEqual(["hote"]);
    expect(renderSnippet(commande, { hote: "srv" }))
      .toBe("docker ps --format '{{.Names}}' {{ json .State }} srv");
    expect(snippetVars("{{ nœud-1_é }} {{}} {{a b}}")).toEqual(["nœud-1_é"]);
    expect(renderSnippet("{{{x}}}", { x: "v" })).toBe("{v}");
    expect(renderSnippet("a{{constructor}}b", {})).toBe("ab");
  });
});

describe("snippetPreview", () => {
  it("aplati les sauts de ligne et tronque", () => {
    expect(snippetPreview("cd /x\ngit pull")).toBe("cd /x ⏎ git pull");
    expect(snippetPreview("x".repeat(80)).endsWith("…")).toBe(true);
  });
});

import { resultatEnvoi } from "./filters";

describe("resultatEnvoi", () => {
  // snippet_send rend le nombre de sessions atteintes : un envoi à 0 session
  // ou partiel (0 < n < total) ne doit pas passer pour réussi.
  it("zéro cible atteinte est une erreur, pas un succès", () => {
    expect(resultatEnvoi(0, 2)).toEqual({ etat: "aucune" });
    expect(resultatEnvoi(0, 1)).toEqual({ etat: "aucune" });
  });
  it("moins de cibles qu'espéré est un envoi partiel", () => {
    expect(resultatEnvoi(1, 2)).toEqual({ etat: "partiel", n: 1, total: 2 });
  });
  it("toutes les cibles atteintes est un envoi complet", () => {
    expect(resultatEnvoi(2, 2)).toEqual({ etat: "complet" });
    expect(resultatEnvoi(1, 1)).toEqual({ etat: "complet" });
  });
});

import { allTags } from "./filters";

describe("tags", () => {
  const th = (alias: string, tags: string[]): Host => host({ alias, tags });
  it("allTags dédupliqué et trié", () => {
    expect(allTags([th("a", ["prod", "web"]), th("b", ["web", "db"])])).toEqual(["db", "prod", "web"]);
  });
  it("filterHosts filtre par tag", () => {
    const hosts = [th("a", ["prod"]), th("b", ["dev"]), th("c", ["prod", "web"])];
    expect(filterHosts(hosts, "", "prod").map((h) => h.alias)).toEqual(["a", "c"]);
    expect(filterHosts(hosts, "", null).length).toBe(3);
  });
  it("matchHost trouve par tag via la recherche", () => {
    expect(matchHost(th("srv", ["staging"]), "stag")).toBe(true);
  });
});

import { sortSftpEntries, type SftpEntry } from "./filters";

describe("sortSftpEntries", () => {
  const e = (name: string, is_dir: boolean): SftpEntry => ({ name, is_dir, size: 0, modified: null });
  it("dossiers d'abord, puis alphabétique", () => {
    const got = sortSftpEntries([e("b.txt", false), e("zeta", true), e("a.txt", false), e("alpha", true)]);
    expect(got.map((x) => x.name)).toEqual(["alpha", "zeta", "a.txt", "b.txt"]);
  });
  it("ne mute pas l'entrée", () => {
    const src = [e("b", false), e("a", true)];
    sortSftpEntries(src);
    expect(src.map((x) => x.name)).toEqual(["b", "a"]);
  });
  // Un Intl.Collator numérique, réutilisé,
  // remplace localeCompare (dix fois plus lent sur 10 000 entrées) et range les
  // numéros comme un humain les lit.
  it("le_tri_place_file2_avant_file10", () => {
    const got = sortSftpEntries([e("file10", false), e("file2", false), e("file1", false), e("dir10", true), e("dir9", true)]);
    expect(got.map((x) => x.name)).toEqual(["dir9", "dir10", "file1", "file2", "file10"]);
  });
});

import { buildFolderTree, folderNodeCount, ensureFolderNode, rdpScancode, le16, rdpMousePos, tailleBureau, choisirVerrous } from "./filters";

describe("buildFolderTree", () => {
  it("range les éléments à la racine et dans des dossiers imbriqués", () => {
    const root = buildFolderTree<string>([], [
      { folder: "", item: "racine" },
      { folder: "prod", item: "p1" },
      { folder: "prod/web", item: "w1" },
      { folder: "prod/web", item: "w2" },
    ]);
    expect(root.items).toEqual(["racine"]);
    const prod = root.children.get("prod")!;
    expect(prod.path).toBe("prod");
    expect(prod.items).toEqual(["p1"]);
    expect(prod.children.get("web")!.items).toEqual(["w1", "w2"]);
  });

  it("crée les dossiers vides du registre, et ceux dérivés des éléments", () => {
    const root = buildFolderTree<string>(["a/b/c"], [{ folder: "x", item: "h" }]);
    // Dossier vide du registre, avec toute sa chaîne d'ancêtres.
    expect(root.children.get("a")!.children.get("b")!.children.get("c")).toBeTruthy();
    // Dossier dérivé d'un élément, même absent du registre.
    expect(root.children.get("x")!.items).toEqual(["h"]);
  });

  it("un dossier vide ('') équivaut à la racine", () => {
    const root = buildFolderTree<number>([], [{ folder: "", item: 1 }, { folder: "", item: 2 }]);
    expect(root.items).toEqual([1, 2]);
    expect(root.children.size).toBe(0);
  });
});

describe("folderNodeCount", () => {
  it("compte récursivement les éléments d'un nœud et de ses descendants", () => {
    const root = buildFolderTree<string>([], [
      { folder: "prod", item: "a" },
      { folder: "prod/web", item: "b" },
      { folder: "prod/web", item: "c" },
      { folder: "autre", item: "d" },
    ]);
    expect(folderNodeCount(root)).toBe(4);
    expect(folderNodeCount(root.children.get("prod")!)).toBe(3);
    expect(folderNodeCount(root.children.get("prod")!.children.get("web")!)).toBe(2);
  });
});

describe("ensureFolderNode", () => {
  it("est idempotent : deux appels renvoient le même nœud", () => {
    const root = buildFolderTree<number>([], []);
    const a = ensureFolderNode(root, "x/y");
    const b = ensureFolderNode(root, "x/y");
    expect(a).toBe(b);
    expect(root.children.get("x")!.children.get("y")).toBe(a);
  });
});

describe("rdpScancode", () => {
  it("mappe les touches usuelles et renvoie null pour l'inconnu", () => {
    expect(rdpScancode("Enter")).toBe(0x1c);
    expect(rdpScancode("KeyV")).toBe(0x2f);
    expect(rdpScancode("ControlLeft")).toBe(0x1d);
    expect(rdpScancode("Escape")).toBe(0x01);
    expect(rdpScancode("F13")).toBeNull();
    expect(rdpScancode("")).toBeNull();
  });
});

describe("le16", () => {
  it("encode un u16 en petit-boutiste", () => {
    expect(le16(0)).toEqual([0, 0]);
    expect(le16(1)).toEqual([1, 0]);
    expect(le16(256)).toEqual([0, 1]);
    expect(le16(0x1234)).toEqual([0x34, 0x12]);
    expect(le16(65535)).toEqual([0xff, 0xff]);
  });
});

describe("rdpMousePos", () => {
  const rect = { left: 0, top: 0, width: 800, height: 600 };

  it("mappe 1:1 quand le canvas remplit exactement (même ratio)", () => {
    // 800x600 affiché dans 800x600 : pas de letterbox.
    expect(rdpMousePos(0, 0, rect, 800, 600)).toEqual([0, 0]);
    expect(rdpMousePos(400, 300, rect, 800, 600)).toEqual([400, 300]);
    expect(rdpMousePos(799, 599, rect, 800, 600)).toEqual([799, 599]);
  });

  it("tient compte des bandes (letterbox) quand les ratios diffèrent", () => {
    // Bureau 400x600 (portrait) dans une zone 800x600 : bandes à gauche/droite.
    // scale = min(800/400, 600/600) = 1 ; image 400 de large, offset X = 200.
    expect(rdpMousePos(200, 0, rect, 400, 600)).toEqual([0, 0]); // bord gauche de l'image
    expect(rdpMousePos(400, 300, rect, 400, 600)).toEqual([200, 300]); // centre
  });

  it("borne au bureau (jamais hors [0, w-1] x [0, h-1])", () => {
    expect(rdpMousePos(-50, -50, rect, 800, 600)).toEqual([0, 0]);
    expect(rdpMousePos(9999, 9999, rect, 800, 600)).toEqual([799, 599]);
  });

  it("reste juste à résolution doublée (HiDPI) : rect CSS → pixels du bureau", () => {
    // Bureau négocié en 1920 pixels PHYSIQUES dans un rect de 960 px CSS
    // (écran à 200 %) : le dernier pixel (clientX = 959) tombe sur 1918, sans
    // toucher à `rdpMousePos`.
    const rectHi = { left: 0, top: 0, width: 960, height: 540 };
    expect(rdpMousePos(959, 0, rectHi, 1920, 1080)[0]).toBe(1918);
  });
});

describe("tailleBureau : résolution en pixels physiques (HiDPI)", () => {
  it("double la définition à 200 % (le bureau était négocié en pixels CSS, flou)", () => {
    // Sur un écran à 200 %, une zone de 960×540 px CSS doit être
    // négociée en 1920×1080 physiques, sinon le bureau est rendu à moitié de la
    // définition réelle puis étiré ×2 (flou).
    expect(tailleBureau({ width: 960, height: 540 }, 2)).toEqual([1920, 1080]);
  });

  it("plafonne à 8192 même à fort DPR, largeur paire", () => {
    // 4K à 200 % : 5000 px CSS × 2 = 10000 dépasserait 8192. Le facteur est borné
    // par 8192 / plus grand côté (ici 1,6384), donc le grand côté sort pile à
    // 8192, pair, et la hauteur reste sous la borne.
    const [w, h] = tailleBureau({ width: 5000, height: 3000 }, 2);
    expect(w).toBe(8192);
    expect(w % 2).toBe(0);
    expect(h).toBeLessThanOrEqual(8192);
  });

  it("DPR 1 : inchangé (écran standard), largeur ramenée au pair", () => {
    expect(tailleBureau({ width: 1900, height: 1000 }, 1)).toEqual([1900, 1000]);
    expect(tailleBureau({ width: 1283, height: 900 }, 1)).toEqual([1282, 900]);
  });

  it("borne basse 200 et DPR nul retombant sur 1", () => {
    expect(tailleBureau({ width: 10, height: 10 }, 1)).toEqual([200, 200]);
    expect(tailleBureau({ width: 1900, height: 1000 }, 0)).toEqual([1900, 1000]);
  });
});

describe("rdpScancode : clavier complet", () => {
  it("le pavé numérique est transmis", () => {
    // Sans ces codes, le pavé numérique est inerte dans le bureau distant.
    expect(rdpScancode("Numpad0")).toBe(0x52);
    expect(rdpScancode("Numpad5")).toBe(0x4c);
    expect(rdpScancode("Numpad9")).toBe(0x49);
    expect(rdpScancode("NumpadAdd")).toBe(0x4e);
    expect(rdpScancode("NumpadSubtract")).toBe(0x4a);
    expect(rdpScancode("NumpadMultiply")).toBe(0x37);
    expect(rdpScancode("NumpadDecimal")).toBe(0x53);
    expect(rdpScancode("NumLock")).toBe(0x45);
  });

  it("AltGr est transmis (touche étendue)", () => {
    // Sur un clavier français, l'antislash s'obtient par AltGr+8 : sans AltGr,
    // le caractère est impossible à saisir dans le bureau distant.
    expect(rdpScancode("AltRight")).toBe(0xe038);
  });

  it("les touches étendues portent le préfixe 0xE0", () => {
    expect(rdpScancode("ArrowUp")).toBe(0xe048);
    expect(rdpScancode("ArrowDown")).toBe(0xe050);
    expect(rdpScancode("ArrowLeft")).toBe(0xe04b);
    expect(rdpScancode("ArrowRight")).toBe(0xe04d);
    expect(rdpScancode("Delete")).toBe(0xe053);
    expect(rdpScancode("Home")).toBe(0xe047);
    expect(rdpScancode("NumpadEnter")).toBe(0xe01c);
    expect(rdpScancode("NumpadDivide")).toBe(0xe035);
    expect(rdpScancode("ControlRight")).toBe(0xe01d);
  });

  it("les touches de fonction sont transmises", () => {
    expect(rdpScancode("F1")).toBe(0x3b);
    expect(rdpScancode("F10")).toBe(0x44);
    expect(rdpScancode("F11")).toBe(0x57);
    expect(rdpScancode("F12")).toBe(0x58);
  });

  it("la touche à gauche de Maj des claviers européens est transmise", () => {
    // Sur AZERTY, c'est « < / > » : absente de la table, elle ne passerait pas.
    expect(rdpScancode("IntlBackslash")).toBe(0x56);
  });

  it("une touche inconnue ne produit rien", () => {
    expect(rdpScancode("ToucheImaginaire")).toBeNull();
  });
});

describe("choisirVerrous : priorité des sources", () => {
  it("le système prime sur les événements clavier", () => {
    // WebKitGTK rapporte NumLock éteint alors qu'il est allumé : laisser les
    // événements primer éteignait le pavé numérique du bureau distant.
    expect(choisirVerrous(1, 0)).toBe(1);
    expect(choisirVerrous(0, 1)).toBe(0);
  });

  it("les événements servent de secours quand le système ne sait pas", () => {
    expect(choisirVerrous(null, 5)).toBe(5);
  });

  it("le système peut légitimement répondre « tout éteint »", () => {
    // 0 est une réponse, pas une absence de réponse.
    expect(choisirVerrous(0, 7)).toBe(0);
  });

  it("aucune source : on n'impose rien au distant", () => {
    expect(choisirVerrous(null, null)).toBeNull();
  });
});

// ── Partage du presse-papiers avec les bureaux RDP ────────────────────────────
// Sans réglage, le presse-papiers local serait transmis à tout bureau RDP
// ouvert sans le moindre geste, y compris au simple retour sur la fenêtre. Le réglage doit
// être révocable et retenu ; par défaut il reste actif (parité avec les autres
// clients RDP), mais un « 0 » enregistré doit couper la transmission.
describe("partage du presse-papiers RDP", () => {
  // Reproduit la lecture faite dans main.ts, qui n'est pas exportable telle
  // quelle (elle vit dans le module d'entrée, chargé avec le DOM de l'app).
  const partage = (brut: string | null) => brut !== "0";

  it("est actif par défaut, avant tout réglage", () => {
    expect(partage(null)).toBe(true);
  });
  it("reste actif si le réglage vaut 1", () => {
    expect(partage("1")).toBe(true);
  });
  it("est coupé par un réglage à 0", () => {
    expect(partage("0")).toBe(false);
  });
});

describe("allFolderPaths", () => {
  it("ajoute chaque préfixe des dossiers utilisés, sans doublon, trié", () => {
    expect(allFolderPaths(["prod"], ["equipes/acme/web", "prod", ""])).toEqual([
      "equipes",
      "equipes/acme",
      "equipes/acme/web",
      "prod",
    ]);
  });

  it("ignore les segments vides et les barres en trop", () => {
    expect(allFolderPaths([], ["/a//b/", undefined as unknown as string])).toEqual(["a", "a/b"]);
  });
});

describe("tailles et dates selon la langue", () => {
  it("humanSize écrit des octets en français et des bytes en anglais", () => {
    expect(humanSize(512)).toBe("512 o");
    expect(humanSize(512, "en")).toBe("512 B");
    expect(humanSize(1536, "en")).toBe("1.5 KiB");
    expect(humanSize(3 * 1024 * 1024)).toBe("3,0 Mio");
    expect(humanSize(3 * 1024 * 1024, "en")).toBe("3.0 MiB");
    expect(humanSize(5 * 1024 ** 3, "en")).toBe("5.0 GiB");
  });

  it("le débit d'un bureau s'écrit avec la même unité binaire", () => {
    // Le bandeau de qualité RDP ne doit pas écrire « Ko/s » à la main.
    expect(debitLisible(512)).toBe("512,0 Kio/s");
    expect(debitLisible(2048, "en")).toBe("2.0 MiB/s");
    expect(debitLisible(0)).toBe("0 o/s");
  });

  it("un seul format de taille : le chiffre ne se groupe pas, la virgule est française", () => {
    // 1023,9 Kio et non « 1 023,9 Kio » : la largeur reste stable pendant un
    // transfert, et la même mesure se lit pareil partout.
    expect(humanSize(1024 * 1024 - 100)).toBe("1023,9 Kio");
    expect(humanSize(1024 * 1024 - 100, "en")).toBe("1023.9 KiB");
  });

  it("shortDate écrit jj/mm/aaaa en français et passe en ISO en anglais", () => {
    // L'année s'écrit sur quatre chiffres, comme partout dans l'interface.
    const now = new Date(2030, 5, 21, 12, 0, 0);
    const hier = Math.floor(new Date(2030, 2, 12, 9, 30).getTime() / 1000);
    expect(shortDate(hier, now)).toBe("12/03/2030");
    expect(shortDate(Math.floor(new Date(2009, 0, 5, 9, 30).getTime() / 1000), now)).toBe("05/01/2009");
    expect(shortDate(hier, now, "en")).toBe("2030-03-12");
    const aujourdhui = Math.floor(new Date(2030, 5, 21, 14, 7).getTime() / 1000);
    expect(shortDate(aujourdhui, now, "en")).toBe("14:07");
  });
});

import { estRaccourciApplicatif, gesteCopierCollerCtrl, ouvrePaletteOuPanneau, classeSante, ilYA, santesARestaurer, libelleSur, SANTE_PERIMEE_MS, SANTE_OUBLIEE_MS } from "./filters";

// Dans un terminal, xterm voit la touche avant l'application : Ctrl+Tab et
// Ctrl+W doivent rester des raccourcis d'onglet, Ctrl+B (préfixe tmux) et
// Ctrl+K (kill-line de readline) doivent aller au shell.
describe("estRaccourciApplicatif (touche pressée dans un terminal)", () => {
  const touche = (key: string, mods: Partial<{ ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean }> = {}) =>
    ({ key, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...mods });

  it("ctrl_tab_est_un_raccourci_de_l_application", () => {
    expect(estRaccourciApplicatif(touche("Tab", { ctrlKey: true }))).toBe(true);
    expect(estRaccourciApplicatif(touche("Tab", { ctrlKey: true, shiftKey: true }))).toBe(true);
    // Sous WebKitGTK, Maj+Tab n'a pas de nom.
    expect(estRaccourciApplicatif({ ...touche("Unidentified", { ctrlKey: true, shiftKey: true }), code: "Tab" })).toBe(true);
    expect(estRaccourciApplicatif({ ...touche("Unidentified", { ctrlKey: true }), code: "KeyQ" })).toBe(false);
  });
  it("Ctrl+W et Ctrl+1..9 restent à l'application", () => {
    expect(estRaccourciApplicatif(touche("w", { ctrlKey: true }))).toBe(true);
    expect(estRaccourciApplicatif(touche("W", { ctrlKey: true, shiftKey: true }))).toBe(true);
    for (const k of "123456789") expect(estRaccourciApplicatif(touche(k, { ctrlKey: true }))).toBe(true);
    expect(estRaccourciApplicatif(touche("0", { ctrlKey: true }))).toBe(false);
  });
  it("ctrl_b_et_ctrl_k_partent_au_shell", () => {
    expect(estRaccourciApplicatif(touche("b", { ctrlKey: true }))).toBe(false);
    expect(estRaccourciApplicatif(touche("k", { ctrlKey: true }))).toBe(false);
  });
  it("ctrl_maj_b_ouvre_le_panneau_depuis_le_terminal", () => {
    expect(estRaccourciApplicatif(touche("B", { ctrlKey: true, shiftKey: true }))).toBe(true);
    expect(estRaccourciApplicatif(touche("K", { ctrlKey: true, shiftKey: true }))).toBe(true);
  });
  it("sans Ctrl, ni Tab ni une lettre ne sont retenus ; avec Alt, tout passe au shell", () => {
    expect(estRaccourciApplicatif(touche("Tab"))).toBe(false);
    expect(estRaccourciApplicatif(touche("w"))).toBe(false);
    expect(estRaccourciApplicatif(touche("w", { ctrlKey: true, altKey: true }))).toBe(false);
  });
  it("Cmd tient lieu de Ctrl sous macOS", () => {
    expect(estRaccourciApplicatif(touche("Tab", { metaKey: true }))).toBe(true);
  });
});

describe("ouvrePaletteOuPanneau (Ctrl+K, Ctrl+B selon le focus)", () => {
  it("hors terminal, Ctrl+K et Ctrl+B restent ceux de l'application", () => {
    expect(ouvrePaletteOuPanneau({ shiftKey: false }, false)).toBe(true);
    expect(ouvrePaletteOuPanneau({ shiftKey: true }, false)).toBe(true);
  });
  it("dans un terminal, seule la variante avec Maj agit", () => {
    expect(ouvrePaletteOuPanneau({ shiftKey: false }, true)).toBe(false);
    expect(ouvrePaletteOuPanneau({ shiftKey: true }, true)).toBe(true);
  });
});

// Les voyants de la dernière sonde, relus de localStorage, portent leur date :
// un résultat ancien ne se présente pas comme actuel.
describe("santé datée des hôtes", () => {
  const maintenant = Date.UTC(2030, 5, 21, 12, 0, 0);
  const joignable = (age: number) => ({ etat: "joignable" as const, latence_ms: 3, quand: maintenant - age });
  it("un_voyant_de_sante_perime_est_grise_et_date", () => {
    expect(classeSante(joignable(60_000), maintenant)).toBe("up");
    expect(classeSante(joignable(SANTE_PERIMEE_MS + 1), maintenant)).toBe("up stale");
    expect(classeSante({ etat: "injoignable", raison: "x", quand: maintenant - 3 * 86_400_000 }, maintenant)).toBe("down stale");
    expect(ilYA(3 * 86_400_000, "fr")).toBe("il y a 3 jours");
    expect(ilYA(2 * 3_600_000, "en")).toBe("2 hours ago");
  });
  it("une sonde sans date ne passe pas pour récente", () => {
    expect(classeSante({ etat: "joignable", latence_ms: 3 }, maintenant)).toBe("up stale");
    expect(classeSante(undefined, maintenant)).toBe("");
  });
  it("rien n'est restauré au-delà de sept jours, ni sans date, ni de forme inattendue", () => {
    const gardees = santesARestaurer([
      ["ssh:a", joignable(1000)],
      ["ssh:b", joignable(SANTE_OUBLIEE_MS + 1)],
      ["ssh:c", { etat: "joignable", latence_ms: 1 }],
      ["ssh:d", "n'importe quoi"],
    ], maintenant);
    expect(gardees.map(([cle]) => cle)).toEqual(["ssh:a"]);
  });
});

// Un contrôle bidi (U+202E) dans un alias ou un nom de bureau réordonnerait
// l'onglet et la barre de titre : « prod‮bd » se lirait « proddb ».
describe("libelleSur", () => {
  it("retire les contrôles de direction et les caractères de contrôle", () => {
    expect(libelleSur("prod\u202ebd")).toBe("prodbd");
    expect(libelleSur("a\u2066b\u2069c\u200fd")).toBe("abcd");
    expect(libelleSur("srv\x1b[31m")).toBe("srv [31m");
    expect(libelleSur("web-1")).toBe("web-1");
  });
});

// Option à la Windows Terminal : Ctrl+C copie la sélection et sinon part au
// shell (interruption), Ctrl+V colle.
describe("gesteCopierCollerCtrl (Ctrl+C / Ctrl+V comme dans Windows Terminal)", () => {
  const touche = (code: string, mods: Partial<{ ctrlKey: boolean; metaKey: boolean; shiftKey: boolean; altKey: boolean }> = {}) =>
    ({ key: code.slice(3).toLowerCase(), code, ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, ...mods });

  it("Ctrl+C copie quand du texte est sélectionné, et part au shell sinon", () => {
    expect(gesteCopierCollerCtrl(touche("KeyC"), true, true)).toBe("copier");
    expect(gesteCopierCollerCtrl(touche("KeyC"), true, false)).toBeNull();
  });

  it("Ctrl+V colle, sélection ou non", () => {
    expect(gesteCopierCollerCtrl(touche("KeyV"), true, false)).toBe("coller");
    expect(gesteCopierCollerCtrl(touche("KeyV"), true, true)).toBe("coller");
  });

  it("option coupée : tout part au shell (Ctrl+V pour vim, Ctrl+C pour interrompre)", () => {
    expect(gesteCopierCollerCtrl(touche("KeyC"), false, true)).toBeNull();
    expect(gesteCopierCollerCtrl(touche("KeyV"), false, false)).toBeNull();
  });

  it("Maj, Alt (AltGr sous Windows) ou Méta : pas ce geste-là", () => {
    for (const mods of [{ shiftKey: true }, { altKey: true }, { metaKey: true }]) {
      expect(gesteCopierCollerCtrl(touche("KeyC", mods), true, true)).toBeNull();
      expect(gesteCopierCollerCtrl(touche("KeyV", mods), true, true)).toBeNull();
    }
    expect(gesteCopierCollerCtrl(touche("KeyV", { ctrlKey: false }), true, true)).toBeNull();
  });

  it("les autres lettres ne sont pas concernées", () => {
    expect(gesteCopierCollerCtrl(touche("KeyX"), true, true)).toBeNull();
    expect(gesteCopierCollerCtrl(touche("KeyD"), true, true)).toBeNull();
  });
});

import { cibleIdentifiants, libelleOnglet } from "./filters";

describe("port par défaut : caché dans l'onglet, toujours dit pour un identifiant", () => {
  // Le port par défaut
  // (22 en SSH, 3389 en RDP, 5900 en VNC) n'apporte rien dans un titre
  // d'onglet, mais la boîte de mot de passe le montre TOUJOURS : c'est là que
  // l'utilisateur vérifie à qui part son secret. Deux fonctions distinctes,
  // pour qu'un appelant ne puisse pas prendre l'une pour l'autre.

  it("l'onglet tait le port par défaut de chaque protocole", () => {
    expect(libelleOnglet({ user: "alice", host: "srv", port: 22 }, "ssh")).toBe("alice@srv");
    expect(libelleOnglet({ user: "alice", host: "srv", port: null }, "ssh")).toBe("alice@srv");
    expect(libelleOnglet({ user: "admin", host: "win", port: 3389 }, "rdp")).toBe("admin@win");
    expect(libelleOnglet({ user: "", host: "vm", port: 5900 }, "vnc")).toBe("vm");
  });

  it("l'onglet garde un port qui n'est pas celui du protocole", () => {
    expect(libelleOnglet({ user: "alice", host: "srv", port: 2222 }, "ssh")).toBe("alice@srv:2222");
    // 22 n'est pas le port par défaut du RDP : deux bureaux sur la même
    // adresse doivent se distinguer dans la barre d'onglets.
    expect(libelleOnglet({ user: "admin", host: "win", port: 22 }, "rdp")).toBe("admin@win:22");
    expect(libelleOnglet({ host: "vm", port: 5901 }, "vnc")).toBe("vm:5901");
  });

  it("la cible d'un identifiant dit toujours le port, défaut compris", () => {
    expect(cibleIdentifiants({ user: "alice", host: "srv", port: 22 }, "ssh")).toBe("alice@srv:22");
    expect(cibleIdentifiants({ user: "alice", host: "srv", port: null }, "ssh")).toBe("alice@srv:22");
    expect(cibleIdentifiants({ user: "admin", host: "win", port: null }, "rdp")).toBe("admin@win:3389");
    expect(cibleIdentifiants({ user: "", host: "vm", port: null }, "vnc")).toBe("vm:5900");
  });

  it("une adresse IPv6 se met entre crochets dès qu'un port la suit", () => {
    expect(cibleIdentifiants({ user: "root", host: "2001:db8::7", port: 22 }, "ssh")).toBe("root@[2001:db8::7]:22");
    expect(libelleOnglet({ user: "root", host: "2001:db8::7", port: 22 }, "ssh")).toBe("root@2001:db8::7");
    expect(libelleOnglet({ user: "root", host: "2001:db8::7", port: 2222 }, "ssh")).toBe("root@[2001:db8::7]:2222");
  });

  it("aucune des deux ne laisse passer un contrôle ni une inversion de sens", () => {
    // La cible du mot de passe est ce que l'utilisateur relit avant d'envoyer
    // son secret : un U+202E retournerait « elpmaxe.live » en « evil.example ».
    const piege = "srv‮elpmaxe.live\x1b]0;x\x07";
    for (const s of [cibleIdentifiants({ user: "a", host: piege, port: 22 }, "ssh"), libelleOnglet({ user: "a", host: piege, port: 2 }, "ssh")]) {
      expect(/[\u0000-\u001f\u007f-\u009f‪-‮⁦-⁩]/.test(s)).toBe(false);
    }
  });

  it("etiquetteHote est la cible d'identifiant d'un hôte SSH : le port y reste", () => {
    expect(etiquetteHote({ alias: "prod", hostname: "srv", user: "alice", port: null })).toBe("alice@srv:22");
  });
});

describe("raisonDesCles", () => {
  it("dit pourquoi la clé n'a pas servi, chemins à parenthèses compris", () => {
    const e = "[AVASH_PASSWORD_REQUIRED] Aucune méthode n'a abouti. Un mot de passe est nécessaire. (la clé C:\\x (1)\\cle a une phrase de passe : chargez-la dans l'agent SSH (ssh-add))";
    expect(raisonDesCles(e, (s) => s)).toBe("La clé C:\\x (1)\\cle a une phrase de passe : chargez-la dans l'agent SSH (ssh-add)");
    expect(raisonDesCles(e, () => "the key")).toBe("The key");
    expect(raisonDesCles("[AVASH_PASSWORD_REQUIRED] Un mot de passe est nécessaire.", (s) => s)).toBeNull();
  });
});
