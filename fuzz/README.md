# Fuzzing des parseurs du cœur et du canal graphique

Ce que le cœur lit depuis un fichier écrit ailleurs (à la main, par un outil
tiers, un dépôt de dotfiles ou une autre machine) et ce que le processus RDP
décode depuis le serveur passent ici sous un générateur guidé par la couverture
([cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz), libFuzzer, nightly).
Les tests de mutation déterministes (`crates/avash/src/lib.rs` pour le
parseur SSH, `rdp-sidecar/src/magnetoscope.rs` pour deux enregistrements de
session xrdp du chemin graphique classique, `rdp-sidecar/tests/assemblage_hostile.rs`
pour le canal graphique) restent la garde rapide, jouée à chaque commit ; le
fuzzing va plus loin, plus longtemps.

| Cible | Entrée | Ce qui doit tenir |
|---|---|---|
| `config_ssh` | `~/.ssh/config` | aucune panique ; alias jamais vide ni multiligne, port jamais nul, rebonds rognés ; tout bloc rendu par `render_host_block` se relit avec le même alias ; remettre à jour les blocs de réglages de dossier garde les hôtes et se stabilise tout de suite |
| `glob_match_pur` | motif et nom d'un `Include` (`~/.ssh/config`), séparés par un octet NUL | aucune panique, aucun retour arrière exponentiel sous `-timeout` ; un motif sans joker correspond à lui-même |
| `putty_session` | un fichier de `~/.putty/sessions/` et son nom encodé `%XX` | aucune panique ; une session acceptée a un alias, un hôte, un port non nul |
| `reg_query` | la sortie de `reg query` (registre Windows) | idem |
| `mobaxterm_ini` | `MobaXterm.ini` (`#109#` SSH, `#91#` bureaux RDP) | idem, et un bureau a un nom, un hôte, un port non nul |
| `journal_commandes` | une commande tapée au terminal, préparée pour le journal des commandes (`journal_commandes::masquer_secrets`, `preparer`) | aucune panique ; le masquage ne vide jamais une commande qui ne l'était pas ; une commande notée n'a aucun caractère de contrôle et respecte la longueur maximale |
| `osinfo` | la sortie brute (stdout et stderr mêlés) de la sonde du système distant (`osinfo::parse_probe_output`) | aucune panique ; un système reconnu a un identifiant non vide, en minuscules, et des familles non vides |
| `yaml_config` | `rdp.yaml`, `tunnels.yaml` et `snippets.yaml` édités à la main ou déposés par un outil de synchronisation | aucune panique, aucune bombe d'alias ; ce qui est lu se réécrit et se relit à l'identique |
| `asciicast` | un enregistrement asciicast v2 | aucune panique ; jamais plus d'événements que de lignes |
| `journal_relire` | un journal de session `.avj` relu sous une clé fixe : tel quel (en-tête, longueurs de lot, troncature, altération), ou coupé aux octets `0xFF` en lots authentiques dont le clair est celui du fuzzer (lecteur JSON Lines, contrôles de `end`, rassemblement des frappes retenues `in_held` et `in_text`) | aucune panique ; jamais plus de deux événements par ligne au clair ; « intacte » seulement avec un `end` final ; un en-tête authentique n'est jamais une erreur, seulement un état |
| `journal_cles` | le jeu de clés du journal : un `AVK1` (`keys.avk`, export) ou le JSON que garde le trousseau, lu derrière une clé déjà dérivée (Argon2id à 64 Mio par essai rendrait le fuzzing inutile) | aucune panique ; un jeu accepté a sa courante dans la liste, des identifiants uniques, et refait l'aller-retour par son JSON à l'identique |
| `journal_secrets_terminal` | un entrelacement quelconque de frappes et de sortie passé au repérage des mots de passe tapés (`DetecteurSecrets`), puis `fin` | aucune panique ; chaque plage tient dans les frappes qu'elle désigne ; la mémoire retenue reste bornée par une constante et le dernier bloc de frappes, jamais par la durée de la session ni par un collage passé |
| `journal_retenue` | le même entrelacement de frappes et de sortie passé au repérage **et** à la retenue des frappes du journal (`journal::retenue`), comme le fait l'onglet, puis `fin` et la relecture | aucune panique ; toute plage rendue par le détecteur est retirée (ses frappes sont encore retenues quand le verdict tombe) ; chaque texte libéré est l'original, les octets des plages remplacés par le remplissage et rien d'autre ; à la fermeture plus rien n'est retenu ; la relecture rend ces mêmes textes à la place des frappes |
| `journal_doc_etapes` | les événements d'une session relue (sortie, frappes, collages, `cmd`, `exit`, `marker`, `secret` quelconques, saisie dite retirée ou non, plages inversées ou hors des frappes comprises) mis en étapes pour les documents (`journal::doc::modele`) | aucune panique ; une étape par `cmd` et par `marker` ; aucune ligne de sortie ne garde un caractère de contrôle ; les plages rendues comprennent celles du journal et celles du rejeu du détecteur |
| `journal_doc_rendu` | des étapes quelconques (commandes, sorties, repères, répertoires, machines, états de session, secrets) rendues en Markdown pour les trois profils, réutilisable ou non (`journal::doc::rendu`) | aucune panique ; chaque bloc de code ouvert est refermé ; aucun titre injecté hors des blocs |
| `journal_couleurs` | une sortie quelconque (séquences SGR complètes, coupées, à deux-points, paramètres immenses, CR, effacements, HTML) rendue avec ses couleurs pour les documents (`journal::doc::couleurs`), puis ses styles réalignés autour d'un masque | aucune panique ; une ligne HTML par ligne rendue, aucun caractère de contrôle, seules des balises `<span style>` aux valeurs du rendu, équilibrées, et le texte, balises retirées, exactement celui de la ligne (contrôle bidirectionnel ou non-caractère en `?`) ; par ligne, aucun style (ligne ordinaire) ou un par caractère ; aucun style sur le masque |
| `journal_masquage` | une sortie quelconque (lignes énormes, UTF-8 coupé, guillemets jamais fermés, blocs PEM sans fin) masquée pour les documents (`journal::doc::masquage`) | aucune panique ; autant de lignes en sortie qu'en entrée ; une ligne n'enfle pas au-delà d'un masque de 12 octets par octet d'entrée |
| `clearcodec` | deux images ClearCodec (MS-RDPEGFX 2.2.4.1) décodées à la suite par le même décodeur : couches résiduelle, bandes et sous-codecs (brut, NSCodec, RLEX), caches de glyphes et de barres | aucune panique ; une image acceptée a exactement `largeur × hauteur × 4` octets |
| `rlgr` | un flux RLGR (MS-RDPRFX 3.1.8.1.7.3) décodé par le décodeur rapide de la copie vendorisée et par l'original gardé comme référence (`rlgr_reference`), en RLGR1 ou RLGR3, vers une sortie jusqu'à 65 535 coefficients | même verdict et mêmes coefficients écrits ; aucune panique |
| `vnc_serveur` | un octet qui choisit la configuration du poste (sans TLS, avec un monteur TLS « identité » pour que la négociation VeNCrypt se joue, le même en refusant le clair, le même pour un serveur épinglé), puis le flux entier d'un serveur VNC (version, sécurité, VeNCrypt, initialisation, mises à jour, presse-papiers), lu par la bibliothèque `vnc-rs` vendorisée ; un codage qu'Avash n'a pas annoncé (Tight, TRLE, curseur, Hextile…) est une erreur | aucune panique, aucune allocation dictée par le serveur au-delà de la borne ; une image acceptée a exactement ses pixels |
| `vnc_texte_coupe` | les octets d'un presse-papiers VNC (`ServerCutText`) décodés par `vnc::presse_papiers` (UTF-8 s'ils en forment avec au moins une séquence multi-octets, ou si leur seule faute est une séquence coupée à la fin après de l'UTF-8 ; windows-1252 sinon), puis réécrits | aucune panique ; UTF-8 retenu exactement dans ces cas ; l'aller-retour dans le codage retenu redonne les mêmes octets (hors séquence coupée) ; jamais plus d'octets codés que l'UTF-8 du texte, la borne vérifiée avant codage tient |
| `egfx_progressif` | les commandes du canal graphique (MS-RDPEGFX) telles que le processus RDP les reçoit après décompression, sur une surface créée d'office : surfaces, cache, remplissages, copies, et l'assemblage RemoteFX Progressive d'Avash (`rdp-sidecar/src/progressif.rs` : lecteur SRL, paliers, tuiles en différence), par la bibliothèque `avash_rdp` | aucune panique ; une trame publiée a exactement `largeur × hauteur × 4` octets, et un seul PDU ne publie jamais plus que le budget de 64 Mio |
| `chemins_distants` | un chemin du lecteur partagé (`\dossier\fichier`) et un chemin relatif suivi d'un nom de fichier reçu (séparés par un octet NUL), tels que le serveur RDP les dicte (`disque::chemin_du_serveur`, `fichiers::chemin_local_annonce`) | aucune panique ; un chemin accepté est relatif et fait de composants ordinaires (ni `..`, ni racine, ni préfixe de disque, ni deux-points) |
| `securite_standard` | ce qu'un serveur **non authentifié** envoie en sécurité RDP standard (MS-RDPBCGR §5.3, `rdp-sidecar/src/securite_standard.rs`) : son certificat et sa clé RSA (forme propriétaire et chaîne X.509), sa réponse MCS, puis les PDU d'une session chiffrée, reçus et émis par le transcodeur sous des clés fixes | aucune panique ; une clé acceptée tient entre 512 et 4096 bits ; la réponse MCS passe intacte ou pas du tout ; ce qui est rendu à IronRDP ne dépasse pas ce qui est entré |

