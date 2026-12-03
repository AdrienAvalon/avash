# Correctifs portés sur IronRDP et vnc-rs

Six crates sont copiés ici, chacun avec quelques changements ciblés, décrits section par section.

Une retouche mécanique s'y ajoute, sans rapport avec les défauts : les
`#[expect(lint)]` deviennent `#[allow(lint)]`. Hors de leur espace de travail
d'origine, les lints attendus ne sont pas activés, l'attente devient « non
satisfaite » et bruite chaque compilation. `diff -r` avec les
versions de crates.io ne doit signaler que le fichier nommé dans chaque section.

## `ironrdp-session` — l'affichage part en biais sur xrdp

Ce répertoire contient une copie de `ironrdp-session` 0.11.0 avec **un seul
changement**, dans `src/fast_path.rs`. Tout le reste est identique à l'amont ;
`diff -r` avec la version de crates.io ne doit signaler que ce fichier.

## Le défaut

RDP autorise `bitmapWidth` à dépasser la largeur du rectangle de destination
(MS-RDPBCGR 2.2.9.1.1.3.1.2.2). xrdp s'en sert : il complète ses tuiles à un
multiple de 4 et annonce, par exemple, 340 pixels de large pour un rectangle
qui n'en fait que 337.

Le décodeur écrit alors le tampon à la largeur du **bitmap**, puis les
fonctions `apply_*` le relisent en le découpant à la largeur du **rectangle**.
Chaque ligne glisse de la différence, et l'image part en biais — d'autant plus
que l'on descend.

Le chemin **non compressé** retire déjà ce remplissage, avec un commentaire qui
cite la spécification. Les chemins **compressés** — RDP 6.0 en 32 bits et RLE
entrelacé — ne le font pas. C'est là le défaut.

Le correctif avait d'abord été recopié format par format, et la copie avait
sauté le RLE **8 bits indexé** : une session négociée en profondeur 8 bits
restait cisaillée. Repéré par l'audit du 9 septembre 2026. Les quatre formats
RLE passent désormais par un seul point de décision, `appliquer_bitmap_rle`,
pour que l'oubli ne puisse pas se reproduire.

## Constaté, pas supposé

Mesuré contre un xrdp réel (SLED-15), en instrumentant le décodeur :

    comprime=true bpp=32 bmp=340x12 rect=337x12   (70 fois)
    comprime=true bpp=32 bmp=352x11 rect=350x11   (38 fois)
    comprime=true bpp=32 bmp=88x30  rect=85x30

Avant le correctif, la fenêtre de connexion xrdp était illisible, cisaillée en
diagonale. Après, elle est nette. Un serveur Windows (Server 2025), qui n'ajoute
jamais ce remplissage, rend exactement pareil avant et après.

## À retirer quand l'amont corrigera

Ce n'est pas un correctif propre à avash : c'est un défaut d'IronRDP qui touche
tout client parlant à xrdp. Dès qu'une version publiée le corrige, supprimer ce
répertoire et la section `[patch.crates-io]` de `rdp-sidecar/Cargo.toml`.


## `ironrdp-session` — un serveur hostile fait tomber le client

Deux défauts distincts dans `src/image.rs` et `src/fast_path.rs`, trouvés par
**fuzzing par mutation sur un enregistrement réel** (voir `src/magnetoscope.rs`).
Un serveur RDP est une entrée non fiable : rien n'oblige celui d'en face à être
bienveillant, ni même correct.

### Écriture hors du tampon

Les fonctions `apply_*` vérifient que le RECTANGLE de destination tient dans
l'image. Rien ne bornait la quantité de données reçue : un serveur envoyant plus
de lignes que le rectangle n'en contient faisait écrire au-delà du tampon.

    index out of bounds: the len is 1228800 but the index is 81776640

Rust arrête l'écriture — il n'y a pas de corruption mémoire — mais le processus
meurt, et avec lui une session établie. Six chemins étaient concernés : aucun ne
bornait le nombre de lignes.

### Débordement sur un rectangle dégénéré

`InclusiveRectangle::width()` calcule `droite - gauche + 1` en supposant
l'invariant `gauche <= droite`. `rect_fits` vérifiait que le rectangle tient
dans l'image, jamais que ses bords sont dans l'ordre. Un rectangle dégénéré
passait la garde puis faisait déborder la soustraction.

Corrigé en deux endroits — la garde elle-même, et le rejet en amont dans le
traitement des mises à jour — parce que la largeur est parfois calculée avant
d'atteindre la garde.

## Deux paniques de plus sur le chemin graphique

