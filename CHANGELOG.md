# Journal des modifications

Toutes les modifications notables d'Avash sont consignées dans ce fichier.

Le format s'inspire de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/),
et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Non publié]

### Corrigé

- **`run` n'abîme plus les accents coupés entre deux blocs.** La sortie d'une
  commande était convertie en texte bloc par bloc : un caractère multi-octets
  coupé en plein milieu par le protocole (aucune frontière n'est garantie)
  devenait deux caractères de remplacement U+FFFD là où le serveur a écrit un
  seul « é ». Les octets sont désormais accumulés bruts et convertis une seule
  fois, à la fin, pour `run` comme pour `run_avec_agent`.
- **Au plafond de sortie, plus de code 0 inventé.** Quand la sortie atteignait
  le plafond d'un Mio sans que le serveur ait envoyé de code de sortie, `run`
  rendait le 0 initial de la variable, qu'un appelant teste comme « réussi » :
  une troncature à l'issue inconnue passait pour un succès. Sans statut reçu,
  `run` rend maintenant une erreur explicite ; avec un statut, la sortie
  tronquée et son code confirmé sont rendus comme avant.

## [0.18.2] - 2026-12-02

### Corrigé

- **Un xrdp qui ne sait pas faire NLA propose de nouveau la connexion sans
  NLA.** Depuis Windows 11 vers un xrdp réglé en `security_layer=negotiate`,
  la connexion échouait sur « client advertised HYBRID | HYBRID_EX, but server
  selected STANDARD_RDP_SECURITY » : xrdp répondait par un protocole
  qu'Avash n'avait pas proposé, et cette réponse n'était pas reconnue. Avash
  pose maintenant la question habituelle, « Se connecter sans NLA », retenue
  pour ce serveur. Si le serveur n'accepte que l'ancienne sécurité RDP (sans
  TLS), le message dit quoi régler dans `/etc/xrdp/xrdp.ini` au lieu d'un code
  brut : Avash ne la propose toujours pas (chiffrement faible, serveur non
  authentifié).

### Sécurité

- **cross-spawn 7.1.2** (GHSA-ghv9-86vm-4v8m, injection de commande sous
  Windows en lançant un fichier batch) dans l'outillage de développement du
  front et de la suite bout en bout (ESLint) ; rien de livré n'en dépend.
  L'avis braces (GHSA-vfj7-8cjw-p6xm), accepté le 6 octobre faute de
  correctif, ne sort plus de l'audit et quitte la liste des avis acceptés.

## [0.18.1] - 2026-11-30

### Ajouté

- **Couleurs dans la procédure.** Case « Couleurs » de « Générer une doc »,
  cochée par défaut pour la procédure, décochée pour la doc client : les
  sorties colorées (`ls --color`, `grep --color`, `printf` avec SGR 30 à
  37, 90 à 97, `38;5;n`, `38;2;r;g;b`, gras) sortent en bloc HTML `<pre>` à
  `<span style="color:…">`, le reste des séquences toujours retiré, le
  texte échappé, jamais un caractère de contrôle. Le masquage passe d'abord
  sur le texte brut, les couleurs sont reposées autour, sans couper un
  masque. GitHub retire ces styles à l'affichage (le texte reste lisible) ;
  VS Code, Obsidian et Typora les montrent. Couleurs coupées : les blocs de
  code d'avant.
- **Les applications plein écran sont résumées.** vim, less, top (écran
  alterné, ou dessin à curseur caché) : la commande est dans le document,
  suivie de « Application plein écran : affichage non reproduit. » au lieu
  de ce qu'elle a dessiné.

### Modifié

- **La procédure contient désormais par défaut les mots de passe en
  clair.** Choix explicite du mainteneur (30 novembre 2026), fait après
  exposé du risque : la case « Inclure les mots de passe (en clair) » de
  « Générer une doc » est cochée, et la procédure garde alors les étapes qui
  touchent un secret, ne masque plus les sorties et liste les secrets tapés,
  dans un fichier Markdown **en clair** sur le disque. Ce qui passe en clair
  n'est pas que les mots de passe tapés : les secrets injectés (mots de
  passe du trousseau, snippets secrets), les jetons et mots de passe écrits
  dans les commandes (leur masquage est coupé) et les secrets affichés dans
  les sorties y sont aussi ; la case et la boîte le disent. Une boîte native
  le rappelle et le fait confirmer à chaque génération, avec un
  avertissement de plus quand « Réutilisable » est coché aussi (les secrets,
  eux, ne sont pas remplacés par des marques) ; une telle procédure ne se
  relit pas dans la fenêtre. Une demande de mots de passe en clair pour la
  doc client ou l'audit est refusée avant toute boîte. **Décochez la case
  pour une procédure sans mots de passe.** La doc client ne les accepte
  jamais : ses secrets restent masqués ou retirés.
- **Le nettoyage devient une option, coupé par défaut pour la procédure.**
  Case « Nettoyer » (doublons, fautes de frappe reprises, erreurs corrigées,
  et pour la doc client la consultation pure) : la procédure garde par
  défaut tout, dans l'ordre, échecs compris à leur place ; la doc client
  reste nettoyée par défaut.
- **Sorties complètes.** Case « Sorties complètes », cochée par défaut pour
  la procédure, décochée pour la doc client : décochée, la troncature reste
  celle d'avant (20 lignes pour la procédure, 5 pour la doc client, « … N
  lignes omises »). Le masquage s'applique à chaque ligne, et l'empreinte de
  la relecture porte ces choix : un aperçu tronqué ne valide pas une
  génération entière.
- **Aucune mention de protection par défaut**, pour tous les documents (la
  Diffusion Restreinte l'était pour la procédure et l'audit) ; elle reste au
  choix, comme le texte libre et la classification.

### Corrigé

- **Sous fish, les commandes manquaient aux documents.** Signalé sur la
  0.18.0 : `cd /var/log` et `ls -la` n'apparaissaient pas dans la procédure,
  sans rien qui le dise. fish replace son curseur après chaque frappe par un
  retour chariot suivi d'un « avancer de n colonnes » (`CSI n C`) ; le
  repérage des mots de passe prenait ce retour chariot pour un effacement de
  la ligne et ne voyait jamais l'écho de la commande : chaque commande tapée
  sous fish passait pour un mot de passe tapé sans écho et sortait des
  documents. L'avance du curseur rend maintenant à la ligne affichée ce qui
  était à gauche du curseur, et rien d'autre : un mot de passe jamais
  affiché reste repéré. Et fish 4 demande au terminal, à chaque invite, sa
  couleur de fond, la position du curseur et ses attributs : les réponses,
  qui passent par le même canal que les frappes, comptaient comme tapées
  devant la commande. Elles sont reconnues sous leurs formes exactes, et
  seulement elles. Les sessions enregistrées avec la 0.18.0 gardent les
  marques posées alors (le journal ne les efface pas : fermé par défaut).
