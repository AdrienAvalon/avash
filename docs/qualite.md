# Qualité : ce que les tests vérifient, et comment

Ce document détaille la section « Qualité » du [README](../README.md) : les
niveaux de tests, leurs compteurs, et les dispositifs qui complètent les tests
unitaires (juge d'accessibilité extérieur, rejeu d'enregistrements de sessions,
conformité RDP contre des serveurs xrdp en conteneur, banc de performance,
couverture et mutations).

**4815 tests** couvrent le projet, tous exécutés à chaque commit sous Linux ;
Windows et macOS en jouent une partie (voir « Par plateforme » plus bas) :

| Niveau | Nombre | En une phrase |
|---|---|---|
| Cœur (`crates/avash`) | 1304 | parseurs, import, journaux, documents, secrets, tunnels |
| Intégration | 181 | contre un vrai serveur SSH : authentification, PTY, SFTP, tunnels, rebonds |
| Interface (`crates/avash-ui`) | 460 | commandes Tauri, journal des onglets, magasin de sessions |
| Processus RDP | 517 | lecteur partagé, VeNCrypt, son, canal graphique, sécurité RDP standard |
| Serveurs de test | 35 | serveur VNC (6), suspension de la mire RDP (1) et côté serveur RDPDR (`test-rdp-server/src/rdpdr/`, 28) |
| Shell incorporé (`shell`) | 39 | le binaire lancé sur de vrais scripts (22) : langage, tubes, commandes, aucun fichier du poste lu ni écrit ; essais unitaires (17) |
| Copies vendorisées d'IronRDP et vnc-rs | 705 | nos correctifs et les tests amont |
| Interface web (Vitest) | 1433 | logique pure et traductions |
| Bout en bout (WebdriverIO) | 141 | l'application réelle, connexions effectives, accessibilité |

S'y ajoutent `clippy` en mode strict, **en profil debug et en profil release**,
qui ne voient pas le même code, sans aucun `unwrap` ni `expect` hors des tests
(lints `unwrap_used` et `expect_used`, sidecar compris), ESLint typé, stylelint, knip (code mort),
`cargo audit`, `cargo deny` et `npm audit` sur tous les arbres de dépendances,
et une garde qui interdit les motifs dangereux. Sur le dépôt : CodeQL,
Semgrep, SonarCloud, gitleaks, le Scorecard de l'OpenSSF et Dependabot (voir
[CONTRIBUTING.md](../CONTRIBUTING.md)). GitHub Actions joue tout cela à chaque
poussée (Linux, Windows, macOS, conformité RDP contre des serveurs xrdp en
conteneur comprise).