Le fuzzing par mutation, étendu à un enregistrement GNOME Remote Desktop, a
montré qu'un flux corrompu pouvait arrêter le processus depuis deux endroits :
la décompression ZGFX (`ironrdp-graphics`, indexation d'une fenêtre glissante)
et la conversion YCbCr (la caisse `yuv`, arithmétique sur des coefficients hors
plage). Ces deux paquets ne sont pas portés ici ; le sidecar isole donc les
appels, et une image illisible reste une image illisible au lieu de couper
toutes les sessions ouvertes.

Ce n'est pas une correction en amont mais un confinement, assumé comme tel :
patcher trois bibliothèques tierces pour un décodeur de pixels serait
disproportionné, et le confinement se teste (`progressif.rs`, campagne de
fuzzing).

## GNOME Remote Desktop ferme sans rien dire

Deux changements liés, dans `ironrdp-connector/src/connection.rs` et
`ironrdp-session/src/{x224/mod.rs, redirection.rs}`.

### Le drapeau qui manquait

GNOME Remote Desktop **exige** que le client annonce le pipeline graphique
(`RNS_UD_CS_SUPPORT_DYNVC_GFX_PROTOCOL`). Sans lui, il ferme la connexion avant
d'envoyer `ServerDemandActive` : le client ne voit qu'une désactivation suivie
d'une coupure, sans la moindre explication. C'est exactement le symptôme
qu'avash présentait, et qu'aucune lecture du code n'aurait expliqué — la
réponse est venue d'une [issue du projet Haven][haven-117], trouvée en
cherchant sur le web.

Vérifié dans les deux sens : avec le drapeau, la connexion aboutit ; et son
ajout ne change rien pour Windows Server 2025, un autre Windows et un xrdp, qui
rendent leur image exactement comme avant. Un serveur ne bascule sur EGFX que si
le client ouvre aussi le canal dynamique correspondant.

[haven-117]: https://github.com/GlassHaven/Haven/issues/117

### Le PDU de redirection, illisible

IronRDP connaît le type `ServerRedirect` (0x0A) mais `ShareControlPdu::from_type`
le rejette : « unexpected share control PDU type ». Or c'est ce qu'envoie GNOME
Remote Desktop une fois la session ouverte, pour renvoyer le client vers la
session de l'utilisateur.

Le décodeur vit dans `ironrdp-session/src/redirection.rs`. Un détail vérifié sur
les octets d'un vrai serveur : la charge commence **huit** octets après le début
du PDU — six d'en-tête Share Control, puis deux de remplissage. Avec six, tous
les champs glissaient de deux et le jeton devenait illisible.

Ce qu'un vrai serveur envoie :

    RedirFlags = 0x0001c016
    LoadBalanceInfo (25 o) = "Cookie: msts=2464288595\r\n"

avash lit la demande **et la suit** depuis la 0.5.0 : reconnexion avec le jeton
de routage, puis échange RDSTLS avec les identifiants à usage unique — seul
mécanisme que ces identifiants acceptent. La couche protocole EGFX, absente
d'IronRDP, est écrite dans le sidecar (`egfx.rs`, `progressif.rs`) ; la
bibliothèque n'en fournissait que les **codecs** (`zgfx`, `progressive`,
`clearcodec`).

### Tolérer ce qui s'intercale avant la réactivation

Dans `ironrdp-connector/src/connection_activation.rs`. Après une redirection,
GNOME Remote Desktop glisse d'autres PDU entre le *Deactivate All* et le *Server
Demand Active* attendu — informations de session, disposition des moniteurs,
code d'erreur. IronRDP ne tolérait que le *Deactivate All* et refusait le reste
avec « unexpected Share Control PDU », ce qui fermait la session juste avant
qu'elle ne devienne utilisable. Un client réel les ignore et continue
d'attendre ; c'est ce que fait le paquet porté, en journalisant ce qu'il écarte.

C'est ce correctif qui a rendu lisible le vrai message du serveur : un
`ServerSetErrorInfo(BadCapabilities)`, jusque-là englouti par le refus.

### Les tests du paquet porté ne s'exécutaient pas

`test = false` dans les `Cargo.toml` vendorisés, hérité du dépôt amont. Les
quatorze tests écrits ici — décalage des tuiles, redirection, capacités
précoces, autodétection — passaient pour verts sans jamais tourner, ni en local
ni en intégration continue, y compris derrière les lignes `cargo test -p
ironrdp-session` du fichier de CI, qui ne lançaient rien. Réactivé.

## `ironrdp-connector` — sans l'ouverture de session par carte à puce

Dans `Cargo.toml`, `src/lib.rs`, `src/credssp.rs` et `src/connection.rs`.
L'amont active la fonctionnalité `scard` de sspi pour proposer
`Credentials::SmartCard`. Avash ne s'authentifie que par nom et mot de passe :
cette voie n'était jamais empruntée, mais elle faisait entrer dans le processus
de bureau distant `winscard`, `cryptoki`, `iso7816` et `heapless` 0.7.17.