- **Commandes de base vérifiées une à une sous bash, zsh, fish,
  PowerShell et cmd.exe.** Un corpus de sessions enregistrées dans de vrais
  shells (`ls`, `cd` sous toutes ses formes, `cat` long, `grep` sans
  résultat, tubes, redirections, `&&`, sous-shell, here-doc, collage de
  plusieurs lignes, suite par `\`, Ctrl+C, `sudo`, plein écran, couleurs ;
  côté Windows, ConPTY vers PowerShell 5.1 et cmd.exe), rejoué dans le vrai
  capteur puis dans le modèle des documents, a trouvé :
  - une commande de plusieurs lignes (here-doc, suite par `\`, collage)
    devenait une commande par ligne, `cat <<FIN` sans son document ; elle
    est notée entière, à son lancement ;
  - sous bash, la sortie d'un collage de plusieurs lignes était vide : bash
    redessine son invite (qui porte le marqueur de fin) avant de l'exécuter ;
  - une commande plus large que le terminal manquait sous zsh, et passait
    pour un mot de passe sous bash et fish (repli de ligne) ;
  - le `q` qui quitte `less` ou `top`, et le `:q` de vim, faisaient de la
    commande suivante, puis de toutes les autres, des mots de passe : prendre
    ou rendre l'écran alterné, et l'invite du shell, closent désormais ce qui
    a été tapé pour le programme fini, qui est tranché à part. Le repérage
    reste actif dans l'écran alterné, où tmux et screen font tourner le
    shell : un `read -s` ou un `sudo` dans tmux est repéré (une version de
    travail ne jugeait plus l'écran alterné, ce qui éteignait le repérage
    sous tmux ; elle n'a pas été publiée) ;
  - sous Windows, la dernière ligne d'une sortie (ConPTY place l'invite par
    positionnement) était prise pour l'invite et écartée, et une commande
    envoyée d'un bloc voyait sa ligne, repeinte par ConPTY, en tête de sa
    sortie ;
  - sous Windows encore, presque toutes les commandes PowerShell et cmd.exe
    manquaient à la doc client : ConPTY pose chaque invite et PSReadLine
    repeint chaque ligne par positionnement absolu du curseur, et le
    repérage des mots de passe excluait de l'écho tout texte dessiné ainsi.
    Il suit maintenant la rangée de la ligne tapée ; un code tapé sans écho
    ou en étoiles (`Read-Host -AsSecureString`) reste repéré, invite connue
    ou non, et seul du texte dessiné depuis le début de la saisie peut en
    être l'écho (une invite qui montrait déjà le code ne le blanchit pas,
    ni un texte replié avant la saisie, ni une sortie arrivée pendant la
    saisie sur la ligne de l'Entrée sans rien de dessiné après elle).
- **Le retour de fish sur sa ligne ne blanchit plus un code.** Relecture
  adverse : fish replace son curseur par un retour chariot suivi d'une
  avance ; une invite qui montrait déjà le code attendu, suivie de la même
  séquence, faisait passer un code tapé sans écho pour une commande. La
  ligne n'est restaurée que si l'avance suit le retour chariot, que rien ne
  l'a effacée entre les deux, et qu'elle porte du texte dessiné depuis la
  dernière frappe. Le deuxième paramètre d'une séquence `CSI` ne s'ajoute
  plus au premier (`CSI 1;2 C` avançait de 12 colonnes).
- **Une commande de plusieurs lignes qui commence par une espace n'est plus
  notée.** Avec l'intégration du shell (OSC 133), la première ligne était
  écartée (comme `HISTCONTROL=ignorespace`), mais les suivantes (suite par
  `\`, here-doc) étaient notées au lancement. Elles sont écartées jusqu'au
  lancement, à l'invite, à la fin ou à Ctrl+C.
- **Les étapes retirées d'un document sont comptées.** L'en-tête de la
  procédure et de la doc client dit « Étapes omises : N », et combien
  touchaient un secret ; elles disparaissaient sans un mot.

## [0.18.0] - 2026-11-29

### Ajouté

- **Le journal des sessions : chaque session SSH et série est enregistrée,
  chiffrée.** Première étape de la documentation d'intervention (procédure,
  audit, doc client, conception du 28 novembre 2026). L'enregistrement est
  toujours actif et garde tout : la sortie, les frappes et les collages, mots
  de passe compris, les commandes lues à l'écran et leurs codes de retour. Le
  journal n'écrit rien en clair (seul l'export asciicast sans les frappes,
  demandé et précédé d'un avertissement, sort en clair) : un fichier par
  session sous `journal-sessions/AAAA/MM/`, en 0600, chiffré en AES-256-GCM
  par une clé propre à la session, elle-même chiffrée par une clé maîtresse
  rangée dans le trousseau du système. Un voyant sur chaque onglet dit qu'il
  est enregistré, ou pourquoi il ne l'est pas (disque plein, seconde instance
  d'Avash, trousseau qui tarde, disque qui ne crée pas le fichier à temps), et
  une notification le dit une fois par cause quand l'onglet passe en défaut ;
  une session s'ouvre toujours, même quand le journal est en défaut, et une
  frappe n'attend jamais le disque.
- **Une session modifiée, raccourcie ou supprimée se voit**, dans des limites
  écrites : avec le trousseau, ce qui suit la dernière tête rangée peut
  disparaître sans alerte ; sous phrase de passe ou clé éphémère, sans ancre
  hors du disque, la fin du dernier lancement aussi. Les lots de chaque
  fichier sont chaînés par SHA-256, et un index scellé, lui aussi chiffré,
  note chaque ouverture, un point de scellement par minute pour une session
  qui a avancé, et chaque fermeture ; sa tête est rangée dans le trousseau. « Vérifier l'intégrité »
  (Paramètres › Journal des sessions) dit de chaque session si elle est
  intacte, tronquée (plantage, coupure de courant) ou altérée, et pourquoi.
  Ce que l'intégrité ne garantit pas, notamment face à qui détient aussi la
  clé, est écrit dans `SECURITY.md`.
- **Les mots de passe tapés sans écho sont repérés** (`sudo`, `passwd`, une
  invite « Password: ») et marqués dans le journal, pour que la procédure et
  la doc client les taisent. C'est une heuristique qui préfère marquer
  trop que pas assez ; ses faux positifs et faux négatifs connus sont décrits.
- **La clé du journal se sauvegarde.** « Exporter la clé… » l'écrit chiffrée
  par une phrase de passe (Argon2id), « Importer une clé… » ajoute celles d'un
  autre poste sans rien remplacer, « Renouveler la clé… » en prend une neuve
  après une fuite et garde les anciennes pour relire. Sans trousseau (Linux
  sans Secret Service, Flatpak), Avash demande une phrase de passe du journal ;
  refusée, les sessions du lancement restent chiffrées sous une clé éphémère,
  illisibles après la fermeture, et l'onglet le dit.
- **Une session s'exporte en asciicast** depuis le menu du terminal. Sans les
  frappes, le fichier est en clair et l'export prévient qu'il contient tout ce
  qui s'est affiché ; avec les frappes, il ne sort que dans une archive zip
  chiffrée en AES-256 (7-Zip, PeaZip, gestionnaire d'archives de GNOME),
  protégée par une phrase de 16 caractères au moins, qu'Avash propose de tirer
  au hasard ; copiée, elle quitte le presse-papiers au bout de 45 secondes.
- **La conservation se règle** : un an par défaut, de 30 jours à 10 ans, dans
  les Paramètres, qui montrent aussi l'espace occupé. La purge passe au
  lancement puis chaque jour, ne touche jamais une session en cours, et chaque
  session retirée est notée dans l'index. Les plus anciens fichiers d'index,
  une fois toutes leurs sessions parties et après un an au moins (quelle que
  soit la conservation réglée), sont retirés eux aussi, notés dans l'index
  courant : la chaîne ne grossit pas sans fin, et la trace d'une purge reste
  un an.
- **Trois cibles de fuzzing pour le journal** (`journal_relire`,
  `journal_cles`, `journal_secrets_terminal`), avec leurs graines ;
  `fuzz/fuzz.sh` accepte des noms de cibles pour n'en jouer que certaines. En
  bornant la mémoire du repérage des mots de passe, la cible a montré qu'un
  grand collage fait de lignes courtes laissait près de 2 Mo retenus par
  onglet jusqu'à sa fermeture : la place est désormais rendue.
- **« Générer une doc » : une procédure, une doc client et un audit tirés du
  journal des sessions**, sans IA et sans rien envoyer hors du poste
  (Paramètres › Journal des sessions, ou la palette). On choisit une période,
  les sessions de l'intervention (avec leur état d'intégrité), les documents
  et leur langue, français ou anglais. Chaque document est un `.md` avec ses
  images, une section par machine dans l'ordre de sa première activité, une
  étape par commande avec sa sortie tronquée, et « Problèmes rencontrés » pour
  un échec resté sans reprise ; une session tronquée ou altérée le dit en tête
  de sa section (par un motif fixe et traduit, jamais la raison brute), et une
  session encore ouverte dans un onglet, vidée sur le disque avant la
  lecture, se dit « en cours ». Les sessions se choisissent sur l'index avant
  tout déchiffrement et se lisent une fois chacune (un an de sessions : la
  liste d'un mois en 64 ms, le journal des commandes en 0,8 s, contre 174 s
  avant la revue finale) ; une sélection de plus de 64 Mio de journal est
  refusée. La procédure et la doc client retirent les fautes de frappe
  suivies de leur correction et les doublons ; la doc client retire aussi les
  commandes de pure consultation. La **procédure réutilisable** remplace
  hôtes, adresses IP et utilisateurs par `<SERVER_1>`, `<IP_1>`, `<USER_1>`,
  avec la table de correspondance en tête.
- **Secrets masqués dans la procédure et la doc client, par des
  heuristiques, puis relus.** Une commande
  dont la ligne touche un mot de passe tapé est retirée, et le repérage est
  refait à la génération : un mot de passe tapé juste avant un plantage, dont
  le verdict n'avait jamais été écrit, reste tu. Les secrets qu'une sortie
  affiche (`cat .env`, `export GITHUB_TOKEN=…`, clés privées PEM, OpenSSH et
  PuTTY, jetons connus, mots de passe d'URL, `.netrc`, y compris coupés par le
  retour à la ligne du terminal) sont masqués. C'est une heuristique, qui en
  fait trop plutôt que pas assez ; ses limites sont écrites dans
  `SECURITY.md`. Avant la doc client, un **écran de relecture** montre chaque
  élément qui va sortir, déjà masqué, et on retire d'un clic ce qui ne doit
  pas sortir ; la case « Relire la procédure » y fait passer la procédure
  aussi. Une commande exécutée par `ssh hôte '…'`, `sh -c`, `bash -c`,
  `su -c` est masquée comme une commande, lue pour sa valeur pour le shell
  (segments collés, `$'…'`, guillemet jamais fermé), `htpasswd -b` prend
  son mot de passe par rang (redirections ignorées), `COMMAND=/usr/bin/…`
  des journaux de `sudo` est reconnu, une ligne qui commence par un
  guillemet orphelin se relit guillemets blanchis, les mots d'une commande
  `ssh` se relisent comme le shell distant les recolle, une chaîne laissée ouverte par le
  retour à la ligne du terminal est masquée jusqu'à son guillemet, la suite
  d'un mot de passe coupé jusqu'au premier blanc (bancs : 0 fuite sur
  608 391 coupures de mots de passe ASCII sans espace, 0 sur 63 314
  coupures de phrases de passe à espaces entre guillemets ; un mot de passe
  à espaces sans guillemets n'est pas couvert), un en-tête de clé privée
  coupé entre deux lignes ouvre quand même le bloc.
- **L'audit garde tout, secrets compris, et ne sort que chiffré** : une
  archive zip AES-256, protégée par une phrase de 16 caractères au moins ou
  une phrase forte tirée au hasard, sans aucun fichier en clair sur le disque.
- **Repères** : `Ctrl+Maj+M` dans un terminal demande le titre de l'étape qui
  commence, et les documents rangent les étapes suivantes sous lui.
- **Mentions de protection et de classification** selon l'IGI 1300 et
  l'II 901 : Diffusion Restreinte par défaut pour la procédure et l'audit,
  aucune pour la doc client, texte libre, et Spécial France avec une
  classification ou la Diffusion Restreinte (seul, il est refusé), en
  timbres SVG ; champs bornés à 200 caractères, contrôles bidirectionnels
  refusés ou neutralisés. Secret et Très Secret, avec les champs de première page, ne
  sont proposés qu'une fois le réglage « Timbres de classification » allumé,
  après un rappel : réservés aux personnes autorisées, sur un système
  homologué, ce que ni Avash ni ce poste ne sont. Un timbre ne protège rien
  par lui-même.
- **Trois cibles de fuzzing pour les documents** (`journal_doc_etapes`,
  `journal_masquage`, `journal_doc_rendu`), avec leurs graines, et un
  scénario bout en bout sur la session SSH réelle : faute corrigée, mot de
  passe tapé sans écho, repère, puis procédure et doc client vérifiées, et
  une procédure tirée d'une session laissée ouverte. La suite bout en bout
  ne touche plus jamais le trousseau réel du poste (`AVASH_TROUSSEAU=memoire`
  par défaut, garde `scripts/tests/e2e-trousseau-isole.mjs`).

### Modifié

- **Le journal des commandes lit les journaux de session.** Sa fenêtre
  montre aussi les commandes des sessions enregistrées, sans jamais une
  commande qui touche un mot de passe tapé ; l'interrupteur ne commande plus
  que l'ancien journal en clair par jour, libellé comme tel, qui peut rester
  coupé.

### Sécurité

- **curve25519-dalek 5.1.0** (RUSTSEC-2026-0620, publié le 29 novembre
  2026) : multiplication scalaire fausse dans le moteur AVX-512 sur un point
  choisi par un attaquant. Avash n'active jamais ce moteur, mais l'espace de
  travail monte en 5.1.0 ; le processus RDP reste en 5.0.0-rc.1, épinglée
  par picky et non touchée sans option de compilation dédiée sur nightly
  (exception justifiée dans sa liste d'audit, à lever avec picky).

### Corrigé

- **Une boîte de dialogue refermée aussitôt ne vole plus le focus.** Les
  demandes de texte, de confirmation et de mot de passe focalisent leur champ
  30 ms après l'ouverture ; refermée avant, la boîte posait quand même le focus
  sur un champ caché, et le clavier ne répondait plus là où on l'attendait.
  Le focus en attente s'annule désormais à la fermeture. Vu au pre-commit du
  28 novembre 2026, où le minuteur survivait au test et rendait la suite
  Vitest rouge par intermittence (`web/focus-differe.dom.test.ts`).

## [0.17.1] - 2026-11-28

La 0.17.0, étiquetée le même jour, n'a pas été publiée : le fuzzing qui
précède toute publication a trouvé dans le décodage RemoteFX Progressive un
débordement que son correctif ne couvrait qu'en partie (voir « Un bureau à
distance hostile… » ci-dessous). Tout ce qu'elle portait est livré ici.

### Ajouté

- **L'historique des terminaux se règle** dans la fenêtre Paramètres : 1 000,
  5 000, 10 000 ou 50 000 lignes, 10 000 par défaut comme avant. Le choix vaut
  pour les terminaux ouverts et les suivants. Un historique plein pèse 13 Mo à
  80 colonnes et 26 Mo à 200, par onglet (audit du 27 novembre 2026, ME-2).

- **La publication vérifie que son binaire ne porte pas le serveur WebDriver
  de la suite bout en bout.** Audit du 27 novembre 2026 (SE-2) : la règle ne
  tenait qu'à l'absence d'une option dans une commande. Le job `build` cherche
  dans `avash-ui` deux littéraux propres au greffon
  (`scripts/verifier-sans-webdriver.sh`) avant d'envoyer quoi que ce soit à
  signer, et les jobs bout en bout Windows et macOS, qui construisent avec
  `--features webdriver`, jouent le contrôle inverse pour que la garde ne
  devienne pas muette à une montée du greffon.
- **La mutation regarde les chemins exposés au réseau.** Audit du 27 novembre
  2026 (QT-6) : cargo-mutants ne mutait que `ssh.rs`, `keys.rs`, `secrets.rs`
  et `lib.rs`. Le workflow « Qualité » mute désormais aussi `sftp.rs`,
  `journal_commandes.rs` et, dans le processus RDP, `disque.rs`,
  `empreintes.rs`, `acces_local.rs` et `vnc_tls.rs`, un job par groupe.
- **Une cible de fuzzing pour l'assemblage du canal graphique et de RemoteFX
  Progressive** (`egfx_progressif`), par la bibliothèque du processus RDP, avec
  des graines tirées des enregistrements de vrais serveurs. Audit du
  27 novembre 2026 (QT-11) : ce code d'Avash n'était secoué que par une
  mutation à graine fixe.
- **Trois scénarios bout en bout** : une session SSH terminée par le serveur
  se reconnecte à Entrée dans le même onglet, « Reconnecter » rend le bureau
  RDP après la coupure, et le bureau RDP affiche bien l'image du serveur, lue
  pixel par pixel dans le canevas (audit du 27 novembre 2026, QT-4 et QT-13).

- **Un banc de mesures qui rejoue l'usage réel, sous Linux et sous Windows.**
  Demandé par le mainteneur, qui se sert d'Avash au travail avec une dizaine
  de sessions ouvertes (SSH, RDP vers Windows, xrdp, SFTP) : améliorer encore,
  mais sur des chiffres. `scripts/banc.mjs` construit une ou deux versions en
  profil de publication, les pilote en alternance sur la même machine avec le
  harnais bout en bout, et compare : démarrage, latence de frappe, `cat` de
  50 Mo, dix sessions mixtes puis 20 et 30 (mémoire, processeur, frappe avec
  un transfert SFTP en cours, ouverture d'onglet), bureau à distance (mire
  1080p, xrdp et Windows réels), débits SFTP par les fonctions de production,
  endurance (pente de la mémoire sur 30 minutes) et micro-bancs Rust. Le
  verdict exige un écart au-delà du seuil **et** des dispersions disjointes :
  la 0.16.0 mesurée contre elle-même ne donne que du bruit. Le workflow
  « Banc » le joue sur chaque PR (Linux et Windows) et chaque nuit. Il a
  trouvé, dès son premier passage, un bureau RemoteFX masqué qui continuait
  d'être décodé à pleine cadence (environ trois cœurs avec dix sessions
  ouvertes et la mire en fond).
- Le harnais bout en bout pilote le binaire que désigne `AVASH_E2E_APP`.

### Amélioré

- **Avash réduit, le bureau distant affiché se met en pause lui aussi.** La
  pause ne suivait que l'onglet affiché : réduire Avash avec un bureau au
  premier plan (pour lire ses courriels) le laissait recevoir, décoder et
  peindre chaque image comme s'il était regardé. Sous Windows, WebView2 ne
  signale même pas la page cachée à la réduction ; Avash suit donc l'état de
  la fenêtre. La restauration relance le bureau. Et revenir sur un onglet de
  bureau ne redemande plus l'écran entier quand le canevas a gardé son image :
  Avash regarde au lieu de supposer (audit du 27 novembre 2026).
- **Chaque image d'un bureau distant n'alloue plus un tampon neuf.** Le
  processus RDP allouait puis libérait à chaque image un tampon à la taille
  du message (8,3 Mo en 1080p) ; sous Windows, un bloc de cette taille
  retourne au système à chaque libération, et le noyau remettait à zéro
  quelque 200 Mo de pages par seconde sur un bureau animé. Le tampon sert
  désormais d'une image à l'autre, RDP comme VNC (audit du 27 novembre 2026).
- **Un bureau distant masqué ne coûte plus rien au processeur.** Derrière un
  onglet SSH, un bureau qui bouge (vidéo, tableau de bord, journal qui
  défile) restait décodé à pleine cadence : la pause de l'onglet ne retenait
  que l'envoi à la page, le serveur continuait d'envoyer et le processus RDP
  de décoder, jusqu'à 300 % d'un cœur au banc. Une seconde après le masquage,
  Avash demande désormais au serveur de suspendre son affichage (Suppress
  Output, comme mstsc quand on réduit sa fenêtre), et le lui fait reprendre
  au retour, avec un rafraîchissement complet. Seulement auprès d'un serveur
  qui l'annonce, et après une première image. Le serveur apprend ainsi qu'un
  onglet est masqué, ce que mstsc lui dit déjà. Notre copie du connecteur
  IronRDP garde pour cela deux capacités du serveur qu'elle jetait ; la mire
  du serveur de test honore la suspension, pour que le banc la voie
  (audit du 27 novembre 2026).

- **Sous Windows, tout reste sur le poste.** Le journal des commandes, les
  enregistrements et le journal de l'application passent de
  `AppData\Roaming` (recopié sur un serveur de fichiers par les profils
  itinérants et la redirection de dossiers) à `AppData\Local` ; les fichiers
  existants y sont déplacés une fois au lancement, sans rien écraser. Les mots
  de passe du trousseau passent de la persistance « Enterprise » (itinérante)
  à « Local Machine », les entrées existantes étant réécrites à l'identique.
  La configuration (hôtes, dossiers, bureaux) reste dans `AppData\Roaming`
  (audit du 27 novembre 2026, SE-5, WI-14, WI-11).
- **Mise à jour sous Windows : Avash demande avant de fermer les sessions.**
  L'installeur termine Avash ; un clic sur « Installer » coupait sans prévenir
  toutes les sessions, transferts compris. Si des sessions sont ouvertes,
  Avash le dit et propose d'installer maintenant (onglets fermés proprement,
  après le téléchargement) ou au prochain lancement (WI-3).
- **La version portable dit vraiment s'il existe une mise à jour.** Elle
  affirmait toujours qu'une nouvelle version était disponible, sans rien
  vérifier ni dire laquelle ; elle lit désormais le manifeste signé et répond
  « à jour » ou nomme la version, sans rien télécharger (WI-2).
- **Windows, session reprise à distance** : Avash lancé sur l'écran du poste
  puis repris par RDP (ou l'inverse) le signale et propose de redémarrer pour
  adapter l'affichage ; le diagnostic dit si la session est distante et si la
  composition logicielle est posée (WI-10).
- **Windows, outils du système** : `icacls`, `reg` et `whoami` partent de
  `System32` par leur chemin absolu, sans console qui clignote ; le droit sur
  une clé privée est accordé par le SID du compte, que les comptes Entra ID et
  les homonymes locaux ne faussent plus (WI-9).

### Corrigé

- **Une frappe rapide sur un poste chargé n'arrive plus dans le désordre.**
  Chaque touche partait au cœur par son propre appel, que Tauri traite en
  parallèle : deux frappes rapprochées pouvaient se doubler avant le canal
  SSH, et « echo » arrivait « cho » ou « ehco ». Vu par la suite bout en bout
  Linux le 27 novembre 2026, puis reproduit en local en chargeant le
  processeur (trois échecs sur quatre). Un seul envoi est désormais en vol par
  onglet, les frappes arrivées entre-temps partent ensemble dans l'ordre, et
  les commandes du panneau SFTP prennent le même chemin. Sous la même charge,
  le scénario passe six fois sur six.

- **La montée SFTP retrouve son débit derrière un VPN.** Audit du 27 novembre
  2026 (PR-2) : depuis la 0.16.0 et russh-sftp 4, un envoi n'avait plus
  qu'une écriture en vol, chaque bloc de 64 Kio attendant l'accusé du
  précédent : 1,5 Mo/s à 40 ms d'aller-retour, plus d'une minute pour 100 Mo.
  Le bridage visait la lecture anticipée, cause réelle des trois tests rougis
  le 21 novembre ; les écritures y avaient été prises par prudence. Seize
  écritures sont de nouveau en vol (4 Mio montés en 0,44 s au lieu de 3,1 s
  à 40 ms), et la reprise reste juste : sa carte n'est écrite qu'après un
  vidage qui attend tous les accusés. Deux tests le gardent désormais : l'un
  compte les écritures en attente de réponse chez le serveur de test, l'autre
  chronomètre un envoi derrière un relais à latence.
- **Dossiers de petits fichiers : moins d'allers-retours, seize fichiers à la
  fois.** Audit du 27 novembre 2026 (PR-3) : derrière un VPN à 40 ms, mille
  petits fichiers prenaient 40 s dans chaque sens, quel que soit le débit
  (25 fichiers par seconde). La descente ne relit plus les attributs que le
  parcours du dossier vient de donner, la montée d'un dossier ne lit plus
  ceux du distant sans carte de reprise à valider (l'envoi unitaire garde ce
  contrôle, qui refuse d'écraser une cible), et seize petits fichiers sont en
  vol au lieu de quatre ; un gros fichier compte pour quatre places
  (200 fichiers de 4 Kio à 40 ms : 12,6 s → 2,5 s en descente, 12,0 s →
  2,6 s en montée). La lecture de fin de fichier reste : un journal qui grossit pendant sa lecture
  est toujours lu jusqu'au bout.
- **Un dossier ne tombe plus en « Timeout » sur un lien lent.** Audit du
  27 novembre 2026 (PR-4, FI-4) : quatre gros fichiers d'un dossier, huit
  bandes chacun, demandaient 8 Mio d'un coup au serveur, et le délai de 10 s
  par requête devenait un débit plancher (6,7 Mbit/s pour un dossier, 4G ou
  Wi-Fi d'hôtel). Les lectures d'une session se partagent désormais un budget
  de 2 Mio en vol, sans rien retirer à un gros fichier seul, et le délai passe
  à 30 s (le keepalive SSH reste juge d'un lien mort).
- **Le point de contrôle d'un envoi ne freine plus un lien rapide.** Audit du
  27 novembre 2026 (PR-7) : toutes les 4 Mio, la file d'écritures était vidée
  et un `fsync` distant attendu, une bulle d'un quart du débit une fois le
  pipelining rétabli. Passé le premier (toujours à 4 Mio), il en tombe un
  toutes les deux secondes : une coupure ne coûte toujours que quelques
  secondes de transfert.
- **Un client local qui ne lit plus ne gèle plus tout le tunnel.** Audit du
  27 novembre 2026 (FI-1) : un téléchargement mis en pause dans le navigateur
  derrière un mandataire SOCKS, ou un `curl … | less` qu'on ne fait pas
  défiler, figeait la connexion SSH du tunnel entière (russh attend dans sa
  boucle que le canal soit lu) : toutes les autres pages restaient blanches,
  keepalive compris, et la ligne du tunnel se disait active. Le canal est
  désormais toujours lu ; au-delà de 8 Mio en attente du client local, cette
  seule connexion est coupée, et la ligne du tunnel le dit.
- **Les relais d'un tunnel s'arrêtent avec lui.** Audit du 27 novembre 2026
  (ME-7) : un client qui ouvrait le port SOCKS sans rien dire tenait sa tâche,
  sa socket et la session SSH pour toujours, même tunnel arrêté. La
  négociation SOCKS a dix secondes, et arrêter un tunnel termine ses
  connexions.
- **Une coupure réseau en plein envoi ne fige plus l'onglet un quart
  d'heure.** Audit du 27 novembre 2026 (FI-3) : quand le VPN tombait pendant
  un envoi SFTP (ou un collage volumineux, un tunnel montant), russh
  attendait que le noyau puisse écrire, hors de sa boucle : plus de keepalive,
  un terminal « vivant » qui avalait les frappes jusqu'à l'abandon TCP,
  environ 924 s sous Linux. La socket d'une session porte désormais un délai
  d'acquittement de 90 s (`TCP_USER_TIMEOUT` sous Linux, `TCP_MAXRT` sous
  Windows), qui n'agit que sur des octets envoyés et jamais acquittés : une
  session calme n'est pas concernée.
- **Sous Windows, un nom contenant « : » ne fait plus échouer tout un
  dossier.** Audit du 27 novembre 2026 (WI-5) : la copie directe d'un dossier
  d'un serveur Linux à un autre échouait pour un seul nom à deux-points,
  alors que rien n'est écrit sur le poste, et télécharger un Maildir (dont
  chaque message en porte un) ou des sauvegardes horodatées échouait en
  entier. Le relais n'applique plus que la règle qui empêche de sortir du
  dossier ; le téléchargement écarte ce que NTFS ne peut pas nommer
  (`< > : " | ? *`, noms réservés, point final) et le dit dans la barre
  d'état, au lieu de tout arrêter. Les noms ne sont pas transcrits : rien
  n'est créé sous un nom que le serveur n'a pas donné, rien n'est écrasé.
- **Un onglet lent ne fait plus attendre les transferts des autres.** Audit
  du 27 novembre 2026 (FI-7) : la file comptait trois transferts en cours
  toutes sessions confondues ; trois sauvegardes lentes sur un serveur
  bloquaient le petit fichier glissé vers un autre. La borne vaut désormais
  par onglet (trois), avec six transferts au plus en tout.

- **Un bureau à distance hostile ne fait plus déborder la conversion de
  couleurs.** Une luminance ou des chrominances hors des valeurs possibles
  faisaient paniquer le décodage RemoteFX Progressive en debug et donnaient
  des couleurs fausses en release ; les trois composantes sont saturées
  avant la conversion, au double de leur plage valide (trouvé par
  cargo-fuzz : la luminance pendant l'audit du 27 novembre 2026, les
  chrominances le lendemain, sur la publication de la 0.17.0).
- **« Connexion RDP fermée » dit de nouveau pourquoi.** Quand une session se
  terminait en erreur (réseau coupé, serveur redémarré brutalement), le
  processus RDP écrivait sa raison juste après la fermeture de sa liaison
  avec la page, qui avait déjà lu son journal et le fermait aussitôt :
  l'incrustation et le diagnostic exporté restaient sans la cause. La page
  attend désormais que le processus ait fini d'écrire (deux secondes au
  plus) avant de le fermer. Et un processus RDP qui meurt au lancement sans
  un mot (bibliothèque manquante, image refusée par Windows) est expliqué
  par son code de sortie, au lieu d'un « s'est arrêté sans se connecter »
  générique (audit du 27 novembre 2026).
