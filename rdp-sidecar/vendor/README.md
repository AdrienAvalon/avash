# Correctifs portés sur IronRDP et vnc-rs

Huit crates sont copiés ici (sept d'IronRDP, plus vnc-rs), chacun avec quelques changements ciblés, décrits section par section.

Une retouche mécanique s'y ajoute, sans rapport avec les défauts : les
`#[expect(lint)]` deviennent `#[allow(lint)]`. Hors de leur espace de travail
d'origine, les lints attendus ne sont pas activés, l'attente devient « non
satisfaite » et bruite chaque compilation. `diff -r` avec les
versions de crates.io ne doit signaler que des fichiers des modules nommés dans les sections du crate.

## `ironrdp-session` : l'affichage part en biais sur xrdp

Ce répertoire contient une copie de `ironrdp-session` 0.11.0. Le changement
décrit ici touche `src/fast_path.rs` ; les autres changements du crate
(`src/image.rs`, `src/x224/mod.rs`, `src/redirection.rs`, `src/rfx.rs`)
sont décrits dans leurs propres sections.

## Le défaut

RDP autorise `bitmapWidth` à dépasser la largeur du rectangle de destination
(MS-RDPBCGR 2.2.9.1.1.3.1.2.2). xrdp s'en sert : il complète ses tuiles à un
multiple de 4 et annonce, par exemple, 340 pixels de large pour un rectangle
qui n'en fait que 337.

Le décodeur écrit alors le tampon à la largeur du **bitmap**, puis les
fonctions `apply_*` le relisent en le découpant à la largeur du **rectangle**.
Chaque ligne glisse de la différence, et l'image part en biais, d'autant plus
que l'on descend.

Le chemin **non compressé** retire déjà ce remplissage, avec un commentaire qui
cite la spécification. Les chemins **compressés** (RDP 6.0 en 32 bits et RLE
entrelacé) ne le font pas. C'est là le défaut.

Les quatre formats RLE, 8 bits indexé compris, passent par un seul point de
décision, `appliquer_bitmap_rle`, pour qu'aucun format n'échappe au retrait du
remplissage.

## Mesures

Formes relevées contre xrdp, en instrumentant le décodeur (bitmap transmis
plus large que le rectangle affiché) :

    comprime=true bpp=32 bmp=340x12 rect=337x12
    comprime=true bpp=32 bmp=352x11 rect=350x11
    comprime=true bpp=32 bmp=88x30  rect=85x30

Sans le correctif, la fenêtre de connexion xrdp est cisaillée en diagonale.
Un serveur Windows, qui n'ajoute jamais ce remplissage, rend exactement pareil
avec et sans.

## À retirer quand l'amont corrigera

Ce n'est pas un correctif propre à Avash : c'est un défaut d'IronRDP qui touche
tout client parlant à xrdp. Dès qu'une version publiée le corrige, supprimer ce
répertoire et la section `[patch.crates-io]` de `rdp-sidecar/Cargo.toml`, ainsi
que les chemins `vendor/` de `fuzz/Cargo.toml`, `fuzz/rdp/Cargo.toml` et
`test-rdp-server/Cargo.toml`.


## `ironrdp-session` : un serveur hostile fait tomber le client

Deux défauts distincts dans `src/image.rs` et `src/fast_path.rs`, trouvés par
**fuzzing par mutation** (voir `rdp-sidecar/src/magnetoscope.rs`). Un serveur RDP est une
entrée non fiable.

### Écriture hors du tampon

Les fonctions `apply_*` vérifient que le RECTANGLE de destination tient dans
l'image. Rien ne bornait la quantité de données reçue : un serveur envoyant plus
de lignes que le rectangle n'en contient faisait écrire au-delà du tampon.

    index out of bounds: the len is 1228800 but the index is 81776640

Rust arrête l'écriture (pas de corruption mémoire), mais le processus meurt, et
avec lui une session établie. Six chemins sont bornés.

### Débordement sur un rectangle dégénéré

`InclusiveRectangle::width()` calcule `droite - gauche + 1` en supposant
l'invariant `gauche <= droite`. `rect_fits` vérifiait que le rectangle tient
dans l'image, jamais que ses bords sont dans l'ordre. Un rectangle dégénéré
passait la garde puis faisait déborder la soustraction.

Corrigé en deux endroits, la garde elle-même et le rejet en amont dans le
traitement des mises à jour, parce que la largeur est parfois calculée avant
d'atteindre la garde.

### Des fragments de chemin rapide sans fin

Dans `src/fast_path.rs` (`CompleteData`). Une mise à jour de chemin rapide
peut arriver en fragments (`First`, `Next`…, `Last`) : chaque `Next`
s'ajoutait au tampon sans borne tant qu'aucun `Last` n'arrivait, et la mémoire
croissait au débit du lien. Le cumul est désormais refusé au-delà de
`CUMUL_FRAGMENTS_MAX`, le `MaxRequestSize` de 8 Mio qu'Avash annonce
(`ironrdp-connector`, `connection_activation.rs`), par une erreur de session
nommée, tampon relâché. Tests `tests_fragments`.

### Une trame du canal graphique rognée à droite partait en biais

Dans `src/image.rs`, `peindre_rgba` (ajout d'Avash, qui reporte une trame du
canal graphique dans l'image). Une trame qui déborde à droite est rognée ; la
largeur rognée servait aussi de pas de lecture dans la source, rangée à la
largeur d'origine, et l'image glissait dès la deuxième ligne. Le pas de la
source reste celui d'origine (test `une_trame_rognee_a_droite_garde_ses_lignes_alignees`).

## Deux paniques de plus sur le chemin graphique

Le fuzzing par mutation montre qu'un flux corrompu peut arrêter le processus
depuis deux endroits : la décompression ZGFX (`ironrdp-graphics`, indexation
d'une fenêtre glissante) et la conversion YCbCr (le crate `yuv`, arithmétique
sur des coefficients hors plage). Le sidecar isole ces appels : une image
illisible reste une image illisible au lieu de couper toutes les sessions
ouvertes.

C'est un confinement, pas une correction en amont : durcir chaque indexation
de ces bibliothèques serait disproportionné, et le confinement se teste
(`progressif.rs`, cibles de fuzzing). L'amplification ZGFX et la conversion de
couleurs, qui échappent à ce confinement, sont corrigées plus bas.

## GNOME Remote Desktop ferme sans rien dire

Deux changements liés, dans `ironrdp-connector/src/connection.rs` et
`ironrdp-session/src/{x224/mod.rs, redirection.rs}`.

### Le drapeau qui manquait

GNOME Remote Desktop **exige** que le client annonce le pipeline graphique
(`RNS_UD_CS_SUPPORT_DYNVC_GFX_PROTOCOL`). Sans lui, il ferme la connexion avant
d'envoyer `ServerDemandActive` : le client ne voit qu'une désactivation suivie
d'une coupure, sans explication (voir l'[issue 117 du projet Haven][haven-117]).

L'annonce ne change rien pour Windows Server et xrdp, qui rendent leur image
sans changement : un serveur ne bascule sur EGFX que si le client ouvre aussi le
canal dynamique correspondant.

[haven-117]: https://github.com/GlassHaven/Haven/issues/117

### Le PDU de redirection, illisible

IronRDP connaît le type `ServerRedirect` (0x0A) mais `ShareControlPdu::from_type`
le rejette : « unexpected share control PDU type ». Or c'est ce qu'envoie GNOME
Remote Desktop une fois la session ouverte, pour renvoyer le client vers la
session de l'utilisateur.

Le décodeur vit dans `ironrdp-session/src/redirection.rs`. La charge commence
**huit** octets après le début du PDU : six d'en-tête Share Control, puis deux
de remplissage. Avec six, tous les champs glissent de deux et le jeton devient
illisible.

Exemple de charge :

    RedirFlags = 0x0001c016
    LoadBalanceInfo (25 o) = "Cookie: msts=1234567890\r\n"

La reconnaissance du type, `charge_de_redirection`, ne rend la charge qu'au-delà
de ces huit octets : un PDU de type 0x0A plus court est un PDU illisible,
ignoré, et non une découpe hors bornes qui ferait paniquer la session (test
`une_redirection_tronquee_ne_panique_pas`).

Avash suit la demande : reconnexion avec le jeton de routage, puis échange
RDSTLS avec les identifiants à usage unique, seul mécanisme que ces
identifiants acceptent. La couche protocole EGFX, absente d'IronRDP, est écrite
dans le sidecar (`egfx.rs`, `progressif.rs`) ; la bibliothèque n'en fournit que
les **codecs** (`zgfx`, `progressive`, `clearcodec`).

### Tolérer ce qui s'intercale avant la réactivation

Dans `ironrdp-connector/src/connection_activation.rs`. Après une redirection,
GNOME Remote Desktop glisse d'autres PDU entre le *Deactivate All* et le *Server
Demand Active* attendu : informations de session, disposition des moniteurs,
code d'erreur. IronRDP ne tolérait que le *Deactivate All* et refusait le reste
avec « unexpected Share Control PDU », ce qui fermait la session juste avant
qu'elle ne devienne utilisable. Le paquet porté les ignore et continue
d'attendre, en journalisant ce qu'il écarte ; un `ServerSetErrorInfo` reste
ainsi lisible au lieu d'être englouti par le refus.

### Les tests des paquets portés

`test = false`, hérité du dépôt amont dans les `Cargo.toml`, empêchait les
tests écrits ici (décalage des tuiles, redirection, capacités précoces,
autodétection) de s'exécuter. Réactivé.

## `ironrdp-connector` : sans l'ouverture de session par carte à puce

Dans `Cargo.toml`, `src/lib.rs`, `src/credssp.rs` et `src/connection.rs`.
L'amont active la fonctionnalité `scard` de sspi pour proposer
`Credentials::SmartCard`. Avash ne s'authentifie que par nom et mot de passe :
cette voie n'est jamais empruntée, mais elle faisait entrer dans le processus
de bureau distant `winscard`, `cryptoki`, `iso7816` et `heapless` 0.7.17.

`heapless` 0.7 est visé par neuf avis « unsound » (RUSTSEC-2026-0574 à 0582 :
libération puis réutilisation, états incohérents, course dans la pile sans
verrou), corrigés seulement en 0.9.4, alors qu'`iso7816` retient la 0.7.
Plutôt qu'accepter neuf avis pour du code qu'on n'appelle pas, le paquet porté
perd la variante `SmartCard`, la structure `SmartCardIdentity`, le drapeau
`PASSWORD_IS_SC_PIN` et les deux fonctions qui lisaient le nom dans le
certificat de la carte : les quatre paquets quittent l'arbre.

À rétablir si Avash prend en charge la carte à puce, et pas avant qu'`iso7816`
ait quitté `heapless` 0.7.

## `ironrdp-connector` : la connexion reste suspendue sans fin

Dans `src/connection.rs`. La détection automatique des caractéristiques réseau
([MS-RDPBCGR] 2.2.14) se déroule ainsi : le serveur envoie *Bandwidth Measure
Start*, une ou plusieurs charges, puis *Stop*, et attend des *Bandwidth Measure
Results*.

La version amont ne répond qu'au RTT. Son commentaire explicite l'hypothèse :

> the server proceeds to licensing whether or not it receives them, so skipping
> them does not stall the sequence

Un serveur Windows contredit cette hypothèse : il attend les résultats, et la
séquence reste suspendue sans message dans l'état
`ConnectTimeAutoDetection`, juste après la charge de mesure.

La mesure est donc réellement effectuée : instant de départ au *Start*, cumul
des octets à chaque charge, **y compris celle que porte le *Stop* lui-même à la
connexion**, puis réponse avec le délai et le volume.

## `ironrdp-connector` : les capacités d'affichage du serveur étaient jetées

Dans `src/connection_activation.rs` et `src/connection.rs`. L'ensemble général
de capacités du serveur (MS-RDPBCGR 2.2.7.1.1) porte deux drapeaux propres au
serveur, `suppressOutputSupport` et `refreshRectSupport` : ils disent si le
client peut lui demander de cesser d'envoyer son affichage (Suppress Output,
2.2.11.3) et de le redessiner (Refresh Rect, 2.2.11.2), et la spécification
interdit d'envoyer l'un ou l'autre à un serveur qui ne les annonce pas. L'amont
lisait cet ensemble pour la seule version de protocole, puis le jetait.