## Lancer

```bash
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --version 0.13.2 --locked

./fuzz.sh                 # chaque cible 60 s, depuis les graines
./fuzz.sh journal_relire  # seulement celle-là (plusieurs noms possibles)
DUREE=600 ./fuzz.sh       # plus longtemps
cd fuzz && cargo +nightly fuzz run config_ssh corpus/config_ssh seeds/config_ssh   # une seule
cd fuzz && cargo +nightly fuzz run egfx_progressif corpus/egfx_progressif seeds/egfx_progressif --fuzz-dir rdp   # processus RDP
```

Les cibles du processus RDP vivent dans un crate à part, `rdp/` (option
`--fuzz-dir rdp`) : le cœur (russh) et IronRDP ne tiennent pas dans un même
graphe de dépendances, picky exigeant une préversion d'`aes-gcm` que russh
refuse. `fuzz.sh` joue les deux crates ; graines et corpus restent ici. Les
graines d'`egfx_progressif` sont des segments synthétiques du canal graphique
(ClearCodec, tuiles progressives, surfaces et cache, un `SolidFill` de 8 000
rectangles plein cadre que le budget de calcul doit arrêter), chacun précédé
des surfaces vivantes à cet instant. Celles de `vnc_serveur` commencent par
l'octet qui choisit la configuration du poste ; elles portent des codages non annoncés (Tight,
TRLE, curseur, Hextile), une négociation VeNCrypt, un serveur épinglé qui
impose le clair et une raison de refus qui imite un marqueur.
Celles de `securite_standard` sont générées par les tests du module (un
certificat propriétaire de 512 bits, celui du xrdp de
`conformite/Containerfile.standard`, une chaîne X.509 fabriquée par
`scripts/certificats-de-test.sh` sous
des noms fictifs, une réponse MCS, une session chiffrée sous des clés fixes)
et un test les compare à ce qui est versionné :
`AVASH_ECRIRE_GRAINES=1 cargo test graines` dans `rdp-sidecar/` les réécrit.

`seeds/<cible>/` contient les graines commises : des entrées synthétiques,
écrites à la main pour couvrir la syntaxe du format ou générées par les tests ;
`corpus/<cible>/` reçoit ce que libFuzzer découvre et reste local.
Un plantage dépose l'entrée fautive dans `artifacts/<cible>/` :

```bash
cd fuzz && cargo +nightly fuzz run config_ssh artifacts/config_ssh/crash-…   # rejouer
cargo +nightly fuzz fmt config_ssh artifacts/config_ssh/crash-…              # la voir
```

La chaîne (`Sécurité`, job `fuzz`) joue chaque cible 45 s à chaque poussée sur
`main` et chaque lundi. Ce crate est hors de l'espace de travail : il exige
nightly, et ne doit pas peser sur `cargo build` ni sur `check.sh`.