- **Un bureau distant dont le réseau a disparu finit par se dire fermé.**
  Rien ne surveillait la liaison : un bureau immobile n'envoie rien, et un
  VPN qui change d'adresse laissait l'onglet vert indéfiniment, l'image
  gardée affichée au retour, sans réponse au clic. La liaison porte
  désormais des sondes de vie TCP (30 s de silence, puis trois sondes à
  10 s), et sous Linux un délai d'acquittement d'une minute pour les
  frappes envoyées dans le vide : l'incrustation « Connexion RDP fermée »
  arrive en une minute environ (deux sous Windows) (audit du 27 novembre
  2026).
- **Un serveur RemoteFX hostile ne fait plus tomber le processus RDP par un
  index de quantification.** Un TileSet qui désignait une table de
  quantification absente (`numQuant = 0`) faisait paniquer le processus, sur
  un chemin que rien n'isole. Il est refusé dès le décodage, dans notre copie
  d'IronRDP (audit du 27 novembre 2026).
- **Le partage du presse-papiers coupé le reste après une reprise de
  connexion.** Le processus RDP partait partage actif et n'apprenait le
  réglage qu'à l'ouverture de la liaison avec la page ; après une redirection
  (ferme RDS, GNOME Remote Desktop) ou une reprise avec le canal graphique, il
  le croyait de nouveau actif et réclamait au serveur le contenu de chaque
  copie distante, contrairement à ce que promet `SECURITY.md`. La page jetait
  ce texte, mais une barrière sur deux était tombée. Le réglage part
  désormais au lancement (`--sans-presse-papiers`), se garde d'un tour à
  l'autre et se redit à chaque reprise, comme la pause d'un onglet masqué.
  Partage coupé, la liste des fichiers copiés sur le distant ne s'affiche
  plus et ne peut plus se recevoir (audit du 27 novembre 2026).

- **F5, Ctrl+R et le menu « Recharger » ne rechargent plus l'interface.** Sous
  Windows, WebView2 gardait ses raccourcis de navigateur : F5 dans la barre
  latérale ou le panneau SFTP faisait disparaître tous les onglets, et les
  sessions SSH restaient ouvertes dans le cœur, invisibles, toujours proposées
  aux snippets, et pouvant recevoir les frappes d'un nouvel onglet du même
  numéro. Les raccourcis de navigateur sont coupés sous Windows, la page annule
  F5 et Ctrl+R hors des terminaux (qui les reçoivent toujours) et n'ouvre plus
  le menu contextuel par défaut hors des champs de saisie. Si la page se
  recharge malgré tout, le cœur ferme au chargement les sessions, transferts
  et bureaux de l'ancienne page ; un moteur de rendu WebView2 tombé est
  relancé au lieu de laisser une page d'erreur (audit du 27 novembre 2026,
  WI-1, FI-2, ME-3, WI-12).
- **Une sortie hostile ne gèle plus l'interface** : chaque séquence OSC 133;B
  posait un repère du terminal jamais libéré, journal coupé compris ; cent
  mille d'entre elles (800 Ko) gardaient 233 Mo et gelaient la page 9 s. Les
  repères sont rendus, aucun n'est posé journal coupé, et fermer l'onglet
  libère le capteur du journal (ME-1, PF-7).
- **Annuler la demande de mot de passe ne fige plus l'onglet** : il se dit
  fermé et Entrée relance la connexion. Deux demandes à la suite attendent
  leur tour au lieu que la seconde annule la première (et change d'hôte sous
  les doigts de l'utilisateur) (FI-11).
- **Diagnostic Windows** : « Pageant présent » s'affichait sur tout poste sans
  agent ; la sonde cherche désormais la fenêtre de Pageant ou son tube (WI-7).
- **Import MobaXterm sous Windows** : `_CurrentDrive_` suit le lecteur du
  fichier lu (MobaXterm portable sur `D:` ou une clé), et un fichier écrit dans
  la page ANSI n'est plus ignoré sans un mot (WI-16).
- **Journal des commandes** : la forme des frappes (longueur d'un mot de passe
  tapé à `sudo` comprise) n'est plus retenue pour le diagnostic quand le
  journal est coupé (SE-8).

- **Les binaires publiés ne sont plus construits sur un cache que d'autres
  workflows écrivent.** Trouvé par l'audit du 27 novembre 2026 (SE-1) : le job
  `build` de la publication restaurait `./target`, `rdp-sidecar/target` et
  `~/.cargo` par Swatinem/rust-cache, dont la clé tient à l'identifiant du
  job ; le job `build` de la CI, homonyme et sur la même image, écrivait à
  chaque poussée sur `main` l'entrée que la publication Linux reprenait. Tout
  code de ce job (serveurs de test, outils d'audit, ESLint, vitest) pouvait
  ainsi atteindre le binaire signé, et `cargo install tauri-cli` ne
  réinstallait pas un outil déjà présent dans `~/.cargo/bin` restauré. La
  publication (et l'installeur d'essai Windows) construit désormais à froid,
  sans cache Rust ni npm, avec un tauri-cli installé dans son propre dossier
  et appelé par ce chemin. Garde : `scripts/tests/release-construit-sans-cache.sh`.
- **La commande de vérification de provenance impose le workflow qui a
  signé.** Audit du 27 novembre 2026 (SE-3) : `gh attestation verify --repo`
  seul n'imposait que le dépôt, et une attestation hors ligne signée par
  n'importe quel workflow du dépôt passait. Les README, `SECURITY.md` et les
  notes de chaque release donnent désormais `--signer-workflow` sur
  `release.yml`, `--source-ref` sur le tag et `--deny-self-hosted-runners`.

### Retiré

- `e2e/mesures/` et `wdio.mesures.conf.js`, remplacés par le banc ;
  `scripts/mesures-front.sh` lance désormais le banc (jeu rapide).

## [0.16.1] - 2026-11-27

### Corrigé

- **Sous Linux, les terminaux retrouvent leur police à chasse fixe et leurs
  couleurs.** Signalé par le mainteneur sur l'AppImage : le texte des sessions
  SSH s'affichait dans la police proportionnelle de l'interface, colonnes
  décalées, art ASCII et cadres cassés, couleurs du thème absentes. Depuis la
  0.14.2, les terminaux passent au rendu DOM sous Linux (compositing de
  WebKitGTK coupé) ; ce rendu met sa police, ses tailles et ses couleurs dans
  des éléments `<style>` que la politique de sécurité de la page refusait :
  Tauri y ajoute un nonce, et un nonce fait ignorer `'unsafe-inline'`. Le
  rendu WebGL de Windows dessine sur un canevas et n'était pas touché. La
  politique reste telle quelle : le CSS que xterm.js génère est recopié dans
  des feuilles construites, que la CSP ne restreint pas
  (`web/styles-xterm.ts`). Un scénario bout en bout vérifie désormais la
  police et la chasse fixe du terminal.

## [0.16.0] - 2026-11-26

### Ajouté

- **Une fenêtre « Paramètres »**, ouverte par la roue crantée en haut de la
  barre latérale (ou « Paramètres… » dans la palette). Demandée par le
  mainteneur : les réglages n'existaient qu'en bascules de la palette
  (`Ctrl+K`). Elle les réunit par section, avec de vraies cases : langue,
  thème, confirmation avant de fermer un onglet, sonde au démarrage ; taille
  du texte et `Ctrl+C`/`Ctrl+V` pour les terminaux ; presse-papiers et son des
  bureaux distants ; journal des commandes et sa durée de conservation. Chaque
  contrôle fait ce que fait sa bascule de palette, qui reste. La taille du
  texte est désormais retenue d'un lancement à l'autre.
- **`Ctrl+C` et `Ctrl+V` copient et collent dans un terminal, comme dans
  Windows Terminal.** Signalé par le mainteneur : sous Windows, ils ne
  copiaient ni ne collaient en SSH. `Ctrl+C` copie quand du texte est
  sélectionné, et sinon interrompt la commande comme avant ; `Ctrl+V` colle,
  par le même chemin que `Ctrl+Maj+V`. Actif d'office sous Windows ; sous
  Linux et macOS, où `Ctrl+V` sert au shell et à vim, il s'active dans les
  paramètres. `Ctrl+Maj+C` et `Ctrl+Maj+V` marchent partout, comme avant.
  Les trois copies passent désormais par le presse-papiers natif (plugin de
  Tauri), comme le collage.

### Corrigé

- **Windows : aucune connexion RDP n'aboutissait sur un poste sans le
  « Visual C++ Redistributable ».** Signalé par le mainteneur (« je n'arrive
  pas à me connecter en RDP sur un xrdp Debian depuis Windows »). Le processus
  RDP, `avash-rdp.exe`, importait `VCRUNTIME140.dll`, que seul ce paquet de
  Microsoft installe ; sur un Windows neuf, il mourait au lancement, avant
  même de joindre le serveur, alors qu'`avash.exe` démarrait normalement (il
  lie ce runtime statiquement). Reproduit sur une machine virtuelle Windows 11
  neuve contre un xrdp Debian 12, puis vérifié : une fois le runtime présent,
  la même connexion arrive à l'écran d'ouverture de session d'xrdp. Le
  processus RDP lie désormais ce runtime comme `avash.exe` (seul l'UCRT,
  composant de Windows, reste dynamique), et la chaîne Windows refuse tout
  binaire livré qui en dépendrait (`scripts/verifier-runtime-windows.ps1`).

- **Terminal SSH : un collage arrivait parfois en double, et le terminal
  perdait le focus.** Signalé par le mainteneur. `Ctrl+Maj+V` lisait le
  presse-papiers et collait, mais laissait aussi le navigateur faire son propre
  collage : sous Windows, WebView2 y voit « coller en texte brut », et
  l'interception de ce collage natif collait le texte une seconde fois.
  L'action par défaut est désormais empêchée, et le presse-papiers se lit par
  le plugin de Tauri, un seul chemin sur les trois systèmes. « Coller » du
  menu du clic droit passe par la même lecture : il ne faisait rien sous
  Linux, où WebKitGTK refuse `navigator.clipboard.readText`. Et le terminal
  reprend le focus après un collage, fait ou refusé à la confirmation, comme
  après « Copier », « Tout sélectionner » et « Effacer l'écran » du menu :
  le clic sur l'entrée le lui ôtait, et la frappe suivante n'allait nulle
  part.

### Performance

- **Bureau distant RemoteFX : deux fois et demie plus d'images par seconde.**
  Sur un bureau plein écran (1920×1080) qui change à chaque image, comme une
  vidéo, Avash plafonnait à 10 images par seconde : le processus RDP décodait
  tout sur un seul cœur, saturé, et passait plus de la moitié de son temps à
  lire le flux compressé bit par bit (mesuré par `perf`). Deux changements
  dans nos copies d'IronRDP : un lecteur de bits par mots pour l'entropie
  RLGR, deux fois plus rapide sur une tuile dense, et le décodage des tuiles
  réparti entre les cœurs, par lots bornés. Le banc passe à 25 images par
  seconde. Ce chemin sert à xrdp (RemoteFX) comme à Windows Server (RemoteFX
  progressif, même entropie). Le nouveau décodeur rend exactement les mêmes
  pixels et les mêmes erreurs que l'ancien, vérifié par des tests et par une
  cible de fuzz qui compare les deux ; elle a trouvé deux débordements
  d'entier de l'original sur un flux hostile, sans effet sur le binaire
  publié, désormais traités explicitement. Voir `rdp-sidecar/vendor/README.md`.

### Interne

- **Banc d'affichage du bureau distant.** Le serveur RDP de test prend
  `--mire <hz>` (une image plein écran neuve à chaque tic), et
  `e2e/mesures/rdp.spec.js` relève sur la vraie application les images par
  seconde, le débit, l'aller-retour jusqu'à la page et le processeur de chaque
  processus.
- **La suite bout en bout ne s'ouvre plus sur le bureau de l'utilisateur.**
  Une session qui hérite de `WAYLAND_DISPLAY` faisait ouvrir la fenêtre
  pilotée sur l'écran réel, où les gestes simulés n'aboutissent jamais : les
  scénarios tombaient sur le délai de 60 s. Le bac à sable recrée aussi son
  `~/.cache`, où le pilote NVIDIA garde ses shaders compilés : les mesures de
  démarrage décrivaient un premier lancement à chaque fois.

## [0.15.0] - 2026-11-25

### Ajouté

- **Journal des commandes passées en SSH**, coupé par défaut. Demandé par le
  mainteneur pour garder une trace de ce qui a été fait sur les serveurs.
  Avash note la ligne de commande telle qu'elle était à l'écran quand elle est
  partie, complétion et rappel d'historique compris, avec l'heure, la
  connexion et sa cible ; jamais les frappes, donc jamais un mot de passe tapé
  à une invite (`sudo`, `passwd`, `read` sans écho), qui ne s'affiche pas. Les
  marqueurs OSC 133 du shell distant, quand il les envoie, rendent le relevé
  exact et ajoutent le code de retour. Rien n'est noté en plein écran (`vim`,
  `less`), ni une ligne qui commence par une espace. Les secrets écrits dans
  une commande (`PGPASSWORD=…`, `--password=…`, `mysql -p…`, `curl -u`,
  `Authorization:`, mot de passe d'une URL) sont masqués avant l'écriture. Il
  s'allume à la palette (`Ctrl+K`), une connexion peut en être exclue ou être
  seule journalisée par son menu, et un repère sur l'onglet dit qu'il tourne.
  La fenêtre « Journal des commandes » cherche par connexion, date ou
  commande, exporte en texte et règle la conservation (90 jours par défaut).
  Fichiers d'un jour en 0600 dans `<config>/avash/journal-commandes/`. Voir
  SECURITY.md, « Le journal des commandes ».

## [0.14.3] - 2026-11-24

### Corrigé

- **Bureau RDP : `Ctrl+V` collait parfois l'ancien contenu du presse-papiers.**
  Signalé depuis Windows 11 vers un Windows Server 2012 R2. Le presse-papiers
  du poste n'était annoncé au bureau distant que sur un clic dans le bureau :
  on copiait dans une autre application, on revenait dans Avash sans cliquer
  (Alt+Tab, barre des tâches), et `Ctrl+V` collait ce que le serveur avait
  déjà, ou rien. Une touche de collage (`Ctrl+V`, `Maj+Inser`) tapée dans le
  bureau est désormais un geste au même titre que le clic : Avash annonce
  d'abord le texte du poste, lui laisse 150 ms, puis envoie la touche. Les
  frappes qui suivent attendent derrière elle, dans l'ordre. Le processus RDP
  annonce ce texte au serveur avant de traiter la frappe suivante, au lieu de
  s'en remettre au découpage du réseau. Le partage reste révocable et ne
  s'exerce que dans la session active.
- **Bureau RDP : le texte copié sur le bureau distant pouvait ne jamais
  arriver dans le presse-papiers du poste, sans un mot.** Sous Windows, une
  seule application à la fois peut ouvrir le presse-papiers, et la
  bibliothèque qui y accède n'insistait que 25 ms quand une autre le tenait
  (historique du presse-papiers, gestionnaire de mots de passe, outil de
  synchronisation). Avash réessaie désormais pendant 300 ms, en lecture comme
  en écriture, et dit quand l'écriture échoue malgré tout au lieu de l'avaler.

## [0.14.2] - 2026-11-23

### Sécurité

- **`cookie` passe en 0.18.3** (RUSTSEC-2026-0594, publié le 23 novembre
  2026 : les nonces des cookies privés peuvent se répéter dans un processus
  qui se duplique). La bibliothèque vient avec Tauri ; Avash ne pose aucun
  cookie privé et ne se duplique pas, la montée ferme l'alerte.

### Corrigé

- **Sous Linux, la frappe dans un terminal pouvait mettre une à trois secondes
  à s'afficher.** Vu sur un portable à deux cartes graphiques (Intel Iris Xe
  et RTX 40, KDE Wayland), alors que le champ de filtre et le reste de
  l'interface répondaient tout de suite. Avash coupe le compositing accéléré
  de WebKitGTK (pour le redimensionnement de la fenêtre), et le terminal était
  malgré tout dessiné par la carte graphique : chaque image devait alors être
  relue du GPU vers la mémoire centrale. Tant que le compositing est coupé,
  le terminal est maintenant dessiné comme le reste de la fenêtre, sans le
  GPU. Lancer Avash avec `WEBKIT_DISABLE_COMPOSITING_MODE=0` rétablit le
  compositing et le rendu par le GPU. Windows et macOS ne changent pas.