Sans eux, un bureau masqué reste décodé à pleine cadence : la pause de
l'interface ne retient que l'envoi à la page, et le serveur n'en sait rien.
mstsc envoie ce PDU à chaque réduction de fenêtre.

Le paquet porté ajoute `DisplayUpdateSupport` (les deux drapeaux, tous deux
faux en l'absence d'ensemble général, le côté sûr) et la fonction
`display_update_support`, relevés à chaque activation, réactivation comprise :
ils sont portés par `ConnectionActivationState::ConnectionFinalization` et
`Finalized` (champ `display_updates`) et par `ConnectionResult`. Rien d'autre
ne change dans la séquence. Le processus RDP s'en sert dans `src/cadence.rs`.
Deux tests dans `connection_activation.rs` (`tests_mises_a_jour_d_affichage`).

À retirer quand l'amont exposera ces drapeaux.

## `ironrdp-connector` : des traces sans secret

Dans `src/credssp.rs` et `src/lib.rs`. L'amont trace chaque `TsRequest`
envoyé ou reçu par son `Debug`, octets compris : les jetons NTLM ou Kerberos
(défi et réponse, de quoi éprouver hors ligne un mot de passe deviné), la
preuve de clé publique et les identifiants délégués, chiffrés. Le paquet porté
n'en trace que la forme, par `tracer_ts_request` : version, taille de chaque
champ, code d'erreur, présence de l'aléa.

`Credentials` dérivait `Debug`, mot de passe compris, et `Config` comme
`ClientConnector` le contiennent : un `{:?}` de l'un d'eux aurait suffi à
l'écrire. Son `Debug` est écrit à la main, sans le mot de passe. Un test
dans `lib.rs` (`tests_debug_sans_secret`).

Le mot de passe en clair, lui, venait des traces de `sspi`, que le processus
RDP coupe de son côté (`rdp-sidecar/src/traces.rs`).