Le 18 novembre 2026, neuf avis « unsound » ont été publiés contre `heapless`
(RUSTSEC-2026-0574 à 0582 : libération puis réutilisation, états incohérents,
course dans la pile sans verrou), corrigés seulement en 0.9.4 quand `iso7816`
retient la 0.7. La chaîne a rougi le 21 novembre. Plutôt qu'accepter neuf avis
pour du code qu'on n'appelle pas, le paquet porté perd la variante
`SmartCard`, la structure `SmartCardIdentity`, le drapeau
`PASSWORD_IS_SC_PIN` et les deux fonctions qui lisaient le nom dans le
certificat de la carte : les quatre paquets quittent l'arbre.

À rétablir le jour où Avash voudra la carte à puce, et pas avant qu'`iso7816`
ait quitté `heapless` 0.7.

## `ironrdp-connector` — la connexion reste suspendue sans fin

Dans `src/connection.rs`. La détection automatique des caractéristiques réseau
([MS-RDPBCGR] 2.2.14) se déroule ainsi : le serveur envoie *Bandwidth Measure
Start*, une ou plusieurs charges, puis *Stop* — et attend des *Bandwidth Measure
Results*.

La version amont ne répond qu'au RTT. Son commentaire explicite l'hypothèse :

> the server proceeds to licensing whether or not it receives them, so skipping
> them does not stall the sequence

Contre un serveur réel du parc de test, cette hypothèse est fausse. Le serveur
attend les résultats, ne les reçoit jamais, et la séquence reste suspendue là —
pour toujours, sans un mot. La trace le montre sans ambiguïté :

    Wait for PDU  connector.state="ConnectTimeAutoDetection"
    PDU received  length=25
    PDU received  length=16347      <- la charge de mesure
    Wait for PDU  connector.state="ConnectTimeAutoDetection"   <- et plus rien

La mesure est donc réellement effectuée : instant de départ au *Start*, cumul
des octets à chaque charge — **y compris celle que porte le *Stop* lui-même à la
connexion** —, puis réponse avec le délai et le volume.

Après ce correctif, la séquence franchit la licence et atteint l'échange de
capacités. Sur ce serveur-là elle échoue ensuite pour une raison qui lui est
propre, mais elle échoue **en le disant**, au lieu de rester pendue.

## `ironrdp-connector` : les capacités d'affichage du serveur étaient jetées

Dans `src/connection_activation.rs` et `src/connection.rs`, trouvé par l'audit
du 27 novembre 2026 (PR-1). L'ensemble général de capacités du serveur
(MS-RDPBCGR 2.2.7.1.1) porte deux drapeaux propres au serveur,
`suppressOutputSupport` et `refreshRectSupport` : ils disent si le client peut
lui demander de cesser d'envoyer son affichage (Suppress Output, 2.2.11.3) et
de le redessiner (Refresh Rect, 2.2.11.2), et la spécification interdit
d'envoyer l'un ou l'autre à un serveur qui ne les annonce pas. L'amont lisait
cet ensemble pour la seule version de protocole, puis le jetait.

Sans eux, un bureau masqué derrière un onglet SSH restait décodé à pleine
cadence : la pause de l'interface ne retenait que l'envoi à la page, et le
serveur n'en savait rien (300 % d'un cœur au banc, mire masquée). mstsc envoie
ce PDU à chaque réduction de fenêtre.

Le paquet porté ajoute `DisplayUpdateSupport` (les deux drapeaux, tous deux
faux en l'absence d'ensemble général, le côté sûr) et la fonction
`display_update_support`, relevés à chaque activation, réactivation comprise :
ils sont portés par `ConnectionActivationState::ConnectionFinalization` et
`Finalized` (champ `display_updates`) et par `ConnectionResult`. Rien d'autre
ne change dans la séquence. Le processus RDP s'en sert dans `src/cadence.rs`.
Deux tests dans `connection_activation.rs` (`tests_mises_a_jour_d_affichage`).

À retirer quand l'amont exposera ces drapeaux.

## `ironrdp-pdu` — ClearCodec refuse toute image d'un vrai serveur

Dans `src/codecs/clearcodec/bands.rs`. Le décodeur d'une barre verticale courte
(SHORT_VBAR_CACHE_MISS, [MS-RDPEGFX] 2.2.4.1.1.2.1.1.3) lisait ses deux champs
dans l'ordre inverse de la spécification :

```rust
let y_on  = first_word >> 6;      // bits 13:6 — faux
let y_off = first_word & 0x3F;    // bits 5:0  — faux
```

alors que `shortVBarYOn` occupe les huit bits de poids faible et
`shortVBarYOff` les six suivants. La conséquence n'était pas un rendu
approximatif : `yOn` sur huit bits dépasse presque toujours `yOff` sur six, et
le contrôle de cohérence juste en dessous rejetait **chaque** image. Or
ClearCodec est le codec par lequel Windows envoie l'essentiel de son dessin sur
le canal graphique — aucun bureau Windows ne s'y affichait.