### Modifié

- **`ironrdp-tls` passe en 0.3.0 et `x509-cert` en 0.3 dans le processus RDP.**
  Le comportement ne change pas : la couche TLS accepte toujours le certificat
  présenté, et c'est l'épinglage au premier contact d'Avash qui le juge, avant
  l'envoi du moindre identifiant. La validation contre les autorités du
  système, nouvelle dans cette version d'`ironrdp-tls`, n'est pas activée :
  un serveur RDP présente presque toujours un certificat auto-signé.

## [0.14.1] - 2026-11-22

### Sécurité

- **La barre d'état de sécurité pouvait dire « clé d'hôte connue » lors d'un
  vrai premier contact.** La clé d'un serveur s'écrit dans `known_hosts`
  pendant l'échange de clés, avant l'authentification. Il suffisait qu'une
  première tentative échoue ensuite (la clé ne suffit pas et un mot de passe
  est demandé, mot de passe erroné, délai) pour que la tentative suivante
  trouve la clé déjà enregistrée et l'affiche comme connue : le premier
  contact, le seul moment où une interception passe inaperçue, n'était alors
  jamais signalé. Même effet après une commande, un tunnel ou un déploiement
  de clé, qui apprennent la clé sans rien montrer. Une clé apprise pendant
  l'exécution reste désormais « premier contact » jusqu'à ce qu'une session
  l'ait montrée. La vérification des clés elle-même n'était pas en cause : une
  clé changée a toujours été refusée. Cette mémoire est aussi tenue sur disque
  (`premiers-contacts`, dans le répertoire de configuration d'Avash) : fermer
  l'application après une tentative ratée ne fait pas passer la clé pour
  connue au lancement suivant. Trouvé par la relecture de sécurité du
  22 novembre 2026.
- **Le premier contact avec un rebond est signalé.** Chaque maillon d'un
  `ProxyJump` vérifiait sa clé, mais seul l'état de la cible remontait : un
  rebond vu pour la première fois derrière une cible connue laissait la barre
  sur « clé d'hôte connue ». La barre nomme maintenant le rebond dont la clé
  vient d'être apprise.
- La barre n'affiche « clé d'hôte connue » que si le cœur l'a dit : un état
  absent ne passe plus pour connu. À la reconnexion, elle ne montre plus un
  instant l'empreinte de la poignée de main précédente. L'infobulle de
  l'empreinte la donne en entier, pour la comparer même dans une fenêtre
  étroite.
### Validation

- **Tous les verrous du dépôt sont audités.** `cargo audit` ne regardait que
  l'espace de travail et le processus RDP ; les serveurs de test, les cibles de
  fuzzing et les verrous autonomes des paquets portés ne l'étaient par
  personne, et le Scorecard de l'OpenSSF y comptait quarante-cinq avis. Rien de
  publié n'était touché. Ces verrous sont mis à jour (il n'y reste que
  l'exception `rsa`, déjà justifiée pour le processus RDP), le serveur RDP de
  test passe par le connecteur porté sans carte à puce, et
  `scripts/audit-verrous-de-test.sh` les audite dans `./check.sh` et dans les
  deux chaînes d'intégration.
- **Alertes d'analyse de code triées.** 124 alertes CodeQL ouvertes depuis
  septembre sont classées avec leur justification : 122 dans du code de test
  (valeurs factices, harnais), 2 sur le chemin TLS hérité, voulu, qui épingle
  le certificat par empreinte.

### Corrigé

- **Les frappes partaient au shell derrière une fenêtre ouverte.** Une fenêtre
  ouverte par-dessus un terminal sans lui prendre le focus (la liste des
  enregistrements, par exemple) laissait passer les frappes au shell qu'elle
  recouvrait, Échap compris : la fenêtre ne se fermait pas et ce qu'on tapait
  s'exécutait sans se voir. Tant qu'une fenêtre ou la palette est ouverte, le
  terminal n'envoie plus rien et Échap ferme la fenêtre. Trouvé par un scénario
  bout en bout qui échouait une fois de temps en temps en intégration, selon
  l'instant où le focus revenait au terminal.
- **L'AppImage ne s'ouvrait pas sur certaines machines sous Wayland.** « Could
  not create default EGL display: EGL_BAD_PARAMETER. Aborting... », puis rien :
  l'AppImage embarque une `libwayland-client` plus vieille que le pilote
  graphique Mesa du système, qui refuse alors de créer son écran. Signalé sur
  un portable Intel et NVIDIA sous CachyOS avec la 0.14.0, reproduit en forçant
  le pilote EGL de Mesa. Lancée depuis une AppImage, l'application se relance
  maintenant une fois avec la bibliothèque du système préchargée, ce qui
  revient au contournement `LD_PRELOAD=/usr/lib/libwayland-client.so.0`.
- **Fenêtre entièrement grise avec le pilote NVIDIA sur X11.** Le paquet natif
  lancé dans une session X11, ou par XWayland, restait vide (« Failed to create
  GBM buffer ») : le rendu DMABUF de WebKitGTK n'y alloue pas ses tampons.
  Avash le coupe dans ce seul cas (pilote NVIDIA et GTK sur X11) ; en Wayland
  natif, rien ne change. `WEBKIT_DISABLE_DMABUF_RENDERER` posé à la main garde
  la priorité.

## [0.14.0] - 2026-11-22

### Ajouté

- **Barre d'état de sécurité d'une session SSH.** Sous le terminal, une ligne
  dit ce que la poignée de main a réellement établi : clé d'hôte connue, ou
  **premier contact** (clé apprise à l'instant, que personne n'a comparée à une
  référence, signalé en ambre) ; algorithme et empreinte SHA-256 de la clé du
  serveur ; échange de clés, chiffrement et code d'intégrité négociés ;
  méthode d'authentification qui a abouti. Rien n'est déduit de la
  configuration : le cœur relève ces valeurs pendant l'échange
  (`AvashSession::securite`) et l'interface les affiche sans les interpréter
  comme du HTML.

### Modifié

- **Nouvelle identité, « Encre et menthe ».** Le logo devient « le A curseur » :
  le A d'Avash, dont la barre est le curseur plein d'un terminal. Deux formes
  seulement, lisibles à 16 px, là où l'écusson doré (bouclier, serveurs,
  circuit, cadenas) devenait une tache dans la barre de titre et jurait avec
  l'interface. L'accent passe du violet au vert menthe sur les deux thèmes,
  terminal compris ; la marque de l'interface prend la couleur du texte et de
  l'accent, donc suit le thème. Jeu d'icônes régénéré par `scripts/icones.sh`,
  qui n'existait pas.
- L'accueil met en tête ce qu'on vient y chercher : la marque en petit, le
  titre, puis la reprise des onglets de la dernière fois en carte d'accent,
  avant les actions (elle était sous les boutons, derrière un logo de 208 px).
- Le bas de la barre latérale garde « Connexion directe » en toutes lettres
  et range clés, tunnels, snippets et import en quatre icônes sur une ligne,
  nommées au survol et pour les lecteurs d'écran.
- Titres et marque en Space Grotesk, embarquée (13 Ko, SIL OFL 1.1) : Avash
  ne fait toujours aucune requête réseau pour s'afficher.
- Vitrine, captures du README et aperçu social aux nouvelles couleurs ;
  l'aperçu social a désormais sa source (`scripts/apercu-social.sh`).
- **README et captures refaits.** Les deux README présentent la barre d'état de
  sécurité et les deux thèmes, corrigent la taille annoncée (un installeur
  d'une dizaine de mégaoctets, pas « une vingtaine » pour l'application) et la
  version minimale de Rust (1.98). Toutes les captures et la démonstration
  animée sont reprises sur la 0.14.0, avec une vue de l'accueil en thème
  clair ; le bureau distant est un Windows 11 d'évaluation en machine
  virtuelle. La démonstration ne prend plus d'image avant le nettoyage de
  l'écran : la bannière du shell de connexion du poste s'y serait retrouvée.
  `scripts/captures-readme.sh` accepte `CAPTURES_RDP_PORT` et un
  `CAPTURES_RDP_MDP` déjà posé, pour une machine de test au mot de passe
  public.

### Sécurité

- **Le lecteur YAML abandonné est remplacé.** `rdp.yaml`, `tunnels.yaml`,
  `snippets.yaml` et `folders.yaml` passaient par `serde_yaml`, que son auteur
  a déclaré abandonné en mars 2024 et qui s'adosse à `unsafe-libyaml`, une
  traduction mécanique du C sans mainteneur. Ils passent par `serde-saphyr`,
  maintenu, écrit en Rust sans aucun `unsafe` (`forbid(unsafe_code)`, lecteur
  compris) et qui borne ce qu'un fichier peut lui faire allouer : une bombe
  d'alias est refusée au lieu d'être développée. Contrepartie pesée : dix
  paquets entrent pour deux qui sortent, tous lus (auteurs, dépôts, absence de
  code natif) avant d'être admis.
  Les fichiers déjà sur le disque se relisent à l'identique : un essai
  différentiel a fait écrire l'ancienne bibliothèque et lire la nouvelle, et
  l'inverse, sur des bureaux, des tunnels et quatre-vingts chaînes piégeuses
  (`yes`, `~`, `012`, `a: b`, sauts de ligne, caractères de contrôle) ; ce que
  l'ancienne écrivait est gardé en témoin dans `crates/avash/tests/donnees` et
  relu à chaque commit. Une seule divergence, bornée par un test : une valeur
  ancienne contenant un séparateur de ligne Unicode (U+2028 ou U+2029, par
  exemple collé depuis un traitement de texte) gagne deux espaces après lui à
  la première relecture, une seule fois. Une dixième cible de fuzzing,
  `yaml_config`, exerce le nouveau lecteur et l'aller-retour lecture-écriture.

### Validation

- **Le contrôle complet rejoué, trois gardes réparés.** Le hook de commit ne
  joue qu'une partie de `./check.sh` ; le contrôle entier, relancé après la
  0.13.3, a montré trois écarts. Le garde des avis d'audit s'arrêtait sans un
  mot dès que `deny.toml` n'ignorait plus aucun avis (un `grep` sans
  correspondance sous `pipefail`), c'est-à-dire exactement dans l'état visé.
  Les trois `overrides` de la suite bout en bout posés sous WebdriverIO 9
  (`deepmerge-ts`, `serialize-javascript`, `@puppeteer/browsers`) n'avaient
  plus d'objet, WebdriverIO 10 exigeant de lui-même les versions saines : ils
  sont retirés, sans changement du verrou, et le garde surveille maintenant
  qu'ils ne reviennent pas et que le verrou reste propre. Le total des tests
  annoncé avait une unité de retard sur la somme de son tableau.
- **Suite bout en bout : ports réservés, échecs lisibles.** Les ports fixes des
  serveurs de test tombent dans la plage que Linux attribue aux connexions
  sortantes ; l'un d'eux, pris au mauvais moment, donnait « port pas prêt à
  temps » en intégration. La chaîne les réserve, et les scénarios VNC et
  d'enregistrement citent désormais le journal du serveur ou la fin du
  fichier quand ils échouent.

## [0.13.3] - 2026-11-22

### Sécurité

- **russh 0.65.3** (depuis la 0.63.3 ; vingt-deux alertes ouvertes au
  21 novembre 2026). Côté client, celui d'Avash : un serveur ne peut plus
  faire accepter une clé d'hôte et une signature d'un autre algorithme que
  celui négocié (GHSA-66vf-xq4p-pg7q), ni faire grossir la mémoire sans borne
  avant l'authentification par des `USERAUTH_FAILURE` répétés
  (GHSA-ppq4-8rhp-9xrq) ou des paquets `EXT_INFO` (GHSA-4p9f-7p9m-5vfg), ni
  figer un canal en annonçant une taille de paquet nulle
  (GHSA-fw5c-8223-6h42) ; `kex_done` n'est plus appelé avant la vérification
  de la clé d'hôte (GHSA-9264-jvgf-6w2f). Les avis sur le serveur d'agent de
  russh ne touchent pas Avash, qui n'en embarque pas. Le serveur SSH de test
  suit la nouvelle signature de `auth_publickey`.
- **L'exception Marvin n'existe plus pour l'application.** russh 0.65 apporte
  `rsa` 0.10.0, première version corrigée de RUSTSEC-2023-0071 (récupération
  de clé par mesure de temps) : la prise en charge RSA, gardée jusqu'ici
  malgré l'avis pour ne pas perdre les serveurs à clé d'hôte RSA et les clés
  `id_rsa`, ne coûte plus rien. L'avis est retiré de `.cargo/audit.toml` et de
  `deny.toml` ; il reste accepté pour le seul processus de bureau distant, où
  `rsa` vérifie des signatures X.509 sans clé privée.
- **russh-sftp 4** (depuis la 2.4). La bibliothèque lit et écrit désormais en
  avance, seize requêtes en vol par fichier ; Avash la règle sur une requête à
  la fois, parce que son parallélisme par bandes et sa reprise (carte des
  bandes reçues, point de contrôle des envois) reposent sur ce qui est
  réellement acquitté. La taille des écritures reste celle qu'annonce le
  serveur. Les poignées de fichier sont des octets opaques, plus des chaînes.
- **Le bureau distant n'embarque plus la carte à puce.** L'ouverture de
  session RDP par carte à puce, qu'Avash n'emploie pas, faisait entrer
  `heapless` 0.7.17 dans le processus de bureau distant ; neuf avis « unsound »
  l'ont visé le 18 novembre 2026 (RUSTSEC-2026-0574 à 0582). Cette voie est
  retirée du connecteur porté : `heapless`, `winscard`, `cryptoki` et
  `iso7816` quittent l'arbre.