À retirer quand l'amont cessera de tracer le contenu d'un `TsRequest` et de
décrire le mot de passe.

## `ironrdp-pdu` : ClearCodec refuse toute image Windows

Dans `src/codecs/clearcodec/bands.rs`. Le décodeur d'une barre verticale courte
(SHORT_VBAR_CACHE_MISS, [MS-RDPEGFX] 2.2.4.1.1.2.1.1.3) lisait ses deux champs
dans l'ordre inverse de la spécification :

```rust
let y_on  = first_word >> 6;      // bits 13:6 : faux
let y_off = first_word & 0x3F;    // bits 5:0  : faux
```

alors que `shortVBarYOn` occupe les huit bits de poids faible et
`shortVBarYOff` les six suivants. `yOn` sur huit bits dépasse alors presque
toujours `yOff` sur six, et le contrôle de cohérence juste en dessous rejetait
**chaque** image. Or ClearCodec est le codec par lequel Windows envoie
l'essentiel de son dessin sur le canal graphique.

Le test amont composait son mot d'entrée avec la même formule que le décodeur :
il vérifiait la cohérence du code avec lui-même, jamais avec le protocole. Il
compose maintenant le mot comme FreeRDP, et échouerait si l'ordre revenait.

### Les tests de ce paquet

Même `test = false` hérité de l'amont que pour les autres paquets portés.
Réactivé. Le compte est vérifié par `verifier-portes.sh`, qui éprouve chaque
paquet depuis son propre répertoire : `cargo test -p` refuse en silence un
paquet qui a des dépendances de développement sans appartenir à l'espace de
travail, ce qui est le cas de celui-ci.

## `ironrdp-pdu` : RLEX à une seule couleur

Dans `src/codecs/clearcodec/rlex.rs`. Le sous-codec RLEX de ClearCodec
([MS-RDPEGFX] 2.2.4.6.2.2) code chaque segment par un octet compacté
(`stopIndex` sur `floor(log2(paletteCount − 1)) + 1` bits, `suiteDepth` sur le
reste) puis une longueur de série. Le parseur amont traitait la palette à UNE
couleur comme un cas à part, sans octet compacté : il lisait alors les octets
de longueur avec un décalage d'un octet par segment et refusait l'image
(« suite exceeds region pixel count »). FreeRDP (`clear_decompress_subcode_rlex`,
table `CLEAR_LOG2_FLOOR`) donne un bit à `stopIndex` dans ce cas, et garde
l'octet compacté. Les serveurs Windows envoient ainsi des blocs unis. Un test compose un tel segment de 896 pixels.

## `ironrdp-graphics` : le sous-codec NSCodec de ClearCodec manquait

Copie d'`ironrdp-graphics` 0.9.0. L'ajout décrit ici vit dans
`src/clearcodec/` (les autres changements du crate, `src/rlgr.rs`, `src/zgfx/`
et `src/color_conversion.rs`, ont leurs propres sections) : le fichier `nscodec.rs` et le bras `SubcodecId::NsCodec`
de `decode_subcodec_region` dans `mod.rs`, qui était un « pas encore
implémenté » vide. Une région codée ainsi restait donc à zéro dans le
composite, sans erreur : un rectangle noir. Or c'est par NSCodec que les serveurs
Windows envoient les images colorées de petite taille, comme les icônes de la
barre des tâches. `SurfaceToCache` emportait ensuite le noir et
`CacheToSurface` le reposait à chaque redessin : des carrés noirs.

Le décodeur est un port de `nsc_rle_decode`, `nsc_rle_decompress_data` et
`nsc_decode` de FreeRDP (`libfreerdp/codec/nsc.c`, [MS-RDPNSC]) : quatre
plans (luma, chroma orange, chroma vert, alpha), chacun brut, compressé RLE
ou absent (tout à 0xFF), largeur de travail arrondie à 8 et hauteur à 2 quand
la chroma est sous-échantillonnée, récupération de la perte de couleur par
décalage puis lecture signée, et conversion YCoCg → BGR. Quatre tests
unitaires sur des flux synthétiques : RLE, image unie, chroma décalée et
sous-échantillonnée, flux menteurs.

Les tests du paquet sont réactivés (`test = true`) et comptés par
`verifier-portes.sh`, comme pour les autres.

## `ironrdp-graphics` : le décodage RLGR lisait bit par bit

Le décodeur RLGR (`src/rlgr.rs`, `decode`), l'entropie de RemoteFX et de
RemoteFX progressif, est réécrit autour d'un lecteur de bits par mots : il
lit 64 bits d'un coup et compte une série de zéros ou de uns d'une seule
instruction, là où l'original passait par des tranches `bitvec` (`split_at`,
`leading_ones`, `load_be`) à chaque lecture. Sur un bureau RemoteFX plein
écran qui change à chaque image (la mire de `e2e/banc/rdp.spec.js`),
l'original prend plus de la moitié du temps du processus RDP ; sur une
tuile dense, le lecteur par mots décode environ deux fois plus vite.

Le comportement est celui d'origine au bit près, flux tronqué ou hostile
compris. L'original est gardé tel quel dans `src/rlgr_reference.rs`, compilé
seulement pour les tests du crate et, par la fonctionnalité
`rlgr-reference` (jamais posée par le processus RDP), pour la cible `rlgr` de
`fuzz/`, qui compare les deux sorties.

Cette cible a trouvé deux débordements d'entier de l'original, sur la même
ligne des deux décodeurs : en RLGR3, `code - val1` quand un flux hostile
annonce `val1` plus grand que le code, puis `val + 1` quand le tour donne
`u32::MAX`. Le binaire publié, compilé sans contrôle de débordement, faisait
le tour ; ce tour est explicite (`wrapping_sub`, `wrapping_add`), et
le verdict reste celui du binaire publié. Les deux flux sont des graines de la
cible et un test du crate.

Les deux décodeurs refusent aussi une tuile de plus de 65 535 octets
(`TileTooLarge`) : au-delà d'environ 600 Ko de zéros, la somme de
`count_run` déborderait d'un `u32`. Une tuile annonce sa longueur sur 16 bits,
ce flux n'arrive donc pas par le réseau ; la borne ne dépend plus de
l'appelant, et un test du crate la vérifie.

L'encodeur, que le client n'utilise pas, avait aussi un défaut : en RLGR1,
après un zéro en mode Golomb-Rice, il augmentait son paramètre de `UP_GR` au
lieu de `UQ_GR` (MS-RDPRFX 3.1.8.1.7.3, et ce que fait le décodeur), et se
désynchronisait du décodeur. Corrigé ici parce que les tests fabriquent leurs
tuiles avec lui ; l'aller-retour d'une tuile est vérifié.

Fichiers : `src/rlgr.rs`, `src/rlgr_reference.rs` (nouveau), `src/lib.rs` (le
module de référence), `Cargo.toml` (la fonctionnalité).

Hors des sept derniers octets de la tuile, le lecteur prend ses 64 bits d'un
bloc, sans la copie de longueur variable que demande la fin du flux.

## `ironrdp-graphics` : les ondelettes et les couleurs, une valeur à la fois

