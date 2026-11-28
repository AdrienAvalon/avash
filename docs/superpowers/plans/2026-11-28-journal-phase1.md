# Journal de session, phase 1 : plan de réalisation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal :** chaque session SSH et série écrit, toujours, un journal chiffré et
chaîné (sorties, frappes, secrets repérés, commandes, codes, redimensionnements),
avec index scellé, clés dans le trousseau, réglages natifs, purge, voyants,
et export asciicast.

**Architecture :** un module `crates/avash/src/journal/` (format, clés, index,
purge, réglages, secrets du terminal, export) sans dépendance à Tauri ; un
branchement dans `crates/avash-ui/src/commands/sessions.rs` aux mêmes points
que l'enregistreur asciicast actuel ; des commandes Tauri dans
`crates/avash-ui/src/commands/journal_session.rs` ; une section des Paramètres
et un voyant d'onglet côté front.

**Tech Stack :** Rust 2024 (`aes-gcm` 0.11, `sha2` 0.11, `argon2` 0.6, `zip`
avec chiffrement AES, `zeroize`, `keyring`), Tauri 2, TypeScript (Vitest).

**Spec :** `docs/superpowers/specs/2026-11-28-journal-de-session-design.md`
(sections 6.1 à 6.4, 6.6, 6.9, 6.11 à 6.13).

## Global Constraints

- Tout en français (commentaires, tests, commits) ; **le contenu des journaux
  est en anglais** : noms de champs, valeurs de `k`, libellés de `note`.
- Heures : `t` en millisecondes depuis l'ouverture, `ts` en UTC ISO 8601.
- Fichiers créés directement en 0600 (`create_new`), répertoires en 0700, sous
  `donnees_locales::repertoire_de_base()/avash/journal/`.
- **Rien n'est jamais écrit en clair** : ni événement, ni clé, ni phrase de
  passe. Clés et lots déchiffrés dans des `Zeroizing`.
- L'enregistrement n'empêche jamais une session de s'ouvrir ni de continuer
  (spec 6.9) ; il ne retarde pas une frappe : aucun appel bloquant sur le
  chemin `pty_write` au-delà d'un `Mutex` court.
- Nouvelles dépendances : `aes-gcm`, `sha2`, `argon2` aux versions déjà dans
  `Cargo.lock` ; `zip` (dernière version, fonctionnalité de chiffrement AES,
  sans les compressions autres que deflate) : justifier chacune dans
  `Cargo.toml` comme le fait le fichier ; `cargo deny` et `cargo audit`
  verts.
- Clippy pédant `-D warnings` en debug et release, `./check.sh` complet vert
  avant chaque poussée. Chaque `unsafe` (aucun prévu) porte `// SAFETY:`.
- Pas de `cargo fmt` dans `vendor/` (rien à y toucher dans cette phase).

## Review Focus

1. Un disque plein au milieu d'une session : la session continue, l'onglet
   passe en alerte, une `note` dit combien d'événements ont été perdus, la
   relecture donne « tronquée » ou « intacte » mais jamais une panique.
   Test : tâche 1 (écrivain qui refuse après N octets) et tâche 5.
2. Deux sessions ouvertes dans la même seconde sur le même hôte : deux
   fichiers distincts, deux entrées d'index, aucun mélange. Test : tâche 3.
3. Un collage de plusieurs mégaoctets ou une sortie massive (`cat` d'un gros
   fichier) : pas de lot géant qui bloque, découpage des lots au-delà de
   1 Mio en clair. Test : tâche 1.
4. Un mot de passe tapé à une invite sans écho **puis** une commande normale
   sur la même session : seul le premier est marqué `secret`. Test : tâche 4.
5. Le trousseau qui échoue au lancement puis revient : pas de double clé
   courante, pas de session illisible. Test : tâche 2.

---

### Task 1 : format `.avj`, écrivain et lecteur

**Files :**
- Create : `crates/avash/src/journal/mod.rs`, `crates/avash/src/journal/format.rs`
- Modify : `crates/avash/src/lib.rs` (`pub mod journal;`), `crates/avash/Cargo.toml`
- Test : `crates/avash/src/journal/tests_format.rs`

