# Feuille de route

Ce document fixe le cap d'Avash. Chaque objectif y est vérifiable : ce qui est
fait est mesuré ou couvert par un test, ce qui reste à faire est dit sans
promesse de date. Elle couvre au moins les douze mois à venir ; ce qu'Avash
ne fera pas est dans « Hors périmètre ». Ce qui change d'une version à
l'autre est dans `CHANGELOG.md` (à la racine).

Dépôt : [GitHub](https://github.com/AdrienAvalon/avash).

---

## Le cap

> Un gestionnaire de connexions sûr, rapide, et qui ne surprend jamais.

Les cinq axes de ce document reprennent les principes du README : Sûr,
Rapide, Partout, Traçable, Ouvert. Quand ils s'opposent, trois exigences
tranchent, dans cet ordre :

1. **Sûreté** : un secret ne fuit pas, une action destructrice demande
   confirmation, une clé d'hôte qui change bloque la connexion.
2. **Justesse** : ce que l'interface affiche correspond à l'état effectif. Pas
   de faux « connecté », pas de bouton qui ne fait rien.
3. **Vitesse** : démarrage immédiat, aucune latence perceptible à la frappe.

Une fonctionnalité qui met l'une de ces exigences en défaut n'est pas livrée,
même terminée.

---

## Où nous en sommes (mesuré)

| Indicateur | Valeur |
|---|---|
| Tests | 2536 Rust (1304 cœur, 181 intégration, 460 interface, 517 processus RDP, 35 serveurs de test, 39 shell incorporé) · 705 dans les copies vendorisées d'IronRDP et vnc-rs · 1433 front · 141 scénarios bout en bout dans 53 fichiers, en intégration continue : tous sous Linux ; sous Windows, serveurs locaux compris, hors import PuTTY, régression visuelle, vraies touches, réouverture des onglets et quelques scénarios propres à Linux (voir `docs/qualite.md`) ; sous macOS, serveurs locaux compris aussi, avec les mêmes sauts et sans fish |
| Binaire Linux | 21 Mo (`codegen-units=1`, LTO fin) ; AppImage 85 Mo |
| Paquet front | 221 Ko de paquet principal ; xterm.js (331 Ko) et ses extensions (WebGL 113, recherche 32, sérialisation 15, liens 2, ajustement 1) chargés à part, à l'oisiveté après l'accueil |
| Plateformes prêtes | Linux (AppImage, deb, rpm) et Windows (NSIS et portable) construits et testés en CI ; macOS (image disque) construite et testée en CI |
| Couverture | 94 % des lignes de l'espace de travail (cœur 96 %, interface 90 %), 92 % du processus RDP, tests unitaires et suite bout en bout confondus sur des binaires instrumentés (`scripts/couverture.sh`, relevé consigné dans `docs/qualite.md`) ; score de mutation par groupe dans chaque passage du workflow Qualité |
| Dette déclarée | aucun `TODO`/`FIXME` dans le code |
| Version | 0.26.0 (Linux AppImage, deb et rpm, Windows, macOS ; artefacts de mise à jour signés, attestation Sigstore et SBOM) |
| Licence | AGPL-3.0-or-later |

---

## Axe 1 : Sûr

Secrets chiffrés, serveurs vérifiés, code analysé et éprouvé (analyse
statique, audit des dépendances, fuzzing, mutation).

### Fait

- **Vérification des serveurs.** La clé d'hôte SSH est comparée par
  algorithme et par valeur : une clé changée bloque la connexion au lieu de
  passer pour un premier contact. Le certificat RDP est épinglé au premier
  contact (TOFU), comme celui de VeNCrypt pour le VNC ; un changement refuse
  la connexion et montre les deux empreintes.
- **Pas de repli silencieux.** Le repli de NLA vers TLS seul, qui enverrait le
  mot de passe sans authentification mutuelle, n'est accepté que sur décision
  explicite, mémorisée par bureau. Les suites TLS héritées de la pile du
  système (serveurs Windows anciens, sans ECDHE avec AES-GCM) le
  sont de la même façon, canal chiffré, NLA et empreinte épinglée conservés ;
  un scénario bout en bout rejoue un serveur qui coupe au premier octet TLS.
- **Entrées distantes bornées.** Sortie de commande, résolution annoncée par
  un serveur RDP, PDU des canaux virtuels : chaque allocation pilotable par
  un serveur a un plafond.
- **Écritures sûres.** Un seul chemin d'écriture des fichiers de
  configuration, atomique, en 0600, qui respecte les liens symboliques ; le
  téléchargement SFTP passe par un partiel exclusif et ne remplace jamais un
  fichier local.
- **Binaire du processus RDP résolu par chemin absolu**, jamais depuis le
  répertoire courant.
- **Fuzzing guidé** (`cargo-fuzz`, nightly) de chaque parseur : config SSH,
  sessions PuTTY, registre, `MobaXterm.ini`, asciicast, journaux de session,
  décodeurs du bureau distant. Les cibles tournent dans le workflow Sécurité ;
  chaque nouveau parseur reçoit la sienne.
- **Force des tests mesurée par mutation** (`cargo mutants`, chaque semaine)
  en six groupes : modules de sécurité du cœur, SFTP, journal des commandes,
  journal des sessions, et deux pour le processus RDP (voir
  `docs/qualite.md`).
- **Contrôle des dépendances** : `cargo-audit`, `cargo-deny` (licences,
  jokers, sources hors registre), `npm audit` sur les deux arbres Node,
  Dependabot ; toute exception est justifiée dans `.cargo/audit.toml` ou
  `deny.toml`.
- **Analyses du dépôt** : CodeQL, Semgrep et SonarCloud (Rust, TypeScript), gitleaks sur tout
  l'historique, Scorecard de l'OpenSSF, chaque semaine et à chaque poussée.
- **Chaîne de publication** : binaires construits à froid, artefacts de mise
  à jour signés, attestation de provenance Sigstore et SBOM SPDX attesté.

### À faire

- Garder chaque alerte de dépendance justifiée ou close, et réexaminer les
  exceptions à chaque montée de version.
- Étendre la mesure par mutation à chaque module qui manipule un secret.

---

## Axe 2 : Rapide

Cœur en Rust, interface légère ; des performances mesurées, de 10 à 30
sessions (banc décrit dans `docs/qualite.md`).

*Principe* : aucune optimisation n'est retenue sans une mesure avant et après.

### Fait

- **Redimensionnement sans gel.** Le profilage (`perf`) attribue l'essentiel
  du coût au renouvellement des tampons graphiques de la webview :
  `WEBKIT_DISABLE_COMPOSITING_MODE` le supprime.
- **Sessions SSH sans Nagle** (`TCP_NODELAY`, comme OpenSSH), et un onglet RDP
  masqué ne tire pas de trames pleines.
- **Téléchargement SFTP en bandes parallèles** : **6,3 × à 7,1 ×** selon la
  latence (10 à 60 ms d'aller-retour), environ 2 × sur un lien à faible
  latence, octets
  identiques dans tous les cas, mesuré contre `internal-sftp` d'OpenSSH
  (`crates/avash/examples/sftp_probe.rs`). Le tableau ci-dessous, relevé à
  part sur 8 Mio, donne 4,7 × à 40 ms et 1,7 × en local : les deux relevés
  ne portent ni sur le même fichier ni sur les mêmes latences.
- **Envoi SFTP séquentiel, par mesure.** L'envoi en bandes, mesuré sur
  8 Mio avec une latence injectée par `netem`, ne gagne qu'à forte latence
  (débits en Mio/s) :

  | aller-retour | montée séquentielle | montée en bandes | descente séquentielle | descente en bandes |
  |---|---:|---:|---:|---:|
  | 0 ms (local) | 160,5 Mio/s | 37,7 Mio/s | 148,7 Mio/s | 253,6 Mio/s |
  | 40 ms | 10,9 Mio/s | 13,0 Mio/s | 1,5 Mio/s | 7,1 Mio/s |

  russh-sftp pipeline déjà l'envoi (huit écritures en vol) : les bandes y
  perdent quatre fois en local pour gagner 1,2 × à 40 ms. L'envoi reste
  séquentiel, avec reprise par point de contrôle.
- **Panneau SFTP sur la session du terminal** : il ouvre un canal `sftp` sur
  la session vivante au lieu de rejouer la connexion complète (rebonds,
  vérification, authentification). Une seule connexion côté serveur pour un
  terminal et son panneau, vérifiée par un test d'intégration, et le mot de
  passe n'est pas conservé une fois connecté.
- **Rectangles sales fusionnés sélectivement** au lieu d'une boîte
  englobante : 8,39 Mo → 4,36 Mo sur le fil pour le même parcours.
- **Paquet front découpé** : xterm.js et ses extensions sont chargés à part
  (`web/xterm-charge.ts`), à l'oisiveté après l'accueil ou au premier
  terminal ; c'est la lecture du paquet qui coûtait, pas son exécution.
- **Décodage RemoteFX** : lecteur RLGR par mots et tuiles décodées en
  parallèle dans nos copies d'IronRDP (`rdp-sidecar/vendor/README.md`), sur
  une mire 1920×1080 qui change entièrement à chaque image
  (`e2e/banc/rdp.spec.js`, `MIRE_HZ=30`) :

  | Étape | Images par seconde | Processus RDP (% d'un cœur) | Aller-retour vers la page |
  |---|---:|---:|---:|
  | décodeur d'origine | 10 | 98 | 0 ms |
  | lecteur RLGR par mots | 13 | 94 | 0 ms |
  | + tuiles décodées en parallèle | 25 | 272 | 30 ms |

  Sur une machine sans carte graphique (8 cœurs à 2 GHz), où la page est plus
  lente, le même banc donne :

  | Étape | Images par seconde | Application entière (% d'un cœur) | Aller-retour vers la page |
  |---|---:|---:|---:|
  | avant | 12 | 313 | 85 ms |
  | + ondelettes et couleurs vectorisées | 13 | 254 | 77 ms |
  | + deux trames en vol | 19 | 299 | 101 ms |

  Le décodage d'une tuile y passe de 106 à 58 µs (`rdp-sidecar/benches/tuile.rs`).
  L'aller-retour vers la page (8 Mio de pixels par image, puis `putImageData`)
  reste la borne de ce cas extrême ; un bureau ordinaire ne change qu'en partie.
- **Gros volumes du terminal** : ce qui attend un accusé de la page part ensuite
  d'un coup, par messages de 16 à 128 Kio selon ce que la page suit
  (`prochain_lot`). Un `cat` de 50 Mo passe de 11 s à 3,2 s, et Ctrl+C l'arrête en
  150 ms au lieu de 420 (`e2e/banc/terminal.spec.js`, 8 cœurs à 2 GHz sans carte
  graphique).
- **Repère de non-régression** : un plancher sur le décodeur UTF-8 en flux,
  dix fois sous la mesure, qui verrait une régression algorithmique sans
  rougir sous charge.

### Mesures de référence

Relevées par `scripts/mesures-front.sh` sur la vraie application (harnais bout
en bout sous Xvfb, cinq lancements, quarante frappes sur le sshd local) :

| Mesure (médiane) | Valeur |
|---|---:|
| Exécution des modules (domInteractive → DOMContentLoaded) | 122 ms |
| DOMContentLoaded depuis la navigation | 135 ms |
| Premier contenu peint | 105 ms |
| Frappe → écho reçu | 1 ms |
| Frappe → image suivante | 9 ms (p95 16) |

Selon le pilote graphique, le tout premier lancement peut payer en plus la
compilation des shaders du rendu de WebKitGTK, que le pilote garde ensuite en
cache.

### À faire

- VNC : pseudo-codage curseur, encodage Tight (JPEG).
- Relever les mesures de référence à chaque version.

---

## Axe 3 : Partout

Les mêmes fonctions sur toutes les plateformes.

### 3.1 macOS : **construit et testé en CI**

Un job `macos-latest` compile le front, teste le cœur (serveur SSH en mémoire
compris), compile et teste le processus RDP et l'interface à chaque commit, et
joue la suite bout en bout sur WKWebView par le serveur WebDriver embarqué
(macOS n'a aucun pilote). La release produit l'image disque
`Avash_x.y.z_aarch64.dmg` et l'archive signée de la mise à jour intégrée
(entrée `darwin-aarch64` du manifeste). Le trousseau natif Apple est celui de
`keyring`. La suite bout en bout y joue de vraies connexions SSH, SFTP, RDP et
VNC contre le sshd du système et les serveurs de test ; la conformité xrdp et la
régression visuelle restent sous Linux. Reste à faire : la notarisation
(identité de développeur Apple), qui épargnera le passage par Réglages
Système › Confidentialité et sécurité › « Ouvrir quand même » au premier
lancement et dont dépend la soumission à Homebrew.

### 3.2 Anglais : **fait**

Les chaînes de l'interface vivent dans `web/i18n.ts` : le français est la
source, l'anglais couvre chaque clé (un test le vérifie, variables comprises).
Les messages du cœur, écrits en français par le Rust, se traduisent à
l'affichage (`web/messages-coeur.ts`), sous une garde.
La langue suit la locale du système au premier lancement (français pour
`fr*`, anglais sinon) et se change dans la palette ; tailles (Kio ou KiB) et
dates (jj/mm/aa ou ISO) suivent.

### 3.3 Import depuis PuTTY et MobaXterm : **fait**

Retrouver ses connexions sans les ressaisir. Les sessions PuTTY sont lues dans
`~/.putty/sessions` (fichiers `clé=valeur`, noms encodés en `%XX`) ou dans le
registre Windows par `reg query` ; celles de MobaXterm dans `MobaXterm.ini` ou
un export `.mxtsessions`, avec leur dossier. Les sessions SSH et, chez
MobaXterm, les bureaux RDP (`#91#` dans `MobaXterm.ini`) sont repris ; telnet, série et les autres
protocoles sont comptés et signalés. Une clé `.ppk` ou un mandataire ne sont
pas repris, et le candidat le signale. L'interface propose la liste, alias
modifiables, un hôte déjà déclaré pour le même serveur décoché d'office, et
écrit les sessions dans `~/.ssh/config` et les bureaux RDP dans le magasin des
bureaux distants. Couvert par des tests de parseurs, de commandes et un
scénario bout en bout.

### 3.4 Canaux de distribution : **en cours**

- **Release GitHub** : AppImage, `.deb` (Debian 12, Ubuntu 22.04 et
  suivants), `.rpm` (Fedora, openSUSE), installeur et archive portable
  Windows, image disque macOS ; empreintes, attestation de provenance
  Sigstore, SBOM SPDX attesté.
- **winget** (`AdrienAvalon.Avash`) : manifestes que
  `scripts/winget-manifeste.sh` générera à chaque version publiée, à proposer à
  `microsoft/winget-pkgs` (voir RELEASE.md §8).
- **AUR** : `packaging/aur/avash/PKGBUILD`, éprouvé par `makepkg` ; la
  publication sur l'AUR reste à faire.
- **Homebrew** (à venir) : cask `packaging/homebrew/avash.rb`, prêt ; sa
  soumission attend un premier essai de l'image disque et la notarisation,
  Homebrew écartant les casks qui échouent aux contrôles de Gatekeeper.
- **Flathub** : manifeste `packaging/flathub/io.github.AdrienAvalon.avash.yml`,
  construction hors ligne (GNOME 49, Rust stable et Node 22 du SDK, sources
  cargo et npm figées et régénérées à chaque version), construit, installé et
  lancé sous Xvfb par `flatpak-builder` ; le
  linter Flathub passe hormis cinq droits qui demandent une exception
  justifiée : `--socket=ssh-auth` (l'agent SSH de la machine),
  `--filesystem=home` (clés, `known_hosts`, transferts SFTP et fichiers RDP),
  `--socket=pulseaudio` (le son du bureau distant, joué par la webview),
  `--device=all` (les consoles série, aucune option plus étroite ne ciblant
  les tty) et `--own-name=dev.avash.app` (Tauri n'enregistre pas ce nom sur
  D-Bus ; droit gardé tant que l'ouverture de la fenêtre sans lui n'est pas
  vérifiée en bac à sable). Chaque justification est rédigée dans
  RELEASE.md §8, dont ce point reste le reflet exact (garde
  `scripts/tests/flathub-exceptions-nombre-coherent.sh`). La soumission
  suit le modèle de PR de Flathub (voir RELEASE.md).
- **Vitrine** : https://adrienavalon.github.io/avash/ (et `/en/`), publiée par
  GitHub Pages à chaque changement de `site/` ; les fichiers de la dernière
  version y sont listés par système.

### 3.5 Windows : **prêt**

Construit et testé à chaque poussée ; installeur NSIS et archive portable
publiés à chaque version. La suite bout en bout, serveurs locaux compris (sshd
d'OpenSSH Server, serveurs RDP et VNC de test), passe sous Windows à chaque
poussée par le serveur WebDriver embarqué ; l'import PuTTY, la régression
visuelle, la réouverture des onglets, les vraies touches et quelques scénarios
(port série, shells zsh et fish) restent réservés à Linux. La console du processus RDP
est masquée (`CREATE_NO_WINDOW`) et le sidecar porte son suffixe `.exe`.

### À faire

- Notarisation sur macOS.
- Publication sur winget, l'AUR et Flathub ; Homebrew après la notarisation.

---

## Axe 4 : Traçable

Chaque session SSH et série peut être journalisée, et se documente.

### Fait

- **Enregistrement asciicast** (asciicast v2) depuis le menu du terminal,
  en 0600 : la sortie et les redimensionnements, jamais les frappes.
- **Journal de session** : chaque session SSH et série enregistrée dans un
  fichier `.avj` chiffré (AES-256-GCM) et chaîné (SHA-256) ; clés maîtresses
  dans le trousseau, sous phrase de passe sans lui, ou éphémères ; index
  scellé par lancement ; vérification intacte, tronquée ou altérée ;
  repérage des mots de passe tapés sans écho ; conservation réglable, purge,
  voyants ; export et import de la clé ; export asciicast, les frappes
  seulement dans un zip chiffré. Quatre cibles de fuzzing (`journal_relire`,
  `journal_cles`, `journal_secrets_terminal`, `journal_retenue`) ; garanties et limites dans
  `SECURITY.md`.
- **Documents du terminal** : génération en `.md` de la procédure, de l'audit
  et du compte rendu, sans IA et sans rien envoyer hors de la machine ; une section
  par machine, nettoyage (fautes corrigées, doublons, consultation pure),
  secrets masqués dans les commandes et les sorties, repères (`Ctrl+Maj+M`),
  bandeau du document facultatif, relecture avant le compte rendu, audit
  dans une archive zip AES-256 seulement. Quatre cibles de fuzzing
  (`journal_doc_etapes`, `journal_masquage`, `journal_doc_rendu`,
  `journal_couleurs`) et un scénario bout en bout.
- **Journal des commandes** SSH : secrets masqués, un fichier JSON Lines par
  jour en 0600, codes de retour rattachés.
- **Diagnostic exportable** depuis la palette : versions, système, emballage,
  trousseau, agent, configuration en nombre, journaux des sessions de bureau
  distant, et rien de ce qui ne doit pas sortir.
- **Signaler un problème** depuis les Réglages : un rapport sans aucun
  texte libre, relu et copié par l'utilisateur, jamais envoyé.

### À faire

1. **RDP, xrdp et VNC** : capture dans le processus RDP (touches, texte,
   clics, presse-papiers, et une capture d'écran quand l'image change après
   une action, pour illustrer l'étape), garde-fous des
   frappes, relecture avant le compte rendu.
2. **PDF** : processus isolé `doc-pdf/` (Typst) et bouton « Générer le PDF ».
3. **Compléments** : transferts SFTP, tunnels et fichiers modifiés par un
   éditeur dans le journal.

---

## Axe 5 : Ouvert

Licence libre, sans limite ni compte, aucune télémétrie. Cet axe recense
aussi la complétude de chaque protocole (santé des hôtes, VNC, série, SFTP,
EGFX…) : un outil ouvert ne sert que s'il couvre ce qu'on attend de chaque
protocole sans module payant ni outil d'appoint.

### Fait

- **Santé des hôtes** : une connexion TCP jusqu'au port de chaque hôte SSH et
  RDP, seize à la fois, bornée à 1,5 s ; voyant vert ou rouge, latence ou
  raison en infobulle ; un hôte derrière un rebond n'est pas sondé.
- **VNC** : RFB 3.8 par le même processus, le même canal et le même canvas
  que le RDP (client `vnc-rs` vendorisé et durci dans `rdp-sidecar/vendor/`),
  clavier en keysyms, presse-papiers, mot de passe au trousseau ; VeNCrypt
  (TLS, sous-types X.509, certificat épinglé). Le VNC sans VeNCrypt n'est
  pas chiffré : hors de la boucle locale, la session est refusée sans accord
  explicite, puis marquée sur l'onglet ; le formulaire et `SECURITY.md`
  recommandent un tunnel SSH.
- **Port série** : mode Série de la connexion directe (ports série de la
  machine proposés, vitesse), session dans un onglet de terminal.
- **Terminal local** : mode Local de la connexion directe et entrée de la
  palette ; un shell du poste dans un onglet (shells du système, PowerShell,
  `cmd`, Git Bash, distributions WSL), choisi dans la liste que dresse le cœur.
  Sous Windows, la liste compte aussi le shell Unix livré avec Avash (`brush`
  et les commandes d'uutils dans un binaire à part).
- **Fichiers par le presse-papiers RDP**, comme mstsc : fichiers copiés sur le
  distant reçus par morceaux, quatre en vol, sans écraser ; fichiers déposés
  sur le bureau collés dans son Explorateur, dossiers compris.
- **Panneau SFTP complet** : dossiers entiers dans les deux sens, reprise d'un
  transfert coupé, file de transferts (trois à la fois, vitesse, annulation),
  copie d'un hôte à un autre par relais ou directe par `scp` chez la source.
- **Onglets de la dernière fois** : hôtes déclarés, bureaux enregistrés et
  connexions directes rouverts dans l'ordre, le mot de passe redemandé.
- **Vue partagée** : `Ctrl+Maj+E` met l'onglet actif et le suivant côte à
  côte, terminal ou bureau distant indifféremment.
- **Son du bureau distant** : canal `rdpsnd` en PCM 16 bits, joué par
  WebAudio, volume du serveur, coupure dans la palette.
- **Redirection de lecteur (RDPDR)** : un dossier local servi au distant
  comme lecteur « Avash », chemins confinés sous la racine.
- **Pipeline graphique RDP (EGFX)** : capacités, surfaces, trames accusées,
  codecs progressif et ClearCodec ; GNOME Remote Desktop s'affiche et se
  redimensionne.
- **Accessibilité au clavier** : boîtes de dialogue (piège de focus, Échap),
  liste d'hôtes parcourue aux flèches, Origine et Fin, un seul arrêt de
  tabulation.

### À faire

- EGFX : décoder le H.264 qu'un serveur Windows peut envoyer sur ce canal
  (refusé par `AVC_DISABLED`). D'ici là, le canal n'est accordé
  qu'aux serveurs qui n'ont que lui : accepter le canal suffit à ce qu'un
  serveur cesse d'envoyer ses images par le chemin classique.
- Port série : parité et bits d'arrêt au choix, port mémorisé dans la barre
  latérale.
- Continuité : une seconde personne capable de publier (droits du dépôt et
  clé de signature des mises à jour), voir [GOVERNANCE.md](../GOVERNANCE.md).

---

## Comment savoir si l'on progresse

Ces mesures sont à relever à chaque version :

| Indicateur | Aujourd'hui | Cap |
|---|---|---|
| Plateformes prêtes et éprouvées | Linux, Windows et macOS construites, testées en CI et publiées | 3 livrées et éprouvées |
| Scénarios bout en bout | 141 | en hausse à chaque fonctionnalité |
| Couverture des tests | 94 % des lignes (cœur + interface), 92 % (processus RDP), unitaires et bout en bout confondus (relevé de `docs/qualite.md`) | en hausse à chaque version |
| Latence à la frappe (SSH local) | 1 ms jusqu'à l'écho, 9 ms jusqu'à l'image (médianes) | < 16 ms, tenue |
| Régressions arrivées à l'utilisateur | à suivre | zéro |

Le dernier indicateur est le seul qui compte vraiment. Les autres servent à le
tenir. Les règles de développement qui le protègent (test vu échouer, attente d'un
état et non d'une durée, serveurs de conformité en conteneurs) sont dans
`CONTRIBUTING.md`.

---

## Hors périmètre

Ces choix ne se rouvrent pas sans raison nouvelle :

- **Pas d'Electron.** Le poids et la mémoire comptent.
- **Pas de télémétrie**, même anonyme : c'est un outil d'administration.
- **Pas de synchronisation par un service tiers.** `~/.ssh/config` est déjà
  versionnable ; un compte en ligne ajouterait une surface d'attaque.

Contrainte d'outillage, provisoire : le passage à TypeScript 7 attend que
`typescript-eslint` le prenne en charge, sans quoi le lint typé tomberait ;
elle se lève avec cette prise en charge.