Trois étapes du décodage RemoteFX traitaient un coefficient ou un pixel après
l'autre, sous une forme que le compilateur ne sait pas vectoriser :

- `src/dwt.rs` (`decode`) reconstruisait la tuile colonne par colonne, avec un
  saut de ligne et un contrôle de bornes par coefficient ;
- `src/dwt_extrapolate.rs` (`decode`), la variante du RemoteFX progressif,
  faisait de même ;
- `src/color_conversion.rs` (`ycbcr_to_rgba`) passait par le crate `yuv`, qui
  vectorise l'encodage RemoteFX mais pas son décodage.

Les trois avancent par lignes ou par blocs entiers, en Rust sûr et sans
dépendance de plus. Temps par tuile de 64×64 (`benches/tuile.rs`) :

| Étape | Avant | Après |
|---|---:|---:|
| entropie (RLGR3) | 51 µs | 41 µs |
| ondelettes | 39 µs | 8 µs |
| ondelettes extrapolées | 30 µs | 16 µs |
| couleurs | 16 µs | 7 µs |

Les octets rendus sont exactement les mêmes, flux hostile compris : les deux
transformées d'origine restent dans un module `reference` compilé pour les
tests, qui comparent les sorties sur toute l'étendue d'un `i16`, et la conversion
est comparée à `yuv`. Une composante plus courte que la sortie est toujours une
erreur.

## `ironrdp-session` : les tuiles RemoteFX décodées sur un seul cœur

Dans `src/rfx.rs`, les tuiles d'une image RemoteFX se décodent en parallèle,
par lots de 256 (4 Mio, quoi qu'annonce le serveur : un TileSet peut porter
65 535 tuiles), sur au plus huit fils de la bibliothèque standard
(`std::thread::scope`, aucune dépendance de plus), puis se recopient dans
l'image dans l'ordre. Une tuile de 64×64 ne dépend d'aucune autre. La recopie
s'arrête à la première tuile en erreur, comme la boucle d'origine : l'image
garde les tuiles d'avant, et l'erreur rendue est la même. Une panique dans un
fil remonte sur le fil de la session. Un test vérifie que deux, trois, quatre
ou huit fils rendent exactement les pixels et les verdicts d'un seul.

Sur la mire 1920×1080, avec le décodeur RLGR ci-dessus, le débit d'images
double à peu près : le processus RDP occupe plusieurs cœurs au lieu d'en
saturer un.

## `ironrdp-pdu` et `ironrdp-session` : un index de quantification hostile

Dans `ironrdp-pdu/src/codecs/rfx/data_messages.rs` (`TileSetPdu::decode`) et
`ironrdp-session/src/rfx.rs` (`map_tiles_data`). Chaque tuile RemoteFX désigne
ses trois tables de quantification par un index dans la liste du TileSet ; le
décodage lisait `numQuant` et les index sans jamais les rapprocher, et
`map_tiles_data` indexait directement. Un serveur qui envoyait un TileSet à
`numQuant = 0` faisait paniquer le processus RDP, sur le RemoteFX du chemin
rapide, que rien n'isole (le `catch_unwind` du sidecar ne couvre que le canal
graphique).

Le TileSet refuse désormais un index hors de la liste (erreur de champ, la
session se ferme en le disant), ce qui protège tout consommateur, et
`map_tiles_data` rend une erreur au lieu d'indexer, en défense. Deux tests :
`un_index_de_quantification_hors_liste_est_refuse_au_decodage` et
`un_index_de_quantification_hors_liste_est_refuse`.

## `ironrdp-graphics` : la décompression ZGFX amplifiait sa sortie sans borne

