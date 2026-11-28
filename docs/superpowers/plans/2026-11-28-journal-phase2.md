# Journal de session, phase 2 : documents des terminaux — plan de réalisation

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal :** depuis les journaux de session SSH et série, Avash génère seul,
pour une intervention (période + sessions choisies), trois documents en
Markdown : procédure, audit (archive chiffrée) et doc client, nettoyés,
masqués, avec repères, mentions de protection et de classification.

**Architecture :** un sous-module `crates/avash/src/journal/doc/` (lecture,
modèle d'étapes, nettoyage, masquage, timbres, rendu, sortie), pur et testé
sans Tauri ; des commandes Tauri et une fenêtre « Générer une doc » côté
interface ; un événement `marker` posé par Ctrl+Maj+M.

**Tech Stack :** Rust 2024 (crates déjà présentes : `serde_json`, `zeroize`,
`zip` via `export_asciicast::ecrire_archive_chiffree`), Tauri 2, TypeScript
(Vitest), WebdriverIO.

**Spec :** `docs/superpowers/specs/2026-11-28-journal-de-session-design.md`,
sections 6.4 (secrets), 6.8 (génération), 6.11, 6.14 (mentions), 6.15
(décisions de la phase 1). Phase 1 livrée (PR #135).

## Global Constraints

- Tout en français (code, tests, commits) ; contenu des journaux en anglais ;
  documents générés en français **ou** en anglais (choix de l'utilisateur).
- **Jamais de secret dans la procédure ni la doc client** : secrets
  enregistrés ∪ secrets recalculés (rejeu de `DetecteurSecrets` + `fin()`),
  `cmd` retirée si ses frappes touchent une plage secrète, sorties masquées.
  Fermé par défaut : dans le doute, masquer.
- L'audit garde tout en clair mais **ne sort que dans une archive zip AES-256
  AE-2** (`ecrire_archive_chiffree`, phrase ≥ 16 caractères ou phrase forte
  générée) ; rien de l'audit ne touche le disque en clair.
- Aucune commande Tauri ne renvoie au front un contenu non masqué ; l'aperçu
  de relecture ne porte que du texte déjà masqué.
- Fichiers et dossiers écrits par `create_new` (jamais d'écrasement), chemins
  choisis par une boîte native (contrat K13), pas de chemin venu du front.
- Mentions selon l'IGI 1300 (2021) et l'II 901 : spec 6.14 à la lettre
  (couleurs, placement, champs de première page). Classification Secret /
  Très Secret seulement si le réglage natif est activé.
- `cwd` (OSC 7) : donnée non fiable, affichée seulement.
- Clippy pédant `-D warnings` debug + release ; `./check.sh` complet vert
  avant de pousser ; chaque correctif avec son test ; nouveau parseur → cible
  de fuzzing.

## Review Focus

1. Un mot de passe tapé à une invite sans écho dont le verdict `secret`
   n'a jamais été écrit (journal tronqué) : absent de la procédure et de la
   doc client. Test : tâche 2.
2. Une sortie qui affiche un jeton (`export GITHUB_TOKEN=ghp_…`, `cat .env`,
   bloc PEM) : masquée dans la procédure et la doc client, intacte dans
   l'audit. Test : tâche 4 et tâche 6.
3. Une intervention qui mêle deux machines en alternance : sections par
   machine dans l'ordre de première activité, reprise datée lisible. Test :
   tâche 6.
4. Une session `Tronquee` ou `Alteree` dans la sélection : le document le dit
   en tête de section, l'audit l'inclut, la procédure aussi avec
   l'avertissement. Test : tâche 6.
5. Une sélection vide ou une période sans session : refus clair, aucun fichier
   écrit. Test : tâche 7.

---

### Task 1 : lecture d'une intervention

**Files :** Create `crates/avash/src/journal/doc/mod.rs`, `crates/avash/src/journal/doc/lecture.rs` ; Modify `crates/avash/src/journal/mod.rs` (`pub mod doc;`).

**Interfaces :**
- Consumes : `index::verifier`, `format::relire`, `cles::JeuDeCles`, `Provenance`, `Evenement`.
- Produces :
  - `pub struct ResumeSession { pub id: String, pub ouverture: SystemTime, pub fin: Option<SystemTime>, pub protocole: String, pub hote: String, pub utilisateur: String, pub alias: String, pub etat: Etat }`
  - `pub fn lister(dir: &Path, jeu: &JeuDeCles, provenance: Provenance, de: SystemTime, a: SystemTime) -> Result<Vec<ResumeSession>>` (sessions dont l'ouverture tombe dans `[de, a]`, triées par ouverture ; les altérées et tronquées incluses avec leur état).
  - `pub struct SessionLue { pub resume: ResumeSession, pub evenements: Vec<Evenement> }`
  - `pub fn charger(dir: &Path, jeu: &JeuDeCles, provenance: Provenance, ids: &[String]) -> Result<Vec<SessionLue>>` (ordre chronologique ; id inconnu → erreur explicite).
- [ ] Tests : période qui ne prend qu'une session sur trois ; session altérée listée avec son état ; id inconnu refusé ; rien de déchiffré n'est écrit nulle part.
- [ ] Implémenter, tests verts, clippy, commit `feat(journal): lecture des sessions d'une intervention`.

### Task 2 : modèle d'étapes et secrets recalculés

**Files :** Create `crates/avash/src/journal/doc/modele.rs`.

**Interfaces :**
- Consumes : `SessionLue`, `secrets_terminal::DetecteurSecrets` (numérotation `seq` des `in` identique à la phase 1 : compteur des événements `In` notés, voir la doc de `journal_session.rs` côté interface).
- Produces :
  - `pub struct Etape { pub t: u64, pub machine: String, pub commande: Option<String>, pub cwd: Option<String>, pub code: Option<i32>, pub sortie: Vec<String>, pub repere: Option<String>, pub collage: bool, pub retiree_secret: bool }` (lignes de sortie sans séquences ANSI, retours chariot appliqués).
  - `pub struct SessionEtapes { pub resume: ResumeSession, pub etapes: Vec<Etape>, pub plages_secretes: Vec<PlageSecrete> }`
  - `pub fn etapes(session: &SessionLue) -> SessionEtapes`
- Règles : une étape par `cmd` (code = premier `exit` qui la suit avant la `cmd` suivante ; sortie = `out` entre cette `cmd` et la suivante) et par `marker` (tâche 8 ajoute la variante) ; frappes d'une `cmd` = `in` après la `cmd` précédente jusqu'à la sienne ; si l'une touche une plage secrète (enregistrée ∪ recalculée) → `retiree_secret = true` ; un collage (`in` avec `paste`) contenant plusieurs lignes → `collage`.
- [ ] Tests : `read -s` dont le `secret` enregistré est absent (journal coupé avant le verdict) → plage recalculée, `cmd` retirée si elle chevauche ; commande ordinaire gardée avec son code et sa sortie ; ANSI et `\r` nettoyés ; numérotation `seq` cohérente avec la phase 1 (test croisé avec un journal produit par `journal_session`).
- [ ] Implémenter, tests verts, commit `feat(journal): étapes d'une session et secrets recalculés`.

### Task 3 : nettoyage selon le profil

**Files :** Create `crates/avash/src/journal/doc/nettoyage.rs`.

**Interfaces :**
- Produces : `pub enum Profil { Procedure, Audit, Client }` ; `pub struct Nettoye { pub etapes: Vec<Etape>, pub problemes: Vec<Etape>, pub omises: usize }` ; `pub fn nettoyer(e: &[Etape], profil: Profil) -> Nettoye`.
- Règles (spec 6.8, procédure et client ; l'audit garde tout, dans l'ordre) : étape `retiree_secret` jamais reprise ; commande en échec suivie dans les 3 commandes d'une commande proche (distance d'édition ≤ 2, ou même programme après un code 127) → retirée ; commandes identiques consécutives au même code → une seule ; échec sans reprise → `problemes` (avec 5 lignes de sortie) ; sorties tronquées à 20 lignes (procédure) ou 5 (client) avec « … N lignes omises » ; client : retirer `ls`, `cd`, `pwd`, `clear`, `history`, `cat` sans redirection, `less`, `more`, `top`, `htop`.
- [ ] Tests : faute de frappe corrigée (`sytemctl` puis `systemctl`) ; `127` puis bon programme ; doublons ; échec sans reprise ; troncatures ; filtre client ; l'audit ne retire rien.
- [ ] Implémenter, tests verts, commit `feat(journal): nettoyage des étapes par profil`.

### Task 4 : masquage des sorties

**Files :** Create `crates/avash/src/journal/doc/masquage.rs` ; Modify `crates/avash/src/journal_commandes.rs` si la fonction de ligne doit être partagée.

**Interfaces :**
- Consumes : `journal_commandes::masquer_secrets(&str) -> String` (lignes de commande).
- Produces : `pub fn masquer_sortie(lignes: &[String]) -> Vec<String>` : affectations `NOM=valeur` dont le nom contient `pass|pwd|secret|token|key|credential|auth|api` (insensible à la casse), jetons connus (`ghp_`, `gho_`, `github_pat_`, `glpat-`, `AKIA…`, `ASIA…`, `xox[abpr]-`, `sk-…`, JWT `eyJ…\.eyJ…\.…`), blocs `-----BEGIN … PRIVATE KEY-----` … `END` (tout le bloc), en-têtes `Authorization:`, identifiants dans une URL ; remplacement par `MASQUE` (`••••`).
- [ ] Tests : chacun des motifs ; bloc PEM sur plusieurs lignes ; une ligne anodine intacte ; cible de fuzzing `journal_masquage` (pas de panique, longueur bornée).
- [ ] Implémenter, tests verts, commit `feat(journal): masquage des secrets dans les sorties`.

### Task 5 : mentions et timbres

**Files :** Create `crates/avash/src/journal/doc/mentions.rs`.

**Interfaces :**
- Produces :
  - `pub enum Protection { Aucune, DiffusionRestreinte, Libre(String) }` ; `pub enum Classification { Secret, TresSecret }` ; `pub struct ChampsClassification { pub echeance: String, pub autorite: String, pub auteur: String, pub date_emission: String, pub enregistrement: String, pub exemplaire: Option<(u32, u32)>, pub reference: Option<String> }` ; `pub struct Mentions { pub protection: Protection, pub classification: Option<(Classification, ChampsClassification)>, pub special_france: bool }`.
  - `pub fn valider(m: &Mentions) -> Result<()>` (Très Secret exige exemplaire et référence ; champs non vides ; texte libre ≤ 60 caractères, sans saut de ligne).
  - `pub fn timbre_svg(texte: &str, couleur: Couleur) -> String` (`Couleur::Rouge` `#E30613`-like rouge, `Couleur::Bleue` pour Spécial France ; cadre, texte centré Arial gras, proportions de l'annexe 37) et `pub fn timbre_couverture_svg(c: Classification) -> String` (avec la phrase légale en petite taille).
  - `pub fn libelle(m: &Mentions) -> Vec<(String, Couleur)>` (ordre : classification ou protection, puis Spécial France).
- [ ] Tests : SVG valides (parse par un lecteur XML simple ou contrôle de structure), texte échappé (pas d'injection), couleurs ; validation des champs ; libellés exacts « DIFFUSION RESTREINTE », « SECRET », « TRÈS SECRET », « SPÉCIAL FRANCE ».
- [ ] Implémenter, tests verts, commit `feat(journal): timbres de protection et de classification`.

### Task 6 : rendu Markdown des trois profils

**Files :** Create `crates/avash/src/journal/doc/rendu.rs`, `crates/avash/src/journal/doc/textes.rs` (libellés FR/EN).

**Interfaces :**
- Consumes : tâches 2 à 5.
- Produces : `pub enum Langue { Fr, En }` ; `pub struct Options { pub profil: Profil, pub langue: Langue, pub reutilisable: bool, pub mentions: Mentions, pub titre: String, pub auteur: String }` ; `pub struct DocumentRendu { pub md: Zeroizing<String>, pub images: Vec<(String, Vec<u8>)> }` ; `pub fn rendre(sessions: &[SessionEtapes], o: &Options) -> Result<DocumentRendu>`.
- Structure (spec 6.8) : timbres (images SVG) ; en-tête (titre, date, durée, machines, auteur ; champs de classification en première page si classifié) ; une section par machine dans l'ordre de première activité, reprises datées ; étapes sous leur repère ; « Problèmes rencontrés » ; « Fichiers modifiés » et « Transferts » annoncés vides (phase 5) seulement s'il y a lieu ; état d'intégrité d'une session non intacte signalé en tête de sa section ; niveau rappelé en fin de document. Procédure réutilisable : hôtes, adresses IP, utilisateurs remplacés par `<SERVER_1>`, `<IP_1>`, `<USER_1>` avec table de correspondance. Audit : tout, secrets en clair, avertissement en tête « contient des secrets en clair ».
- [ ] Tests : document attendu pour une intervention type (deux machines alternées, faute corrigée, sudo, jeton affiché, repère) en procédure, client, audit, FR et EN ; aucun mot de passe ni jeton dans procédure et client (recherche des valeurs témoins) ; table de correspondance ; session altérée signalée.
- [ ] Implémenter, tests verts, commit `feat(journal): rendu Markdown de la procédure, de l'audit et de la doc client`.

### Task 7 : écriture des documents

**Files :** Create `crates/avash/src/journal/doc/sortie.rs`.

**Interfaces :**
- Produces : `pub fn ecrire_dossier(parent: &Path, nom: &str, doc: &DocumentRendu) -> Result<PathBuf>` (dossier neuf `nom/`, `nom.md` + `images/`, `create_new`, jamais d'écrasement, nom assaini) ; `pub fn ecrire_audit(chemin: &Path, doc: &DocumentRendu, phrase: &str) -> Result<()>` (archive : `audit.md` + `images/…`, via `ecrire_archive_chiffree`).
- Nom par défaut : `AAAA-MM-JJ-intervention-<machines>-<profil>`.
- [ ] Tests : dossier existant refusé sans rien toucher ; nom assaini ; archive qui se rouvre avec la phrase et ne contient rien en clair ; sélection vide refusée en amont (Review Focus 5, côté commande en tâche 8).
- [ ] Implémenter, tests verts, commit `feat(journal): écriture des documents et de l'archive d'audit`.

### Task 8 : repères, commandes et fenêtre « Générer une doc »

**Files :** Modify `crates/avash/src/journal/mod.rs` (variante `Marker { t, ts, title }`), `crates/avash-ui/src/journal_session.rs` (`noter_repere`), `crates/avash-ui/src/commands/journal_session.rs`, `crates/avash-ui/src/lib.rs`, `web/raccourcis.ts`, `web/index.html`, `web/i18n.ts` ; Create `web/journal-doc.ts`, `web/journal-doc.dom.test.ts`.

**Interfaces :**
- Commandes : `journal_repere(id_onglet, titre)` ; `journal_doc_sessions(de_ms, a_ms) -> Vec<ResumeSessionFront>` (sans contenu) ; `journal_doc_apercu(ids, options) -> AperçuClient` (pour la relecture : étapes et extraits **déjà masqués**, indexés) ; `journal_doc_generer(ids, options, exclusions: Vec<u32>, phrase: Option<String>) -> Result<String, String>` (ouvre la boîte native de dossier ou de fichier `.zip` pour l'audit ; renvoie le chemin écrit) ; réglage natif `classification_activee` (dans `journal.yaml`) avec `journal_classification(activer: bool)`.
- Front : raccourci Ctrl+Maj+M → petite saisie du titre → `journal_repere` ; fenêtre « Générer une doc » (période, par défaut aujourd'hui ; sessions cochées avec hôte, heure, état ; profils ; langue ; procédure réutilisable ; protection, Spécial France, classification et ses champs si activée) ; écran de relecture avant la doc client (extraits et commandes retenus, retirer d'un clic) ; phrase d'archive avec le générateur de la phase 1 ; Paramètres : interrupteur « Timbres de classification » avec le rappel à confirmer (spec 6.14).
- [ ] Tests Rust des commandes (sélection vide refusée, classification refusée si désactivée, aucun contenu non masqué dans l'aperçu, exclusions appliquées) ; Vitest (fenêtre, relecture, interrupteur, FR/EN) ; i18n complet.
- [ ] Implémenter, tests verts, `./check.sh --quick`, commit `feat(journal): repères et fenêtre de génération des documents`.

### Task 9 : le journal des commandes sur le journal de session

**Files :** Modify `crates/avash-ui/src/commands/journal.rs`, `web/journal-commandes.ts` (et la fenêtre existante).

**Interfaces :** la fenêtre du journal des commandes lit les `cmd`/`exit` des journaux de session (masqués par `masquer_secrets`, `cmd` en plage secrète exclues), en plus des anciens fichiers jusqu'à leur purge (spec 6.11) ; l'interrupteur de l'ancien journal ne commande plus que l'écriture des anciens fichiers, puis disparaît quand ils sont vides (décision : garder l'interrupteur tant que des anciens fichiers existent).
- [ ] Tests : une commande d'une session journalisée apparaît dans la fenêtre ; secret masqué ; ancien fichier toujours lu.
- [ ] Implémenter, tests verts, commit `feat(journal): le journal des commandes lit les journaux de session`.

### Task 10 : fuzzing, scénario bout en bout, documentation, porte complète

**Files :** `fuzz/fuzz_targets/journal_doc.rs` (rendu sur une suite d'événements arbitraires : pas de panique), `fuzz/fuzz_targets/journal_masquage.rs` si non fait en tâche 4, graines ; `e2e/specs/journal-doc.spec.js` (session SSH réelle : commande, faute corrigée, `read -s` à une invite, repère, puis génération procédure et client : fichiers présents, mot de passe absent, faute retirée) ; `SECURITY.md`, `docs/architecture.md`, `docs/feuille-de-route.md`, `CHANGELOG.md`, README FR/EN, compteurs partout.
- [ ] Fuzz 60 s par cible, `./check.sh` complet, build release, `cd e2e && xvfb-run -a npm test`.
- [ ] Commits `test(fuzz): …`, `test(e2e): …`, `docs(journal): …`.
