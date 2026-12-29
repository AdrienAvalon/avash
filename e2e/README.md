# Tests E2E d'Avash

Ces tests pilotent la **vraie application compilée** (WebKitGTK) via `tauri-driver` + WebdriverIO.
C'est le seul niveau qui attrape les bugs du runtime réel : par exemple, sous
WebKitGTK/WRY, `window.confirm()` ne bloque pas et renvoie une Promise toujours vraie,
et `window.prompt()` renvoie toujours `null` : deux pièges invisibles en unitaire.

## Prérequis (une fois)

```bash
cargo install tauri-driver --version 2.0.6 --locked
# WebKitWebDriver : paquet webkit2gtk-driver sous Debian et Ubuntu (celui de
# la CI) ; ailleurs, le paquet qui fournit WebKitWebDriver (webkitgtk-6.0 sous
# Arch), qui pilote l'app même liée à webkit2gtk-4.1. xvfb pour lancer sans
# écran, socat (serie.spec.js), zsh et fish (matrice des shells de
# journal-doc.spec.js, qui saute un shell absent), openssh-server (le sshd du
# harnais) : la ligne de la CI.
sudo apt-get install -y webkit2gtk-driver xvfb socat zsh fish openssh-server
# Le certificat du serveur RDP de test, que git ne suit pas : sans lui, le
# serveur sort au démarrage et chaque fichier RDP échoue sur « port … pas
# prêt à temps ».
openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=localhost" \
  -keyout test-rdp-server/key.pem -out test-rdp-server/cert.pem
cd e2e && npm install
```

`tauri-driver` est lancé une fois pour toute la suite et enchaîne le pilote
natif. Avant chaque fichier, la configuration vérifie qu'il répond encore
(`/status`) et le relance sinon, sur un port natif neuf : un pilote natif
tombé en cours de suite n'emporte pas les fichiers suivants.

Le même harnais prend les **captures d'écran du README** (`docs/captures/`) :
`scripts/captures-readme.sh` démarre un sshd et un bureau XFCE en conteneur
(`captures/Containerfile.ssh` et `captures/Containerfile.bureau`), puis lance
`wdio.captures.conf.js` sous Xvfb, avec le bac à sable semé d'hôtes plausibles,
une session SSH ouverte sur le sshd du conteneur et un bureau RDP. Le même parcours dépose des cadres aux
moments clés, que le script monte en démonstration animée (`demo.webp`,
ffmpeg). Ce n'est pas un test : rien n'est comparé, et `captures/` n'est pas
dans la liste des spécifications.

## Lancer

```bash
# Depuis la racine : le front, le processus RDP (déposé là où avash-ui
# l'attend, voir CONTRIBUTING.md), l'app (le binaire EMBARQUE le front et le
# processus RDP) et les serveurs de test
npm --prefix web run build
cargo build --release --manifest-path rdp-sidecar/Cargo.toml
mkdir -p crates/avash-ui/binaries
cp rdp-sidecar/target/release/avash-rdp \
   "crates/avash-ui/binaries/avash-rdp-$(rustc -vV | sed -n 's/^host: //p')"
cargo build --release -p avash-ui
cargo build --release --manifest-path test-rdp-server/Cargo.toml
cargo build --release --manifest-path test-vnc-server/Cargo.toml
cd e2e && npm test                    # toute la suite
npx wdio run wdio.conf.js --spec specs/rdp.spec.js   # un seul fichier
```

> Après toute modification du front, **reconstruire `web/dist` puis recompiler
> `avash-ui`** : le binaire release embarque `web/dist`. Un `vite build` seul ne
> suffit pas, un `cargo build` seul non plus.

## Banc de mesures (`banc/`, hors de la suite)

Le même harnais pilote le banc de mesures, mais ce n'est pas un test : aucune
assertion sur les chiffres, et ses fichiers (`banc/*.spec.js`,
`wdio.banc.conf.js`) ne sont ni dans `npm test` ni dans le compteur de
scénarios. Il rejoue des scénarios de charge (démarrage, frappe, `cat` de 50 Mo
et son arrêt par Ctrl+C, 10, 20 et 30 sessions mixtes, bureau à distance, SFTP,
endurance) et verse des échantillons bruts dans un JSON que `banc/comparer.js`
juge.

```bash
# Depuis la racine, machine au repos. Ligne de base de l'arbre courant :
node scripts/banc.mjs --jeu rapide
# Deux versions, construites chacune dans son worktree, mesurées en alternance :
node scripts/banc.mjs --base vX.Y.Z --tete HEAD --jeu complet --repetitions 5
# Contre tout serveur xrdp ou Windows de test (mots de passe par l'environnement) :
BANC_XRDP=127.0.0.1:3390:essai BANC_XRDP_MDP=… node scripts/banc.mjs --jeu complet
```