Deux changements dans `src/zgfx/` : `mod.rs` (`read_encoded_bytes`,
`read_unencoded_bytes`, le type d'erreur) et `circular_buffer.rs`
(`read_with_offset`).

Le défaut : la longueur d'une correspondance ZGFX vaut `2^(n+1) + valeur`, où
`n` est le nombre de bits à 1 en tête du préfixe de longueur, lu sans plafond
(`leading_ones`). Un segment d'une quinzaine d'octets (un littéral pour amorcer
l'historique, un jeton Match de distance 1, puis un long préfixe de longueur,
n = 34) faisait écrire à `read_with_offset` ~2³⁵ octets (32 Gio) dans le tampon
de sortie. Le `catch_unwind` du sidecar (`egfx.rs`) ne protège pas : la
croissance du `Vec` finit en échec d'allocation (abort) ou en OOM-kill, pas en
panique, et emporte le processus RDP, donc la session (un processus par
session), et peut peser sur tout le poste. Le compresseur du
même dossier plafonne pourtant à `MAX_MATCH_LENGTH = 65535`, et FreeRDP refuse
au-delà de son `OutputBuffer[65536]` par segment.

Le correctif : `decompress_segment` tient un `bytes_written` de segment (il
existait déjà) et refuse (`ZgfxError::SegmentDeSortieTropGrand`) tout jeton qui
porterait la sortie du segment au-delà de `OCTETS_MAX_SEGMENT` (65 535 octets,
comme FreeRDP et la taille maximale d'un segment) **avant** `read_with_offset`
(correspondance) **et avant** l'écriture d'un bloc brut ; la borne est passée à
`handle_match`, `read_encoded_bytes` et `read_unencoded_bytes`. Le calcul de
`base` passe de `2usize.pow` (qui débordait, panique en debug, pour n ≥ 63) à
`checked_pow`, un débordement valant refus. Enfin `read_with_offset` refuse une
distance nulle ou plus grande que la fenêtre glissante (les `distance_base`
montent à ~33 Mio, la fenêtre fait 2,5 Mio) : le calcul `buffer.len() + position
- offset` débordait sinon en usize (panique en debug, index faux en release).

Trois tests de régression : un segment réclamant 65 536 octets de sortie est
refusé (`zgfx::mod`), une lecture au-delà de la fenêtre est refusée
(`zgfx::circular_buffer`), et le round-trip haute entropie du compresseur se
vérifie sur un bloc conforme tout en gardant sa borne de table de hachage.

Portée volontairement limitée : les paniques d'**indexation de bits** du
décodeur ZGFX sur un flux tronqué restent confinées par le `catch_unwind` du
sidecar, comme décrit plus haut (« Deux paniques de plus sur le chemin
graphique »). Les durcir toutes serait disproportionné, et une cible
cargo-fuzz les traiterait à tort comme des plantages (le hook de panique de
libFuzzer avorte avant tout `catch_unwind`). Seule l'amplification, qui n'est
**pas** rattrapable par `catch_unwind`, est corrigée dans le code.

### Le message en plusieurs segments

La borne ci-dessus vaut pour UN segment. Un message `Multipart` en porte
jusqu'à 65 535 (`segment_count` sur 16 bits), et rien ne bornait leur somme :
`uncompressed_size` n'était comparé qu'après avoir tout écrit. Environ 1,3 Mo
reçus (65 535 segments d'un littéral et d'une longue correspondance)
donnaient ≈ 4 Gio de sortie, puis autant de copies dans le découpage en PDU
du processus RDP : l'OOM, hors de portée de son `catch_unwind`.
`Decompressor::decompress` refuse désormais un message dont la taille annoncée
dépasse `PLAFOND_MESSAGE` (16 Mio, comme le réassemblage d'`ironrdp-svc`)
avant tout segment, et vérifie la somme à chaque segment. La longueur de chaque
segment, lue sur le fil, passait par `split_at`, qui paniquait au-delà du
message : `split_at_checked` en fait une erreur. Deux tests dans
`src/zgfx/mod.rs` : `un_message_zgfx_multipart_ne_depasse_pas_le_plafond`
et `une_taille_de_segment_mensongere_est_une_erreur_pas_une_panique`.

## `vnc-rs` : un serveur VNC hostile, et une file qu'on ne peut pas attendre

Copie de `vnc-rs` 0.5.3 (client RFB : poignée de main, authentification VNC
classique, ZRLE, Tight, Raw, CopyRect), qui sert la session VNC d'Avash
(`src/vnc.rs`). Les dépendances de développement (`minifb`, qui tire X11) et
le profil de compilation, ignoré hors racine, sont retirés du `Cargo.toml`.
Six familles de changements, chacune avec son test, à côté du code ou dans
`src/client/tests_hostiles.rs` (un serveur entier scénarisé dans un tampon) :

- **Ce qu'un serveur fait allouer.** Chaque longueur lue sur le fil (ZRLE,
  Tight, texte du presse-papiers) et chaque rectangle devenaient une
  allocation à la taille dictée par le serveur, dans un `Vec` non initialisé
  (`set_len`) : 65535 × 65535 × 4, soit 17 Gio, et le processus meurt avec la
  session. `codec::tampon` borne toute allocation à 8192 × 8192 × 4 octets et
  la met à zéro ; la résolution annoncée (à l'entrée et par le pseudo-codage
  DesktopSize) est refusée au-delà de 8192 dans chaque dimension ; un
  rectangle qui déborde du cadre est refusé avant qu'un décodeur n'alloue.
  Le texte (presse-papiers `ServerCutText`, nom du bureau) a sa propre borne,
  `codec::TEXTE_MAX` (16 Mio), celle des pixels laissant un serveur faire
  allouer 256 Mio de texte à tout moment. Un `ServerCutText` plus long n'est pas
  une attaque pour autant (il suffit de copier un grand journal) : il est lu et
  jeté, `VncEvent::TexteTropLong` le dit dès l'annonce, et la session continue.
  Au-delà de `codec::TEXTE_JETE_MAX` (256 Mio), la session se ferme par une
  erreur : le flux n'a rien pour sauter un message, et rien d'autre n'arrive tant
  qu'il dure. La forme étendue (longueur négative), que le portage n'annonce pas,
  tombe dans ce cas. Tests `un_texte_trop_long_est_jete_et_la_session_continue`,
  `un_texte_trop_long_qui_ne_vient_pas_se_dit_et_laisse_fermer` et
  `un_texte_demesure_ferme_la_session_sans_attendre_ses_octets`.
- **Deux comportements indéfinis et deux paniques.** Le résultat
  d'authentification (un `u32` du serveur) était transmuté vers une
  énumération à deux variantes ; un message `SetColorMapEntries` tombait sur
  `unimplemented!` ; une liste de types de sécurité vide sur `assert!`. Tout
  cela devient une erreur qui ferme la session en le disant.
- **La file des événements et le verrou.** `recv_event` garde le verrou du
  client pendant toute son attente : une tâche qui attend une image empêche
  toute autre d'envoyer une frappe par `input`, jusqu'à l'image suivante.
  `VncClient::take_events` détache la file ; l'appelant attend sans verrou et
  ne prend le verrou que pour écrire. `set_screen` suit la taille du cadre
  pour que les demandes de mise à jour couvrent tout le bureau après un
  agrandissement.
- **Ce qu'un serveur fait lire.** La raison qui suit un refus (mot de passe
  refusé, ou connexion refusée faute de type de sécurité, RFB 3.8 7.1.2) est
  précédée de sa longueur ; le paquet lisait cette longueur pour la jeter et
  ramassait la suite par `read_to_string`, qui n'a d'autre fin que la fermeture
  du flux. Un serveur qui refuse puis garde la connexion ouverte tenait le
  sidecar en lecture jusqu'au délai de connexion (25 s), à empiler en mémoire
  tout ce qu'il y déversait. `auth::lire_raison` s'en tient désormais à la
  longueur annoncée, bornée à 1024 octets, et une fin de flux y reste un refus.
- **Fin propre ou coupure.** Une erreur de lecture ou d'écriture sur le flux
  (connexion réinitialisée) parvenait au décodeur comme une fin de flux, que
  rien ne distinguait d'une fermeture voulue par le serveur. La boucle réseau
  (`connection.rs`) lui transmet désormais l'erreur elle-même :
  elle sort en `VncEvent::Error`, et seule une vraie fin de flux ferme la file
  sans erreur. Le sidecar s'en sert pour taire une fin de session voulue.
- **Lire pendant qu'on écrit.** La boucle réseau attendait la fin de l'écriture
  d'un message avant de relire le flux. Un grand texte collé pendant que le
  serveur envoie une grande image bloquait les deux côtés, quand le serveur ne
  relit pas tant qu'il écrit. `async_connection_process_loop` partage le flux
  (`tokio::io::split`) et mène l'écriture à part, dans la même tâche ; chaque
  message écrit est aussi vidé (`flush`), pour que TLS n'en garde pas la fin.
  Test `un_grand_collage_n_arrete_pas_la_lecture`, dans `connection.rs`.

Et un détail de protocole : le texte du presse-papiers voyage en Latin-1
(RFC 6143, 7.5.6), un octet par caractère, mais beaucoup de serveurs y mettent
de l'UTF-8 ; `src/presse_papiers.rs` décide du codage par une heuristique
bornée, décrite en tête du fichier.

**Un ajout, VeNCrypt.** Le paquet ne connaissait que les types de sécurité
None et VncAuth, donc tout passait en clair. `VncConnector::set_tls_upgrader`
reçoit une fermeture qui monte TLS sur le flux ; quand le serveur annonce le
type 19 (VeNCrypt), `connector::vencrypt` négocie la version 0.2, choisit
X509Vnc (261) sinon X509None (260), refuse les sous-types TLS anonymes (qui
ne présentent aucun certificat, donc rien à épingler) par une erreur typée,
`VncError::VeNCryptSansX509`, qui dit si un type RFB classique était offert
(le sidecar se reconnecte alors sans VeNCrypt), remonte le flux par la
fermeture, puis reprend l'authentification classique. Le montage lui-même
(rustls, épinglage TOFU sous `vnc:<hôte>:<port>`) reste dans le sidecar,
`src/vnc_tls.rs` : le paquet ne dépend d'aucune bibliothèque TLS. Testé
contre TigerVNC et contre le serveur de test, dont `src/vencrypt.rs` joue le
terminateur TLS.

**Un refus, le clair.** `VncConnector::refuser_clair(true)` interdit toute
session qui ne passe pas par VeNCrypt : la bibliothèque rend `VncError::ClairRefuse`
après avoir lu la liste des types de sécurité et avant d'en choisir un, donc
avant la réponse au défi DES et avant `ClientInit` (RFB 3.3 compris, où le
serveur impose le type). Le sidecar le pose quand l'utilisateur n'a pas
accordé le VNC en clair et que le serveur n'est pas sur la boucle locale.

**Une exigence, TLS pour un serveur épinglé.** `VncConnector::exiger_tls`
reçoit la ligne `vnc:<hôte>:<port>` d'un serveur déjà connu sous TLS : toute
session qui ne passerait pas par VeNCrypt est alors refusée, et l'erreur nomme
la ligne à retirer. Un serveur épinglé n'est jamais rétrogradé.

## `ironrdp-rdpdr` : la liste de périphériques part même vide

Copie de `ironrdp-rdpdr` 0.7.0 (redirection de périphériques, MS-RDPEFS), qui
porte le lecteur partagé du sidecar (`src/disque.rs`). Un seul changement, dans
`src/lib.rs`, `handle_client_id_confirm` ; le `rustfmt.toml` reproduit le style
d'IronRDP pour que `diff -r` avec crates.io reste lisible, et `test = false` est
retiré du manifeste, comme pour les autres paquets.

Le défaut : à la Server Client ID Confirm d'un serveur dont la version mineure
n'est pas 5, le paquet n'annonce que les cartes à puce et garde les lecteurs
pour la Server User Logged On ; sans carte à puce, il n'envoie **rien**. Or un
serveur récent (rdpdr 1.13) attend une Client Device List Announce à
ce moment-là avant d'envoyer la Server User Logged On : le dialogue s'arrête à
la confirmation, et aucun lecteur n'est annoncé. Le serveur de test et
xfreerdp n'attendent pas ce message. mstsc et FreeRDP envoient toujours cette
liste, à zéro périphérique s'il le faut (MS-RDPEFS 2.2.2.9) ; le paquet fait
désormais de même. Deux tests dans `src/lib.rs` : la liste vide part à la
confirmation d'un serveur récent et le lecteur attend l'ouverture de session ;
un serveur 5.1 reçoit tout d'un coup.

Note d'usage : un serveur dont la session de l'utilisateur est déjà ouverte
n'émet pas de Server User Logged On à la reconnexion, et le lecteur n'y
apparaît qu'à la prochaine ouverture de session. C'est le comportement de
Windows, indépendant de ce correctif.


## `ironrdp-svc` : le réassemblage des morceaux d'un canal statique était illimité

Copie d'`ironrdp-svc` 0.8.0 avec **un seul changement**, dans `src/lib.rs`
(`ChunkProcessor::dechunkify` et `process_header`). `diff -r` avec la version de
crates.io ne doit signaler que ce fichier (et le manifeste : `test = false`
retiré du `[lib]` pour que les tests s'exécutent, plus un `rustfmt.toml` au
style d'IronRDP). Ce paquet n'a aucun `#[expect]` à convertir.

### Le défaut

`dechunkify` réassemble les morceaux d'un PDU de canal statique dans un
`Vec<u8>` (`chunked_pdu`) : chaque morceau porte un CHANNEL_PDU_HEADER dont le
champ `length` donne la longueur totale du PDU, et le drapeau
`CHANNEL_FLAG_LAST` marque le dernier morceau. Le code décodait l'en-tête,
**ignorait `length`**, et étendait le tampon sans aucune borne jusqu'à voir
`FLAG_LAST`. Deux abus, pilotables par le serveur sur **n'importe quel** canal
statique (cliprdr, rdpdr, rdpsnd, drdynvc) puisque tous passent par
`StaticVirtualChannel::process` :

- des morceaux `FIRST` puis intermédiaires **sans jamais** poser `FLAG_LAST` :
  `chunked_pdu` grossit sans fin (1 Gio, 2 Gio…) jusqu'à l'OOM ;
- une réponse géante (une FormatDataResponse d'un gigaoctet en réponse à une
  demande de presse-papiers) : tout est réassemblé avant le moindre contrôle.

Le « plafond 8 Mio » du presse-papiers (`presse_papiers.rs`) ne borne, lui,
que la transmission au front : il s'applique à un texte **déjà** réassemblé et
décodé, trop tard pour la mémoire.

### Le correctif

`process_header` rend désormais aussi le `length` annoncé. `dechunkify` refuse,
**avant d'allouer**, un `length` au-delà de `REASSEMBLAGE_MAX` (16 Mio, de quoi
couvrir texte, listes de fichiers et son) puis un cumul qui dépasserait ce
plafond, en vidant le tampon et en rendant une erreur de champ invalide. Le
processus RDP étant isolé de russh, un OOM ne tuerait que la session RDP
courante, mais un déni de service déclenchable par le serveur reste un déni de
service. Quatre tests dans `src/lib.rs` (`tests_reassemblage`) : un flux sans
`FLAG_LAST` refusé avant l'OOM, un `length` géant refusé sans allouer, un PDU
complet raisonnable qui passe, et la valeur du plafond.

### À retirer quand l'amont corrigera

Défaut d'IronRDP, pas propre à Avash : dès qu'une version publiée borne le
réassemblage, supprimer ce répertoire et sa ligne `[patch.crates-io]` (et son
chemin dans `fuzz/rdp/Cargo.toml`).

## `ironrdp-dvc` : le réassemblage d'un message de canal dynamique était illimité

Copie d'`ironrdp-dvc` 0.8.0 avec **un seul changement**, dans
`src/complete_data.rs`. `diff -r` avec la version de crates.io ne doit signaler
que ce fichier, la retouche mécanique des `#[expect]` (`src/lib.rs`,
`src/pdu.rs`), le manifeste (`test = false` retiré du `[lib]`) et un
`rustfmt.toml` au style d'IronRDP.

### Le défaut

Un message de canal dynamique trop long pour un PDU arrive en un `DATA_FIRST`,
dont le champ `Length` (un `u32`) annonce la taille totale, puis en `DATA`
successifs. `CompleteData` ajoutait chaque `DATA` au tampon tant que le cumul
restait sous ce `Length`, sans autre borne : un serveur annonçait 4 Gio puis
envoyait des `DATA` sans fin, et la mémoire du processus suivait. Le plafond de
16 Mio d'`ironrdp-svc` ne borne qu'un PDU du canal statique `drdynvc`, pas le
message dynamique reconstitué au-dessus. Le canal d'affichage
(`Microsoft::Windows::RDS::DisplayControl`) est toujours ouvert : aucun accord
n'est nécessaire pour l'atteindre.

### Le correctif

`process_data_first_pdu` refuse un `Length` au-delà de `MESSAGE_MAX` (16 Mio,
comme le canal statique) avant d'accumuler quoi que ce soit, tampon vidé, par
une erreur de champ invalide qui ferme la session. Deux tests
(`tests_reassemblage`) : un `DATA_FIRST` de 1 Gio refusé sans accumuler les
`DATA` qui suivent, un message fragmenté ordinaire reconstitué.

### À retirer quand l'amont corrigera

Dès qu'une version publiée borne ce réassemblage, supprimer ce répertoire, sa
ligne `[patch.crates-io]` et son chemin dans `fuzz/rdp/Cargo.toml`.

## `ironrdp-graphics` : une composante hostile faisait déborder la conversion de couleurs

Trouvé par la cible cargo-fuzz `egfx_progressif`. `ycbcr_to_rgba` et
`ycbcr_to_argb` passent les composantes à `yuv` (0.8.20), qui calcule
`y + 4096` sur un `i16` (au-delà de 28 671, l'addition déborde), puis, sur un
`i32` et sans contrôle, `(y + 4096) × 65 536` plus ou moins les chrominances
multipliées par leurs coefficients (jusqu'à 115 993 pour le bleu) : une
luminance juste sous cette borne et des chrominances extrêmes débordent encore.
En debug, le processus RDP panique ; en release, le calcul boucle et donne des
couleurs fausses. Aucun pixel valide n'approche ces valeurs : elles ne viennent
que d'un flux hostile ou corrompu.

`color_conversion.rs` sature les **trois** composantes dans [-8192, 8191] avant
l'appel. Un pixel valide vaut `(composante − 128) × 32`, soit [-4096, 4095] :
la borne en laisse le double, et chaque calcul de `yuv` reste sous 1,8 × 10⁹.
La copie ne se fait que lorsqu'une valeur dépasse (un flux valide n'est pas
recopié). Tests :
`une_luminance_hostile_ne_fait_pas_paniquer_la_conversion`,
`des_chrominances_hostiles_ne_font_pas_paniquer_la_conversion` (les coins de
l'espace des i16) et `une_luminance_valide_n_est_pas_touchee` (mêmes pixels
que l'appel direct).

### À retirer quand l'amont corrigera

Le défaut est dans `yuv` ; si une version de `yuv` ou d'IronRDP borne les
composantes elle-même, retirer `composante_bornee` et ses tests.


## `ironrdp-pdu` : le Deactivate All de xrdp tient en six octets

Dans `src/rdp/headers.rs` (`ShareControlHeader::decode`). Quand il accepte un
changement de définition, xrdp (0.9.21 au moins) ouvre la renégociation par un
Deactivate All réduit aux trois premiers champs de l'en-tête Share Control :
longueur, type, source. Ni `shareId`, ni descripteur de source ; son
`xrdp_rdp_send_deactivate` porte le commentaire « why are all the fields
missing from the TS_DEACTIVATE_ALL_PDU ». Octets envoyés par xrdp 0.9.21.1 :

    06 00 16 00 ef 03

L'amont tolérait déjà l'absence du descripteur de source, mais lisait le
`shareId` avant de connaître le type : « not enough bytes provided to decode:
received 6 bytes, expected 10 bytes », et la session se fermait au premier
redimensionnement de la fenêtre. mstsc et FreeRDP acceptent ce PDU court.

xrdp ne renégocie qu'avec un client dont le build dépasse 419 ; sinon, il
redimensionne sa session sans rien envoyer et l'écran reste figé (voir
`build_config` dans `src/connexion.rs`). Les deux corrections vont ensemble :
annoncer un build sans accepter ce PDU changerait un écran figé en session
fermée.

Le décodeur lit désormais les six premiers octets, puis, pour le seul
Deactivate All, admet que le `shareId` manque (rendu à zéro : personne ne le
lit, la réactivation prend celui du Demand Active qui suit). Tout autre PDU
tronqué avant son `shareId` reste refusé. Tests :
`le_deactivate_all_de_xrdp_tient_en_six_octets` et
`un_autre_pdu_tronque_avant_le_share_id_reste_refuse`.

### À retirer quand l'amont corrigera

Dès qu'une version publiée d'`ironrdp-pdu` accepte ce Deactivate All court.

## `ironrdp-connector` et `ironrdp-pdu` : la sécurité RDP standard, sur consentement

Deux changements, dans `ironrdp-connector/src/{lib.rs, connection.rs}` et
`ironrdp-pdu/src/gcc/security_data.rs`.

IronRDP ne parle pas la sécurité RDP standard (MS-RDPBCGR §5.3 : RC4, échange
de clé RSA, serveur non authentifié) et refusait de la demander : « standard
RDP security is not supported ». Avash la parle comme un mode dégradé, sur
consentement explicite, pour les serveurs qui ne proposent rien d'autre (par
exemple un xrdp dont le service ne peut pas lire sa clé privée). Tout le
chiffrement vit hors des paquets portés, dans
`rdp-sidecar/src/securite_standard.rs` : un transcodeur posé entre IronRDP et
la socket. Les paquets portés ne reçoivent que ce qu'il faut pour que la
négociation passe :

- `Config::standard_rdp_security` (connecteur) : quand il est vrai, la
  requête X.224 ne porte aucun protocole (PROTOCOL_RDP), et une sélection vide
  du serveur est acceptée. Faux, rien ne change : l'ancienne erreur demeure ;
- le bloc de sécurité du client (`ClientSecurityData`) annonce
  `ENCRYPTION_METHOD_128BIT`, et elle seule, quand le protocole retenu est la
  sécurité standard. Les variantes à 40 et 56 bits et FIPS ne sont jamais
  annoncées ;
- `MAX_SERVER_CERT_LEN` (bloc de sécurité du serveur) passe de 1024 octets à
  16 Kio : 1024 suffisent au certificat propriétaire, pas à une chaîne X.509,
  que la spécification autorise (MS-RDPBCGR 2.2.1.4.3.1) et qu'emploient les
  serveurs Windows qui gèrent des licences RDS. La borne reste une borne.

Le connecteur ne chiffre rien lui-même : poser `standard_rdp_security` sans le
transcodeur enverrait les identifiants en clair. Le seul appelant est
`connexion::connecter_standard`, qui pose les deux ensemble.

### Vérification

Contre xrdp 0.9.21.1 (conteneurs `standard` de `conformite/`) : la connexion
aboutit, l'écran s'affiche, les clés se renouvellent dans les deux sens sans
rupture (`scripts/conformite.sh standard`). Un xrdp réglé en `crypt_level=low`,
`medium`, `none` ou `fips` est refusé avec son explication. L'analyse de la
chaîne X.509 est testée sur la chaîne authentique des tests de licence
d'ironrdp-pdu.

### À retirer quand l'amont corrigera

Ce mode est propre à Avash, l'amont n'a pas de raison de le reprendre : ces
trois changements restent tant que le mode existe. À chaque montée de version
du connecteur, vérifier que `create_gcc_blocks` et l'état
`ConnectionInitiationWaitConfirm` portent encore les deux gardes (les tests
`tests_securite_standard` de `connexion.rs` et la conformité rougissent sinon).

## `ironrdp-graphics` : une image annoncée immense faisait réserver des gigaoctets

Report de correctifs amont (`ironrdp-graphics` 0.10.0), dans `src/rle.rs`
(`decompress_helper`), `src/rdp6/rle.rs` (`min_compressed_plane_size`) et
`src/rdp6/bitmap_stream/decoder.rs` (`init`, `decode`). Une mise à jour bitmap
porte une largeur et une hauteur sur 16 bits, que rien ne rapprochait du corps
reçu. Le décodeur RLE dimensionnait sa sortie à `largeur × hauteur ×
profondeur` avant de lire un octet, et le décodeur RDP 6.0 réservait `largeur ×
hauteur × 3` : une mise à jour de deux octets qui annonce 65 535 × 65 535 fait
demander 12 Gio. L'allocation échoue et le processus RDP s'arrête, hors de
portée d'un `catch_unwind`.

Le décodeur RLE refuse désormais une dimension au-delà de 8 192 pixels
(`RleError::DimensionsTooLarge`), la plus grande largeur de bureau des serveurs
Windows actuels. Le décodeur RDP 6.0 refuse une image dont le produit des
dimensions déborde, puis un corps trop court pour elle : un plan compressé
compte au moins un segment par ligne, et un segment décode au plus 47 valeurs.
La réservation ne vient qu'après la décompression des plans. Une image valide
se décode comme avant.

Tests : les trois de l'amont (`width_over_the_decode_limit_is_rejected_before_allocating`,
`height_over_the_decode_limit_is_rejected_before_allocating`,
`dimensions_at_the_decode_limit_are_not_rejected_by_the_dimension_check`) et
trois ajoutés dans `decoder.rs` (`tests_dimensions_hostiles` : l'image immense
refusée sans rien réserver, que ses plans soient annoncés compressés ou bruts,
et une image d'un pixel qui se décode toujours).

### À retirer quand l'amont sera repris

Ces lignes sont celles de l'amont : elles disparaissent avec la montée
d'`ironrdp-graphics` à 0.10.0 ou plus (voir « Écart avec l'amont »).