Ce qui a rendu le défaut durable : le test amont qui couvre cette fonction
composait son mot d'entrée avec la même formule que le décodeur. Il vérifiait
donc la cohérence du code avec lui-même, jamais avec le protocole, et passait au
vert pendant que le codec refusait tout. Il compose maintenant le mot comme le
fait FreeRDP — vérifié sur son source — et échouerait si l'ordre revenait.

Trouvé en forçant le canal graphique (`AVASH_EGFX=toujours`) contre deux
serveurs Windows réels, puis en comparant l'erreur à l'implémentation de
référence.

### Les tests de ce paquet non plus ne s'exécutaient pas

Même `test = false` hérité de l'amont que pour les deux autres paquets portés,
et **trois cent soixante-treize** tests concernés. Réactivé. Le compte est
vérifié par `verifier-portes.sh`, qui éprouve chaque paquet depuis son propre
répertoire : `cargo test -p` refuse en silence un paquet qui a des dépendances
de développement sans appartenir à l'espace de travail — exactement le cas de
celui-ci.

## `ironrdp-pdu` — RLEX à une seule couleur

Dans `src/codecs/clearcodec/rlex.rs`. Le sous-codec RLEX de ClearCodec
([MS-RDPEGFX] 2.2.4.6.2.2) code chaque segment par un octet compacté
(`stopIndex` sur `floor(log2(paletteCount − 1)) + 1` bits, `suiteDepth` sur le
reste) puis une longueur de série. Le parseur amont traitait la palette à UNE
couleur comme un cas à part, sans octet compacté : il lisait alors les octets
de longueur avec un décalage d'un octet par segment et refusait l'image
(« suite exceeds region pixel count »). FreeRDP (`clear_decompress_subcode_rlex`,
table `CLEAR_LOG2_FLOOR`) donne un bit à `stopIndex` dans ce cas, et garde
l'octet compacté. Windows Server envoie ainsi les coins unis de sa barre des
tâches (14×64, 64×46, 50×64 : neuf refus sur un enregistrement de vingt
secondes). Trouvé en corrélant, dans le journal du canal graphique
(`AVASH_RDP_JOURNAL_EGFX=1`), les refus et les rectangles concernés. Un test
compose un tel segment de 896 pixels.

## `ironrdp-graphics` — le sous-codec NSCodec de ClearCodec manquait

Copie d'`ironrdp-graphics` 0.9.0 avec **un seul ajout**, dans
`src/clearcodec/` : le fichier `nscodec.rs` et le bras `SubcodecId::NsCodec`
de `decode_subcodec_region` dans `mod.rs`, qui était un « pas encore
implémenté » vide. Une région codée ainsi restait donc à zéro dans le
composite, sans erreur : un rectangle noir. Or c'est par NSCodec que Windows
Server envoie les images colorées de petite taille, à commencer par les icônes
de la barre des tâches (68×24, 46×14). `SurfaceToCache` emportait ensuite le
noir et `CacheToSurface` le reposait à chaque redessin de la barre : les
« carrés noirs » signalés par le mainteneur dans un avash Windows affichant un
bureau, reproduits sans réseau par le rejeu de son enregistrement
(`windows-clearcodec-nscodec`, PDU 249 : deux images dont toute la charge est
une région NSCodec).

Le décodeur est un port de `nsc_rle_decode`, `nsc_rle_decompress_data` et
`nsc_decode` de FreeRDP (`libfreerdp/codec/nsc.c`, [MS-RDPNSC]) : quatre
plans (luma, chroma orange, chroma vert, alpha), chacun brut, compressé RLE
ou absent (tout à 0xFF), largeur de travail arrondie à 8 et hauteur à 2 quand
la chroma est sous-échantillonnée, récupération de la perte de couleur par
décalage puis lecture signée, et conversion YCoCg → BGR. Quatre tests
unitaires (RLE, image unie, chroma décalée et sous-échantillonnée, flux
menteurs), plus la fixture.

Les tests du paquet sont réactivés (`test = true`) et comptés par
`verifier-portes.sh`, comme pour les trois autres.

## `ironrdp-graphics` : le décodage RLGR lisait bit par bit

