# Qualité : ce que les tests vérifient, et comment

Ce document détaille la section « Qualité » du [README](../README.md) : les
niveaux de tests, leurs compteurs, et les trois dispositifs qui ont fait leurs
preuves (juge d'accessibilité extérieur, rejeu d'enregistrements réels,
conformité RDP contre de vrais serveurs).


**3197 tests** couvrent le projet, tous exécutés à chaque commit :

| Niveau | Nombre | Ce qui est vérifié |
|---|---|---|
| Cœur (`crates/avash`) | 837 | parseur `~/.ssh/config` et son **fuzzing par mutation** (plus vingt-deux cibles cargo-fuzz dans `fuzz/`, dont le décodeur ClearCodec du canal graphique, le lecteur des journaux de session, leur jeu de clés, le repérage des mots de passe tapés, le modèle, le masquage, les couleurs et le rendu des documents, l'assemblage du canal graphique et de RemoteFX Progressive par le processus RDP (`fuzz/rdp/`), le décodeur RLGR de RemoteFX comparé à l'original, le flux entier d'un serveur VNC et le codage de son presse-papiers), import PuTTY et MobaXterm, enregistrement asciicast, journal des commandes (masquage des secrets, fichiers 0600, purge), **journal de session** (format chiffré et chaîné relu intact, tronqué ou altéré, disque plein, lots découpés, clés du trousseau, sous phrase de passe et éphémères, index scellé par lancement, élagué par la purge, et sa tête, retour en arrière, purge datée par l'index et qui épargne les sessions en cours, repérage des mots de passe tapés sans écho, export asciicast et archive chiffrée), **documents tirés du journal** (étapes et secrets recalculés, nettoyage, masquage des secrets affichés sur des sorties réalistes coupées de 40 à 160 colonnes, procédure réutilisable, timbres IGI 1300, rendu Markdown sans injection, écriture sans écrasement, archive d'audit), sonde de santé, clés d'hôte, secrets, dossiers, tunnels, snippets, écritures atomiques, clés générées privées dès leur création |
| Intégration | 110 | contre un **vrai serveur SSH** : authentification et ses refus, PTY, SFTP sur la session du terminal (dossiers récursifs dans les deux sens, reprise après annulation, relais entre deux serveurs, sur un système de fichiers en mémoire), tunnels, rebonds `ProxyJump` ; l'outil en ligne de commande exercé comme binaire |
| Interface (`crates/avash-ui`) | 345 | commandes Tauri, fenêtre « Générer une doc » (aperçu toujours masqué, relecture exigée et périmée, classification refusée réglage éteint, audit en archive seulement, repères), journal de session des onglets (frappes hors du verrou d'écriture, clôture par tranches sans perdre un secret, seconde instance, création de fichier bornée, rafale de commandes sous les plafonds, sceaux des seules sessions qui avancent, arrêt avant une mise à jour, réglages, clés et vérification), import de sessions, enregistrement, santé des hôtes, magasin de sessions sur moteur factice (annulation pendant la connexion, éviction par époque), résolution des rebonds `ProxyJump`, décodage UTF-8 en flux, verrous clavier, annonce du processus RDP, variables d'environnement de la webview |
| Processus RDP | 332 | lecteur partagé RDPDR (confinement des chemins, aller-retour créer-écrire-relire, énumération par motif DOS, suppression et renommage, volume, réponse par le fil), VeNCrypt (montage TLS, clé d'épinglage), son du distant (formats PCM, message, relais), fichiers par le presse-papiers (réception par morceaux dans le désordre, refus, réponse courte, offre et parcours des dossiers), session VNC (entrées, masque de boutons, copie de rectangles), empreinte du serveur, fichier des empreintes, écriture atomique, plafond de résolution, négociation, identifiants et domaine, format binaire des trames, nouvelle taille d'écran sans image vidée, configuration après redirection, origine WebSocket, disposition clavier, isolation des tests, zone sale, **résistance aux messages malformés**, canal graphique (surfaces bornées, image refusée hors surface, cache, ClearCodec, RemoteFX Progressive : décodeur SRL, paliers d'affinage, tuiles en différence, tuile hors surface sans état), magnétoscope, rejeu d'enregistrements réels (icônes NSCodec non noires), fuzzing par mutation sur cinq enregistrements ; sécurité RDP standard (clés de session, signature et renouvellement comparés à une transcription de la spécification, RC4 sur les vecteurs de la RFC 6229, aléa chiffré puis déchiffré par la paire RSA d'exemple de MS-RDPBCGR, certificat propriétaire d'un vrai xrdp et chaîne X.509 d'un vrai Windows, session entière contre un serveur simulé, refus des chiffrements à 40 et 56 bits, des données en clair et des signatures fausses, sonde qui interdit l'abaissement, hôte connu en TLS refusé sans question, accord mémorisé lié à l'épingle `rsa:`, clé lue avant la question, redirection refusée sous ses deux formes, clés effacées à la libération) |
| Serveurs de test | 33 | serveur VNC (4), suspension de la mire RDP (1) et côté serveur RDPDR (`test-rdp-server/src/rdpdr/`, 28) : décodeurs des PDU client écrits à la main (aller-retour contre les encodeurs du paquet, préfixes tronqués sans panique), automate du scénario contre des complétions simulées, dialogue complet avec le canal client d'`ironrdp-rdpdr` sur un dossier temporaire |
| Paquets IronRDP et vnc-rs portés | 668 | nos correctifs : remplissage des tuiles, bande passante, redirection de serveur, capacités précoces, **ordre des champs de ClearCodec**, RLEX à une couleur, **sous-codec NSCodec**, **décodeur RLGR rapide comparé à l'original** et **décodage des tuiles RemoteFX en parallèle**, et pour le client VNC un serveur hostile scénarisé (allocations bornées, résultat d'authentification, rectangle hors cadre, refus sans raison, presse-papiers UTF-8 ou Latin-1 dans les deux sens) — les tests amont de `ironrdp-pdu` et `ironrdp-graphics`, qui ne s'exécutaient nulle part (voir [rdp-sidecar/vendor](../rdp-sidecar/vendor/README.md)), et les onze de l'`ironrdp-server` porté par le serveur de test (en-têtes RemoteFX conservés au premier essai, autodétection réseau ; voir [test-rdp-server/vendor](../test-rdp-server/vendor/README.md)) |
| Front (Vitest) | 766 | logique pure : arborescence, chemins de dossiers, filtres, scancodes, keysyms VNC, mappage souris, réglages, collage sûr, traductions (couverture des deux dictionnaires, variables, page) |
| Bout en bout (WebdriverIO) | 106 | l'application réelle : connexions SSH, RDP et VNC effectives, SFTP, enregistrement asciicast, journal des commandes, procédure (tout, mot de passe en clair par défaut) et doc client (sans le mot de passe tapé) tirées du journal sous bash, zsh et fish, santé des hôtes, presse-papiers RDP, dossiers, import PuTTY, langue, modales, tunnels, snippets, accessibilité, navigation au clavier, **audit axe-core sur les deux thèmes** — tous en intégration continue, serveurs locaux compris |

S'y ajoutent `clippy` en mode strict — **en profil debug et en profil release**,
qui ne voient pas le même code, sans aucun `unwrap` ni `expect` hors des tests
(lints `unwrap_used` et `expect_used`, sidecar compris) — ESLint typé, stylelint, knip (code mort),
`cargo audit`, `cargo deny` et `npm audit` sur tous les arbres de dépendances,
et une garde qui interdit les motifs dangereux. Sur le dépôt : CodeQL,
gitleaks, le Scorecard de l'OpenSSF et Dependabot (voir
[CONTRIBUTING.md](../CONTRIBUTING.md)). GitHub Actions joue tout cela à chaque
poussée (Linux, Windows, macOS, conformité RDP contre de vrais serveurs xrdp
comprise). La chaîne GitLab, sur un exécuteur du mainteneur, est en pause
depuis le 6 octobre 2026 (voir [CONTRIBUTING.md](../CONTRIBUTING.md),
« Exécuteur GitLab »).

### Accessibilité : un juge extérieur

Les vérifications écrites à la main couvrent ce à quoi on a pensé — rôles des
modales, piège à focus, retour du focus. `axe-core` couvre ce à quoi on n'a pas
pensé, et il a trouvé du premier coup : un texte secondaire à **3,15:1** au lieu
de 4,5, des initiales d'avatar à 4,44, un champ sans étiquette visible, un rôle
ARIA interdit sur un `<form>`. Le thème clair était **pire encore** — 2,45:1 —
et aucun test ne l'aurait montré : ils tournent tous en sombre.

Corrigé par le calcul, pas à l'œil : chaque couleur retenue tient 4,5:1 sur
*toutes* les surfaces où elle apparaît, et l'encre des initiales mêle la teinte
de l'hôte à la couleur de texte du thème, de sorte que la lisibilité suive
automatiquement.

### Rejouer un serveur disparu

Le dialogue d'un vrai serveur est capturé une fois, puis rejoué sans réseau :
**5 millisecondes contre 5 secondes de connexion**. Une machine du parc devient
une fixture permanente, et le rendu obtenu est comparé à une empreinte de
référence — en débranchant le correctif du cisaillement, elle change.

Surtout, ces enregistrements servent de graines à un **fuzzing par mutation**.
Muter des octets au hasard ne franchit jamais les premières validations ; muter
du trafic authentique atteint le décodeur d'images. Il y a trouvé deux façons
pour un serveur hostile de faire tomber le client — une écriture hors tampon et
un débordement arithmétique — l'une et l'autre corrigées. Détails dans
[SECURITY.md](../SECURITY.md).

**Exemption de fuzzing (décembre 2026).** La règle veut qu'un nouveau
parseur reçoive une cible dans `fuzz/`. Deux lecteurs de lignes du protocole
entre l'application et le processus RDP en sont exemptés, par décision écrite
ici : `accord_depuis_ligne` (entrée standard du processus,
`ACCORD <lot> <empreinte> <dossier>`) et `lot_depuis_ligne` (sortie standard,
`FICHIERS <json>`). Ni l'un ni l'autre ne lit d'octets d'un serveur ni de la
page : chacun lit ce qu'écrit l'autre moitié d'Avash, sur un tube que la page
n'atteint pas. Le premier n'est qu'un retrait de préfixe et deux découpes
(numéro, 64 chiffres hexadécimaux, chemin absolu), le second un retrait de
préfixe puis `serde_json`, déjà éprouvé ailleurs ; tous deux refusent ce qui
ne leur ressemble pas, et leurs tests couvrent les formes piégées (saut de
ligne, empreinte courte, dossier relatif). Les noms hostiles venus du serveur
sont, eux, gardés par une fixture commune écrite par `ligne_lot` et relue
par l'interface (`crates/avash-ui/tests/fixtures/lot-fichiers-hostile.txt`).
Leur jumeau plus ancien, `designation_depuis_ligne` (`AUTORISE <chemin>`),
n'est pas fuzzé non plus, pour la même raison.

### Conformité RDP : de vrais serveurs, pas des simulacres

Trois défauts RDP corrigés en 0.3.3 — image cisaillée en diagonale, clavier
interprété en QWERTY, connexion suspendue sans fin — ont **tous** été signalés
par l'usage, et **aucun** n'était visible depuis les tests. Les tests unitaires
vérifiaient nos fonctions, la suite bout en bout vérifiait l'interface ; entre
les deux se trouvait le seul endroit où ces défauts vivaient : le dialogue réel
avec un serveur RDP.

Un parc de serveurs en conteneur comble ce vide : deux bureaux xrdp — XFCE et
GNOME, parce qu'ils ne dessinent pas de la même façon — et un sshd qui refuse la
méthode `password`, pour éprouver le repli `keyboard-interactive` dont l'absence
empêchait tout compte de domaine de se connecter.

```bash
scripts/parc-rdp.sh up tous        # XFCE 3390, GNOME 3391, sshd 2222, standard 3392 à 3394
scripts/conformite.sh tous         # connexion, image, trafic, rafraîchissement, clavier, sécurité RDP standard, SSH, SFTP
scripts/parc-rdp.sh down
```

Le détecteur de cisaillement est lui-même éprouvé : en désactivant le correctif
porté, il annonce `CISAILLÉE décalage=-2 (96% des lignes)` ; correctif remis,
`saine décalage=+0 (100%)`. Détails dans
[tests-parc/README.md](../tests-parc/README.md).

Une règle tient lieu de discipline : **un nouveau test doit avoir été vu
échouer**. On débranche ce qu'il couvre et on vérifie qu'il tombe — un test qui
ne peut pas échouer ne protège rien.

```bash
./check.sh              # tout valider
./check.sh --quick      # sans le build release
cd e2e && npm test      # tests bout en bout (ouvre des fenêtres)

# conformité RDP contre de vrais serveurs xrdp
scripts/parc-rdp.sh up tous && CONFORMITE_RDP=1 PARC=tous ./check.sh
```


### Banc de performance : mesurer avant de croire

Depuis le 27 novembre 2026, `scripts/banc.mjs` mesure la vraie application
sur des scénarios qui rejouent l'usage du mainteneur (dix sessions mixtes et
plus), sous Linux et sous Windows, et compare deux versions construites en
profil de publication et mesurées **en alternance sur la même machine**.
Détail des scénarios et usage : `e2e/README.md`, « Banc de mesures ».

**Le verdict.** Une métrique régresse quand l'écart des médianes dépasse son
seuil (10 % par défaut, `e2e/banc/seuils.json`) **et** que les dispersions
(premier et troisième quartiles) ne se chevauchent pas. Un seul des deux
critères ne suffit pas : sur une machine partagée, une médiane bouge de 15 %
sans que rien n'ait changé. Mesurée contre elle-même (trois répétitions, poste
de développement), la 0.16.0 donne « bruit » sur les dix-sept métriques, avec
des écarts de médiane jusqu'à 17 % sur la frappe à dix sessions : c'est
pour cela qu'un écart seul ne bloque rien.

**En CI.** Le workflow « Banc » joue le jeu rapide en A/B (base de la PR
contre sa tête) sur chaque PR qui touche du code, sous Linux et sous Windows,
et publie le tableau dans le résumé du job. Seules les métriques **gardées**
(`garde: true` dans `seuils.json`) bloquent ; elles le sont après calibration
sur les exécuteurs (la tête contre elle-même, dix répétitions, déclenchement
manuel `a_vide`), avec un seuil de deux fois le plus grand écart vu à vide.
Sous Windows, si le bruit des exécuteurs rend la garde aveugle, le job est
informatif. La nuit, `main` est comparée à la dernière version publiée, et
l'endurance (dix sessions pendant trente minutes) échoue si la mémoire monte
de plus de `absolus["S8/pente-memoire"].max` Mo par heure.

**Ce qui ne quitte pas la machine.** Les binaires de banc (sous Windows, ils
embarquent le serveur WebDriver) restent dans le cache de l'exécuteur ; seuls
les JSON et le tableau sont versés, et les exécutables sont retirés du cache
de compilation avant sa sauvegarde.

### Couverture et mutations : le workflow hebdomadaire

`.github/workflows/qualite.yml` (chaque lundi, ou à la demande) mesure ce que
les tests exercent réellement, sans bloquer les poussées : la couverture par
`scripts/couverture.sh` (rapports HTML en artefact, résumé dans le journal du
passage), puis `cargo-mutants`, qui altère le code un point à la fois et
compte les mutants que les tests ne voient pas. La mutation tourne en quatre
jobs, chacun sous sa propre limite de six heures : les modules de sécurité du
cœur (`ssh.rs`, `keys.rs`, `secrets.rs`, `lib.rs`), `sftp.rs` (noms d'entrées
venus du serveur, borne des listages, reprise), `journal_commandes.rs`
(masquage des secrets), et dans le processus RDP `disque.rs` (confinement du
lecteur partagé), `empreintes.rs` (TOFU RDP), `acces_local.rs` (jeton du canal
local) et `vnc_tls.rs` (épinglage). Jusqu'au 27 novembre 2026, seul le premier
groupe était muté : aucun des chemins qu'un serveur hostile atteint, ajoutés
depuis septembre, n'était regardé (audit du 27 novembre 2026, QT-6).
`commands/sessions.rs`, qui exige l'interface Tauri compilée à chaque mutant,
attend un passage mesuré. Le décompte des mutants de chaque groupe au
27 novembre 2026 (`cargo mutants --list`) : 524, 246, 222 et 360.

**Comment la couverture est mesurée.** Tests unitaires **et** suite bout en
bout, ensemble : `cargo-llvm-cov` seul ne voit que les tests unitaires, et
les commandes Tauri (qui exigent une fenêtre) comme la boucle de session du
processus RDP (qui exige un serveur) ne sont traversées que par les 71
scénarios sur la vraie application. Le script construit l'application et le
processus RDP instrumentés (en release, celui que la suite pilote, `strip`
désactivé pour garder la table de couverture), joue les tests unitaires puis
la suite dessus, et fusionne les profils. Un détail a compté : le pilote
WebDriver tue l'application sans sortie propre, et le profil ne s'écrit qu'à
la sortie ; sous `cfg(coverage)`, posé par cargo-llvm-cov seul, les deux
`main` réécrivent donc le profil chaque seconde. Le front se mesure à part,
par Vitest, sur les modules de logique pure qui ont des tests (le reste du
front est du DOM, exercé par la suite).

Relevé du 06/09/2026, et ce que la seule mesure unitaire du 05/09 donnait.
**Ce relevé est périmé** (constaté par l'audit du 27 novembre 2026, QT-14) :
il précède les audits du 9 et du 12 septembre, le journal des commandes, le
décodeur RLGR réécrit et la montée à russh-sftp 4, et les badges des README
le reprennent. Le prochain passage du workflow « Qualité » le remplace, daté,
et chaque version doit en reporter un de moins d'un mois, comme le demande
l'en-tête de `qualite.yml`.

| Périmètre | Lignes (unitaires + bout en bout) | Lignes (unitaires seuls) | Fonctions | Régions |
|---|---:|---:|---:|---:|
| Espace de travail (cœur et interface) | **84,3 %** (7129/8455) | 77,6 % | 72,8 % | 84,1 % |
| dont cœur (`crates/avash`) | **91,3 %** (5254/5756) | 91,5 % | | |
| dont interface Tauri (`crates/avash-ui`) | **69,5 %** (1875/2699) | 48,0 % | | |
| Processus RDP | **81,2 %** (5098/6280) | 70,9 % | 81,9 % | 81,2 % |
| Front (Vitest, modules testés) | **99,3 %** | 84,1 % | 95,8 % | branches 95,1 % |

Ce que ces chiffres disent : le cœur, où vit la logique, est traversé à plus
de neuf lignes sur dix ; l'interface l'est aux deux tiers, et ce qui reste
est nommé. Deux trous réels de la suite ont été comblés ce jour-là, révélés
par la mesure : aucun scénario ne générait de clé SSH, aucun ne démarrait un
tunnel (le scénario ne faisait qu'en créer la définition). Ce qui reste
découvert, et pourquoi : le déploiement d'une clé (`key_deploy`) et la
mémorisation d'un mot de passe exigent une authentification par mot de passe
et un trousseau que le sshd du harnais, non root et à clé seule, et
l'exécuteur sans session de bureau n'offrent pas (le cœur les teste contre
son propre serveur) ; l'envoi et la réception de fichiers par le panneau SFTP
passent par le sélecteur de fichiers natif, que WebDriver ne pilote pas (le
cœur teste les transferts contre un vrai sshd) ; dans le processus RDP, les
codecs qu'aucun serveur de test ne produit (`egfx.rs`, une partie de
`session.rs`) sont exercés par le job de conformité contre de vrais xrdp, non
mesuré. Viser 95 % sur ces lignes-là demanderait des simulacres écrits pour le
chiffre ; le score de mutation ci-dessous dit mieux si les tests mordent.

Mutations, même passage : 264 mutants sur les quatre modules, en deux heures ;
179 attrapés, 65 manqués, 19 non viables, 1 délai. Les survivants les plus
parlants ont reçu leur test le jour même : le plafond de sortie d'une commande
(`1024 * 1024` devenu `1024 + 1024` passait), `run_avec_agent` vidé, la
déconnexion sans effet, le marqueur `@revoked` ignoré par la vraie lecture de
`known_hosts`, la redirection distante en port 0, et dans `lib.rs` la ligne
vide avant un bloc ajouté, le bloc `Match` qui suit un hôte retiré, la place du
commentaire de dossier, les directives faites d'espaces, l'étoile en fin de
motif. Second passage, ces tests posés : 201 attrapés, 43 manqués. Restaient
alors sans test, à dessein : l'agent SSH (aucun agent dans la suite), les
réglages de la session russh (keepalive, `TCP_NODELAY`), et les fonctions qui
n'existent que pour Windows. L'audit du 27 novembre 2026 a montré que deux de
ces trois cas sont devenus testables, et ne sont donc plus « à dessein » : un
agent servi par `russh::keys::agent::server` sur un socket temporaire pour
l'agent (QT-7), et un intervalle de keepalive injecté en test seulement, comme
`connect_borne` l'a fait pour le délai de connexion (QT-5). Ils attendent leurs
tests.