## `ironrdp-pdu` : un module RSA nul arrêtait l'échange de licence

Report d'un correctif amont (`ironrdp-pdu` 0.11.0), dans `src/crypto/rsa.rs`.
Pendant l'échange de licence, `encrypt_with_public_key` élève le secret à la
puissance de l'exposant, modulo le module lu dans le certificat du serveur,
sans contrôle : un module nul fait paniquer `num-bigint` et emporte la
connexion. Un module de moins de 512 bits est désormais refusé par une erreur
(`MIN_MODULUS_BITS`). 512 bits est la taille de la clé d'un certificat
propriétaire : aucun serveur conforme n'est en dessous.

Quatre tests ajoutés (`tests_module_hostile`) : le module nul, seul puis
arrivé dans un certificat propriétaire, un module de 511 bits, et un module de
512 bits qui chiffre toujours.

## `ironrdp-pdu` : les secrets de l'échange de licence sortaient par `Debug`

Report de correctifs amont (`ironrdp-pdu` 0.10.0 et 0.11.1), dans
`src/rdp/server_license/` (`mod.rs` et les modules de chaque message),
`src/rdp/session_info/logon_extended.rs` et `src/rdp/client_info.rs`. Le
`Debug` dérivé des messages de licence, de `LicenseEncryptionData` et du
cookie de reconnexion automatique imprimait leurs octets : secret prémaître,
clés de licence et de MAC, aléas, licence, vérificateur de reconnexion
partaient dans toute trace qui les décrit, celles du connecteur comprises
(`license_exchange.rs`).