Le décodeur RLGR (`src/rlgr.rs`, `decode`), l'entropie de RemoteFX et de
RemoteFX progressif, est réécrit autour d'un lecteur de bits par mots : il
lit 64 bits d'un coup et compte une série de zéros ou de uns d'une seule
instruction, là où l'original passait par des tranches `bitvec` (`split_at`,
`leading_ones`, `load_be`) à chaque lecture. Le 26 novembre 2026, le profil
(`perf`) du processus RDP sur un bureau RemoteFX plein écran qui change à
chaque image (la mire du banc, aujourd'hui `e2e/banc/rdp.spec.js`) y mettait plus de la
moitié du temps ; sur une tuile dense, le décodage passe de 108 à 55 µs.

Le comportement est celui d'origine au bit près, flux tronqué ou hostile
compris. L'original est gardé tel quel dans `src/rlgr_reference.rs`, compilé
seulement pour les tests de la caisse et, par la fonctionnalité
`rlgr-reference` (jamais posée par le processus RDP), pour la cible `rlgr` de
`fuzz/`, qui compare les deux sorties : 1,6 million de flux en cinq minutes,
aucune différence.

Cette cible a trouvé deux débordements d'entier de l'original, en moins d'une
minute, sur la même ligne des deux décodeurs : en RLGR3, `code - val1` quand
un flux hostile annonce `val1` plus grand que le code, puis `val + 1` quand le
tour donne `u32::MAX`. Le binaire publié, compilé sans contrôle de
débordement, faisait le tour ; ce tour est désormais explicite
(`wrapping_sub`, `wrapping_add`), et le verdict reste celui du binaire
publié. Les deux flux sont des graines de la cible et un test de la caisse.

L'encodeur, que le client n'utilise pas, avait aussi un défaut : en RLGR1,
après un zéro en mode Golomb-Rice, il augmentait son paramètre de `UP_GR` au
lieu de `UQ_GR` (MS-RDPRFX 3.1.8.1.7.3, et ce que fait le décodeur), et se
désynchronisait du décodeur. Corrigé ici parce que les tests fabriquent leurs
tuiles avec lui ; l'aller-retour d'une vraie tuile est désormais vérifié.

Fichiers : `src/rlgr.rs`, `src/rlgr_reference.rs` (nouveau), `src/lib.rs` (le
module de référence), `Cargo.toml` (la fonctionnalité).

## `ironrdp-session` : les tuiles RemoteFX décodées sur un seul cœur

Dans `src/rfx.rs`, les tuiles d'une image RemoteFX se décodent en parallèle,
par lots de 256 (4 Mio, quoi qu'annonce le serveur : un TileSet peut porter
65 535 tuiles), sur au plus huit fils de la bibliothèque standard
(`std::thread::scope`, aucune dépendance de plus), puis se recopient dans
l'image dans l'ordre. Une tuile de 64×64 ne dépend d'aucune autre. La recopie
s'arrête à la première tuile en erreur, comme la boucle d'origine : l'image
garde les tuiles d'avant, et l'erreur rendue est la même. Une panique dans un
fil remonte sur le fil de la session, qui l'isole comme avant. Un test vérifie
que deux, trois, quatre ou huit fils rendent exactement les pixels et les
verdicts d'un seul.

Sur la mire 1920×1080, avec le décodeur RLGR ci-dessus : de 13 à 25 images
par seconde, le processus RDP passant d'un cœur saturé à 2,7 cœurs.

## `ironrdp-pdu` et `ironrdp-session` : un index de quantification hostile

Dans `ironrdp-pdu/src/codecs/rfx/data_messages.rs` (`TileSetPdu::decode`) et
`ironrdp-session/src/rfx.rs` (`map_tiles_data`), trouvé par l'audit du
27 novembre 2026 (SE-4). Chaque tuile RemoteFX désigne ses trois tables de
quantification par un index dans la liste du TileSet ; le décodage lisait
`numQuant` et les index sans jamais les rapprocher, et `map_tiles_data`
indexait directement. Un serveur qui envoyait un TileSet à `numQuant = 0`
faisait paniquer le processus RDP, sur le RemoteFX du chemin rapide, que rien
n'isole (le `catch_unwind` du sidecar ne couvre que le canal graphique).
Défaut d'origine, présent avant le décodage parallèle.

Le TileSet refuse désormais un index hors de la liste (erreur de champ, la
session se ferme en le disant), ce qui protège tout consommateur, et
`map_tiles_data` rend une erreur au lieu d'indexer, en défense. Le
commentaire du décodage par lots, qui prétendait la panique isolée, dit
maintenant ce qui est. Deux tests :
`un_index_de_quantification_hors_liste_est_refuse_au_decodage` et
`un_index_de_quantification_hors_liste_est_refuse`.

## `ironrdp-graphics` — la décompression ZGFX amplifiait sa sortie sans borne

Deux changements dans `src/zgfx/`, trouvés par l'audit du 7 septembre 2026 :
`mod.rs` (`read_encoded_bytes`, `read_unencoded_bytes`, le type d'erreur) et
`circular_buffer.rs` (`read_with_offset`).

Le défaut : la longueur d'une correspondance ZGFX vaut `2^(n+1) + valeur`, où
`n` est le nombre de bits à 1 en tête du préfixe de longueur, lu sans plafond
(`leading_ones`). Un serveur envoyait sur le canal graphique un segment d'une
quinzaine d'octets — un littéral pour amorcer l'historique, un jeton Match de
distance 1, puis un long préfixe de longueur (n = 34) — et `read_with_offset`
tentait alors d'écrire ~2³⁵ octets (32 Gio) dans le tampon de sortie, par
morceaux, sans jamais borner par la taille de l'historique ni par un plafond de
segment. Ni `decompress` ni `handle_segment` ne bornaient la sortie ; le
`catch_unwind` du sidecar (`egfx.rs`) ne protège pas : la croissance du `Vec`
finit en échec d'allocation (abort) ou en OOM-kill, pas en panique, et emporte
alors **toutes** les sessions RDP du sidecar, pas seulement celle du serveur
hostile. Le compresseur du même dossier plafonne pourtant à
`MAX_MATCH_LENGTH = 65535`, et FreeRDP refuse au-delà de son `OutputBuffer[65536]`
par segment.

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
(`zgfx::circular_buffer`), et le round-trip haute entropie du compresseur, qui
décompressait 100 000 octets en un seul segment (désormais interdit, conforme au
fil), se vérifie sur un bloc conforme tout en gardant sa borne de table de
hachage.

Portée volontairement limitée : les paniques d'**indexation de bits** du
décodeur ZGFX sur un flux tronqué restent confinées par le `catch_unwind` du
sidecar, comme décrit plus haut (« Deux paniques de plus sur le chemin
graphique ») — les durcir toutes serait le patch disproportionné que l'on a
refusé, et une cible cargo-fuzz les traiterait à tort comme des plantages
(le hook de panique de libFuzzer avorte avant tout `catch_unwind`). Seule
l'amplification, qui n'est **pas** rattrapable par `catch_unwind`, est corrigée
dans le code.

### Le message en plusieurs segments (audit du 12 septembre 2026)

La borne ci-dessus vaut pour UN segment. Un message `Multipart` en porte
jusqu'à 65 535 (`segment_count` sur 16 bits), et rien ne bornait leur somme :
`uncompressed_size` n'était comparé qu'après avoir tout écrit. Environ 1,3 Mo
reçus (65 535 segments d'un littéral et d'une longue correspondance)
donnaient ≈ 4 Gio de sortie, puis autant de copies dans le découpage en PDU
du processus RDP : l'OOM, hors de portée de son `catch_unwind`.
`Decompressor::decompress` refuse désormais un message dont la taille annoncée
dépasse `PLAFOND_MESSAGE` (16 Mio, comme le réassemblage d'`ironrdp-svc`)
avant tout segment, et vérifie la somme à chaque segment. Au passage, la
longueur de chaque segment, lue sur le fil, passait par `split_at`, qui
paniquait au-delà du message : `split_at_checked` en fait une erreur. Deux
tests dans `src/zgfx/mod.rs` : `un_message_zgfx_multipart_ne_depasse_pas_le_plafond`
et `une_taille_de_segment_mensongere_est_une_erreur_pas_une_panique`.

## `vnc-rs` — un serveur VNC hostile, et une file qu'on ne peut pas attendre

Copie de `vnc-rs` 0.5.3 (client RFB : poignée de main, authentification VNC
classique, ZRLE, Tight, Raw, CopyRect), qui sert la session VNC d'avash
(`src/vnc.rs`). Les dépendances de développement (`minifb`, qui tire X11) et
le profil de compilation, ignoré hors racine, sont retirés du `Cargo.toml`.
Trois familles de changements, relevés en relisant le code avant de
l'embarquer, chacun avec son test dans `src/client/tests_hostiles.rs` (un
serveur entier scénarisé dans un tampon) :

- **Ce qu'un serveur fait allouer.** Chaque longueur lue sur le fil (ZRLE,
  Tight, texte du presse-papiers) et chaque rectangle devenaient une
  allocation à la taille dictée par le serveur, dans un `Vec` non initialisé
  (`set_len`) : 65535 × 65535 × 4, soit 17 Gio, et le processus meurt avec la
  session. `codec::tampon` borne toute allocation à 8192 × 8192 × 4 octets et
  la met à zéro ; la résolution annoncée (à l'entrée et par le pseudo-codage
  DesktopSize) est refusée au-delà de 8192 dans chaque dimension ; un
  rectangle qui déborde du cadre est refusé avant qu'un décodeur n'alloue.
  Le texte (presse-papiers `ServerCutText`, nom du bureau) a sa propre borne,
  `codec::TEXTE_MAX` (16 Mio) : celle des pixels laissait un serveur faire
  allouer 256 Mio de texte à tout moment (audit du 12 septembre 2026, test
  `un_texte_du_presse_papiers_demesure_est_refuse_avant_toute_allocation`).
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
  Repéré par l'audit du 9 septembre 2026.

Et un détail de protocole : le texte du presse-papiers voyage en Latin-1
(RFC 6143, 7.5.6), un octet par caractère ; le paquet envoyait et lisait de
l'UTF-8, et « é » arrivait en « Ã© ».

**Un ajout, VeNCrypt.** Le paquet ne connaissait que les types de sécurité
None et VncAuth, donc tout passait en clair. `VncConnector::set_tls_upgrader`
reçoit une fermeture qui monte TLS sur le flux ; quand le serveur annonce le
type 19 (VeNCrypt), `connector::vencrypt` négocie la version 0.2, choisit
X509Vnc (261) sinon X509None (260), refuse les sous-types TLS anonymes (qui
ne présentent aucun certificat, donc rien à épingler), remonte le flux par la
fermeture, puis reprend l'authentification classique. Le montage lui-même
(rustls, épinglage TOFU sous `vnc:<hôte>:<port>`) reste dans le sidecar,
`src/vnc_tls.rs` : le paquet ne dépend d'aucune bibliothèque TLS. Testé
contre TigerVNC et contre le serveur de test, dont `src/vencrypt.rs` joue le
terminateur TLS.

## `ironrdp-rdpdr` — Windows 11 attend une liste de périphériques, même vide

Copie de `ironrdp-rdpdr` 0.7.0 (redirection de périphériques, MS-RDPEFS), qui
porte le lecteur partagé du sidecar (`src/disque.rs`). Un seul changement, dans
`src/lib.rs`, `handle_client_id_confirm` ; le `rustfmt.toml` reproduit le style
d'IronRDP pour que `diff -r` avec crates.io reste lisible, et `test = false` est
retiré du manifeste, comme pour les autres paquets.

Le défaut : à la Server Client ID Confirm d'un serveur dont la version mineure
n'est pas 5, le paquet n'annonce que les cartes à puce et garde les lecteurs
pour la Server User Logged On ; sans carte à puce, il n'envoie **rien**. Or un
Windows 11 (version 1.13) attend une Client Device List Announce à ce
moment-là avant d'envoyer la Server User Logged On : le dialogue s'arrêtait à
la confirmation, et aucun lecteur n'était jamais annoncé, alors que tout
passait contre le serveur de test et xfreerdp, qui n'attendent pas ce message.
Éprouvé contre un Windows 11 du parc le 05/09/2026, traces du canal à l'appui :
avec le correctif, le serveur envoie sa Server User Logged On, puis ouvre le
lecteur et interroge son volume ; sans lui, le dialogue s'arrêtait à la
confirmation. mstsc et FreeRDP envoient toujours cette liste, à zéro
périphérique s'il le faut (MS-RDPEFS 2.2.2.9) ; le paquet fait désormais de
même. Deux tests dans `src/lib.rs` : la liste vide part à la confirmation d'un
serveur récent et le lecteur attend l'ouverture de session ; un serveur 5.1
reçoit tout d'un coup.

Note d'usage : un poste dont la session de l'utilisateur est déjà ouverte
n'émet pas de Server User Logged On à la reconnexion, et le lecteur n'y
apparaît qu'à la prochaine ouverture de session. C'est le comportement de
Windows, indépendant de ce correctif.


## `ironrdp-svc` — le réassemblage des morceaux d'un canal statique était illimité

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

Le « plafond 8 Mio » du presse-papiers (`presse_papiers.rs`) ne bornait, lui,
que la transmission au front : il s'applique à un texte **déjà** réassemblé et
décodé, trop tard pour la mémoire.

### Le correctif

`process_header` rend désormais aussi le `length` annoncé. `dechunkify` refuse,
**avant d'allouer**, un `length` au-delà de `REASSEMBLAGE_MAX` (16 Mio, de quoi
couvrir texte, listes de fichiers et son) puis un cumul qui dépasserait ce
plafond, en vidant le tampon et en rendant une erreur de champ invalide. Le
processus RDP étant isolé de russh, un OOM n'aurait de toute façon tué que la
session RDP courante, mais un DoS distant déclenchable par le serveur reste un
DoS. Quatre tests dans `src/lib.rs` (`tests_reassemblage`) : un flux sans
`FLAG_LAST` refusé avant l'OOM, un `length` géant refusé sans allouer, un PDU
complet raisonnable qui passe, et la valeur du plafond.