Le harnais lit le binaire à piloter dans `AVASH_E2E_APP` (par défaut celui de
`target/release`) : c'est ainsi que le lanceur mesure deux versions avec le
harnais de l'arbre courant. Les binaires de banc vivent dans
`~/.cache/avash-banc` (Windows : `%LOCALAPPDATA%\avash-banc`) et n'en sortent
pas : sous Windows, ils embarquent le serveur WebDriver. Seuils et garde de
CI : `docs/qualite.md`, « Banc de performance ».

## Robot

`scripts/robot.sh [gestes] [graine]` lâche un utilisateur imprévisible dans
l'application réelle : créer, modifier, renommer, ranger, supprimer, annuler,
chercher, redimensionner, ouvrir et refermer les fenêtres. Après chaque geste,
`ssh -G` doit lire ce que dit un modèle simple, l'écran doit montrer ces hôtes
et ces dossiers, les lignes tenues à la main de `~/.ssh/config` n'ont pas bougé
d'un octet, et un geste annulé a rendu le fichier. Un échec donne sa graine, les
derniers gestes et ce que la page a reçu ; la même graine rejoue le parcours.
`ROBOT_SEULEMENT=ranger,taille` insiste sur quelques gestes. Il ne fait pas
partie de `npm test` : le workflow hebdomadaire le joue sur des graines neuves.

Certains défauts ne paraissent que sur une machine lente : le relancer avec les
processeurs occupés avant de conclure.

## Violations de la CSP

`csp-violations.mjs`, chargé par `mochaOpts.require`, pose avant chaque
scénario un écouteur `securitypolicyviolation` dans la page, et fait échouer
le scénario (dans son `afterEach`) si la politique de sécurité du contenu a
refusé quoi que ce soit pendant son déroulement : un style en ligne, une
image, une connexion. Ces refus sont silencieux pour l'utilisateur ; sans ce
relevé, une régression ne se verrait qu'à l'œil. Seul refus admis : les
`<style>` que xterm.js insère dans son terminal, dont le texte passe par des
feuilles construites (`web/styles-xterm.ts`) ; un `<style>` inséré ailleurs
est relevé à son insertion, même retiré aussitôt.

**Un clic doit pouvoir se faire à la souris.** Le pilote vise l'élément, pas ce
qui le recouvre : un calque invisible bloquerait l'utilisateur sans faire
échouer un scénario. `clics.js` vérifie avant chaque `click()` et
`doubleClick()` que le milieu de l'élément reçoit le pointeur, et nomme sinon ce
qui le couvre. Un clic émis par `browser.execute` échappe à ce contrôle : à
réserver aux éléments que le pilote ne sait pas viser.

## Isolation