Ces types écrivent désormais leur `Debug` à la main : un champ sensible des
messages de licence n'y laisse que sa longueur (`<48 bytes withheld>`), et le
cookie de reconnexion n'y figure plus. Les noms d'utilisateur et de
machine de la demande de licence, la chaîne de certificats, le module et la
signature du serveur suivent la même règle, comme chez l'amont. Aucun
encodage ni décodage ne change.

Écart avec l'amont : son `Debug` d'`ExtendedClientOptionalInfo` montre aussi
`auto_reconnect`, la forme analysée du cookie, absente de cette version ; la
ligne n'est pas reprise. Tests : les deux de l'amont
(`debug_output_withholds_keying_material_and_licenses`,
`auto_reconnect_random_is_redacted_from_debug_output`) et un ajouté
(`le_cookie_de_reconnexion_ne_sort_pas_du_debug`, celui de l'amont s'appuyant
sur le type absent).

### À retirer quand l'amont sera repris

Les deux sections d'`ironrdp-pdu` ci-dessus disparaissent avec sa montée à
0.11.1 ou plus.

## `ironrdp-session` : une tuile RemoteFX placée hors de la plage des coordonnées

Report partiel d'un correctif amont (`ironrdp-session` 0.14.0), dans
`src/rfx.rs` (`tiles_to_rectangles`, `process_frame`). Le rectangle d'une
tuile se calculait en `u16` sans contrôle (`destination.left + x × 64`) : un
index de tuile au-delà de 1 023, ou une destination qui pousse la tuile
au-delà de 65 535, faisait paniquer la multiplication sous `overflow-checks`
et posait la tuile ailleurs en release. Une tuile qui commence hors de la
plage est désormais ignorée, avec une trace `debug`, et celle qui la chevauche
est coupée à sa fin. Le saut est dans la boucle de recopie de notre décodage
par lots : la tuile ignorée est décodée, bornée par le lot, puis laissée.