- **pageant 0.2.5** (Windows) : tampon de trame non borné sur une longueur
  annoncée par le pair (GHSA-662x-8wvj-2276).
  pour proposer d'oublier une clé changée ou de saisir un mot de passe. La
  chaîne d'erreur complète est désormais transmise.
- **Un `cat` d'un fichier binaire ne fige plus l'onglet.** Le décodeur UTF-8 du
  flux du terminal ne sautait qu'une séquence invalide par bloc et différait le
  reste : sur un flot d'octets invalides, sa mémoire tampon grossissait sans
  borne (coût quadratique) jusqu'à faire tomber l'onglet, et le texte suivant un
  octet invalide n'apparaissait qu'au bloc d'après. Tout le bloc est maintenant
  décodé d'un coup, les octets invalides rendus par le caractère de
  remplacement.
- **Une copie directe interrompue n'est plus annoncée réussie.** La copie d'un
  fichier d'un hôte à un autre (scp) lisait le code de sortie de la commande
  distante, mais celui-ci valait 0 par défaut : un canal fermé sans code (lien
  coupé, processus tué) passait pour un succès. L'absence de code de sortie, ou
  une interruption par signal, est désormais une erreur.
- **Une clé dont le chemin contient une espace ne casse plus toute la
  configuration.** Une valeur avec espace (`IdentityFile C:\Users\Jean
  Dupont\…`, courant sous Windows) était écrite sans guillemets ; OpenSSH lisait
  alors « extra arguments » et rejetait toute la configuration, rendant chaque
  hôte inutilisable par `ssh`. Ces valeurs sont désormais guillemetées à
  l'écriture et déguillemetées à la lecture ; une espace est refusée pour
  `HostName`, `User` et `ProxyJump`, où rien de légitime n'en contient.
- **Une clé chiffrée par phrase de passe ne bloque plus la connexion.** Le
  chargement d'une `IdentityFile` chiffrée échouait avant même que l'agent SSH
  ou le mot de passe ne soient essayés : l'onglet se fermait alors que `ssh`
  (clé dans l'agent) fonctionnait. L'échec de chargement dégrade désormais vers
  l'agent puis le mot de passe, comme le fait OpenSSH ; la raison n'apparaît que
  dans l'erreur finale, si tout échoue.
- **Une copie relais depuis une source illisible n'écrit plus un fichier vide.**
  La copie d'un hôte à l'autre lisait la taille de la source par une opération
  dont l'échec était ignoré (valeur nulle) : un lien symbolique cassé ou un
  fichier disparu créait une cible vide annoncée « copiée », et une cible
  existante était tronquée. La source est désormais lue et ouverte avant que la
  cible ne soit créée ou modifiée.

- **Redirection de lecteur RDP : plus d'évasion hors du dossier partagé.** Un
  chemin du serveur dont le dernier composant portait un préfixe de disque
  (`\C:`, `\D:`) ou un flux ADS échappait à la racine partagée sous Windows
  (`PathBuf::push` d'un préfixe sans racine repart du répertoire courant) :
  lecture, écrasement et suppression de fichiers hors du partage. Chaque
  composant est désormais validé (ni `.`, `..`, deux-points, octet nul) avec un
  contrôle de confinement en plus.
- **Réception de fichiers par le presse-papiers RDP : plus d'écriture hors du
  dossier.** Un nom annoncé « C:evil.exe » ou un composant « D: » échappait de
  la même façon au dossier de réception ; et le fichier de travail `.part`
  tronquait un fichier existant du poste (un téléchargement Firefox en cours de
  même nom). Les noms sont confinés et le fichier de travail ne peut plus
  écraser un fichier présent.
- **Canal graphique RDP : un serveur ne peut plus faire allouer 17 Gio.** Un
  `RDPGFX_RESET_GRAPHICS` annonçant une taille absurde (65535×65535) contournait
  le plafond 8192×8192 appliqué ailleurs et tuait le processus de bureau (déni
  de service pilotable par le serveur). Cette taille passe désormais par le même
  garde-fou.
- **VNC : le presse-papiers du poste ne part plus au serveur sans geste.** Le
  presse-papiers local (souvent un mot de passe fraîchement copié) était poussé
  au serveur VNC dès la connexion et à chaque focus, en clair en RFB classique.
  L'envoi suit désormais un geste de collage, comme en RDP.
- **VNC : plus de repli silencieux en clair pour un serveur connu sous TLS.** Un
  serveur déjà épinglé sous VeNCrypt pouvait retomber en RFB clair si un
  interposeur retirait le type de sécurité 19 de la liste annoncée : le client
  livrait alors sa réponse au défi puis toute la session en clair, sans consulter
  l'empreinte. La connexion est refusée avant tout envoi (modèle HSTS).
- **VNC : un type de sécurité inconnu ne fait plus échouer la connexion.** Un
  serveur annonçant, à côté d'un type connu (VncAuth), un type hors de
  l'énumération du client (partage d'écran macOS ARD, UltraVNC MS-Logon)
  faisait tout échouer, alors que le protocole veut qu'on ignore l'inconnu.
- **VNC : le bureau ne reste plus figé après une mise à jour sans pixels.** Une
  FramebufferUpdate sans rectangle (changement de résolution d'un invité
  QEMU/Xvnc) laissait le client ne plus jamais redemander d'image.
- **Bureau RDP : une connexion refusée n'entraîne plus de seconde tentative.**
  Sous la politique « Observer », un refus (mot de passe faux, délai NLA,
  certificat changé) était pris pour un serveur ne dessinant que par le canal
  graphique, déclenchant une seconde authentification avec le même mot de passe
  (double 4625 côté serveur) et une inscription parasite de l'hôte.
- **Son du bureau RDP : le bon format audio est joué.** Le format d'un bloc
  d'onde était résolu contre notre liste fixe alors que l'indice du serveur vise
  la liste envoyée par le client, dont l'ordre varie d'un lancement à l'autre.
- **Snippet « insérer sans valider » : plus rien ne s'exécute avant relecture.**
  Un snippet multi-lignes envoyait chaque saut de ligne comme une Entrée et
  exécutait toutes les commandes sauf la dernière (un `stop / rm -rf / start`
  lançait `stop` et `rm`). L'insertion passe désormais par le collage entre
  crochets, que le shell distant n'exécute qu'à la validation de l'utilisateur.
- **Mise à jour intégrée : plus de fausse proposition sur les paquets Linux.**
  Sur deb, rpm, AUR et Flathub, la vérification proposait une mise à jour puis
  échouait après avoir téléchargé l'AppImage (le manifeste ne servait que cette
  cible). Le workflow publie désormais les cibles deb et rpm signées, et
  l'application renvoie au gestionnaire de paquets là où l'installation intégrée
  est impossible.

### Vague des constats moyens (audit du 7 septembre 2026)

Soixante-treize constats de sévérité moyenne, corrigés par voie (cœur, interface,
processus RDP, front, chaîne), chacun avec le test qui l'aurait vu et un contrôle
négatif ; check.sh et la suite bout en bout au vert.