`wdio.conf.js` (`onPrepare`) crée un `HOME`/`XDG_CONFIG_HOME` temporaire et y **sème**
une config SSH de test (hôtes `web-1` rangé dans `prod`, `db-1` à la racine), sans
effet sur la vraie config. Le **stockage web** de la webview (langue, partage de
presse-papiers et son RDP, santé, thème, largeurs de panneaux, dossiers repliés,
cache des logos) ne vit pas sous `.config` mais sous les répertoires XDG de
données, de cache et d'état ; `ENV_APP` les redirige donc aussi dans le bac à
sable (`XDG_DATA_HOME`/`XDG_CACHE_HOME`/`XDG_STATE_HOME`) et `seedSandbox` les
efface, si bien que `beforeSession` remet à zéro le stockage web **avec le
reste** : une machine où `XDG_DATA_HOME` est exporté n'écrit jamais dans les
données réelles de l'utilisateur. Seul le **sshd non-root** (port 2223, clé)
est monté dans `onPrepare`, pour `ssh.spec.js` ; les serveurs RDP et VNC, eux,
ne sont pas partagés : **chaque spec démarre son propre serveur dédié** dans son
`before` (aucun couplage), **chacun sur son port** : deux specs sur le même
port se le voleraient à un SIGTERM près, le serveur du suivant sortant sur un
port encore tenu (`scripts/tests/e2e-ports-uniques.sh` l'interdit). RDP sur `33899` (`rdp.spec.js`, identifiants
`test`/`test`), `33898` (`rdp-reconnect`), `33897` (`rdp-clipboard`), `33896`
(`rdp-fichiers`), `33895` (`rdp-lecteur`), `33894` (`rdp-audio`) et `33893`
(`onglets-mixtes`), `33901` (`rdp-tls-herite`), `33902` (`enregistrer-et-connecter`),
`33903` (`rdp`, la mire), `33904`/`33905` (`rdp-securite-standard`) et `33910`
(`rdp-clipboard`, ordre des annonces) ;
VNC sur `35900` (`vnc.spec.js`, mot de passe `test`, image connue qui réagit
aux entrées), `35903`/`35904` (`vnc-tls`, VeNCrypt derrière son terminateur
TLS), `35905` (`enregistrer-et-connecter`) et `35906` (`vnc-fin`, serveur
arrêté en pleine session). Deux autres sshd ont chacun leur fichier :
`2225` (`ssh-mot-de-passe`, mot de passe refusé) et `2226`
(`ssh-cle-changee`, clé d'hôte changée).

« Générer un document » écrit la procédure et le compte rendu dans un dossier que
choisit une boîte native, qu'aucun pilote ne conduit : `ENV_APP` pose
`AVASH_E2E_DOSSIER_DOC` sur `<bac à sable>/documents-e2e`, que `seedSandbox`
recrée vide à chaque fichier, et l'application y écrit sans ouvrir la boîte.
La variable ne vaut jamais pour l'audit, dont l'archive passe toujours par sa
boîte. Comme toute variable `AVASH_E2E_…`, elle n'agit que sous le pilotage de
la suite : binaire construit avec `webdriver` sous Windows et macOS,
`TAURI_WEBVIEW_AUTOMATION=true` (posée par `tauri-driver`) sous Linux
(`SECURITY.md`).

Un terminal local ne s'ouvre qu'après un accord donné dans une boîte native.
Pour `terminal-local.spec.js` seulement (`ACCORD_LOCAL_DES_SPECS`), le harnais
pose `AVASH_E2E_TERMINAL_LOCAL=1`, qui en tient lieu ; partout ailleurs
l'application tourne sans : `terminal-sans-accord.spec.js`, joué juste après,
vérifie que la variable n'y est plus et que le cœur refuse l'ouverture. Même
règle : sans effet hors pilotage, et le shell ouvert ne la reçoit pas.

L'application pilotée ne touche jamais le trousseau réel de la machine :
`ENV_APP` pose `AVASH_TROUSSEAU=memoire` (trousseau simulé, perdu à la
fermeture). Un fichier qui veut un autre mode simulé le déclare dans
`TROUSSEAU_DES_SPECS` (`parametres.spec.js` : `panne`, pour la phrase de passe
du journal des sessions) ; le harnais relance alors le pilote avec cet
environnement. Garde : `scripts/tests/e2e-trousseau-isole.mjs`.

Sous Windows, `ENV_APP` pose aussi `WEBVIEW2_USER_DATA_FOLDER` dans le bac à
sable : le profil WebView2 (stockage local compris) ne se range pas sous le
compte. Chaque fichier de tests reçoit un dossier de profil neuf
(`<bac à sable>/webview2/profil-…`) : le moteur peut tenir les fichiers de
l'ancien après la fin de l'application, dont la suppression est seulement
retentée à chaque remise à zéro. Garde :
`scripts/tests/e2e-isolation-stockage-web.mjs`.

## Couverture (142 scénarios, 53 fichiers)

| Fichier | Ce qui est vérifié |
|---|---|
| `smoke.spec.js`       | démarrage, barre latérale, accueil |
| `hosts.spec.js`       | rendu des hôtes semés, dossier `prod`, sélection (`.picked`) |
| `hosts-move.spec.js`  | déplacer un hôte dans un dossier via « Déplacer vers… » |
| `ecran-hotes.spec.js` | écran des hôtes : recherche sur plusieurs mots, parcours aux flèches, adresse inconnue jointe directement, hôte ouvert à l'Entrée puis remonté en tête, retour par « Tous » ; recherche gardée en vue, retrouvée après un rechargement (Linux), puis supprimée |
| `protection.spec.js` | dossier de production : cadre rouge et mot « protégé », collage de plusieurs lignes qui nomme le serveur, protection retirée puis remise session ouverte |
| `reglages-dossier.spec.js` | réglages SSH d'un dossier : la clé écrite dans `~/.ssh/config`, l'hôte sans clé qui **se connecte avec elle**, sa fiche qui la montre, une valeur dangereuse refusée, le retrait puis **annuler** |
| `gestion-hotes.spec.js` | ajouter un hôte sans s'y connecter, le modifier, en supprimer deux puis **annuler** (`~/.ssh/config` rendu à l'octet près), ranger un lot, supprimer un dossier avec ses hôtes, garder un avis à droite de la colonne dans une fenêtre étroite |
| `folders.spec.js`     | cycle de vie complet : créer, sous-dossier, renommer, **supprimer** (modale maison), **annulation respectée** |
| `snippets.spec.js`    | snippet : créer, lister, **supprimer** (askConfirm) |
| `tunnels.spec.js`     | tunnel local : créer, lister, **supprimer** (askConfirm) ; **tunnel réellement ouvert** vers le sshd du harnais à travers la session de `test-ssh`, le port local sert la bannière SSH, trafic compté (sauf sous le serveur embarqué, où le compteur tarde parfois sans que le relais soit en cause), arrêt |
| `cles.spec.js`        | **clés SSH** : génération d'une paire ed25519 depuis la fenêtre, listée et présente sur le disque du bac à sable, second essai sous le même nom refusé (le déploiement exige un mot de passe que le sshd du harnais, à clé seule, n'offre pas : couvert par les tests d'intégration du cœur) |
| `a11y.spec.js`        | **accessibilité** : role=dialog + titre accessible, piège de focus (Tab ne fuit pas), focus rendu au déclencheur, noms accessibles des boutons icône |
| `axe.spec.js`         | **audit axe-core** de l'application réelle : vue principale, thème clair, boîte de connexion manuelle (voir plus bas) |
| `isolation.spec.js`   | **garde-fou d'isolation** : chaque fichier part de l'état semé, sans reste des autres scénarios |
| `modals.spec.js`      | « Connexion directe » ne se ferme pas au clic dehors, se ferme à Échap ; palette Ctrl+K |
| `ssh.spec.js`         | **connexion SSH réelle** (sshd local, auth par clé) → session live ; police à chasse fixe et couleurs 24 bits du terminal (rendu DOM sous la CSP) ; une session quittée se dit « terminée », une connexion tombée « coupée » (sauté sous Windows), et Entrée reconnecte |
| `ssh-mot-de-passe.spec.js` | **mot de passe SSH refusé** (sshd dédié sur `2225`, mot de passe seul, qui refuse tout faute de droits) : la connexion directe dit le refus sans marqueur interne ; un mot de passe mémorisé refusé laisse place à la saisie, case « mémoriser » cochée ; chaque saisie refusée est redemandée en le disant, trois au plus, puis l'onglet dit l'échec (hors Windows, dont le sshd du système est à clé seule) |
| `ssh-cle-changee.spec.js` | **clé d'hôte SSH changée** (sshd dédié sur `2226`, known_hosts semé d'une autre clé) : la connexion est refusée avec le marqueur que le front reconnaît, et known_hosts reste identique octet pour octet ; la page ne peut pas faire ouvrir la boîte native pour un onglet sans question (la boîte elle-même : tests de `cle_hote`) (hors Windows, dont le sshd du système garde sa clé) |
| `sftp.spec.js`        | **panneau SFTP** sur la session SSH : listing du répertoire distant, **téléchargement d'un dossier entier** par la file des transferts (octets comparés), **copie d'un fichier vers un autre onglet SSH** sans passer par le disque local |
| `rdp.spec.js`         | **connexion RDP réelle** (serveur dédié) → handshake CredSSP + canvas (`.state.live`) |
| `rdp-clipboard.spec.js` | **presse-papiers RDP** (distant → local) : pilote le sidecar sur son WebSocket, sans toucher au presse-papiers du système |
| `rdp-reconnect.spec.js` | **bandeau de reconnexion** quand le serveur RDP coupe : boutons dans l'ordre commun, aucune notification en double |
| `rdp-fichiers.spec.js` | **fichiers par le presse-papiers RDP**, dans les deux sens : liste annoncée sans contenu, réception après accord (2,5 Mo, octets comparés), offre d'un fichier local reçu par le serveur (300 Ko) |
| `rdp-audio.spec.js`   | **son du bureau distant** : le sidecar piloté sur son WebSocket relaie le la 440 Hz du serveur de test en PCM 44,1 kHz stéréo, en temps réel, pas du silence ; rien avec `--sans-son` |
| `vnc.spec.js`         | **connexion VNC réelle** (serveur dédié, ZRLE) : pixels rouge et bleu, carré magenta au clic, bureau vert après « g », keysym 0xe9 pour « é », mauvais mot de passe refusé avec sa raison |
| `rdp-lecteur.spec.js` | **lecteur partagé (RDPDR)** : le dossier donné dans le formulaire est servi au serveur de test, qui annonce le lecteur « Avash », lit le volume, énumère, lit `bonjour.txt` (taille et SHA-256 exacts) et écrit `ecrit.txt` ; puis le sidecar seul avec `--sans-son`, où le canal audio muet garde le lecteur vivant |
| `vnc-fin.spec.js`     | **fin de session VNC voulue** : le serveur ferme proprement, rien ne surgit (ni bandeau ni notification), l'onglet passe « terminé » avec une ligne de rappel, Entrée sur le bureau reconnecte |
| `vnc-tls.spec.js`     | **VeNCrypt** : le serveur de test derrière son terminateur TLS ; type 19, sous-type X509Vnc, TLS, authentification sous TLS, pixels, empreinte épinglée sous `vnc:hôte:port` ; relancé avec un autre certificat, refus avec la raison |
| `rdp-tls-herite.spec.js` | **serveur sans suite TLS moderne** (faux serveur : négociation acceptée, RST au premier octet TLS, comme un serveur sans suite ECDHE/AES-GCM) : proposition des suites héritées avec la cause nommée, refus respecté, réessai par la pile du système, explication si le serveur coupe encore |
| `rdp-securite-standard.spec.js` | **serveur qui ne parle que l'ancienne sécurité RDP** (deux faux serveurs : sélection vide à toute négociation, puis réponse MCS en RC4 à 40 ou 128 bits). La question se pose dans une boîte native, qu'aucun pilote ne conduit : ce fichier vérifie les trois refus qui n'en ouvrent aucune. RC4 à 40 bits refusé avec son explication avant toute question ; hôte connu en TLS qui se dit « standard seule » refusé sans question, fichier de confiance intact ; et la page elle-même, qui ne peut ni passer l'accord à `rdp_open`, ni l'inscrire, ni faire ouvrir la boîte pour un bureau non refusé |
| `clavier.spec.js`     | palette aux flèches, `Ctrl+K` bloqué par-dessus une boîte, Échap ne ferme qu'une boîte à la fois |
| `liste-clavier.spec.js` | **barre latérale au clavier** : un seul arrêt de tabulation, flèches et Origine/Fin, focus qui vaut sélection, `Maj+F10` et navigation dans le menu |
| `prefs.spec.js`       | réglage du **partage de presse-papiers** : présent à la palette, bascule, retenu, libellé qui annonce l'état courant |
| `resize.spec.js`      | l'application reste répondante après une rafale de redimensionnements |
| `onglets-mixtes.spec.js` | SSH et RDP côte à côte : bascule d'onglets, fermeture, l'autre survit ; un onglet SSH actif (barre de sécurité, panneau SFTP) ne fausse ni la taille qu'un bureau demande au retour, ni celle d'un bureau qu'on ouvre |
| `enregistrer-et-connecter.spec.js` | « Enregistrer et connecter » depuis la modale de connexion directe, pour un hôte SSH, un bureau RDP et un bureau VNC : l'onglet porte le nom saisi et la ligne de la barre a sa pastille verte dès l'ouverture (serveurs RDP et VNC de test sur 33902 et 35905) |
| `enregistrement.spec.js` | **enregistrement asciicast** sur la session SSH réelle : l'écran initial, la sortie, le fichier ; la liste dans la palette |
| `collage.spec.js` | **copier-coller** sur la session SSH réelle : texte copié par un vrai geste, `Ctrl+Maj+V` puis « Coller » du menu collent une seule fois (lu dans le résultat d'un `echo`, le shell pouvant redessiner sa ligne) et le terminal garde le focus |
| `signalement.spec.js` | « Signaler un problème » : rapport préparé sans aucun nom de la configuration, complété et copié |
| `parametres.spec.js` | **paramètres** : sous la panne simulée du trousseau, l'accueil s'ouvre sans boîte de phrase de passe et la première session SSH, éphémère, le signale par son voyant et un avis ; la roue crantée ouvre la fenêtre (la phrase du journal des sessions s'y pose, saisie deux fois, et l'onglet SSH ouvert ensuite a son voyant « enregistré »), la case de `Ctrl+C`/`Ctrl+V` s'active ; puis sur la session SSH réelle `Ctrl+V` colle une seule fois, `Ctrl+C` sans sélection interrompt toujours (`cat`), avec une sélection la copie |
| `journal-commandes.spec.js` | **journal des commandes** sur la session SSH réelle : allumé à la palette, repère d'onglet, une commande notée, un secret lu sans écho (`read -s`) et une ligne précédée d'une espace jamais notés, ni dans la fenêtre ni sur le disque |
| `journal-doc.spec.js` | **« Générer un document »** sur la session SSH réelle (bash avec marqueurs OSC 133) : une commande, une faute de frappe (`127`) suivie de sa correction, un mot de passe tapé sans écho à l'invite `Password:` de `read -s`, un repère posé par `Ctrl+Maj+M` ; le journal des commandes montre la faute, puis la procédure (par défaut : faute gardée, mot de passe en clair) et le compte rendu (relu : sans le mot de passe ni la faute) sortent avec le titre du repère, la procédure avec le bandeau libre choisi (`images/bandeau.svg`), et sans bandeau quand le champ est vide ; l'onglet laissé ouvert, la session se dit « en cours » ; puis la **matrice des shells** (bash, zsh, fish, chacun sauté s'il manque sur la machine) : `cd /var/log`, `ls -la`, `seq 30` entier, faute, échec, mot de passe, repère, procédure par défaut onglet ouvert puis fermé et compte rendu nettoyé sans mot de passe ; le **corpus des commandes de base** par shell (tube, `2>&1` et code 2, `grep` sans résultat et code 1, `||`, suite par `\`, here-doc, `top -n 1` résumé en « Application plein écran », couleurs en `<pre>`, `sleep 30` interrompu par Ctrl+C et code 130) ; une **commande tapée en avance** par shell (`echo avance` pendant `sleep 3; echo termine` : les deux étapes, chacune avec sa sortie, rien d'omis ; pas sous Windows) ; sous Windows, **PowerShell 5.1 et cmd.exe** posés comme shell du sshd (`DefaultShell`, rendu ensuite) : commandes, sorties entières et mot de passe dans la procédure par défaut, compte rendu sans lui |
| `sante.spec.js`       | **santé des hôtes** : voyant vert sur le sshd local, rouge sur une adresse sans route, résultat retenu |
| `import.spec.js`      | **import PuTTY** : sessions semées dans `.putty/sessions`, aperçu, application (hors Windows) |
| `langue.spec.js`      | **langue** imposée par `AVASH_LANGUE`, bascule à la palette, retenue |
| `diagnostic.spec.js`  | **export d'un diagnostic** : l'entrée de palette (le contenu du fichier, sans alias ni adresse de la configuration, est vérifié par les tests Rust de `commands/diagnostic.rs`) |
| `restauration.spec.js` | **mémoire des onglets** : session SSH ouverte, front rechargé, proposition de rouvrir, réouverture live ; « Ignorer » efface |
| `vue-partagee.spec.js` | **vue partagée** : `Ctrl+Maj+E` met deux sessions SSH côte à côte (deux volets, largeurs voisines), fermer l'une referme le partage |
| `serie.spec.js`       | **port série** sur un pseudo-terminal `socat` qui renvoie ce qu'il reçoit : connexion directe en mode Série, session live, écho reçu par `pty-output` (Linux) |
| `terminal-local.spec.js` | **terminal local** : le mode Local de la connexion directe liste les shells du poste et ouvre celui qu'on valide, une commande tapée rend son résultat, `exit` termine l'onglet sans coupure et Entrée le relance ; la palette ouvre le shell par défaut ; le shell livré avec Avash n'est proposé que s'il est à côté de l'application, et ses commandes répondent alors |
| `terminal-sans-accord.spec.js` | **terminal local sans accord** : sans l'accord donné dans la boîte native, l'accord de la suite ne passe pas au fichier suivant, le cœur refuse l'ouverture qu'une page demanderait d'elle-même, et rien ne s'ouvre |
| `visuel.spec.js`      | **régression visuelle** : accueil sur les deux thèmes, palette, modale, contre `visuel/reference` (`VISUEL=1`, Linux) |
| `hote-local.spec.js` | **hôte local de la connexion directe** : un onglet de terminal sans aucune connexion, qui rend des images, suit le clavier et se ferme comme un autre |

Chaque fichier de tests repart de l'état semé (`beforeSession` remet le bac à sable à zéro). Le
journal des sessions, coupé par défaut, y est activé (`journal.yaml` semé) :
plusieurs scénarios lisent des sessions enregistrées.
Serveurs locaux : chaque spec RDP démarre son propre serveur de test (aucun couplage) ;
un **sshd non-root** (port 2223, clé) est monté dans `onPrepare` pour `ssh.spec`.

Sans serveur local (`E2E_NO_RDP=1` : une machine sans sshd ni serveurs de test), la configuration **exclut** les fichiers qui exigent
un serveur local (`ssh`, `ssh-mot-de-passe`, `ssh-cle-changee`, `sftp`, `rdp`, `rdp-reconnect`, `rdp-clipboard`, `rdp-fichiers`, `rdp-audio`, `rdp-lecteur`, `vnc`, `vnc-tls`, `vnc-fin`,
`onglets-mixtes`, `enregistrer-et-connecter`, `enregistrement`, `journal-commandes`,
`journal-doc`, `sante`, `restauration`, `vue-partagee`, `serie`, `collage`, `parametres`).
Les jobs Linux, Windows et macOS (`ci.yml`) jouent la suite complète
avec ses serveurs.
C'est une exclusion et non une énumération de ce qui tourne : une nouvelle
spec sans serveur tourne en intégration continue d'office.

L'attendu d'`isolation.spec.js` est **dérivé du semage** (`HOTES_SEMES`, exporté
par `wdio.conf.js`) : le réénoncer le rendrait faux avec `E2E_NO_RDP`, qui ne
sème pas l'hôte réellement joignable.

## Sous Windows : le serveur WebDriver embarqué

Même suite, autre chemin vers l'application. Edge WebDriver, le pilote natif
que `tauri-driver` enchaîne sous Windows, ne lance plus une application
WebView2 depuis sa version 133 (« DevToolsActivePort file doesn't exist »),
exception d'automatisation de `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` ou non.
L'application est donc compilée avec `--features webdriver` : elle embarque un
serveur WebDriver (`tauri-plugin-wdio-webdriver`, 127.0.0.1:4445) et le harnais
la lance lui-même dans `beforeSession`, attend `/status`, puis WebdriverIO lui
parle en direct ; `afterSession` l'arrête. Une application par fichier de
scénarios, comme sous Linux. Les serveurs locaux tournent là aussi : le sshd est le service OpenSSH Server du système (port 22, clé
dans `administrators_authorized_keys`, bash de Git for Windows comme shell de
connexion), les serveurs RDP et VNC de test sont construits sur place. Se sautent
l'import PuTTY, la régression visuelle, les vraies touches
(`liste-clavier.spec.js`), la réouverture des onglets (`restauration.spec.js`),
le port série, la fin de session VNC voulue (`vnc-fin.spec.js`), le mot de
passe SSH refusé puis corrigé (`ssh-mot-de-passe.spec.js`) et, dans
`journal-doc.spec.js`, les shells zsh et fish et la commande tapée en avance,
et l'interruption par Ctrl+C sans sélection (`parametres.spec.js`, dont le
presse-papiers inchangé reste vérifié avant le saut). Partout, la police et
les couleurs 24 bits du terminal (`ssh.spec.js`) se sautent sous le rendu
WebGL, qui n'a pas de lignes DOM à relire.
Le job `e2e-windows` de la chaîne joue tout le reste. Contre le serveur SSH
de Windows Server 2022, la fin d'une commande brève peut arriver avant sa
sortie (limite de son pseudo-terminal, décrite dans `SECURITY.md`).

`E2E_EMBARQUE=1` force ce chemin sur toute plateforme (Linux compris, sur un
binaire compilé avec la fonctionnalité) : c'est ainsi que le harnais se
vérifie avant de pousser. C'est aussi le chemin de macOS (WKWebView), qui n'a aucun pilote :
le job macOS de la chaîne y joue la suite avec ses serveurs locaux.

Une limite connue : le serveur embarqué synthétise les touches en JavaScript
(Origine et Fin non traduites, flèches gérées seulement sur des boutons radio,
modificateurs ignorés sur les touches de fonction). `liste-clavier.spec.js`,
qui a besoin de vraies touches, se saute sur ce chemin et reste joué sous
Linux.

Autre limite : l'action « doubleClick » du protocole n'atteint jamais le DOM
par ce serveur, alors qu'un clic simple passe. Les scénarios ouvrent donc un hôte par `doubleCliquerHote`
(`helpers.js`), qui émet l'événement `dblclick` à la main sur ce chemin et
garde la vraie action ailleurs ; même traitement pour le clic sur le canvas VNC
(`mousedown`/`mouseup` émis à la main). Et `restauration.spec.js`, qui recharge
la page pour simuler un relancement, se saute sur ce chemin : le rechargement
coupe la session de pilotage embarquée (la page ne répond plus, `ECONNRESET`).
Pour la même raison, `ecran-hotes.spec.js` ne recharge la page, entre la vue
gardée et sa relecture, que sous tauri-driver.

## Astuces WebKitGTK

- `getText()` renvoie parfois vide : lire `getProperty("textContent")`.
- Le clic droit ne génère pas de `contextmenu` : le dispatcher (`helpers.openCtx`).
- Les radios stylées ne sont pas « interactables » : cocher via `browser.execute` + event `change`.
- **Attendre un état, jamais une durée.** Les `browser.pause` qui subsistent
  bornent une attente qu'aucun état observable ne borne : stabilisation
  du rendu avant une capture visuelle (`visuel.spec.js`), boucle de retape du
  port série (`serie.spec.js`, on retape tant que l'écho n'est pas revenu),
  nettoyage d'un tunnel encore ouvert (`tunnels.spec.js`). Quelques pauses
  courtes restent dans d'autres fichiers (collage, paramètres, journal,
  accessibilité `a11y.spec.js`) : à remplacer dès qu'un état observable
  existe. Le scénario sans son de `rdp-audio.spec.js` attend trois fois le
  délai que le scénario précédent a mesuré jusqu'au premier bloc audio, sur la
  même machine, plutôt qu'une durée fixe. Pour tout nouveau scénario,
  attendre un événement observable, pas une horloge : `requestAnimationFrame`
  pour un aller simple jusqu'au moteur, `sortiePty()` pour un octet vu par le
  cœur.