Trois tests ajoutés (`tests_tuiles_hors_plage`), sur une vraie trame : une
tuile valide garde sa place, un index hors plage est ignoré, une destination
qui pousse la tuile hors plage aussi.

Deux pièces du même correctif amont ne sont pas reprises, parce qu'elles
changent le rendu d'une entrée valide : les rectangles de découpe
(`clipping_rectangles`, dont l'amont déplace la butée quand la destination
n'est pas à l'origine) et la destination des Surface Bits (`fast_path.rs`, que
l'amont remplace par le coin haut-gauche plus la taille du bitmap). Leur
soustraction sur un rectangle nul panique encore sous `overflow-checks` ; en
release, la garde `rect_fits` écarte le rectangle (section « Débordement sur
un rectangle dégénéré »).

## Écart avec l'amont

Les copies sont celles de la façade `ironrdp` 0.17 : connector 0.10.0,
session 0.11.0, pdu 0.9.0, graphics 0.9.0, svc 0.8.0, dvc 0.8.0, rdpdr 0.7.0.
L'amont a publié depuis (relevé de décembre 2026) connector 0.13.0, session
0.14.1, pdu 0.11.1, graphics 0.11.2, svc 0.10.1, dvc 0.10.1 et rdpdr 0.9.1.
Ces sept paquets ne montent qu'ensemble : `ironrdp-core` et `ironrdp-pdu`
changent de version majeure, tous les autres en dépendent, et la façade
n'accepte que les versions de sa série. La montée est donc une migration, avec la session, le
connecteur et le décodage progressif à réécrire contre de nouvelles API ; le
job « Paquets portés » du workflow Qualité signale l'écart à chaque passage.

En attendant, les correctifs de sécurité de l'amont qui ne refusent que des
entrées hostiles sont reportés un à un (sections « Report » ci-dessus). Ceux
qui changent le dialogue avec un serveur ou le rendu d'une entrée valide
attendent la migration : le rapprochement de chaque fragment d'un canal
statique avec la longueur annoncée (`ironrdp-svc` 0.10.1 ; notre plafond de
16 Mio borne déjà la mémoire), et les deux pièces d'`ironrdp-session` nommées
plus haut.