- **Robustesse du processus RDP face à un serveur hostile.** Bornage des
  allocations pilotables par le serveur, jusque-là sans plafond ou contournant
  celui existant : nombre et taille des surfaces EGFX, ResetGraphics, cache de
  surfaces (en octets, pas seulement en entrées), réassemblage du presse-papiers,
  nom du bureau VNC (ServerInit), longueur d'une correspondance ZGFX et indice de
  palette ZRLE/TRLE (portages `vendor/`). Un rectangle EGFX hors image ne fait
  plus paniquer le sidecar (bornage à l'image). Un fichier spécial (FIFO) ou un
  motif DOS récursif dans le lecteur partagé ne fige plus son fil.
- **Sécurité.** Le durcissement WebKit retire aussi `WEBKIT_INSPECTOR_HTTP_SERVER` ;
  le canal d'agent ouvert le temps d'une commande est bien refermé ; un fichier
  d'empreintes illisible n'est plus traité comme « aucun serveur connu » (fin de
  TOFU silencieuse) et sa mise à jour est atomique ; `set_readonly(false)` ne rend
  plus un fichier accessible en écriture à tous les comptes ; le presse-papiers du
  poste ne part au bureau distant (RDP et VNC) que sur un geste.
- **Justesse.** Import : une même clé `.ppk` partagée par plusieurs sessions est
  convertie une fois et rattachée à tous ; un bureau MobaXterm sans utilisateur ne
  fait plus échouer l'import ni le dupliquer. Trousseau : modifier ou supprimer un
  alias ne déplace ni n'oublie plus le secret d'un autre alias visant le même
  compte. SFTP : téléchargement et envoi ne remplacent plus un fichier existant
  sans prévenir ; une reprise ne promeut plus un `.part` tronqué. La configuration
  applique les valeurs par défaut d'un bloc `Host *` comme `ssh`, et une réécriture
  ne mange plus le commentaire du bloc suivant. La sonde de santé borne sa
  résolution DNS.
- **Interface et accessibilité.** Le panneau SFTP est pilotable au clavier
  (flèches, Entrée, Maj+F10) ; le focus est visible sur les interrupteurs
  segmentés ; le thème clair corrige les couleurs des messages de modale ; la
  bascule de langue met à jour les libellés restés figés ; la perte de focus
  relâche les touches maintenues côté distant ; le glisser-déposer d'un hôte sur
  lui-même ne le renvoie plus à la racine. Un échec de tunnel, une clé i18n
  manquante et un diagnostic RDP effacé trop tôt sont désormais montrés.
- **Chaîne d'intégration et tests.** L'échec de Vitest en CI n'est plus masqué
  (pipefail) ; le corpus de fuzz est conservé et rejoué ; le stockage web est
  remis à zéro entre fichiers E2E ; plusieurs scénarios (palette, enregistrement,
  visuel) et tests unitaires (TOFU RDP, jeton du canal local, canal d'agent
  refusé) ne peuvent plus passer à tort. La redirection d'agent tente Pageant sous
  Windows ; `puttygen` ne fait plus clignoter de fenêtre ; le manifeste Flathub
  ouvre le son et les périphériques série.

### Vague des constats bas (audit des 7-8 septembre 2026)

Cent-neuf constats de sévérité basse, corrigés par voie, chacun avec le test ou
le contrôle reproductible qui l'aurait vu ; check.sh et la suite bout en bout au
vert. Pour l'essentiel : finitions d'accessibilité et d'ergonomie, cohérence de
la documentation, hygiène des tests, petits écarts de plateforme.

- **Accessibilité et ergonomie.** Rôles et libellés ARIA de la palette et des
  interrupteurs segmentés ; vérification des mises à jour atteignable au clavier ;
  contrastes du thème clair ; messages d'erreur rendus visibles ; menus au
  clavier sans fuite d'écouteur ; diagnostic Windows qui reconnaît Pageant.
- **Cohérence de la documentation, rendue vérifiable.** Une quarantaine de
  contrôles reproductibles ajoutés (`scripts/tests/`) et branchés dans check.sh :
  compteurs de scénarios et de couverture accordés entre la feuille de route, les
  README (français et anglais, même structure), `docs/qualite.md`, `CONTRIBUTING`
  et `e2e/README` ; versions cohérentes dans tous les manifestes ; justifications
  des exceptions d'audit ; permissions Flathub ; emplacements de version au
  release. Le README anglais porte désormais la même section Documentation.
- **Hygiène des tests.** Plusieurs tests rendus discriminants ou isolés : un test
  « en parallèle » qui ne l'était pas, un `known_hosts` partagé réécrit pendant
  que d'autres tests y apprennent, un dernier utilisateur porté par serveur plutôt
  qu'en global, l'absence de fichier temporaire observée pendant le transfert et
  non après coup, un garde de lisibilité qui n'exerçait pas sa fonction.
- **Outillage.** `fuzz.sh` montre la fin du journal quand la compilation échoue ;
  le tableau des cibles du README de fuzz se rend en entier ; divers scripts de
  la chaîne durcis (sortie par identifiant, mot de passe RDP par l'entrée
  standard, détachement des conteneurs du parc).

Compteurs de tests à jour : 623 Rust, 614 dans les paquets portés, 273 front,
74 scénarios bout en bout — 1584 au total.

## [0.9.2] - 2026-09-06

- **Un fichier offert au bureau distant juste après en avoir reçu un n'échoue
  plus.** Le canal du presse-papiers met quelques PDU à revenir à l'état prêt
  après un collage ; une offre déposée dans cet intervalle était refusée
  (« clipboard channel is not in Ready state »), vu en intégration continue
  sur le scénario des fichiers RDP. L'offre attend désormais le canal, jusqu'à
  trois secondes, et l'accusé part quand elle est annoncée ; passé le délai,
  l'erreur est dite.
- **La couverture mesurée sur ce que les tests exercent vraiment.** Le relevé
  ne comptait que les tests unitaires : les commandes Tauri et la boucle du
  processus RDP, que seule la suite bout en bout traverse, valaient zéro, et
  l'espace de travail affichait 76 % pour un cœur à 91 %. `scripts/couverture.sh`
  construit l'application et le processus RDP instrumentés, joue les tests
  unitaires puis la suite dessus, et fusionne : 84 % de l'espace de travail
  (interface 48 → 70 %), 81 % du processus RDP (71 → 81 %). Les deux `main`
  réécrivent leur profil chaque seconde sous `cfg(coverage)`, parce que le
  pilote WebDriver tue l'application sans sortie propre ; ce cfg n'existe que
  sous cargo-llvm-cov. Le workflow qualité joue ce script et mesure aussi le
  front.
- **Deux trous de la suite bout en bout comblés, trouvés par la mesure.** Rien
  ne générait de clé SSH depuis la fenêtre « Mes clés SSH », et le scénario des
  tunnels ne faisait qu'en créer la définition : un tunnel est désormais
  réellement ouvert vers le sshd du harnais, le port local sert la bannière
  SSH, le trafic est compté, puis il s'arrête. Le front gagne neuf tests
  (réglages sous stockage refusé, son du bureau, politique de lecture du
  lecteur audio) : ses modules de logique pure passent de 84 à 99 %.
- **Avash est sur winget.** `winget install AdrienCros.Avash` installe la
  0.9.1 : la première soumission au dépôt communautaire de Microsoft, mise à
  jour sur place de la 0.7.2 à la 0.9.1 pendant qu'elle attendait, a été
  validée (installation réelle comprise) puis approuvée par un modérateur le
  5 septembre 2026. Les README et le site le disent, avec le badge de version
  winget.

## [0.9.1] - 2026-09-05

- **Le lecteur partagé fonctionne contre un vrai Windows 11.** Éprouvé contre
  le serveur de test et xfreerdp, il n'apparaissait jamais sur un Windows 11
  du parc : à la Server Client ID Confirm d'un serveur de version 1.13, le
  paquet `ironrdp-rdpdr` n'annonçait que les cartes à puce et, sans carte,
  n'envoyait rien, alors que Windows attend une Client Device List Announce,
  même vide, avant d'émettre la Server User Logged On qui déclenche l'annonce
  des lecteurs (mstsc et FreeRDP l'envoient toujours, MS-RDPEFS 2.2.2.9).
  Le paquet est porté dans `rdp-sidecar/vendor/ironrdp-rdpdr` avec ce seul
  changement et deux tests. Rejoué contre un Windows 11 du parc, traces du
  canal à l'appui : le serveur envoie sa Server User Logged On, puis ouvre le
  lecteur et interroge son volume. Un poste dont la session était déjà
  ouverte n'émet pas de Server User Logged On et le lecteur n'y apparaît pas
  tant qu'une ouverture de session ne survient pas, ce qui est le
  comportement de Windows, pas un défaut d'avash.
- **Le lot de provenance joint à chaque release.** L'attestation Sigstore
  vivait dans l'API de GitHub seulement ; son lot est désormais aussi un
  fichier de la release (`avash-vX.Y.Z.intoto.jsonl`), vérifiable hors ligne,
  et reconnu par le Scorecard de l'OpenSSF, qui ne voyait aucune provenance.
- **Documentation à jour de la 0.9.0** : les README et le site disent le
  lecteur partagé, le son et VeNCrypt, la section Sécurité les gardes qui
  vont avec ; `CONTRIBUTING.md` décrit la suite Windows complète ; les
  descriptions et sujets des dépôts GitHub et GitLab nomment VNC et le port
  série ; deux badges de plus, couverture et mutants, suivent le relevé du
  workflow qualité.

## [0.9.0] - 2026-09-05

- **Démarrage plus court : xterm.js chargé à part.** Deux repères de mesure
  ont montré que l'exécution des modules au démarrage (303 ms de médiane)
  tenait presque entière dans la lecture et la compilation du paquet
  (283 ms), l'évaluation (13 ms) et l'initialisation d'avash (7 ms) n'y
  étant pour rien. xterm.js et ses extensions, la moitié du paquet, sont
  désormais chargés par imports dynamiques (`web/xterm-charge.ts`), à
  l'oisiveté juste après l'accueil ou au premier terminal : le paquet
  principal passe de 666 à 172 Ko, DOMContentLoaded de 323 à 205 ms de
  médiane, le premier contenu peint de 190 à 152 ms, la latence à la frappe
  inchangée (mesures dans `docs/feuille-de-route.md`, axe 3).
- **Sous `AVASH_HOME`, les téléchargements restent sous ce toit.** Le dossier
  de réception (panneau SFTP, fichiers reçus d'un bureau RDP) était celui du
  système même quand la variable isolait le reste : sous Windows, où
  `dirs::download_dir()` l'ignore, un bac à sable de test écrivait dans le
  vrai dossier Téléchargements de l'utilisateur. Le sous-dossier des
  téléchargements du foyer est pris s'il existe, le foyer sinon ; un test
  d'intégration et un test du processus le vérifient.
- **La suite bout en bout complète tourne sous Windows.** Quatre passages
  instrumentés pour trouver que l'action « doubleClick » du protocole
  n'atteint jamais le DOM par le serveur WebDriver embarqué : toute session
  ouverte par double-clic sur un hôte restait « jamais live » sans qu'un seul
  appel n'atteigne le cœur. Les scénarios ouvrent un hôte par une aide qui
  émet l'événement à la main sur ce chemin ; de même pour la frappe dans un
  terminal, le serveur ne synthétisant que keydown et keyup quand xterm.js
  prend les caractères sur l'événement `input` de son textarea ; le chemin
  d'un enregistrement n'est plus présumé commencer par `/` ; le scénario de
  réouverture des
  onglets, qui recharge la page, se saute sur ce chemin (le rechargement
  coupe le pilotage embarqué) ; `waitForPort` attend jusqu'à quinze
  secondes, dépassé une fois en suite complète. Le job `e2e-windows` de la
  chaîne joue désormais cette suite complète à chaque poussée (sshd
  d'OpenSSH Server, serveurs RDP et VNC de test construits sur place), au
  lieu des seuls scénarios sans serveur ; le workflow d'essai qui a servi
  aux sept passages est retiré.
- **Miroir GitLab : le second double-clic sur un hôte.** Dans le scénario de
  la vue partagée, le second double-clic suivait immédiatement le premier
  « live », pendant que la barre latérale se reconstruisait (le voyant de la
  ligne) ; la référence était caduque et le double-clic tombait dans le vide
  sans erreur sous WebKitWebDriver. L'aide qui ouvre un hôte attend que la
  même ligne soit rendue deux fois de suite avant de cliquer.
- **Chaîne : références visuelles renouvelées** (la palette a trois entrées
  de plus : son, partage, diagnostic) ; le workflow qualité ne combinait plus
  `--in-place` et `--jobs`, que cargo-mutants refuse ensemble.
- **Un dossier du poste comme lecteur du bureau distant (redirection de
  lecteur, MS-RDPEFS).** La fiche d'un bureau RDP et la connexion directe
  prennent un « dossier partagé » (champ ou sélecteur du système) ; le
  processus RDP annonce alors le canal `rdpdr` avec un lecteur « Avash »,
  que le distant voit comme un disque réseau : l'explorateur y lit, écrit,
  crée, renomme et supprime, et n'importe quel programme distant y ouvre un
  fichier. Le serveur pilote tout par des requêtes d'entrée-sortie (ouvrir,
  lire, écrire, énumérer, informations de fichier et de volume, disposition,
  renommage, verrous) ; `rdp-sidecar/src/disque.rs` y répond depuis un fil
  dédié, hors de la boucle de session, par `completion_id`. Chaque chemin
  venu du serveur est ramené sous la racine partagée avant toute ouverture
  (`..` refusé, parent résolu liens compris et tenu sous la racine, lien en
  dernier composant non suivi) : un serveur hostile ne sort pas du dossier.
  Le volume se présente en NTFS distant (pas FAT32, dont l'explorateur
  refuserait les fichiers de plus de quatre gigaoctets), avec l'espace réel
  du disque du poste. MS-RDPEFS exige que `rdpdr` soit annoncé avec `rdpsnd`
  : le son coupé, un canal audio muet (aucun format, pas de drapeau ALIVE)
  reste annoncé pour que le lecteur réponde. Huit tests dans le processus
  (confinement, aller-retour créer-écrire-relire, énumération par motif
  DOS, suppression et renommage, volume, réponse par le fil, motif, dates)
  et deux dans l'interface (dossier absent refusé avant tout lancement, drapeaux du processus). Le
  serveur de test gagne son côté serveur RDPDR (`test-rdp-server/src/rdpdr/`
  : annonce 1.12, capacités, `UserLoggedOn`, puis un scénario fixe qui lit
  le volume, énumère, lit `bonjour.txt` et écrit `ecrit.txt`, une ligne par
  étape sur sa sortie), sur un ironrdp-server porté dans
  `test-rdp-server/vendor/` avec un point d'attache de canal statique que
  le paquet n'offre pas ; 27 tests (décodeurs écrits à la main, automate,
  dialogue complet avec le canal client du paquet), éprouvé aussi contre
  xfreerdp 3.31. Deux scénarios bout en bout : par le formulaire, puis le
  processus seul avec le son coupé.
- **VNC chiffré : VeNCrypt, avec le certificat épinglé.** Quand le serveur
  offre le type de sécurité VeNCrypt, le client porté le choisit, négocie la
  version 0.2 et un sous-type X.509 (`X509Vnc` d'abord, `X509None` sinon ;
  les sous-types TLS anonymes, sans certificat, sont refusés parce qu'ils ne
  prouvent pas à qui l'on parle), rend le flux au processus qui monte TLS
  (`rdp-sidecar/src/vnc_tls.rs`, le même rustls que le RDP), puis
  s'authentifie sous TLS. Le certificat n'est pas jugé par une autorité mais
  épinglé comme en RDP : clé publique mémorisée au premier contact sous
  `vnc:<hôte>:<port>` dans `rdp_known_hosts`, et un changement refuse la
  connexion avant que le mot de passe ne parte, empreintes à l'appui. Sans
  VeNCrypt, l'authentification VNC classique en clair reste ce qu'elle était
  ; le formulaire le dit. Le serveur VNC de test gagne un terminateur
  VeNCrypt (`--tls-port`, `--cert`, `--key`) qui mène la poignée de main et
  TLS puis relie le client au serveur RFB en clair ; deux scénarios bout en
  bout : la connexion chiffrée (type 19, X509Vnc, TLS, pixels, empreinte
  épinglée) et le refus d'un certificat qui change, raison affichée. Au
  passage, l'incrustation « connexion fermée » rend entière une erreur du
  processus sur plusieurs lignes : elle n'en montrait que la dernière, et un
  certificat changé se résumait à « retirez la ligne de rdp_known_hosts ».
- **Le son du bureau distant.** Le processus RDP annonce le canal `rdpsnd`
  (MS-RDPEA) avec du PCM 16 bits seulement (44,1 et 48 kHz, stéréo et mono)
  et relaie chaque bloc d'ondes à l'interface (message `[20]`, cadence et
  canaux en tête, un mégaoctet au plus par bloc), qui le joue par WebAudio
  bout à bout sur un curseur de temps, avec le volume que le serveur demande
  (`[21]`). Aucun périphérique audio ni bibliothèque native dans le
  processus : rien à embarquer dans l'AppImage, rien à réclamer au bac à
  sable Flatpak, et pas de codec à faire décoder à un serveur hostile. La
  palette coupe ou rétablit le son pour les prochaines connexions (le canal
  n'est alors pas annoncé, `--sans-son`). Trois tests dans le processus
  (formats, message, relais), trois en Vitest (en-tête, désentrelacement,
  gain), et un scénario bout en bout qui pilote le processus contre le
  serveur de test, lequel joue un la 440 Hz : PCM 44,1 kHz stéréo relayé en
  temps réel, pas du silence, et rien avec `--sans-son`.
- **Un onglet fermé laissait son conteneur.** `closeSession` demandait le
  conteneur du terminal après l'avoir disposé, quand xterm avait déjà
  détaché son élément : chaque onglet de terminal fermé laissait un
  conteneur vide dans la zone centrale. Le conteneur se retient avant.
  Vu en écrivant le scénario de la vue partagée, qui compte les conteneurs.
- **Test d'annulation d'un téléchargement rendu déterministe.** Sur
  l'exécuteur macOS de la chaîne, le transfert de 400 Kio finissait avant
  que la boucle de progression n'ait posé le drapeau d'annulation : Ok au
  lieu de « annulé ». Le fichier passe à 8 Mio (seize blocs par bande, le
  drapeau est vu), et la propriété « la reprise ne relit pas les bandes que
  la carte dit faites » a son propre test, sur une carte posée à la main.
- **Publication : un seul motif pour les signatures.** Le workflow Release
  listait `*.app.tar.gz.sig` en plus de `*.sig` : la signature macOS partait
  deux fois, et la seconde copie, en écrasement, tombait sur un fichier que la
  première venait de remplacer (« Not Found »). La 0.8.0 est restée en
  brouillon sans cette signature, terminée à la main (signature reprise de
  l'artefact du même run, empreintes, manifeste et attestations vérifiés,
  puis publication). Le motif en double est retiré.
- **Port série.** « Connexion directe » gagne un mode Série : le port (ceux
  du poste sont proposés, un chemin se tape aussi) et la vitesse, 8 bits sans
  parité ni contrôle de flux, le réglage des consoles de commutateurs, de
  routeurs et de cartes. La session vit dans un onglet de terminal comme une
  session SSH (mêmes canaux, même pump, enregistrement asciicast compris),
  sans SFTP ni sonde d'OS. Deux fils bloquants lisent et écrivent le port
  (`serialport`, sans libudev) ; fermer l'onglet ferme le port. Testé sur un
  pseudo-terminal (`openpty`) dans le cœur, et de bout en bout sur un
  pseudo-terminal tenu par `socat` qui renvoie ce qu'il reçoit ; le chemin
  doit ressembler à un port (`/dev/…`, `COMn`), pas à un fichier quelconque.
- **Vue partagée.** `Ctrl+Maj+E` (le raccourci de Terminator, ou la palette) met l'onglet actif et le
  suivant côte à côte, chacun dans son volet ; un terminal SSH et un bureau
  RDP ou VNC se partagent l'écran de la même façon. L'onglet actif est celui
  des deux qui a le clavier ; cliquer un onglet qui n'est dans aucun volet le
  met à la place de l'actif ; fermer l'un des deux referme le partage. Les
  terminaux se réajustent à leur volet, et un bureau distant affiché dans un
  volet se redimensionne à sa taille (le processus n'envoie d'images qu'aux
  bureaux visibles, comme avant). Ce que la zone centrale montre passe
  maintenant par un seul endroit (`web/vue-partagee.ts`) au lieu de quatre
  boucles qui se recopiaient. Scénario bout en bout sur deux sessions SSH.
- **Les onglets de la dernière fois se rouvrent.** À chaque ouverture ou
  fermeture d'onglet, la liste de ce qui est ouvert (alias SSH, bureaux RDP
  et VNC enregistrés ; jamais une connexion directe, qui n'a ni configuration
  ni mot de passe rejouable) est écrite dans le répertoire de configuration
  (`onglets.json`, 32 entrées au plus). Au lancement suivant, l'accueil dit
  « La dernière fois, N onglets étaient ouverts » et propose de les rouvrir,
  dans l'ordre ; « Ignorer » efface la mémoire. Proposé, jamais imposé : un
  onglet SSH rouvert peut demander un mot de passe. Un hôte supprimé depuis
  n'est pas compté. Écrit à chaque changement plutôt qu'à la fermeture,
  parce que WebKitGTK ne laisse pas toujours le temps d'un `beforeunload`.
  Deux tests Rust (aller-retour, fichier cassé et liste trop longue), deux
  tests Vitest (ce qui est retenu, ce qui est proposé) et un scénario bout en
  bout qui recharge le front sur le sshd local.
- **« Exporter un diagnostic… »** dans la palette : l'utilisateur choisit un
  fichier, le cœur y écrit (en 0600, d'un seul tenant) ce qu'un ticket a
  besoin de savoir : version, moteur web, système et session graphique,
  emballage (AppImage, Flatpak…), chemin du processus de bureau distant,
  réponse du trousseau et de l'agent SSH, variables d'environnement suivies,
  la configuration en nombre (hôtes, dossiers, rebonds, clés ; bureaux RDP et
  VNC ; tunnels) et les dernières lignes du processus de chaque session de
  bureau distant ouverte. Jamais un mot de passe ni un nom d'hôte de
  `~/.ssh/config` ; l'en-tête rappelle que les journaux peuvent citer
  l'adresse d'un serveur. Le trousseau est sondé sur une entrée qui n'existe
  pas : « mot de passe redemandé à chaque fois » vient presque toujours d'un
  trousseau absent, que l'application masque à dessein le reste du temps.
  Quatre tests (texte, collecte sans recopier les hôtes, écriture 0600 et
  refus d'un chemin relatif) et un scénario bout en bout sur la commande.

## [0.8.0] - 2026-09-04

- **Paquets `.deb` et `.rpm`, et nomenclature logicielle.** Chaque release
  porte, à côté de l'AppImage, un paquet Debian (Debian 12, Ubuntu 22.04 et
  suivants) et un paquet RPM (Fedora, openSUSE) qui s'installent par le
  gestionnaire de paquets et dépendent du WebKitGTK et du GTK du système ;
  tous deux ont été installés et lancés dans des conteneurs Ubuntu et Fedora
  avant d'être annoncés. Un SBOM au format SPDX 2.3 (les bibliothèques
  exactes de l'espace de travail, du processus RDP et du front, sans les
  arbres de test) est joint et attesté par Sigstore, lié aux binaires. Le
  README ne parle plus de « binaires reproductibles » : la construction ne
  l'est pas (SECURITY.md le disait déjà), elle est attestée.
- **Un site.** La vitrine d'Avash est sur https://adrienavalon.github.io/avash/
  (et `/en/`) : ce que fait l'application, pourquoi elle est sûre, comment
  elle est éprouvée, et les fichiers de la dernière version par système,
  lus sur l'API GitHub avec des liens statiques en repli. Une page HTML par
  langue, une feuille de style, aucun service tiers ; publiée par le
  workflow `pages.yml` à chaque changement de `site/` ou des captures.
- **Dépendances.** La suite bout en bout n'embarque plus `extract-zip`
  (GHSA-jmr9-qjv8-65gv, traversée de chemin par lien symbolique, sans
  version corrigée) : `@puppeteer/browsers` est forcé en version 3, qui
  l'a remplacé par `modern-tar` ; WebdriverIO ne s'en sert que pour
  installer un pilote de navigateur, ce que la suite ne fait jamais.
  L'avis RUSTSEC-2024-0429 sur `glib` 0.18, imposé par la pile GTK 3 de
  Tauri et déjà justifié dans `deny.toml`, est clos côté Dependabot avec la
  même raison.
- **Flathub.** Le manifeste `packaging/flathub/io.github.AdrienAvalon.avash.yml`
  construit Avash hors ligne dans le bac à sable de flatpak-builder (runtime
  GNOME 49, Rust stable et Node 22 du SDK, sources cargo et npm figées par
  `scripts/flathub-sources.sh`), avec les droits que le métier impose et
  pas plus : réseau, agent SSH, trousseau, dossier personnel. Construit,
  installé et lancé sur le poste avant d'être soumis ; l'identifiant suit le
  dépôt GitHub, l'application gardant `dev.avash.app` pour GTK et D-Bus.
- **Le panneau SFTP transfère des dossiers entiers, reprend, envoie en
  bandes, empile et copie d'un hôte à l'autre.** Télécharger ou déposer un
  dossier le transfère avec son arborescence (sous-dossiers vides compris),
  fichier par fichier. Un transfert annulé (bouton sur sa ligne) ou coupé
  garde ce qui est fait : une carte de reprise à côté du `.part` (ou du
  fichier local, pour un envoi) note les bandes complètes, et relancer le
  même transfert ne redemande que le reste, si le fichier n'a pas changé
  entre-temps (taille et date) ; un envoi reprend au dernier point de contrôle
  vidé (tous les 4 Mio). L'envoi en bandes parallèles a été écrit, mesuré
  contre un `internal-sftp` d'OpenSSH, et **refusé** : la bibliothèque
  pipeline déjà huit écritures, et huit descripteurs en parallèle étaient
  quatre fois plus lents en réseau local pour 1,2 × à 40 ms d'aller-retour
  (les chiffres sont dans la feuille de route). Un serveur qui nomme une
  entrée « ../x » ou « a/b » dans un dossier parcouru est refusé : rien ne
  s'écrit hors du dossier de réception ni hors du dossier cible d'un relais
  (relevé par la revue de sécurité du commit, avec le test qui le joue). Les transferts vont dans une file, trois à
  la fois, chacun avec sa ligne, sa progression, sa vitesse et son bouton
  d'annulation. « Copier vers un autre hôte… » dans le menu d'un fichier ou
  d'un dossier le copie vers un autre onglet SSH : par défaut les octets
  traversent le poste sans y être écrits (relais par bandes, un descripteur
  de lecture ici, un d'écriture là-bas) ; en cochant « copie directe »,
  l'hôte source envoie lui-même par `scp`, avec l'agent SSH du poste prêté
  le temps de la commande et refusé à tout autre moment. Le serveur SFTP de
  test gagne un système de fichiers en mémoire ; six tests d'intégration
  jouent le dossier récursif dans les deux sens, la reprise après annulation
  (les bandes faites ne sont pas relues, le fichier repris est identique), le
  relais entre deux serveurs et l'annulation ; le scénario bout en bout
  télécharge un dossier et copie un fichier d'un onglet à l'autre contre le
  vrai sshd.
- **Des fichiers par le presse-papiers RDP, dans les deux sens.** Quand le
  bureau distant copie des fichiers, Avash n'en demande que la liste (noms,
  tailles) et la montre dans une pastille sous le bureau ; un clic, une
  confirmation qui dit combien, quelle taille et où, et les fichiers
  arrivent dans le dossier des téléchargements, par morceaux d'un mégaoctet,
  quatre en vol, dans un `.part` promu une fois complet, sans jamais écraser
  un fichier existant (« (2) »). Dans l'autre sens, des fichiers déposés sur
  le bureau (ou choisis par la palette, « Envoyer des fichiers au bureau
  distant… ») lui sont offerts : ils se collent dans son Explorateur, les
  dossiers avec leur arborescence, et le poste sert les octets demandés, y
  compris sur la copie verrouillée par le distant si le presse-papiers change
  entre-temps. Le protocole est celui de mstsc (`FileGroupDescriptorW`,
  flux `FileContentsRequest`, verrous), porté par IronRDP ; le processus
  d'Avash tient le découpage et l'écriture (`rdp-sidecar/src/fichiers.rs`,
  neuf tests, dont l'écriture dans le désordre, le refus d'un fichier, la
  réponse courte et le parcours des dossiers). Le serveur RDP de test offre
  un fichier et reçoit ceux du client ; le scénario bout en bout compare les
  octets d'un fichier de 2,5 Mo dans un sens et de 300 Ko dans l'autre. Les
  chemins reçus sont assainis par IronRDP (ni absolu, ni `..`), et le contenu
  n'est jamais téléchargé sans accord.
- **VNC.** Avash ouvre les bureaux VNC (RFB 3.8, authentification VNC
  classique, ZRLE, CopyRect, Raw, taille de bureau suivie) par le même
  processus, le même canal local et le même canvas que le RDP : « Connexion
  directe » et le formulaire d'un bureau enregistré ont un protocole, VNC met
  le port à 5900 et rend l'utilisateur facultatif, le mot de passe va dans le
  trousseau sous un compte `vnc:`. Le clavier voyage en keysyms X11 (le
  caractère obtenu, « a » sur un AZERTY comme sur un QWERTY, message `[14]`)
  là où le RDP transporte la touche physique ; un cran de molette est un
  bouton virtuel ; le presse-papiers passe dans les deux sens (Latin-1, ce que
  le protocole classique sait faire). Le client est `vnc-rs`, copié dans
  `rdp-sidecar/vendor/` avec ce qu'une relecture a rendu nécessaire avant de
  l'embarquer : toute allocation dictée par le serveur bornée à 8192 × 8192
  pixels, un `transmute` sur le résultat d'authentification et deux paniques
  remplacés par des erreurs, la file des événements détachée du verrou du
  client (une frappe ne pouvait pas partir tant qu'aucune image n'arrivait),
  un refus sans raison qui s'affichait « unexpected end of file », le
  presse-papiers en Latin-1 au lieu d'UTF-8 doublé ; le flux entier d'un
  serveur hostile a sa cible cargo-fuzz. Un serveur VNC de test
  (`test-vnc-server/`, rustvncserver, ZRLE) sert une image connue et réagit
  aux entrées ; le scénario bout en bout mesure les pixels : rouge et bleu au
  départ, un carré magenta là où l'on clique, tout vert après « g », le
  keysym 0xe9 reçu pour « é », et un mauvais mot de passe refusé avec sa
  raison. VNC ne chiffre rien : le formulaire le dit, et `SECURITY.md`
  recommande un tunnel SSH hors du réseau local.
- **Avash se soumet à winget.** `scripts/winget-manifeste.sh <version>` écrit
  les quatre manifestes du paquet `AdrienCros.Avash` (version, installeur
  NSIS par utilisateur avec sa clé de désinstallation, locales en-US et
  fr-FR) depuis la release GitHub et son `SHA256SUMS` ; ceux de la 0.7.2
  sont dans `packaging/winget/` et soumis à `microsoft/winget-pkgs` depuis
  le fork du mainteneur, par l'API, sans cloner le dépôt. La procédure, et
  l'automatisation possible depuis le workflow Release, sont dans
  `RELEASE.md`.
- **Le front est mesuré, sur la vraie application.** `scripts/mesures-front.sh`
  lance le harnais bout en bout et relève, machine au repos, le démarrage
  (189 ms d'exécution des modules JavaScript en médiane, 101 ms avant le
  premier contenu peint) et la latence à la frappe sur le sshd local (11 ms
  jusqu'à l'écho, 18 ms jusqu'à l'image suivante, médianes sur quarante
  touches). La feuille de route reprend ces chiffres : le cap de 16 ms à la
  frappe est tenu ; le découpage du paquet front attend une mesure qui
  sépare la compilation de xterm.js de l'initialisation d'avash.
- **Arch Linux, macOS et les logithèques : les paquets sont prêts.** Un
  `PKGBUILD` (`packaging/aur/avash/`) construit Avash depuis l'archive de la
  version publiée, front, processus RDP et application, à jeu de dépendances
  figé, et installe binaires, icônes, entrée de menu et métadonnées ; éprouvé
  sur le poste par `makepkg` puis en installant le paquet. Un cask Homebrew
  (`packaging/homebrew/avash.rb`, image disque et empreinte de la release,
  `livecheck`) attend un Mac pour être essayé puis soumis. Un fichier
  AppStream (`packaging/dev.avash.app.metainfo.xml`, validé par
  `appstreamcli`) décrit l'application aux logithèques et prépare Flathub. La
  publication sur l'AUR demande le compte du mainteneur ; les étapes sont dans
  `RELEASE.md`.
- **Les correctifs du décodeur RDP remontent à IronRDP.** Le drapeau de
  différence des tuiles progressives et la continuité du lecteur SRL sont déjà
  corrigés sur la branche principale d'IronRDP ; la palette RLEX à une seule
  couleur ne l'était pas (l'octet compacté était pris pour une longueur), la
  correction est proposée en amont avec son test
  ([Devolutions/IronRDP#1903](https://github.com/Devolutions/IronRDP/pull/1903)).
  Les copies portées dans `rdp-sidecar/vendor/` restent en place tant que la
  version publiée ne les contient pas.
- **Chaîne d'approvisionnement : l'image de la chaîne GitLab est épinglée et
  Node y est installé sans rien exécuter de téléchargé.** Le Scorecard de
  l'OpenSSF, désormais affiché sur le README, relevait deux choses dans
  `ci/Dockerfile` : une image de base sur une étiquette mobile
  (`rust:1-bookworm`) et le script d'installation de NodeSource téléchargé
  puis exécuté. L'image est fixée par empreinte, Dependabot (écosystème
  docker) propose la suivante ; Node 22 vient de l'archive officielle,
  vérifiée par sa somme publiée, essayée dans un conteneur jetable avant
  d'être confiée à la chaîne. Le paquet `wnaf`, retiré du registre dans sa
  version 0.14.0 (dépendance de russh par p256), passe en 0.14.1 dans les
  deux arbres. Les autres avis que le Scorecard compte, la famille GTK 3
  non maintenue qu'embarque Tauri sous Linux et l'attaque Marvin sur `rsa`
  via russh, n'ont pas de correctif en amont.
- **Le dépôt se présente comme les projets qu'on adopte.** README refondu
  sur le modèle des dépôts les plus suivis : accroche, badges réels (version,
  téléchargements, chaînes, Scorecard de l'OpenSSF, licence), une vraie
  capture en tête, une grille de fonctionnalités, l'installation par système
  avec la vérification des fichiers, un tableau face à PuTTY, MobaXterm,
  Remmina et Termius, et la qualité résumée en un tableau dont le détail (ce
  que chaque dispositif a trouvé) part dans `docs/qualite.md`. Une version
  anglaise, `README.en.md`, avec un sélecteur de langue en tête des deux. Les
  captures (`docs/captures/`) sont prises sur l'application réelle par le
  harnais bout en bout, bac à sable semé d'hôtes plausibles, session SSH
  ouverte sur le sshd local, bureau Windows du parc ; `scripts/captures-
  readme.sh` les régénère, mot de passe lu dans le trousseau. Une image
  d'aperçu social (1280 × 640) attend d'être déposée dans les réglages
  GitHub. Côté dépôt : description accentuée, vingt sujets, page d'accueil
  vers la dernière version, discussions ouvertes, gabarits d'issue (défaut,
  proposition, faille redirigée vers la divulgation privée) et de PR, code
  de conduite. Les notes de chaque release reprennent désormais la section
  du CHANGELOG de la version, avec les commandes de vérification ; une
  section absente fait échouer la publication plutôt que de publier sans un
  mot. Puis, sur les deux plateformes : une démonstration animée en tête
  (WebP de onze secondes et cent trente kilooctets, accueil, terminal SSH,
  connexion directe, bureau Windows, montée par le même harnais), un schéma
  d'architecture Mermaid rendu nativement par GitHub et GitLab, un
  « premier lancement en trois gestes », et, côté GitLab, trois badges de
  projet (pipeline, version, licence) posés par l'API ; le rendu GitLab a
  été contrôlé par son API markdown (blocs centrés, largeurs d'images,
  tableaux et badges conservés).

## [0.7.2] - 2026-09-04

- **La suite bout en bout relance son pilote s'il meurt en route.** Chaîne
  GitLab #3382 du 2026-09-04 : au milieu de la suite, WebKitWebDriver, le
  pilote natif que `tauri-driver` enchaîne, s'est éteint (« connection
  closed » puis « Connection refused ») et les deux derniers fichiers sur
  vingt-six ont échoué, alors que les trois exécutions précédentes passaient
  tout. Rien ne le relançait. Avant chaque fichier, la configuration vérifie
  que le pilote répond et, sinon, relance `tauri-driver` sur un port natif
  neuf. Essayé en tuant le natif à la main : la relance répond en moins de
  deux secondes ; la suite locale passe ensuite ses dix-sept fichiers sans
  serveur RDP.
- **Un serveur ne peut plus faire allouer n'importe quoi au canal graphique.**
  `CreateSurface` acceptait les côtés tels quels : 65535 × 65535 × 4 octets,
  dix-sept gigaoctets, et l'allocation tuait le processus, donc la session.
  La surface est bornée comme la résolution négociée (8192 de côté). Et
  `WireToSurface1` décodait une image aux dimensions annoncées avant tout
  rognage, ClearCodec en tête avec ses quatre plans NSCodec : une image qui ne
  tient pas dans sa surface est refusée avant décodage, comme chez FreeRDP.
  L'état des tuiles progressives, qui pèse trente-six kilooctets par tuile et
  couvre désormais les tuiles simples, n'est gardé que pour les tuiles de la
  surface, et son plafond passe de 4096 à celui d'une surface au maximum
  (16 384) : l'ancien refusait un écran 8K. Trois tests.
- **Le décodeur ClearCodec passe sous cargo-fuzz, et le fuzzing par mutation
  rejoue les cinq enregistrements.** Sixième cible dans `fuzz/`, deux images
  décodées à la suite par le même décodeur (caches compris), sept graines
  (NSCodec avec et sans sous-échantillonnage, RLEX à une et deux couleurs,
  brut, résiduel, glyphe mémorisé puis réutilisé) : 52 000 exécutions en une
  minute sans plantage. Le test de mutation du processus RDP inclut
  `windows-surfaces-successives` et `windows-clearcodec-nscodec`. Pour que
  cela reste supportable à chaque commit, les dépendances sont optimisées
  dans le profil de développement du processus RDP : sa suite passe de 224 s
  à 36 s. 101 tests dans le processus RDP, 1085 au total.
- **Une panne du registre npm ne fait plus tomber les chaînes.** Le
  2026-09-03, le job bout en bout de GitLab est tombé sur « 503 Service
  Unavailable » du point d'audit de registry.npmjs.org, après sept minutes
  d'attente, sans qu'aucune vulnérabilité soit en cause. Les six appels de
  `npm audit` (`check.sh`, GitHub, GitLab) passent par
  `scripts/npm-audit.sh`, qui réessaie trois fois, avec des délais de réseau
  bornés, quand le registre est indisponible, et jamais sur une faille. La
  panne ayant duré des heures le lendemain, les audits npm quittent les jobs
  de construction pour un job à eux dans chaque chaîne (`audit-npm` sur
  GitHub, `dependances` sur GitLab, avec l'audit cargo) : logés dans le job
  du front, dont dépendent la construction Rust et la suite bout en bout, ils
  sautaient tout le reste. Une panne ne rougit plus que ce job. Et pour la
  suite bout en bout seulement, dont les dépendances ne tournent que sur la
  machine de test, une panne du registre après trois essais est un
  avertissement, pas une erreur : le point d'audit a refusé sa requête de
  480 paquets pendant des heures, rougissant chaque PR Dependabot. Le
  front, périmètre de confiance réel, garde la porte fermée.
- **`SHA256SUMS` publié avec les seuls noms de fichiers.** Depuis la 0.7.0,
  chaque ligne portait le chemin du fichier dans la chaîne
  (`artefacts/avash-linux/target/…`) : `sha256sum -c SHA256SUMS` depuis le
  dossier de téléchargement, comme le README le promet, ne trouvait rien. Les
  prochaines versions écrivent le nom seul.

## [0.7.1] - 2026-09-04

- **Le processus RDP ne vide plus son image quand le chemin classique
  répète une taille que le canal graphique a déjà posée.** Deux chemins
  annoncent la même nouvelle taille l'un après l'autre, le canal graphique
  (`ResetGraphics`) puis le chemin classique (`DeactivateAll`) ; le second
  recréait l'image vide sans condition, ce qui pouvait jeter les premières
  trames de la nouvelle surface encore en attente d'accusé et, par la fusion
  des rectangles sales en boîtes englobantes, envoyer le noir de l'image
  vide à l'interface. Ce cas n'a pas été observé : le rectangle noir qui a
  motivé cette relecture, cru vu dans la barre des tâches d'un bureau
  imbriqué, s'est révélé à la mesure des pixels être un gris clair uniforme
  lu de travers sur une capture réduite (le message du commit `e2ef200`
  l'affirme à tort). Le durcissement reste : l'image n'est recréée que si la
  taille change, et repart alors de l'ancienne étirée, comme le canvas de
  l'interface. Trois tests (taille inchangée préservée, image étirée sans
  noir, réductions et tailles nulles). 98 tests dans le processus RDP, 1082
  au total.
- **Les carrés noirs d'un bureau Windows sont corrigés : le sous-codec
  NSCodec de ClearCodec manquait.** Reproduit sans réseau par le rejeu de
  l'enregistrement d'un avash Windows affichant `rdp-01`
  (`windows-clearcodec-nscodec`, sixième enregistrement de référence) : au
  PDU 249, les icônes de la barre des tâches (68×24 et 46×14) arrivent en
  ClearCodec, toute leur charge dans une région NSCodec, et IronRDP 0.9 les
  « décodait » sans erreur en laissant la région à zéro. Un rectangle noir,
  que `SurfaceToCache` emportait puis que `CacheToSurface` reposait à chaque
  redessin de la barre. Le paquet `ironrdp-graphics` rejoint les paquets
  portés avec un décodeur NSCodec écrit d'après FreeRDP (quatre plans, RLE,
  perte de couleur, YCoCg, sous-échantillonnage de la chroma). Dans la
  foulée, le parseur RLEX du paquet `ironrdp-pdu` porté lit la palette à une
  seule couleur comme FreeRDP et la spécification (un bit pour `stopIndex`,
  octet compacté conservé) : les coins unis de la barre des tâches (14×64,
  64×46) n'étaient plus refusés. Le journal du canal graphique décrit
  désormais aussi chaque image ClearCodec (couches, sous-codecs, glyphes),
  c'est lui qui a désigné NSCodec. L'enregistrement de référence
  `windows-egfx` avait le même rectangle noir dans sa barre des tâches, et
  son empreinte l'entérinait : elle change. 95 tests dans le processus RDP,
  585 dans les paquets portés, 1079 au total.
- **Les carrés gris et les blocs flous d'un bureau Windows vu à travers un
  avash Windows sont corrigés dans le décodeur.** Le magnétoscope, enregistré
  depuis l'avash Windows du contrôleur de domaine du parc pendant qu'il
  affichait `rdp-01`, rejoue le défaut sans réseau : `windows-surfaces-
  successives`, cinquième enregistrement de référence. Deux causes, toutes
  deux dans le codec RemoteFX Progressive, toutes deux tranchées en relisant
  FreeRDP, l'implémentation de référence. D'abord, quand Windows referme un
  contexte de codec et en rouvre un sur la même surface, ses premières
  tuiles sont « en différence » : elles ne portent que l'écart avec les
  coefficients déjà gardés, et le décodeur (comme IronRDP 0.9) les prenait
  pour des images complètes ; un coin de bureau inchangé devenait un carré
  gris uniforme, la dernière colonne de tuiles une bouillie de blocs. L'écart
  s'ajoute désormais à l'état, qui vit avec la surface et survit à
  `DeleteEncodingContext`. Ensuite, les paliers d'affinage (`upgrade`)
  repartaient du début des flux SRL et brut à chaque sous-bande, avec un
  décodeur SRL qui n'était pas celui de la spécification et un décalage qui
  oubliait le quantificateur de base : ils n'affinaient rien (netteté mesurée
  identique à la passe grossière) ou abîmaient. Le palier est réécrit d'après
  FreeRDP, un seul ruban par composante sur les dix bandes, LL3 en brut, et
  l'image gagne réellement en netteté (de 3,9 à 5,5 au laplacien sur
  l'enregistrement). Pour le diagnostic : `AVASH_RDP_JOURNAL_EGFX=1` fait
  décrire chaque commande du canal graphique, `--jusqu-a N` arrête le rejeu
  après N PDU pour bissecter en regardant les images, et le rejeu suit les
  redimensionnements (`ResetGraphics`). 94 tests dans le processus RDP, 880
  au total.
- **Plus de zones noires persistantes dans un bureau RDP affiché à travers
  une session RDP.** Reproduit sur un avash Windows 0.6.2 ouvert dans une
  session distante : dans son bureau `rdp-01`, le bouton OK de
  l'avertissement de connexion manquait, noir, jusqu'à ce que la souris le
  survole et que le serveur renvoie la zone — dans notre client comme dans
  FreeRDP, et notre décodeur, connecté au même serveur à la même
  résolution, l'affichait bien. La tuile se perdait donc dans WebView2 : le
  canvas 2D est une texture GPU, le GPU d'une session RDP est virtualisé, et
  chaque perte de contexte (une reconnexion suffit) efface la texture ;
  Chromium ne repeint ensuite que ce que le serveur renvoie. Le canvas est
  désormais logiciel (`willReadFrequently`), son bitmap vit en mémoire
  centrale et survit à tout : on ne fait que des `putImageData`, c'était le
  bon chemin de toute façon, sur toutes les plateformes. Un workflow
  « Essai Windows », déclenché à la main, construit l'installeur sans rien
  publier, pour éprouver un correctif sur une vraie machine avant la
  version.
- **Le magnétoscope s'enregistre depuis l'application, et se rejoue en image.**
  Des carrés noirs persistants sont signalés dans la fenêtre d'un avash
  Windows vu à travers une session RDP depuis un avash Linux, malgré le
  correctif de la 0.6.1. Pour trancher entre notre décodage et le rendu
  distant, il fallait le flux : `AVASH_RDP_ENREGISTRER=<fichier>` dans
  l'environnement d'avash fait enregistrer la session par le processus RDP
  (l'interface ne passait pas `--enregistrer`), avec un plafond réglable par
  `AVASH_RDP_ENREGISTRER_PLAFOND` (4 Mio par défaut, taillé pour une fixture,
  pas pour des minutes de flux), et `avash-rdp --rejouer <fichier> --image
  <png>` écrit l'image finale du rejeu sans réseau. L'enregistrement, qui
  contient tout ce que le serveur a affiché, naît désormais en 0600 (89
  tests dans le processus RDP, 875 au total).
- **La chaîne GitLab ne refait plus deux fois le même travail.** Un tag ne
  lance plus de pipeline (celui de la branche vient de vérifier le même
  commit, la publication est l'affaire du workflow Release de GitHub : 38
  minutes économisées par version), et une autre référence que `main` part
  du cache de `main` au lieu de compiler à froid. Les jobs tournent dans une
  image de base (`ci/Dockerfile`) construite sur le démon Docker du poste par
  le premier job du pipeline : paquets, Node 22, rustfmt, clippy, outils
  cargo et client Docker y sont figés au lieu d'être réinstallés cinq fois
  par passage. Les caches sont découpés par usage (registre, cibles,
  sidecar, npm) : un seul cache archivait plusieurs gigaoctets à la fin de
  chaque job, quatre minutes pour le job front qui n'en touchait rien. La
  conformité RDP pilote son parc xrdp sur le démon de l'hôte, plus en
  docker-in-docker : ses trois images sont construites une fois et gardées,
  ses conteneurs vivent sur un réseau Docker dédié sans rien publier, et le
  sidecar lui vient déjà compilé du job `rust`. Le job se raccorde à ce
  réseau par l'identifiant de son conteneur, pas par son nom d'hôte, que
  l'exécuteur choisit autrement : le premier passage a pendu une heure sur
  une adresse injoignable, l'attente est désormais bornée à deux secondes
  par essai. L'exécuteur passe à trois jobs en parallèle.

## [0.7.0] - 2026-09-03

- **Trois avis de sécurité de moins dans la suite bout en bout.** Les
  dépendances de test (WebdriverIO 9) traînaient `deepmerge-ts` 7
  (épuisement de pile) et `serialize-javascript` 6 (exécution de code par
  `RegExp`) sans qu'aucune version de WebdriverIO ne les corrige ; deux
  `overrides` npm imposent les versions corrigées, la suite tourne pareil.
  Restent treize avis, tous par `extract-zip`, sans correctif amont : c'est
  du code de test, jamais embarqué, et l'audit de `e2e/` ne bloque que sur
  « critique » pour cette raison.
- **La branche `main` est protégée**, sur GitHub comme sur GitLab : ni
  poussée forcée ni suppression, mainteneur compris, sans exiger de PR.
- **Un dossier créé par la modale s'attend plus longtemps, et l'échec dit ce
  qu'il voyait.** Sur l'exécuteur Windows, le scénario « + dossier » a une
  fois attendu huit secondes une ligne qui n'est pas venue, sans qu'on sache
  si la création traînait ou si le nom saisi différait. L'attente passe à
  quinze secondes et, si elle échoue, nomme les dossiers présents.
- **La clé de test SSH n'est plus une course.** Le harnais d'intégration
  générait sa clé « si le fichier n'existe pas », depuis chaque test : deux
  tests en parallèle passaient tous deux ce contrôle, ou le second lisait un
  fichier à moitié écrit, et six tests tombaient d'un coup sur « Could not
  read key » (vu en CI GitHub sur un commit qui ne touchait ni au cœur ni à
  ces tests). La clé est désormais générée une fois par processus et écrite
  par renommage ; un test à huit fils fixe le comportement (34 tests
  d'intégration, 872 au total).
- **Un répertoire existant garde ses droits.** `ecrire_atomiquement`
  resserrait à 0700 le répertoire parent de chaque fichier écrit, même quand
  il existait déjà : un export déposé dans `~/Documents` rendait `~/Documents`
  privé, sans un mot. Vu de la pire façon quand la suite de tests, lancée en
  root sur le poste du mainteneur, a passé `/tmp` en 0700 par les cas qui y
  écrivent directement, et privé tout le poste de son répertoire temporaire.
  Ne sont désormais resserrés que les répertoires d'Avash (`~/.ssh`,
  `~/.config/avash` et ses sous-répertoires) et ceux que l'écriture crée ;
  deux tests fixent les deux comportements (147 tests dans le cœur, 871 au
  total).
- **Le miroir GitLab vérifie enfin.** Un exécuteur est enregistré sur le poste
  du mainteneur (Docker privilégié, deux travaux à la fois) : la chaîne de
  `.gitlab-ci.yml`, écrite en 0.4.0, tourne pour la première fois — et ce
  premier passage a montré trois défauts qu'aucune relecture n'aurait vus :
  l'image `rust:1-bookworm` n'embarque ni `rustfmt` ni `clippy` ; Debian n'y
  fournit que Node 18, sous le plancher de stylelint et knip ; et son git 2.39
  reçoit un 401 de GitHub en HTTP/2 quand `cargo-deny` clone la base d'avis.
  La chaîne installe désormais les deux composants et Node 22, comme sur
  GitHub, force HTTP/1.1 pour ce clone, et met en cache les outils compilés
  (`tauri-driver`, `cargo-audit`, `cargo-deny`). Le job bout en bout, rejoué
  pièce par pièce dans un conteneur nu, crée aussi `/run/sshd` : lancé par
  root, le `sshd` du harnais l'exige. Ce job est ensuite mort trois fois au
  même endroit, sans message (`unknown_failure`) : GitLab est derrière le
  pare-feu applicatif de Cloudflare, qui rejetait le morceau de journal
  contenant la ligne de dpkg « Creating config file /etc/ssh/sshd_config »,
  et le runner abandonnait. Le déclencheur a été retrouvé en bissectant la
  sortie du conteneur contre le pare-feu ; le job installe désormais ses
  paquets en silence. La conformité RDP, elle, parle au parc par une
  variable `PARC_HOTE` : sur GitLab le parc tourne dans un démon
  docker-in-docker à part, et les scripts n'attendaient que `127.0.0.1`. Et
  comme un conteneur n'a pas de disposition clavier, les deux chaînes jouent
  un poste en français (`XKB_DEFAULT_LAYOUT=fr`) et le contrôle exige
  désormais la valeur exacte (`DISPOSITION_ATTENDUE=1036`), pas seulement
  autre chose que 0.
  Ce même root a fait tomber le test qui
  retire les droits d'un `known_hosts` : il lit un fichier `0o000` sans
  broncher, le test constate désormais que les droits sont appliqués avant
  d'exiger une erreur.
  Le miroir, qui avait cinquante commits de retard, est rattrapé, et son
  jeton rejoint celui de GitHub dans les secrets chiffrés du poste.
  `CONTRIBUTING.md` dit comment déclarer un autre exécuteur.
- **Les deux chaînes d'intégration lintent tout le front.** `ci.yml` et
  `.gitlab-ci.yml` passaient ESLint sur une liste énumérée de cinq fichiers
  — une trentaine de modules depuis le découpage — et sautaient stylelint,
  knip et l'audit des dépendances de la suite bout en bout, que `check.sh` et
  le hook de pré-commit jouent depuis la 0.6.2. Les deux chaînes font
  désormais exactement ce que fait la porte locale. Une poussée qui en suit
  une autre de près annule par ailleurs l'exécution devenue sans objet
  (groupes de concurrence sur `ci.yml` et `securite.yml`) : les exécuteurs
  Windows et macOS, les plus rares, vont au dernier commit. La liste des
  modules du front dans `docs/architecture.md`, le tableau des scénarios
  d'`e2e/README.md` et les compteurs de tests (869, dont 145 dans le cœur et
  62 dans l'interface) sont remis à niveau.
- **`AVASH_LANGUE` impose la langue.** Sur une machine sans la locale
  installée, la webview démarre en anglais quoi que disent `LANG` et
  `LANGUAGE` ; la variable, lue par le cœur et injectée avant le premier
  script, tranche — après un choix mémorisé, avant la locale. Le harnais
  bout en bout s'en sert sur toutes les plateformes.
- **Claude sur le dépôt GitHub.** Deux workflows installés depuis Claude Code :
  une mention `@claude` dans une issue ou une PR obtient une réponse, un
  correctif ou un résumé ; chaque PR reçoit une revue automatique en
  commentaires en ligne (les PR de Dependabot exceptées). Alignés sur les
  règles du dépôt : actions épinglées sur leur commit, permissions minimales.
- **Fuzzing guidé par la couverture.** Un crate `fuzz/` (cargo-fuzz, nightly)
  secoue les cinq parseurs qui lisent un fichier écrit par quelqu'un d'autre :
  `~/.ssh/config`, session PuTTY, sortie de `reg query`, `MobaXterm.ini`,
  asciicast. Chaque cible tourne 45 s dans le workflow Sécurité, à chaque
  poussée et chaque lundi ; en local, `fuzz/fuzz.sh`. Deux trouvailles en
  quelques secondes chacune. `Port 0` était lu comme un port, qu'OpenSSH
  refuse ; il vaut désormais « pas de port », pour l'hôte comme pour un
  rebond, et le test de mutation reçoit le fragment qui lui manquait. Et le
  décodage des noms de session PuTTY (`prod%20web`) **paniquait** sur un `%`
  suivi d'un caractère accentué — un simple nom de fichier dans
  `~/.putty/sessions` faisait tomber l'import ; il travaille désormais octet
  par octet, et n'accepte plus `%+2` comme séquence.
- **La suite bout en bout tourne aussi sous Windows.** À chaque poussée, sur
  tout ce qui ne demande pas de serveur local. Edge WebDriver ne sait plus
  lancer une application WebView2 depuis sa version 133 (« DevToolsActivePort
  file doesn't exist ») : l'application se compile avec la fonctionnalité
  `webdriver`, qui embarque un serveur WebDriver (tauri-plugin-wdio-webdriver)
  que le harnais lance et arrête à chaque fichier de scénarios. Jamais dans
  un binaire publié. Au passage, sous pilotage WebDriver, avash ne retire plus
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` — hors pilotage, rien ne change.
  Le même chemin joue la suite **sous macOS** (WKWebView), qui n'a aucun
  pilote WebDriver : première fois que l'interface y est exercée.
- **Régression visuelle.** Un scénario compare l'accueil sur les deux
  thèmes, la palette et la modale de connexion à des captures de référence,
  pixel à pixel ; ce que les autres scénarios ne voient pas — une marge qui
  saute, une couleur de jeton qui change — rougit désormais. Les références
  sont celles de la chaîne, publiées en artefact à chaque passage.
- **Les commandes Tauri sont découpées par domaine.** `commands.rs` (2 900
  lignes) devient un répertoire : sessions, SFTP, tunnels, snippets,
  enregistrement, clés, secrets, dossiers, import, santé, et les tests à
  part ; chaque fichier importe explicitement ce qu'il prend à ses voisins,
  et `commands::x` reste le chemin de chaque commande. Le texte est repris
  tel quel.
- **Dépendances suivies.** Les quatre premières mises à jour d'actions
  proposées par Dependabot sont fusionnées ; le processus RDP passe à
  tokio-tungstenite 0.30 ; deux majeures sont écartées avec leur raison
  (x509-cert, lié aux paquets IronRDP portés ; TypeScript 7, que
  typescript-eslint n'accepte pas encore). Second lot, en une poussée :
  checkout 7, upload-artifact 7, action-gh-release 3 (toutes trois passent
  à Node 24) et codeql-action 4 — ses trois étapes ensemble, là où Dependabot
  ne proposait qu'`analyze` et `upload-sarif`, et l'analyse échouait avec un
  `init` resté en 3. Deux `Cargo.lock` orphelins dans les membres de l'espace
  de travail, que Cargo ignorait, sont retirés : ils faisaient compter à
  Scorecard des versions que personne ne construit.
- **La langue suit la locale au premier lancement** : français pour un
  système en `fr*`, anglais pour les autres, jusqu'à un choix explicite ;
  les tailles s'écrivent en Ko ou en KB, les dates en jj/mm/aa ou en ISO.
- **Finitions sur ce qui venait d'arriver.** L'enregistrement de session
  s'ouvre sur l'écran tel qu'il est au moment de démarrer, et non sur du
  noir ; deux enregistrements dans la même seconde ne se marchent plus
  dessus ; la palette liste les enregistrements, du plus récent au plus
  ancien, avec le dossier à portée de clic. La santé des hôtes survit au
  relancement et peut se sonder au démarrage, sur option, sans annonce.
  L'import reprend les bureaux RDP de MobaXterm et convertit les clés
  `.ppk` avec `puttygen` quand il est présent, au lieu de les laisser de
  côté.
- **La force des tests est mesurée par mutation.** Un premier passage de