**Interfaces :**
- Produces :
  - `pub struct CleFichier(Zeroizing<[u8; 32]>)` ; `pub struct CleMaitresse { pub id: [u8; 8], cle: Zeroizing<[u8; 32]> }`
  - `pub enum Evenement` sérialisé en JSON avec `#[serde(tag = "k", rename_all = "snake_case")]` : `Meta { ts, protocol, host, port, user, alias, host_key, app_version, tz_offset_min }`, `Out { t, data }`, `In { t, data, paste: bool }`, `Secret { t, from_seq, from_byte, to_byte, origin }` (`origin` : `"no_echo" | "prompt" | "injected"`), `Cmd { t, line, cwd: Option<String> }`, `Exit { t, code }`, `Resize { t, cols, rows }`, `Note { t, text }`, `End { t, reason, events, chain }`. `data` : chaîne UTF-8 avec échappement JSON standard (les octets non UTF-8 sont déjà décodés par `Utf8Stream` côté sortie ; côté entrée la chaîne vient du front). Les autres `k` de la spec arrivent aux phases suivantes : prévoir `#[non_exhaustive]`.
  - `pub struct Ecrivain` : `pub fn creer(dir: &Path, maitresse: &CleMaitresse, ouverture: SystemTime, sortie: Box<dyn Write + Send>) -> Result<Ecrivain>` (variante de test) et `pub fn creer_fichier(dir: &Path, maitresse: &CleMaitresse, ouverture: SystemTime) -> Result<Ecrivain>` ; `pub fn noter(&mut self, e: Evenement)` (en mémoire, jamais d'E/S) ; `pub fn vider(&mut self) -> Result<()>` (chiffre et écrit un lot) ; `pub fn clore(self, reason: &str) -> Result<FinSession>` ; `pub fn id(&self) -> &str` ; `pub fn chemin(&self) -> &Path` ; `pub fn sceau(&self) -> Sceau` (`Sceau { seq: u64, chain: [u8; 32] }`) ; `pub fn evenements_perdus(&self) -> u64`.
  - `pub fn relire(chemin: &Path, cles: &[CleMaitresse]) -> Result<Relecture>` ; `pub struct Relecture { pub etat: Etat, pub evenements: Vec<Evenement>, pub dernier_sceau: Sceau }` ; `pub enum Etat { Intacte, Tronquee, Alteree(String) }`.
  - `pub fn millis_depuis(ouverture: Instant) -> u64` (aide de temps).

- [ ] **Step 1 : tests qui échouent** (`tests_format.rs`) :
  - `un_journal_ecrit_se_relit_a_l_identique` : 3 lots, 7 événements de types variés ; `relire` rend `Etat::Intacte` et les 7 événements dans l'ordre.
  - `un_octet_modifie_rend_la_session_alteree` : on retourne un bit au milieu du 2e lot → `Alteree`.
  - `deux_lots_inverses_rendent_la_session_alteree` et `un_lot_duplique_rend_la_session_alteree`.
  - `un_lot_retire_au_milieu_rend_la_session_alteree`.
  - `sans_evenement_end_la_session_est_tronquee_et_se_lit_jusqu_au_dernier_lot` (couper le fichier après le 2e lot, puis au milieu du 3e).
  - `une_mauvaise_cle_rend_une_erreur_explicite` (message contenant l'identifiant de clé attendu).
  - `le_fichier_nait_en_0600_dans_un_repertoire_0700` (`#[cfg(unix)]`), nom de la forme `AAAAMMJJ-HHMMSS-<32 hex>.avj` sous `AAAA/MM/`.
  - `rien_du_contenu_ne_se_lit_en_clair_dans_le_fichier` : un `In` contenant `"motdepasse-temoin-123"` n'apparaît pas dans les octets du fichier.
  - `un_ecrivain_qui_refuse_apres_n_octets_compte_les_evenements_perdus` : `vider` rend une erreur, `evenements_perdus() > 0`, et un `vider` ultérieur réussi écrit une `Note` « N events lost » avant les événements suivants.
  - `un_lot_de_plus_d_un_mio_est_decoupe` : 3 Mio de `Out` → plusieurs lots, relecture intacte.
- [ ] **Step 2 :** `cargo test -p avash journal::` → échecs de compilation attendus.
- [ ] **Step 3 : implémenter.** Format (spec 6.1, 6.3) :
  - en-tête en clair : `b"AVJ1"`, `u16` version = 1, `[u8;8]` id de clé maîtresse, clé de fichier enveloppée (AES-256-GCM sous la maîtresse, nonce aléatoire 12 octets stocké, 32+16 octets), `[u8;4]` préfixe de nonce aléatoire, `[u8;16]` id de session aléatoire (hex = nom de fichier).
  - lot : `u32` LE longueur du chiffré, puis chiffré AES-256-GCM sous la clé de fichier ; nonce = préfixe ‖ `u64` BE numéro de lot ; données associées = id de session ‖ `u64` BE numéro de lot. Clair d'un lot = 32 octets de chaîne (SHA-256 du clair du lot précédent, zéros pour le premier) puis JSON Lines.
  - `End.chain` = SHA-256 du clair du dernier lot, en hex.
  - `noter` après une erreur de `vider` : les événements s'accumulent jusqu'à 10 000, au-delà on jette et on compte.
- [ ] **Step 4 :** `cargo test -p avash journal::` → tout vert ; `cargo clippy -p avash --all-targets -- -D warnings`.
- [ ] **Step 5 : commit** `feat(journal): format chiffré et chaîné des journaux de session`.

### Task 2 : clés du journal

**Files :**
- Create : `crates/avash/src/journal/cles.rs`
- Test : `crates/avash/src/journal/tests_cles.rs`

**Interfaces :**
- Consumes : `CleMaitresse` (tâche 1), `avash::secrets::{save, charger}` et le trousseau simulé `AVASH_TROUSSEAU=memoire`.
- Produces :
  - `pub struct JeuDeCles { pub courante: [u8; 8], pub cles: Vec<CleMaitresse> }`
  - `pub enum Provenance { Trousseau, PhraseDePasse, Ephemere }`
  - `pub const COMPTE_TROUSSEAU: &str = "journal-keyring";`
  - `pub fn charger_ou_creer(dir_journal: &Path) -> Result<(JeuDeCles, Provenance), TrousseauIndisponible>` : lit le compte du trousseau, crée un jeu d'une clé s'il est absent ; `TrousseauIndisponible` est une erreur typée distincte de « jeu corrompu ».
  - `pub fn ouvrir_par_phrase(dir_journal: &Path, phrase: &str) -> Result<JeuDeCles>` et `pub fn creer_par_phrase(dir_journal: &Path, phrase: &str) -> Result<JeuDeCles>` (fichier `keys.avk`, 0600).
  - `pub fn ephemere() -> JeuDeCles`.
  - `pub fn exporter(jeu: &JeuDeCles, phrase: &str) -> Result<Vec<u8>>` / `pub fn importer(jeu: &mut JeuDeCles, donnees: &[u8], phrase: &str) -> Result<usize>` (nombre de clés ajoutées ; une clé déjà présente n'est pas dupliquée ; la courante ne change pas) / `pub fn renouveler(jeu: &mut JeuDeCles)`.
  - `pub fn enregistrer(jeu: &JeuDeCles, provenance: &Provenance, dir_journal: &Path, phrase: Option<&str>) -> Result<()>`.
- Format d'export et de `keys.avk` : `b"AVK1"`, sel 16 octets, paramètres Argon2id (m = 64 Mio, t = 3, p = 1) écrits dans l'en-tête, nonce 12 octets, AES-256-GCM du JSON `{"current": hex, "keys": [{"id": hex, "key": hex}]}` tenu en `Zeroizing<String>`. Dans le trousseau, le même JSON en clair (le trousseau est le coffre).

- [ ] **Step 1 : tests qui échouent :**
  - `le_premier_lancement_cree_une_cle_courante_dans_le_trousseau` puis `le_second_lancement_retrouve_la_meme`.
  - `un_export_se_reimporte_avec_la_bonne_phrase` ; `une_mauvaise_phrase_est_refusee_sans_rien_modifier`.
  - `importer_ajoute_sans_remplacer_ni_dupliquer` (jeu A + export de B → 2 clés, courante = A ; réimporter B → 0 ajoutée).
  - `renouveler_garde_les_anciennes_pour_relire` : journal écrit avant, relu après avec le jeu renouvelé.
  - `keys_avk_nait_en_0600_et_ne_contient_pas_la_cle_en_clair`.
  - `un_trousseau_en_echec_rend_trousseau_indisponible` (trousseau simulé en échec ; ajouter au besoin un mode `AVASH_TROUSSEAU=echec` dans `secrets.rs`, réservé aux tests et documenté comme tel).
  - `le_trousseau_qui_revient_ne_cree_pas_une_seconde_cle_courante` (Review Focus 5) : échec puis succès → toujours un seul jeu, une seule courante.
- [ ] **Step 2 :** lancer, échecs attendus.
- [ ] **Step 3 : implémenter** `cles.rs`.
- [ ] **Step 4 :** tests verts, clippy.
- [ ] **Step 5 : commit** `feat(journal): clés maîtresses dans le trousseau, export et phrase de passe`.

### Task 3 : index scellé, réglages et purge

**Files :**
- Create : `crates/avash/src/journal/index.rs`, `crates/avash/src/journal/reglages.rs`, `crates/avash/src/journal/purge.rs`
- Test : `crates/avash/src/journal/tests_index.rs`

**Interfaces :**
- Consumes : `Ecrivain`, `relire`, `Sceau` (tâche 1), `JeuDeCles` (tâche 2).
- Produces :
  - `pub struct Index` (écrivain `.avj` dédié, fichier `journal/index.avj`, même format, id de session fixe en hex `0`×32 ; si l'index courant atteint 64 Mio, il est clos et renommé `index-AAAAMMJJ.avj`, un nouveau commence, et le premier événement du nouveau rappelle l'empreinte finale du précédent).
  - Événements d'index (même enum, variantes ajoutées) : `SessionOpened { ts, id, file }`, `Seal { ts, id, seq, chain }`, `SessionClosed { ts, id, seq, chain }`, `Purged { ts, id, file }`.
  - `impl Index { pub fn ouvrir(dir: &Path, jeu: &JeuDeCles) -> Result<Index>; pub fn ouverte(&mut self, id: &str, fichier: &Path); pub fn sceller(&mut self, id: &str, s: Sceau); pub fn close(&mut self, id: &str, s: Sceau); pub fn purgee(&mut self, id: &str, fichier: &Path); pub fn vider(&mut self) -> Result<()> }`
  - `pub fn verifier(dir: &Path, jeu: &JeuDeCles) -> Result<Vec<EtatSession>>` ; `pub struct EtatSession { pub id: String, pub fichier: PathBuf, pub ouverture: SystemTime, pub etat: Etat, pub octets: u64 }` : une session de l'index dont le fichier manque (et non purgé) → `Alteree("missing")` ; un fichier plus court que son dernier `Seal` → `Alteree("shorter than last seal")` ; un fichier présent mais absent de l'index → `Alteree("not in index")`.
  - `pub struct Reglages { pub retention_jours: u32 }` (YAML `journal.yaml`, défaut 365, bornes 30..=3650, valeur hors bornes ramenée à la borne et signalée par `tracing::warn!`) ; `pub fn lire(dir: &Path) -> Reglages` ; `pub fn ecrire(dir: &Path, r: &Reglages) -> Result<()>` via `crate::ecrire_atomiquement`.
  - `pub fn purger(dir: &Path, index: &mut Index, retention_jours: u32, maintenant: SystemTime) -> Result<usize>` (supprime les `.avj` de session plus vieux que la rétention, jamais l'index, note `Purged`) ; `pub fn espace_occupe(dir: &Path) -> u64`.

- [ ] **Step 1 : tests qui échouent :**
  - `une_session_supprimee_entierement_se_voit` ; `une_session_coupee_sur_une_limite_de_lot_apres_un_sceau_se_voit` ; `une_session_coupee_avant_tout_sceau_est_seulement_tronquee`.
  - `deux_sessions_dans_la_meme_seconde_ont_deux_fichiers_et_deux_entrees` (Review Focus 2).
  - `la_purge_retire_les_vieilles_sessions_et_le_note_dans_l_index` ; une session purgée n'est pas « altérée ».
  - `les_reglages_absents_valent_365_jours` ; `une_retention_hors_bornes_est_ramenee`.
  - `l_index_qui_depasse_64_mio_tourne_en_gardant_la_chaine` (seuil injectable pour le test).
- [ ] **Step 2-4 :** échecs, implémentation, verts, clippy.
- [ ] **Step 5 : commit** `feat(journal): index scellé des sessions, réglages et purge`.

### Task 4 : repérage des secrets tapés au terminal

**Files :**
- Create : `crates/avash/src/journal/secrets_terminal.rs`
- Test : dans le même fichier (`#[cfg(test)] mod tests`).

**Interfaces :**
- Produces : `pub struct DetecteurSecrets` ; `pub fn entree(&mut self, seq_evenement: u64, data: &str) -> Vec<PlageSecrete>` ; `pub fn sortie(&mut self, data: &str)` ; `pub struct PlageSecrete { pub from_seq: u64, pub from_byte: u32, pub to_byte: u32, pub origine: &'static str }` (`"no_echo"` ou `"prompt"`).
- Règle (spec 6.4) : entre deux Entrée (`\r` ou `\n` dans l'entrée), on accumule les caractères imprimables tapés et leur position (numéro d'événement `In`, octets). Un caractère tapé est « écrit en écho » si la sortie reçue après lui et avant le caractère suivant le contient. À l'Entrée : au moins un caractère tapé et **aucun** en écho → plage `no_echo`. Indépendamment, si la dernière ligne de sortie avant la saisie correspond (insensible à la casse) à `password|passphrase|mot de passe|passwort|contraseña|pin` suivi de `:` en fin de ligne (espaces tolérés) → plage `prompt`, même avec écho (cas d'un `*` affiché par saisie). Retour arrière et Ctrl+U ajustent la saisie courante.

- [ ] **Step 1 : tests qui échouent :**
  - `une_saisie_sans_echo_apres_une_invite_sudo_est_un_secret`.
  - `une_commande_ordinaire_avec_echo_n_est_pas_un_secret`.
  - `un_secret_puis_une_commande_normale_seul_le_premier_est_marque` (Review Focus 4).
  - `une_invite_mot_de_passe_avec_etoiles_en_echo_est_un_secret_par_l_invite`.
  - `une_saisie_repartie_sur_plusieurs_evenements_couvre_toute_la_plage`.
  - `un_retour_arriere_ne_casse_pas_la_plage`.
  - `une_entree_vide_n_est_pas_un_secret`.
- [ ] **Step 2-4 :** échecs, implémentation, verts, clippy.
- [ ] **Step 5 : commit** `feat(journal): repérage des mots de passe tapés sans écho`.

### Task 5 : branchement des sessions SSH et série

**Files :**
- Create : `crates/avash-ui/src/journal_session.rs` (état applicatif : jeu de clés, provenance, index, écrivains par onglet, tâche de scellement)
- Modify : `crates/avash-ui/src/commands/sessions.rs` (`SessionHandle`, `open_on_target`, `relayer_sortie`, `pty_write`, `pty_resize`, `clore_session_avec`, `pty_close`), `crates/avash-ui/src/commands/serie.rs`, `crates/avash-ui/src/lib.rs` (état géré, purge au lancement et quotidienne)
- Test : `crates/avash-ui/src/commands/tests_journal_session.rs` (avec le serveur SSH en mémoire de `avash::testutil`)

**Interfaces :**
- Consumes : tâches 1 à 4.
- Produces :
  - `SessionHandle.journal: JournalOnglet` avec `pub type JournalOnglet = Arc<Mutex<Option<JournalVivant>>>` ; `pub struct JournalVivant { ecrivain: Ecrivain, detecteur: DetecteurSecrets, seq_in: u64, depart: Instant }`.
  - `pub(crate) fn ouvrir_journal(app, meta: Evenement) -> JournalOnglet` (n'échoue jamais : en cas d'erreur, rend `None` dedans et émet l'alerte).
  - Événement front `journal-etat` : `{ id: u64, etat: "actif" | "alerte" | "ephemere" | "inactif", detail: Option<String> }`.
  - `pty_write` gagne un paramètre `secret: Option<bool>` : `Some(true)` → l'`In` est suivi d'une `Secret { origin: "injected" }` couvrant tout l'événement.
  - Le relais appelle `noter(Out)` puis `detecteur.sortie` au même point que `Enregistreur::sortie`, et `vider` au même point que l'enregistreur (contrat K4).
  - Scellement : une tâche tokio toutes les 60 s appelle `index.sceller` pour chaque journal vivant, puis `index.vider`.
  - Purge : au lancement (après chargement des clés) puis toutes les 24 h.
  - Meta SSH : `protocol: "ssh"`, hôte, port, utilisateur, alias (libellé), `host_key` = empreinte SHA-256 de `SecuriteSession`, version d'Avash, décalage horaire local en minutes. Série : `protocol: "serial"`, `host` = chemin du port, `port` = débit.

- [ ] **Step 1 : tests qui échouent** (serveur SSH en mémoire, trousseau `memoire`) :
  - `une_session_ssh_ecrit_meta_out_in_resize_et_end`.
  - `une_frappe_injectee_marquee_secret_produit_un_evenement_secret_injected`.
  - `une_saisie_sans_echo_produit_un_evenement_secret_no_echo` (le serveur de test lit une ligne sans écho : ajouter ce mode à `testutil` s'il n'existe pas).
  - `un_journal_impossible_a_creer_n_empeche_pas_la_session` (répertoire en lecture seule) et émet `journal-etat` « alerte ».
  - `la_fermeture_de_l_onglet_clot_le_journal_et_l_index` : relecture `Intacte`, index avec `SessionClosed`.
  - `une_console_serie_est_journalisee` (paire de pseudo-terminaux sous Unix, `#[cfg(unix)]`).
  - `le_disque_plein_en_cours_de_session_ne_coupe_pas_la_session` (Review Focus 1, écrivain injecté qui refuse).
- [ ] **Step 2-4 :** échecs, implémentation, verts ; `./check.sh --quick`.
- [ ] **Step 5 : commit** `feat(journal): journal de toutes les sessions SSH et série`.

### Task 6 : commandes Tauri, Paramètres et voyant d'onglet

**Files :**
- Create : `crates/avash-ui/src/commands/journal_session.rs`, `web/journal-session.ts`, `web/journal-session.dom.test.ts`
- Modify : `crates/avash-ui/src/commands/mod.rs`, `crates/avash-ui/src/lib.rs` (enregistrement des commandes, permissions), `web/parametres.ts`, `web/index.html`, `web/i18n.ts`, `web/main.ts` (voyant), styles
- Test : tests Rust des commandes ; Vitest

**Interfaces :**
- Produces (commandes Tauri, toutes `async`, aucune ne rend de clé ni de contenu de journal au front) :
  - `journal_reglages() -> { retention_jours, espace_octets, provenance: "trousseau"|"phrase"|"ephemere", sessions: u64 }`
  - `journal_retention(jours: u32) -> Result<u32, String>` (valeur retenue après bornage)
  - `journal_cle_exporter(chemin: String, phrase: String) -> Result<(), String>` ; `journal_cle_importer(chemin: String, phrase: String) -> Result<usize, String>` ; `journal_cle_renouveler() -> Result<(), String>`
  - `journal_phrase_definir(phrase: String) -> Result<(), String>` (trousseau indisponible : crée ou ouvre `keys.avk`, bascule de `ephemere` à `phrase`)
  - `journal_verifier() -> Vec<{ id, ouverture, etat, octets }>`
  - Front : section « Journal des sessions » des Paramètres (rétention 30 j / 90 j / 1 an / 3 ans / 10 ans, espace occupé, provenance, boutons exporter / importer / renouveler la clé, vérifier l'intégrité) ; voyant dans l'onglet piloté par `journal-etat` (point discret « enregistré », point orange « alerte » avec info-bulle, gris « éphémère ») ; au démarrage, si la provenance est `ephemere`, une boîte propose de définir la phrase de passe (réutilise `askPassword`).
  - Phrases de passe : 12 caractères au moins, refus sinon ; saisies deux fois à la création et à l'export.
- [ ] **Step 1-4 :** tests (Rust : bornage, refus d'une phrase courte, export puis import par les commandes ; Vitest : rendu de la section, voyant selon `journal-etat`, libellés FR et EN présents), implémentation, verts.
- [ ] **Step 5 : commit** `feat(journal): réglages, clés et voyant d'enregistrement`.

### Task 7 : commandes et codes de retour, injections marquées

**Files :**
- Modify : `web/journal-capteur.ts`, `web/journal-commandes.ts`, `crates/avash-ui/src/commands/journal.rs` (ou `journal_session.rs`), points d'injection de secrets du front (rechercher les appels qui écrivent un mot de passe ou un snippet secret dans le terminal : `grep -rn "pty_write\|ecrire(" web/*.ts`)
- Test : Vitest du capteur, test Rust

**Interfaces :**
- Produces : commandes `journal_session_cmd(id, ligne, cwd: Option<String>)` et `journal_session_exit(id, code)` ; le capteur tourne **toujours** et les appelle ; il n'appelle `journal_noter` / `journal_noter_code` que si le journal des commandes est activé, comme aujourd'hui (le passage du journal des commandes sur le journal de session est en phase 2, spec 6.11). OSC 7 (`file://hôte/chemin`) relevé par le capteur pour `cwd`.
- Toute écriture d'un secret dans le terminal par le front passe `secret: true` à `pty_write`.
- [ ] **Step 1-4 :** tests (Vitest : le capteur envoie `cmd` même journal des commandes coupé ; un collage de mot de passe depuis le trousseau part avec `secret: true` ; OSC 7 donne `cwd`), implémentation, verts.
- [ ] **Step 5 : commit** `feat(journal): commandes, codes de retour et secrets injectés dans le journal`.

### Task 8 : export asciicast

**Files :**
- Create : `crates/avash/src/journal/export_asciicast.rs`
- Modify : `crates/avash/Cargo.toml` (`zip`), commande `journal_exporter_asciicast` dans `commands/journal_session.rs`, menu du terminal (`web/terminal-outils.ts`), i18n
- Test : tests du module

**Interfaces :**
- Produces :
  - `pub fn vers_asciicast(relecture: &Relecture, avec_frappes: bool) -> Result<String>` (en-tête asciicast v2 depuis `Meta` et le premier `Resize`, `"o"` pour `Out`, `"r"` pour `Resize`, `"i"` pour `In` seulement si `avec_frappes`).
  - `pub fn ecrire_archive_chiffree(chemin: &Path, fichiers: &[(&str, &[u8])], phrase: &str) -> Result<()>` : zip AES-256 (AE-2), deflate, rien en clair sur le disque (construit en mémoire, écrit en 0600 par `create_new`). Réutilisé par la phase 2 pour l'audit.
  - Commande `journal_exporter_asciicast(id_onglet: u64, chemin: String, avec_frappes: bool, phrase: Option<String>)` : sans frappes → `.cast` en clair (comme l'enregistrement actuel) ; avec frappes → phrase obligatoire, archive chiffrée contenant le `.cast`.
  - L'enregistreur asciicast manuel existant reste en place dans cette phase.
- [ ] **Step 1 : tests :** `l_export_sans_frappes_ne_contient_aucun_evenement_i` ; `l_export_avec_frappes_contient_les_i_et_se_relit_avec_asciinema` (format v2 validé par le parseur de `enregistrement.rs`) ; `l_archive_chiffree_ne_contient_rien_en_clair_et_se_rouvre_avec_la_phrase` (relue par la crate `zip`) ; `l_export_avec_frappes_sans_phrase_est_refuse`.
- [ ] **Step 2-4 :** échecs, implémentation, verts, `cargo deny check`, `cargo audit`.
- [ ] **Step 5 : commit** `feat(journal): export asciicast, frappes seulement en archive chiffrée`.

### Task 9 : fuzzing, documentation, compteurs, porte complète

**Files :**
- Create : `fuzz/fuzz_targets/journal_relire.rs`, graines `fuzz/seeds/journal_relire/`
- Modify : `fuzz/Cargo.toml` (+ verrou), `SECURITY.md`, `docs/architecture.md`, `docs/feuille-de-route.md`, `CHANGELOG.md` (`[Non publié]`), `README.md`, `README.en.md`, `docs/qualite.md`, `site/index.html`, `site/en/index.html`, `CONTRIBUTING.md` / `e2e/README.md` si le compteur de scénarios change
- Test : `fuzz/fuzz.sh` 60 s sur la nouvelle cible ; `./check.sh` complet

- [ ] **Step 1 :** cible de fuzzing : `relire` sur des octets arbitraires avec une clé fixe, sans panique ; graines = un journal valide de 3 lots, un tronqué, un altéré.
- [ ] **Step 2 :** `DUREE=60 fuzz/fuzz.sh journal_relire` → aucun plantage.
- [ ] **Step 3 :** documentation : `SECURITY.md` (ce que le journal enregistre, mots de passe compris ; chiffrement ; ce que l'intégrité garantit et ne garantit pas, spec 6.3 ; clés ; phrase de passe ; éphémère) ; `docs/architecture.md` (module journal, points de capture) ; CHANGELOG (Ajouté) ; README FR/EN (fonctionnalité) ; compteurs de tests partout (méthode : `cargo test -- --list`, `verifier-portes.sh`, `grep -hcE '^\s*it\(' e2e/specs/*.spec.js`).
- [ ] **Step 4 :** `./check.sh` complet → « Tout est vert » ; build release puis suite bout en bout Linux (`cd e2e && xvfb-run -a npm test`).
- [ ] **Step 5 : commit** `docs(journal): sécurité, architecture et compteurs de la phase 1`.