**Par plateforme.** Sous Linux, tout ce qui précède. Les essais du shell
incorporé se jouent sur les trois systèmes, et une seconde fois sous Windows
sur le binaire livré. Sous Windows, les tests
du cœur, de l'interface et du processus RDP, et la suite bout en bout
serveurs locaux compris (sshd d'OpenSSH Server, serveurs RDP et VNC de test),
hors import PuTTY, régression visuelle, vraies touches, réouverture des
onglets et quelques scénarios propres à Linux (liste dans `e2e/README.md`). Sous macOS, les tests du cœur (serveur SSH en mémoire compris), de
l'interface et du processus RDP, et la suite bout en bout serveurs locaux compris
(le sshd du système, sans privilège, et les serveurs RDP et VNC de test), avec les
mêmes sauts que sous Windows et sans fish. Les tests
du front, des copies vendorisées et des serveurs de test, la conformité xrdp et
le fuzzing tournent sous Linux.

## Ce que couvre chaque niveau

- **Cœur (`crates/avash`)** : parseur `~/.ssh/config` et son **fuzzing par mutation** (plus vingt-quatre cibles cargo-fuzz dans `fuzz/`, dont le décodeur ClearCodec du canal graphique, le lecteur des journaux de session, leur jeu de clés, le repérage des mots de passe tapés, le modèle, le masquage, les couleurs et le rendu des documents, l'assemblage du canal graphique et de RemoteFX Progressive par le processus RDP (`fuzz/rdp/`), le décodeur RLGR de RemoteFX comparé à l'original, le flux entier d'un serveur VNC et le codage de son presse-papiers), import PuTTY et MobaXterm, enregistrement asciicast, journal des commandes (masquage des secrets, fichiers 0600, purge), **journal de session** (format chiffré et chaîné relu intact, tronqué ou altéré, disque plein, lots découpés, clés du trousseau, sous phrase de passe et éphémères, index scellé par lancement, élagué par la purge, et sa tête, retour en arrière, purge datée par l'index et qui épargne les sessions en cours, repérage des mots de passe tapés sans écho, export asciicast et archive chiffrée), **documents tirés du journal** (étapes et secrets recalculés, nettoyage, masquage des secrets affichés sur des sorties réalistes coupées de 40 à 160 colonnes, procédure réutilisable, bandeau du document, rendu Markdown sans injection, écriture sans écrasement, archive d'audit), sonde de santé, clés d'hôte, secrets, dossiers, tunnels, snippets, écritures atomiques, clés générées privées dès leur création.
- **Intégration** : contre un **vrai serveur SSH** : authentification et ses refus, PTY, SFTP sur la session du terminal (dossiers récursifs dans les deux sens, reprise après annulation, relais entre deux serveurs, sur un système de fichiers en mémoire), tunnels, rebonds `ProxyJump` ; l'outil en ligne de commande exercé comme binaire.
- **Interface (`crates/avash-ui`)** : commandes Tauri, fenêtre « Générer un document » (aperçu toujours masqué, relecture exigée et périmée, bandeau du document libre et facultatif, audit en archive seulement, repères), journal de session des onglets (frappes hors du verrou d'écriture, clôture par tranches sans perdre un secret, seconde instance, création de fichier bornée, rafale de commandes sous les plafonds, sceaux des seules sessions qui avancent, arrêt avant une mise à jour, réglages, clés et vérification), import de sessions, enregistrement, santé des hôtes, magasin de sessions sur moteur factice (annulation pendant la connexion, éviction par époque), résolution des rebonds `ProxyJump`, décodage UTF-8 en flux, verrous clavier, annonce du processus RDP, variables d'environnement de la webview.
- **Processus RDP** : lecteur partagé RDPDR (confinement des chemins, aller-retour créer-écrire-relire, énumération par motif DOS, suppression et renommage, volume, réponse par le fil), VeNCrypt (montage TLS, clé d'épinglage), son du distant (formats PCM, message, relais), fichiers par le presse-papiers (réception par morceaux dans le désordre, refus, réponse courte, offre et parcours des dossiers), session VNC (entrées, masque de boutons, copie de rectangles), empreinte du serveur, fichier des empreintes, écriture atomique, plafond de résolution, négociation, identifiants et domaine, format binaire des trames, nouvelle taille d'écran sans image vidée, configuration après redirection, origine WebSocket, disposition clavier, isolation des tests, zone sale, **résistance aux messages malformés**, canal graphique (surfaces bornées, image refusée hors surface, cache, ClearCodec, RemoteFX Progressive : décodeur SRL, paliers d'affinage, tuiles en différence, tuile hors surface sans état), magnétoscope, rejeu d'enregistrements (icônes NSCodec non noires), fuzzing par mutation sur les enregistrements ; sécurité RDP standard (clés de session, signature et renouvellement comparés à une transcription de la spécification, RC4 sur les vecteurs de la RFC 6229, aléa chiffré puis déchiffré par la paire RSA d'exemple de MS-RDPBCGR, certificat propriétaire du xrdp en conteneur et chaîne X.509 fabriquée à la forme de celle d'un serveur Windows, session entière contre un serveur simulé, refus des chiffrements à 40 et 56 bits, des données en clair et des signatures fausses, sonde qui interdit l'abaissement, hôte connu en TLS refusé sans question, accord mémorisé lié à l'épingle `rsa:`, clé lue avant la question, redirection refusée sous ses deux formes, clés effacées à la libération).
- **Serveurs de test** : serveur VNC (6), suspension de la mire RDP (1) et côté serveur RDPDR (`test-rdp-server/src/rdpdr/`, 28) : décodeurs des PDU client écrits à la main (aller-retour contre les encodeurs du paquet, préfixes tronqués sans panique), automate du scénario contre des complétions simulées, dialogue complet avec le canal client d'`ironrdp-rdpdr` sur un dossier temporaire.
- **Copies vendorisées d'IronRDP et vnc-rs** : nos correctifs : remplissage des tuiles, bande passante, redirection de serveur, capacités précoces, **ordre des champs de ClearCodec**, RLEX à une couleur, **sous-codec NSCodec**, **décodeur RLGR rapide comparé à l'original** et **décodage des tuiles RemoteFX en parallèle**, et pour le client VNC un serveur hostile scénarisé (allocations bornées, résultat d'authentification, rectangle hors cadre, refus sans raison, presse-papiers UTF-8 ou Latin-1 dans les deux sens) ; les tests amont de `ironrdp-pdu` et `ironrdp-graphics`, qui ne s'exécutaient nulle part (voir [rdp-sidecar/vendor](../rdp-sidecar/vendor/README.md)), et les onze de la copie vendorisée d'`ironrdp-server` du serveur de test (en-têtes RemoteFX conservés au premier essai, autodétection réseau ; voir [test-rdp-server/vendor](../test-rdp-server/vendor/README.md)).
- **Front (Vitest)** : logique pure : arborescence, chemins de dossiers, filtres, scancodes, keysyms VNC, mappage souris, réglages, collage sûr, traductions (couverture des deux dictionnaires, variables, page).
- **Bout en bout (WebdriverIO)** : l'application réelle : connexions SSH, RDP et VNC effectives, SFTP, enregistrement asciicast, journal des commandes, procédure (tout ce que le journal garde ; le mot de passe tapé n'y est pas écrit, la procédure dit la saisie retirée) et compte rendu (sans le mot de passe tapé) tirées du journal sous bash, zsh et fish, santé des hôtes, presse-papiers RDP, dossiers, import PuTTY, langue, modales, tunnels, snippets, accessibilité, navigation au clavier, **audit axe-core sur les deux thèmes**, tous en intégration continue sous Linux, serveurs locaux compris.

## Accessibilité : un juge extérieur

Les vérifications écrites à la main couvrent les rôles des modales, le piège à
focus et le retour du focus. `axe-core` couvre le reste, sur **les deux
thèmes** : contrastes, étiquettes, rôles ARIA. Les tests ne tournant pas tous
dans les deux thèmes, c'est lui qui garde le thème clair.

Les couleurs sont choisies par le calcul : chaque couleur retenue tient 4,5:1
sur *toutes* les surfaces où elle apparaît, et l'encre des initiales d'avatar
mêle la teinte de l'hôte à la couleur de texte du thème, de sorte que la
lisibilité suive automatiquement.

## Rejouer une session RDP

Le dialogue d'un serveur est capturé une fois, puis rejoué sans réseau :
**5 millisecondes contre 5 secondes de connexion**. Les enregistrements
(`conformite/enregistrements/`, issus des conteneurs XFCE et GNOME) deviennent
des fixtures permanentes, et le rendu obtenu est comparé à une empreinte de
référence : en débranchant le correctif du cisaillement, elle change.

Ces enregistrements servent aussi de graines à un **fuzzing par mutation**.
Muter des octets au hasard ne franchit pas les premières validations ; muter
du trafic authentique atteint le décodeur d'images. Les paniques qu'il y
trouve sont corrigées dans les copies vendorisées d'IronRDP (écriture hors tampon,
débordement arithmétique) ou confinées par le processus RDP (décompression
ZGFX, conversion YCbCr). Détails dans [SECURITY.md](../SECURITY.md) et
[rdp-sidecar/vendor](../rdp-sidecar/vendor/README.md).

**Exemption de fuzzing.** La règle veut qu'un nouveau parseur reçoive une
cible dans `fuzz/`. Deux lecteurs de lignes du protocole entre l'application
et le processus RDP en sont exemptés : `accord_depuis_ligne` (entrée standard
du processus, `ACCORD <lot> <empreinte> <dossier>`) et `lot_depuis_ligne`
(sortie standard, `FICHIERS <json>`). Ni l'un ni l'autre ne lit d'octets d'un
serveur ni de la page : chacun lit ce qu'écrit l'autre moitié d'Avash, sur un
tube que la page n'atteint pas. Le premier n'est qu'un retrait de préfixe et
deux découpes (numéro, 64 chiffres hexadécimaux, chemin absolu), le second un
retrait de préfixe puis `serde_json`, déjà éprouvé ailleurs ; tous deux
refusent ce qui ne leur ressemble pas, et leurs tests couvrent les formes
piégées (saut de ligne, empreinte courte, dossier relatif). Les noms hostiles
venus du serveur sont, eux, gardés par une fixture commune écrite par
`ligne_lot` et relue par l'interface
(`crates/avash-ui/tests/fixtures/lot-fichiers-hostile.txt`). Leur jumeau,
`designation_depuis_ligne` (`AUTORISE <chemin>`), n'est pas fuzzé non plus,
pour la même raison.

## Conformité RDP : des serveurs xrdp, pas des simulacres

Les tests unitaires vérifient nos fonctions, la suite bout en bout vérifie
l'interface ; entre les deux se trouve le dialogue avec un serveur RDP, où
vivent des défauts comme une image cisaillée en diagonale, un clavier
interprété en QWERTY ou une connexion suspendue sans fin.

Des serveurs de conformité en conteneur couvrent ce dialogue : deux bureaux xrdp (XFCE
et GNOME, qui ne dessinent pas de la même façon), des xrdp en sécurité RDP
standard, et un sshd qui refuse la méthode `password`, pour éprouver le repli
`keyboard-interactive` qu'exigent les hôtes dont PAM mène l'authentification.

```bash
scripts/conformite-rdp.sh up tous        # XFCE 3390, GNOME 3391, sshd 2222, standard 3392 à 3394
scripts/conformite.sh tous         # connexion, image, trafic, rafraîchissement, clavier, sécurité RDP standard, SSH, SFTP
scripts/conformite-rdp.sh down
```

Le détecteur de cisaillement est lui-même éprouvé : en désactivant le correctif
de la copie vendorisée, il annonce `CISAILLÉE décalage=-2 (96% des lignes)` ; correctif remis,
`saine décalage=+0 (100%)`. Détails dans
[conformite/README.md](../conformite/README.md).

Une règle tient lieu de discipline : **un nouveau test doit avoir été vu
échouer**. On débranche ce qu'il couvre et on vérifie qu'il tombe : un test qui
ne peut pas échouer ne protège rien.

```bash
./check.sh              # tout valider
./check.sh --quick      # sans le build release
cd e2e && npm test      # tests bout en bout (ouvre des fenêtres)

# conformité RDP contre les serveurs xrdp en conteneur
scripts/conformite-rdp.sh up tous && CONFORMITE_RDP=1 CONFORMITE_SERVEURS=tous ./check.sh
```

## Conformité SSH : cinq serveurs qui ne sont pas les nôtres

`scripts/conformite-sshd.sh` démarre en conteneurs les serveurs SSH de Debian 13,
Ubuntu 22.04, Rocky Linux 8 et Alpine, et Dropbear, puis joue contre eux les
commandes de l'application : dossier envoyé, rapporté après une coupure en plein transfert,
chaque machine jointe par rebond à travers chacune des autres (sous un nom que le
poste ne sait pas résoudre), dossier copié de
chacune vers chacune (directement depuis un OpenSSH 8.5 ou suivant, par le poste
sinon). La commande `ssh` de la machine relit ce qui a été écrit. Un essai en
mémoire n'y suffit pas : `sshd` n'accepte qu'une demande de redirection d'agent
par connexion, ce que notre serveur de test ne faisait pas.

## Banc de performance : mesurer avant de croire

`scripts/banc.mjs` mesure la vraie application sur des scénarios de charge
(10, 20 et 30 sessions mixtes), sous Linux et sous Windows, et compare
deux versions construites en profil de publication et mesurées **en
alternance sur la même machine**. Détail des scénarios et usage :
`e2e/README.md`, « Banc de mesures ».

**Le verdict.** Une métrique régresse quand l'écart des médianes dépasse son
seuil (10 % par défaut, `e2e/banc/seuils.json`) **et** que les dispersions
(premier et troisième quartiles) ne se chevauchent pas. Un seul des deux
critères ne suffit pas : sur une machine partagée, une médiane bouge de 15 %
sans que rien n'ait changé. Une version mesurée contre elle-même donne
« bruit » sur les dix-sept métriques, avec des écarts de médiane jusqu'à
17 % sur la frappe à dix sessions : c'est pourquoi un écart seul ne bloque
rien.

**En CI.** Le workflow « Banc » joue le jeu rapide en A/B (base de la PR
contre sa tête) sur chaque PR qui touche du code, sous Linux et sous Windows,
et publie le tableau dans le résumé du job. Seules les métriques **gardées**
(`garde: true` dans `seuils.json`) peuvent bloquer, et **aucune ne l'est
encore** : `metriques` est vide dans `e2e/banc/seuils.json`, le tableau de PR
est donc informatif. Une métrique se garde après calibration sur les
exécuteurs (la tête contre elle-même, dix répétitions, déclenchement manuel
`a_vide`), avec un seuil de deux fois le plus grand écart vu à vide. Sous
Windows, le job reste informatif (`--informatif`) : le bruit des exécuteurs
rendrait la garde aveugle. Hors de ce cas, le job échoue aussi quand la tête
perd une mesure (aucune valeur, ou moins de la moitié de celles de la base) ou
quand aucune de ses passes n'aboutit : sinon, seule une ligne « absent » du
tableau le dirait. La nuit, `main` est comparée à la dernière version publiée, et
l'endurance (dix sessions pendant trente minutes) échoue si la mémoire monte
de plus de 60 Mo par heure (`absolus["endurance/pente-memoire"].max` de
`e2e/banc/seuils.json`) ou si sa pente n'a pas été mesurée.

**Ce qui ne quitte pas la machine.** Les binaires de banc (sous Windows, ils
embarquent le serveur WebDriver) restent dans le cache de l'exécuteur ; seuls
les JSON et le tableau sont versés, et les exécutables sont retirés du cache
de compilation avant sa sauvegarde.

## Couverture et mutations : le workflow hebdomadaire

`.github/workflows/qualite.yml` (chaque lundi, ou à la demande) mesure ce que
les tests exercent réellement, sans bloquer les poussées : la couverture par
`scripts/couverture.sh` (rapports HTML en artefact, résumé dans le journal du
passage), puis `cargo-mutants`, qui altère le code un point à la fois et
compte les mutants que les tests ne voient pas. La mutation porte sur six
groupes de modules : dans le cœur, les modules de sécurité (`ssh.rs`,
`keys.rs`, `secrets.rs`, `lib.rs`), `sftp.rs` (noms d'entrées venus du
serveur, borne des listages, reprise), `journal_commandes.rs` (masquage des
secrets) et le journal des sessions (`journal/format.rs`, `cles.rs`,
`secrets_terminal.rs`, `doc/masquage.rs`) ; dans le processus RDP,
`disque.rs` (confinement du lecteur partagé), `empreintes.rs` (TOFU RDP),
`acces_local.rs` (jeton du canal local) et `vnc_tls.rs` (épinglage), puis ce
qu'un serveur non authentifié atteint (`securite_standard.rs`, `fichiers.rs`,
`tls_herite.rs`). `commands/sessions.rs`, qui exige l'interface Tauri compilée
à chaque mutant, n'est pas encore muté.

Ces groupes comptent environ quatre mille mutants, trop pour un seul job :
`scripts/mutation-plan.py` les compte à chaque passage et découpe chaque
groupe en tranches d'une heure et demie (`--liste` en donne le décompte), un
job par tranche. Les binaires de test tournent sous un plafond de mémoire : un
mutant qui fait croître la mémoire sans fin est compté attrapé au lieu
d'emporter l'exécuteur. Un dernier job, `scripts/mutation-bilan.py`, réunit les
tranches en un score par groupe et liste les survivants ; il rougit si une
tranche manque.

**Comment la couverture est mesurée.** Tests unitaires **et** suite bout en
bout, ensemble : `cargo-llvm-cov` seul ne voit que les tests unitaires, et
les commandes Tauri (qui exigent une fenêtre) comme la boucle de session du
processus RDP (qui exige un serveur) ne sont traversées que par les
scénarios sur la vraie application. Le script construit l'application et le
processus RDP instrumentés (en release, celui que la suite pilote, `strip`
désactivé pour garder la table de couverture), joue les tests unitaires puis
la suite dessus, et fusionne les profils. Le pilote WebDriver tue
l'application sans sortie propre, et le profil ne s'écrit qu'à la sortie ;
sous `cfg(coverage)`, posé par cargo-llvm-cov seul, les deux `main`
réécrivent donc le profil chaque seconde. Le front se mesure à part, par
Vitest, sur les modules que ses tests chargent (le reste du front est du DOM,
exercé par la suite).

Le relevé ci-dessous est celui du passage du 19 décembre 2026 (version
0.24.1), tests unitaires et suite bout en bout confondus. Le rapport compte
tout le code compilé avec les tests, modules de tests compris, ce qui le
place un peu au-dessus d'un relevé du seul code livré. L'interface web n'a
qu'une mesure, celle de Vitest sur les modules que ses tests chargent : la
suite bout en bout n'instrumente pas le JavaScript de la webview. Chaque
passage du workflow « Qualité » donne un nouveau relevé dans son résumé, à
reporter ici à chaque version.

| Périmètre | Lignes | Fonctions | Régions |
|---|---:|---:|---:|
| Espace de travail (cœur et interface) | **94,3 %** (49 257/52 262) | 90,2 % | 93,8 % |
| dont cœur (`crates/avash`) | **96,0 %** (34 606/36 051) | 95,0 % | 95,4 % |
| dont interface Tauri (`crates/avash-ui`) | **90,4 %** (14 651/16 211) | 81,1 % | 90,1 % |
| Processus RDP | **92,1 %** (15 399/16 721) | 91,5 % | 92,2 % |
| Interface web (Vitest seul, modules chargés par les tests) | **83,9 %** | 77,7 % | branches 73,6 % |

Le cœur, où vit la logique, et l'interface sont traversés à plus de neuf
lignes sur dix. Ce qui reste découvert, et pourquoi : le
déploiement d'une clé (`key_deploy`) et la mémorisation d'un mot de passe
exigent une authentification par mot de passe et un trousseau que le sshd du
harnais, non root et à clé seule, et l'exécuteur sans session de bureau
n'offrent pas (le cœur les teste contre son propre serveur) ; l'envoi et la
réception de fichiers par le panneau SFTP passent par le sélecteur de fichiers
natif, que WebDriver ne pilote pas (le cœur teste les transferts contre un
vrai sshd) ; dans le processus RDP, les codecs qu'aucun serveur de test ne
produit (`egfx.rs`, une partie de `session.rs`) sont exercés par le job de
conformité contre les xrdp en conteneur, non mesuré. Couvrir ces lignes-là
demanderait des simulacres écrits pour le chiffre ; le score de
mutation dit mieux si les tests mordent.

Mutations : le score de chaque groupe (attrapés, manqués, délais dépassés, non
viables) est dans le résumé de chaque passage du workflow « Qualité ». Les
survivants connus ont leur test (plafond de sortie d'une commande, déconnexion,
marqueur `@revoked` de `known_hosts`, redirection distante en port 0, cas
d'écriture de `~/.ssh/config`). Restent sans test : les fonctions qui
n'existent que pour Windows et l'effet du keepalive sur une session muette
(ses réglages, eux, sont vérifiés).

**Sous charge.** Le même passage hebdomadaire rejoue les essais du cœur, unités
et intégration, quarante fois sur un exécuteur saturé (`scripts/sous-charge.sh`).
Un essai qui y tombe dépend de l'ordonnanceur : il se corrige, il ne se relance
pas.