- **Jamais de pause fixe devant une assertion négative.** Une pause qui précède
  un `expect(...).not...` ou un `toBe(0)` juge « rien n'est venu » avant que la
  chose ait eu le temps de venir : sous charge, l'écho arrive après le délai et
  le test passe alors même que le comportement est cassé. Attendre plutôt l'état
  qui prouve que le trajet est bouclé (`sortiePty()` capte l'octet avant
  l'émission `pty-output`), puis constater l'absence.
- `waitForPort` enchaîne **deux** connexions successives, mais comme simple délai
  supplémentaire, pas comme preuve : l'événement `connect` est émis dès que le
  noyau a fini la poignée de main (file d'attente, *backlog*), sans que le serveur
  ait appelé `accept()`, donc deux connexions ne prouvent pas que la boucle
  d'acceptation soit *revenue* écouter. Une sonde probante lirait les premiers
  octets du serveur (VNC émet « RFB 003.008 » dès accept ; RDP exige un échange
  X.224), non faite. Le serveur de test traite ses clients l'un après l'autre, et
  notre sonde en est un.

## Dépendances : les `overrides` de `package.json`

Cinq `overrides` restent. C'est du code de test, jamais embarqué, et
`npm audit` n'y bloque que sur « critique » pour cette raison.

Le premier est pour `domutils`, que cheerio demande en `^3.2.2`, une ligne visée
par GHSA-42h4-gpjh-8xhf et des avis voisins (lenteur ou pile épuisée sur un
document très imbriqué), corrigés à partir de la 4.1.0. Il est forcé en
`^4.1.2`, ce qui a un prix : la 4 ne donne plus `isTag`, que `cheerio-select` 2
y prend, et cheerio échoue dès son premier usage. Seul `getHTML` de WebdriverIO
charge cheerio : **aucun scénario ne doit l'appeler** (lire `innerHTML` par
`browser.execute`). `web/` force la même version : `postcss-html` n'en emploie que
`getFeed`, qui y est toujours.

Deux sont pour mocha, que WebdriverIO 10 tire en version 12 : il demande
`minimatch` `^10.2.2` et `glob` `^13.0.0`, des lignes visées par des avis que
seules les suivantes corrigent. Ils sont forcés en `minimatch` `^11.0.9` et
`glob` `^14.0.6`, les versions que `@wdio/cli` et `@wdio/config` demandent
déjà d'eux-mêmes ; la suite tourne pareil.

Le quatrième est pour `css-what`, l'analyseur de sélecteurs de cheerio, que
WebdriverIO tire. `css-select` 5 et `cheerio-select` 2 le demandent en
`^6.1.0`, une ligne visée par GHSA-4x64-245j-54h4 (délimiteurs CSS réémis
tels quels), corrigé à partir de la 8.1.0. Il est forcé en `^8.1.0` : ce que
ces deux paquets en emploient (`parse`, `isTraversal`, `SelectorType`,
`AttributeAction`) y est toujours. La 8 est un module ES, que Node 22 charge
aussi par `require`.

Le cinquième est pour `parse5`, l'analyseur HTML de cheerio, qui le demande en
`^7.3.0`, une ligne visée par GHSA-wp8c-jm64-5g84 (déni de service), corrigé à
partir de la 8.1.1. Il est forcé en `^8.1.1`.

Conditions de retrait : retirer celui de `domutils` dès que cheerio demandera la
4.1 ou plus ; retirer ceux de mocha dès qu'il exigera lui-même
`minimatch` 11 ou `glob` 14, ou plus ; retirer celui de `css-what` dès que
`css-select` et `cheerio-select`, tels que WebdriverIO les tire, demanderont
la 8.1 ou plus ; retirer celui de `parse5` dès que cheerio demandera la 8.1.1
ou plus.

Trois versions minimales sont tenues sans `overrides`, par les dépendances
elles-mêmes : WebdriverIO 10 exige `deepmerge-ts` 8 (la 7 épuise la pile sur
un graphe récursif), mocha exige `serialize-javascript` 7.1 (la 6 exécute du
code par `RegExp.flags`), et `@puppeteer/browsers` 3 emploie `modern-tar` au
lieu d'`extract-zip` (GHSA-jmr9-qjv8-65gv, traversée de chemin par lien
symbolique), absent du verrou e2e.

## Audit d'accessibilité (`axe.spec.js`)

`axe-core` est injecté dans l'application réelle et audite la vue principale, le
thème clair et la boîte de connexion manuelle.

Deux précautions :

- **Geler transitions et animations AVANT toute bascule de thème.** Sans cela,
  l'audit lit des couleurs à mi-transition, à mi-chemin entre les deux
  palettes, et invente des violations qui n'existent dans aucune image
  réellement affichée.
- **Basculer le thème par le bouton**, comme l'utilisateur, et non en posant
  `data-theme` à la main : l'application repilote cet attribut depuis sa
  préférence, et l'écraserait en cours d'audit.

Un test d'accessibilité qui produit de faux positifs finit ignoré, donc
inutile.