### À retirer quand l'amont corrigera

Défaut d'IronRDP, pas propre à avash : dès qu'une version publiée borne le
réassemblage, supprimer ce répertoire et sa ligne `[patch.crates-io]`.

## `ironrdp-graphics` : une composante hostile faisait déborder la conversion de couleurs

Trouvé le 27 novembre 2026 par la cible cargo-fuzz `egfx_progressif` (audit,
QT-11), en 150 exécutions. `ycbcr_to_rgba` et `ycbcr_to_argb` passent la
luminance à `yuv` (0.8.20), qui calcule `y + 4096` sur un `i16` : au-delà de
28 671, l'addition déborde. En debug, le processus RDP paniquait (la panique
était rattrapée par le `catch_unwind` du décodeur progressif, pas par le
chemin RemoteFX) ; en release, l'addition bouclait et donnait des couleurs
fausses. Aucun pixel valide n'approche cette valeur : elle ne vient que d'un
flux hostile ou corrompu.

Ce premier correctif saturait la seule luminance, à `i16::MAX - 4096`. Le
28 novembre 2026, le fuzzing qui précède la publication de la 0.17.0 l'a
mis en défaut en 821 exécutions : `yuv` calcule ensuite, sur un `i32` et
sans contrôle, `(y + 4096) × 65 536` plus ou moins les chrominances
multipliées par leurs coefficients (jusqu'à 115 993 pour le bleu). Une
luminance juste sous la borne et des chrominances extrêmes débordaient
encore (la publication s'est arrêtée là, la 0.17.0 n'est pas sortie).

`color_conversion.rs` sature désormais les **trois** composantes dans
[-8192, 8191] avant l'appel. Un pixel valide vaut `(composante − 128) × 32`,
soit [-4096, 4095] : la borne en laisse le double, et chaque calcul de `yuv`
reste sous 1,8 × 10⁹. La copie ne se fait que lorsqu'une valeur dépasse (un
flux valide n'est pas recopié). Tests :
`une_luminance_hostile_ne_fait_pas_paniquer_la_conversion`,
`des_chrominances_hostiles_ne_font_pas_paniquer_la_conversion` (les coins de
l'espace des i16) et `une_luminance_valide_n_est_pas_touchee` (mêmes pixels
que l'appel direct). Quinze minutes de fuzzing local sur la cible, soit
147 000 exécutions, sans plantage.

### À retirer quand l'amont corrigera

Le défaut est dans `yuv` ; si une version de `yuv` ou d'IronRDP borne les
composantes elle-même, retirer `composante_bornee` et ses tests.


## `ironrdp-pdu` : le Deactivate All de xrdp tient en six octets

Dans `src/rdp/headers.rs` (`ShareControlHeader::decode`), ticket #213 du
3 décembre 2026. Quand il accepte un changement de définition, xrdp (0.9.21
au moins) ouvre la renégociation par un Deactivate All réduit aux trois
premiers champs de l'en-tête Share Control : longueur, type, source. Ni
`shareId`, ni descripteur de source ; son `xrdp_rdp_send_deactivate` porte le
commentaire « why are all the fields missing from the TS_DEACTIVATE_ALL_PDU ».
Octets relevés sur un xrdp 0.9.21.1 de Debian 12 :

    06 00 16 00 ef 03

L'amont tolérait déjà l'absence du descripteur de source, mais lisait le
`shareId` avant de connaître le type : « not enough bytes provided to decode:
received 6 bytes, expected 10 bytes », et la session se fermait au premier
redimensionnement de la fenêtre. mstsc et FreeRDP acceptent ce PDU court.

Le défaut ne se voyait pas tant qu'Avash annonçait un `clientBuild` nul : xrdp
ne renégocie pas avec un client dont le build ne dépasse pas 419, il
redimensionne sa session sans rien envoyer, et l'écran restait figé (voir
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
`ironrdp-pdu/src/gcc/security_data.rs` (ticket #212, 3 décembre 2026).

IronRDP ne parle pas la sécurité RDP standard (MS-RDPBCGR §5.3 : RC4, échange
de clé RSA, serveur non authentifié) et refusait de la demander : « standard
RDP security is not supported ». Avash la parle désormais comme un mode
dégradé, sur consentement explicite, pour les serveurs qui ne proposent rien
d'autre (un xrdp Debian dont le service ne peut pas lire sa clé privée, cas
signalé par Adrien). Tout le chiffrement vit hors des paquets portés, dans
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
  16 Kio : 1024 suffisaient au certificat propriétaire, pas à la chaîne X.509
  qu'envoie un serveur de terminaux Windows doté d'un serveur de licences. La
  borne reste une borne.

Le connecteur ne chiffre rien lui-même : poser `standard_rdp_security` sans le
transcodeur enverrait les identifiants en clair. Le seul appelant est
`connexion::connecter_standard`, qui pose les deux ensemble.

### Constaté, pas supposé

Contre un xrdp 0.9.21.1 réel (Debian 12, conteneurs `standard` du parc) : la
connexion aboutit, l'écran s'affiche, les clés se renouvellent dans les deux
sens sans rupture (`scripts/conformite.sh standard`). Un xrdp réglé en
`crypt_level=low`, `medium`, `none` ou `fips` est refusé avec son explication.
La chaîne X.509 n'a pas été éprouvée contre un Windows réel : son analyse est
testée sur la chaîne authentique des tests de licence d'ironrdp-pdu.

### À retirer quand l'amont corrigera

Ce n'est pas un défaut d'IronRDP mais un choix d'Avash, que l'amont n'a pas
de raison de reprendre : ces trois changements restent tant que le mode
existe. À chaque montée de version du connecteur, vérifier que
`create_gcc_blocks` et l'état `ConnectionInitiationWaitConfirm` portent encore
les deux gardes (les tests `tests_securite_standard` de `connexion.rs` et la
conformité rougissent sinon).
