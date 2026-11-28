//! Repérage des secrets tapés au terminal (conception, 6.4).
//!
//! Une saisie validée par Entrée dont le texte ne revient pas en écho dans la
//! sortie est un mot de passe (`sudo`, `ssh`, `passwd`). Le détecteur est
//! une machine à états pure : il ne fait aucune entrée-sortie et ne connaît ni
//! Tauri ni le format du journal.
//!
//! # Contrat pour l'appelant
//!
//! L'appelant passe chaque événement `In` à `entree` et chaque bloc de sortie
//! à `sortie`, dans l'ordre d'arrivée, puis appelle `fin` à la fermeture de la
//! session. Ces trois appels renvoient les plages à marquer, et **le verdict
//! peut venir d'un autre appel que celui de l'Entrée** (voir la règle 3).
//!
//! # Règles exactes
//!
//! 1. **Ligne affichée virtuelle.** Le détecteur rejoue la dernière ligne de
//!    sortie : un caractère imprimable s'ajoute ; Retour arrière et `ESC[nD`
//!    reculent (modèle « on tronque au curseur ») ; CR vide la ligne (les
//!    redessins de readline envoient CR, invite, texte ; un CR suivi de LF
//!    clôt la ligne telle qu'elle était) ; LF passe à la ligne
//!    suivante ; les séquences ANSI sont retirées (le contenu des chaînes
//!    OSC, DCS, APC, PM et SOS est avalé jusqu'à `ESC \\` ou BEL) ; le texte entre sauvegarde
//!    et restauration du curseur (`ESC 7`/`ESC 8`, `ESC[s`/`ESC[u` sans
//!    paramètre, jamais `CSI ? s` ni `CSI > n u` du clavier kitty) est exclu,
//!    ainsi que tout texte dessiné après un positionnement absolu du curseur
//!    (`CSI H`, `f`, `d`, `G`) jusqu'au prochain CR/LF ou à la restauration :
//!    barre d'état de tmux (qui se dessine par positionnement absolu),
//!    messages du noyau. `CSI P` (effacement de caractères) n'est pas modélisé.
//! 2. **Texte tapé édité.** Le texte de la ligne en cours, avec Retour
//!    arrière, Ctrl+U et Ctrl+W appliqués. La ligne est « en écho » dès que,
//!    lors de l'arrivée d'une sortie ou à l'Entrée, la ligne affichée se
//!    termine par ce texte (espaces de fin ignorés des deux côtés, texte non
//!    vide). Ce n'est pas la présence d'un caractère isolé qui compte. Chaque
//!    frappe imprimable remet l'écho à zéro : il doit être revu après la
//!    DERNIÈRE frappe (il reste acquis à travers les touches de contrôle,
//!    Tab par exemple).
//! 3. **Fermeture de ligne** (Entrée, Alt+Entrée, Ctrl+C, Ctrl+D) : invite reconnue =
//!    `Prompt` tout de suite, même avec des étoiles en écho ; sinon écho vu =
//!    commande ordinaire ; sinon la ligne est « en attente » et son verdict
//!    est différé jusqu'au prochain `entree`, à 4 Kio de sortie, ou à `fin` :
//!    un écho tardif la blanchit seulement si, dans la sortie venue après
//!    l'Entrée, la **première ligne affichée non vide** se termine par le
//!    texte tapé (close par CR/LF, ou courante au moment du verdict). Pour
//!    les lignes suivantes d'un collage, c'est la première ligne non vide
//!    après la ligne d'écho précédente. Aucune recherche plus loin ; sinon
//!    c'est un `NoEcho`. Un redessin d'invite avant l'écho (zsh, fish)
//!    convient : la ligne finit par la commande.
//! 4. **Invite.** Un mot clé (`password`, `passphrase`, `mot de passe`,
//!    `passwort`, `contraseña`, `pin` en mot entier) n'importe où dans la
//!    dernière ligne affichée, qui finit par `:` (espaces et guillemets de
//!    fin tolérés), évaluée à chaque bloc de sortie tant que la ligne est
//!    ouverte, sauf si la ligne affichée se termine par le texte tapé (c'est
//!    alors l'écho d'une commande qui parle de mot de passe). Une invite dans une
//!    langue inconnue n'est pas reconnue : elle repose sur la voie sans écho.
//! 5. **`fin`** tranche les lignes en attente, puis ferme la ligne encore
//!    ouverte (tapée sans Entrée : onglet fermé, connexion perdue) avec les
//!    mêmes règles, sans attente puisqu'aucun écho ne peut plus venir.
//! 6. **Frappes.** Une séquence d'échappement tapée n'est avalée que complète
//!    et bien formée dans son événement (voir `longueur_sequence_entree`) ;
//!    sinon seul ESC est ignoré et la suite compte comme tapée (Alt+touche,
//!    Alt+Entrée ferme la ligne). Une ligne de plus de `2 * LIGNE_MAX` octets
//!    (clé PEM, jeton collé) garde sa plage entière ; seul le texte comparé
//!    à l'écho est réduit à sa queue.
//!
//! # Faux positifs connus (voulus)
//!
//! Le détecteur préfère marquer trop que pas assez : un secret non marqué est
//! une fuite définitive. Sont marqués à tort :
//!
//! - une saisie en avance sur son écho au point de tomber dans le prochain
//!   `entree` avant que le serveur n'ait répondu ;
//! - une commande dont l'écho n'est pas redessiné en fin de ligne affichée :
//!   applications plein écran (vim, less), édition au milieu de la ligne
//!   (flèches, non modélisées dans le texte édité), effacement de
//!   caractères (`CSI P`, non modélisé), retour à la ligne automatique
//!   d'une longue commande que readline redessine par CR ;
//! - les redessins par positionnement absolu : rafraîchissement de la barre
//!   d'état de tmux qui tombe entre une frappe et son écho, et surtout
//!   OpenSSH pour Windows (`ConPTY`), qui repeint la ligne par `CSI H` au lieu
//!   de l'écrire : une session vers Windows marque beaucoup de commandes ;
//! - la deuxième commande d'un collage séparée de la première par une ligne
//!   de sortie ;
//! - un caractère effacé reste dans la plage d'octets.
//!
//! # Faux négatifs résiduels connus
//!
//! Le seul chemin connu est le **blanchiment par coïncidence** : un secret
//! tapé sans écho est pris pour une commande si, par hasard, la ligne
//! affichée (pendant la saisie) ou la première ligne non vide après l'Entrée
//! (écho tardif) se termine par le même texte. Le risque est réel pour un
//! secret court (code PIN) tapé à une invite d'une langue inconnue, donc non
//! reconnue, suivi d'une sortie asynchrone qui finit par ces chiffres
//! (compteur, horloge, journal). Une invite reconnue n'a pas ce risque : elle
//! marque la saisie même avec écho. Deux cas voisins, d'un caractère au
//! plus : Alt+[ suivi d'une majuscule dans le même événement est pris pour
//! une flèche ou une touche de fonction (octets identiques), de même que
//! Alt+Maj+O suivi d'une majuscule (SS3).

use super::OrigineSecret;

/// Queue du texte tapé gardée pour la comparaison à l'écho quand une ligne
/// dépasse le double de cette taille (collage). Borne aussi la recherche de
/// la fin d'une chaîne de contrôle tapée.
const LIGNE_MAX: usize = 4096;
/// Sortie gardée après une Entrée sans écho : au-delà, on tranche.
const APRES_ENTREE_MAX: usize = 4096;
/// Taille maximale de la ligne affichée virtuelle (on garde la queue).
const AFFICHAGE_MAX: usize = 16 * 1024;

/// Intervalle d'octets tapés à marquer comme secret.
///
/// `from_byte` est le décalage dans l'événement `In` numéro `from_seq`.
/// `to_byte` (exclu) est compté depuis le début de ce même événement, sur la
/// concaténation des données des événements `In` suivants : une saisie
/// répartie sur plusieurs événements reste ainsi une seule plage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlageSecrete {
    pub from_seq: u64,
    pub from_byte: u64,
    pub to_byte: u64,
    pub origine: OrigineSecret,
}

/// Ce que devient un caractère passé à l'automate d'échappement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pas {
    /// Caractère ordinaire (visible ou de contrôle).
    Texte,
    /// Fait partie d'une séquence d'échappement.
    Sequence,
    /// Sauvegarde du curseur (`ESC 7`, `ESC[s`).
    Sauve,
    /// Restauration du curseur (`ESC 8`, `ESC[u`).
    Restaure,
    /// Curseur reculé de `n` colonnes (`ESC[nD`).
    Gauche(usize),
    /// Positionnement absolu du curseur (`CSI H`, `f`, `d`, `G`).
    Absolu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Etat {
    #[default]
    Aucun,
    /// Après `ESC`, en attente du type de séquence.
    Debut,
    /// Séquence CSI (`ESC [`), finie par un octet `@`..`~`.
    Csi,
    /// Chaîne de contrôle (OSC `ESC ]`, DCS `ESC P`, APC `ESC _`, PM `ESC ^`,
    /// SOS `ESC X`), finie par `BEL` ou `ESC \` : tout son contenu est avalé.
    Chaine,
    /// `ESC` rencontré dans une chaîne (peut être le début de `ESC \`).
    ChaineEsc,
    /// `ESC O` ou `ESC (` : un seul octet encore à avaler.
    Un,
}

/// Analyseur de séquences d'échappement, conservé d'un bloc à l'autre.
#[derive(Debug, Clone, Copy, Default)]
struct Echappement {
    etat: Etat,
    /// Premier paramètre numérique de la CSI en cours.
    param: usize,
    /// La CSI porte un paramètre, un préfixe privé (`?`, `>`, `<`, `=`) ou un
    /// intermédiaire : `ESC[s` et `ESC[u` ne valent sauvegarde et restauration
    /// que nus.
    decoree: bool,
}

impl Echappement {
    fn avance(&mut self, c: char) -> Pas {
        match self.etat {
            Etat::Aucun => {
                if c == '\x1b' {
                    self.etat = Etat::Debut;
                    Pas::Sequence
                } else {
                    Pas::Texte
                }
            }
            Etat::Debut => {
                let (suite, pas) = match c {
                    '[' => (Etat::Csi, Pas::Sequence),
                    // Relecture du tour 3 : seul l'octet suivant `ESC P` était
                    // avalé, le contenu d'une DCS (réponse DECRQSS, passage
                    // de tmux) passait pour du texte, donc pour un écho.
                    ']' | 'P' | '_' | '^' | 'X' => (Etat::Chaine, Pas::Sequence),
                    'O' | '(' | ')' => (Etat::Un, Pas::Sequence),
                    '7' => (Etat::Aucun, Pas::Sauve),
                    '8' => (Etat::Aucun, Pas::Restaure),
                    _ => (Etat::Aucun, Pas::Sequence),
                };
                self.etat = suite;
                self.param = 0;
                self.decoree = false;
                pas
            }
            Etat::Csi => {
                match c {
                    '0'..='9' => {
                        let chiffre = c as usize - '0' as usize;
                        self.param = (self.param * 10 + chiffre).min(LIGNE_MAX);
                        self.decoree = true;
                    }
                    ' '..='?' => self.decoree = true,
                    '@'..='~' => {
                        self.etat = Etat::Aucun;
                        return match c {
                            's' if !self.decoree => Pas::Sauve,
                            'u' if !self.decoree => Pas::Restaure,
                            'D' => Pas::Gauche(self.param.max(1)),
                            'H' | 'f' | 'd' | 'G' => Pas::Absolu,
                            _ => Pas::Sequence,
                        };
                    }
                    _ => {}
                }
                Pas::Sequence
            }
            Etat::Chaine => {
                self.etat = match c {
                    '\x07' => Etat::Aucun,
                    '\x1b' => Etat::ChaineEsc,
                    _ => Etat::Chaine,
                };
                Pas::Sequence
            }
            Etat::ChaineEsc => {
                self.etat = if c == '\\' { Etat::Aucun } else { Etat::Chaine };
                Pas::Sequence
            }
            Etat::Un => {
                self.etat = Etat::Aucun;
                Pas::Sequence
            }
        }
    }
}

/// Ligne validée sans écho ni invite : le verdict attend la suite.
#[derive(Debug)]
struct EnAttente {
    plage: PlageSecrete,
    /// Texte tapé édité (pour reconnaître un écho tardif).
    attendu: String,
}

/// Détecteur de secrets pour un terminal.
///
/// Les cinq drapeaux sont des faits indépendants (pas des états exclusifs) :
/// une machine à états les compliquerait.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default)]
pub struct DetecteurSecrets {
    // --- côté sortie ---
    esc_sortie: Echappement,
    /// Entre une sauvegarde et une restauration du curseur : texte étranger
    /// à la ligne (barre d'état de tmux, message du noyau), jamais un écho.
    sauvegarde: bool,
    /// Après un positionnement absolu du curseur et jusqu'au prochain CR/LF
    /// (ou une restauration) : le texte est dessiné ailleurs, jamais un écho.
    deplace: bool,
    /// Ligne de sortie telle qu'affichée (voir la règle 1).
    affichage: String,
    /// Ligne qu'un CR vient de vider : un LF qui suit la clôt (`cmd\r\n`),
    /// du texte la remplace (redessin de readline).
    avant_cr: String,
    /// Lignes affichées closes (CR/LF) depuis la dernière Entrée en attente.
    lignes_apres: Vec<String>,
    /// Taille cumulée de `lignes_apres`.
    apres_taille: usize,
    // --- côté entrée : la ligne en cours ---
    /// Octets imprimables tapés depuis la dernière Entrée (saturé).
    nb_tapes: usize,
    /// Texte tapé édité (Retour arrière, Ctrl+U, Ctrl+W appliqués).
    edite: String,
    /// La ligne affichée a fini par le texte tapé (règle 2).
    echo_vu: bool,
    /// Une invite de mot de passe a été vue pendant la saisie.
    invite_vue: bool,
    /// `edite` n'est plus que la queue du texte tapé (ligne de plus de
    /// `2 * LIGNE_MAX` octets) : la plage, elle, couvre toujours la ligne.
    edite_tronque: bool,
    /// Début de la plage : (numéro d'événement `In`, décalage dans celui-ci).
    debut: Option<(u64, u64)>,
    /// Fin (exclue) de la dernière frappe, comptée depuis le début de
    /// l'événement `debut`.
    fin: u64,
    /// Octets des événements `In` entiers vus depuis l'événement de début.
    octets_avant_evenement: u64,
    /// Dernier événement traité et sa taille, pour cumuler les décalages.
    dernier_evenement: Option<(u64, u64)>,
    // --- lignes fermées dont le verdict est différé ---
    en_attente: Vec<EnAttente>,
}

impl DetecteurSecrets {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reçoit un bloc de sortie du serveur (écho, invite...). Peut trancher
    /// les lignes en attente quand la sortie dépasse 4 Kio.
    pub fn sortie(&mut self, data: &str) -> Vec<PlageSecrete> {
        for c in data.chars() {
            match self.esc_sortie.avance(c) {
                Pas::Texte => {}
                Pas::Sauve => {
                    self.sauvegarde = true;
                    continue;
                }
                Pas::Restaure => {
                    self.sauvegarde = false;
                    // Le curseur revient là où il écrivait avant la sauvegarde.
                    self.deplace = false;
                    continue;
                }
                Pas::Absolu => {
                    self.deplace = true;
                    continue;
                }
                Pas::Gauche(n) => {
                    if !self.sauvegarde && !self.deplace {
                        self.reculer(n);
                    }
                    continue;
                }
                Pas::Sequence => continue,
            }
            if c == '\n' {
                // Garde-fou : une sauvegarde jamais restaurée ne doit pas
                // aveugler le détecteur pour toujours.
                self.sauvegarde = false;
            }
            if matches!(c, '\n' | '\r') {
                self.deplace = false;
            }
            if self.sauvegarde || self.deplace {
                continue;
            }
            match c {
                '\r' => {
                    if !self.affichage.is_empty() {
                        self.avant_cr = std::mem::take(&mut self.affichage);
                    }
                }
                '\n' => self.clore_ligne_affichee(),
                '\x08' => self.reculer(1),
                c if c.is_control() => {}
                c => self.afficher(c),
            }
        }
        // Le texte tapé et l'invite sont réévalués à chaque bloc : l'invite
        // peut arriver après les frappes (saisie en avance).
        self.evaluer_echo();
        if self.nb_tapes > 0
            && !self.invite_vue
            && invite_de_mot_de_passe(&self.affichage)
            && !self.est_echo_de_la_saisie()
        {
            self.invite_vue = true;
        }
        if !self.en_attente.is_empty()
            && self.apres_taille + self.affichage.len() >= APRES_ENTREE_MAX
        {
            return self.trancher_en_attente();
        }
        Vec::new()
    }

    /// Reçoit les frappes d'un événement `In` (`seq_evenement` est son
    /// numéro dans le journal). Renvoie les plages à marquer : verdicts
    /// différés des lignes précédentes, puis celles de ce bloc.
    pub fn entree(&mut self, seq_evenement: u64, data: &str) -> Vec<PlageSecrete> {
        // Le serveur a eu tout le temps de répondre avant cette nouvelle frappe.
        let mut plages = self.trancher_en_attente();
        self.demarrer_evenement(seq_evenement, data.len());
        // Les séquences d'échappement sont reconnues dans l'événement même,
        // jamais à cheval sur deux : un ESC isolé en fin d'événement ne doit
        // pas avaler le début du suivant.
        let mut i = 0;
        while i < data.len() {
            if data.as_bytes()[i] == 0x1b {
                // Séquence complète et valide : avalée. Sinon seul ESC est
                // ignoré et la suite est traitée comme tapée (Alt+touche).
                i += longueur_sequence_entree(&data.as_bytes()[i..]).unwrap_or(1);
                continue;
            }
            let Some(c) = data[i..].chars().next() else {
                break;
            };
            let debut_car = i as u64;
            i += c.len_utf8();
            let octet = i as u64;
            match c {
                // Entrée, Ctrl+C, Ctrl+D ferment la ligne en cours.
                '\r' | '\n' | '\x03' | '\x04' => plages.extend(self.fermer_ligne(false)),
                // Retour arrière : le texte édité recule, la plage non (un
                // caractère effacé peut être un bout de mot de passe).
                '\x7f' | '\x08' => {
                    self.edite.pop();
                }
                '\x15' => {
                    self.edite.clear();
                    // Toute la ligne est effacée : la queue gardée redevient
                    // le texte entier.
                    self.edite_tronque = false;
                }
                '\x17' => {
                    let sans_blancs = self.edite.trim_end().len();
                    self.edite.truncate(sans_blancs);
                    while self
                        .edite
                        .chars()
                        .next_back()
                        .is_some_and(|c| !c.is_whitespace())
                    {
                        self.edite.pop();
                    }
                }
                c if c.is_control() => {}
                c => self.frappe(seq_evenement, c, debut_car, octet),
            }
        }
        plages
    }

    /// Fermeture de la session : tranche les lignes en attente, puis ferme la
    /// ligne encore ouverte (aucun écho ne peut plus arriver).
    pub fn fin(&mut self) -> Vec<PlageSecrete> {
        let mut plages = self.trancher_en_attente();
        plages.extend(self.fermer_ligne(true));
        plages
    }

    fn afficher(&mut self, c: char) {
        self.avant_cr.clear();
        self.affichage.push(c);
        if self.affichage.len() > AFFICHAGE_MAX {
            // On garde la queue : l'invite et l'écho sont en fin de ligne.
            let mut coupe = self.affichage.len() - AFFICHAGE_MAX / 2;
            while !self.affichage.is_char_boundary(coupe) {
                coupe += 1;
            }
            self.affichage.drain(..coupe);
        }
    }

    fn reculer(&mut self, n: usize) {
        for _ in 0..n {
            if self.affichage.pop().is_none() {
                break;
            }
        }
    }

    /// LF dans la sortie : la ligne affichée (ou celle qu'un CR vient de
    /// vider) est close.
    fn clore_ligne_affichee(&mut self) {
        let ligne = std::mem::take(&mut self.affichage);
        let ligne = if ligne.is_empty() {
            std::mem::take(&mut self.avant_cr)
        } else {
            self.avant_cr.clear();
            ligne
        };
        if ligne.is_empty() {
            return;
        }
        if !self.en_attente.is_empty() {
            // La taille compte toujours (elle déclenche le verdict à 4 Kio),
            // mais on ne garde que les lignes que le verdict ancré peut lire :
            // une par ligne en attente au plus. Sans cette borne, un `cat`
            // massif reçu d'un seul bloc gardait toutes ses lignes jusqu'à la
            // fin du bloc.
            self.apres_taille = self.apres_taille.saturating_add(ligne.len());
            if self.lignes_apres.len() < self.en_attente.len() {
                self.lignes_apres.push(ligne);
            }
        }
    }

    /// La ligne affichée se termine-t-elle par le texte tapé (non vide) ?
    fn est_echo_de_la_saisie(&self) -> bool {
        texte_comparable(&self.edite, self.edite_tronque)
            .is_some_and(|tape| self.affichage.trim_end().ends_with(tape))
    }

    /// Règle 2 : la ligne affichée finit-elle par le texte tapé ?
    fn evaluer_echo(&mut self) {
        if !self.echo_vu && self.est_echo_de_la_saisie() {
            self.echo_vu = true;
        }
    }

    /// Cumule la taille de l'événement précédent dans les décalages.
    fn demarrer_evenement(&mut self, seq: u64, taille: usize) {
        if let Some((precedent, longueur)) = self.dernier_evenement {
            if precedent != seq && self.debut.is_some() {
                self.octets_avant_evenement += longueur;
            }
        }
        self.dernier_evenement = Some((seq, taille as u64));
    }

    fn frappe(&mut self, seq: u64, c: char, debut_car: u64, fin_car: u64) {
        if self.nb_tapes == 0 {
            self.invite_vue = invite_de_mot_de_passe(&self.affichage);
            self.debut = Some((seq, debut_car));
            self.octets_avant_evenement = 0;
        }
        self.nb_tapes = self.nb_tapes.saturating_add(c.len_utf8());
        self.edite.push(c);
        if self.edite.len() > 2 * LIGNE_MAX {
            // Relecture du tour 3 : une ligne de plus de 4 Kio était
            // abandonnée sans plage, une clé PEM ou un jeton collé à une
            // invite sans écho restait en clair. On garde le début et la
            // fin de la plage ; seul le texte comparé à l'écho est réduit à
            // sa queue, ce qui borne la mémoire (coupe amortie).
            let mut coupe = self.edite.len() - LIGNE_MAX;
            while !self.edite.is_char_boundary(coupe) {
                coupe += 1;
            }
            self.edite.drain(..coupe);
            self.edite_tronque = true;
        }
        // L'écho doit être revu après la dernière frappe imprimable : un
        // préfixe déjà affiché ne vaut pas pour la suite du texte.
        self.echo_vu = false;
        self.fin = self.octets_avant_evenement + fin_car;
    }

    /// Ferme la ligne : invite reconnue = secret tout de suite, écho vu =
    /// commande ordinaire, sinon le verdict est différé (`definitif` : à la
    /// fermeture de la session, plus rien ne viendra, on tranche).
    fn fermer_ligne(&mut self, definitif: bool) -> Option<PlageSecrete> {
        self.evaluer_echo();
        let edite = std::mem::take(&mut self.edite);
        // Texte attendu en écho tardif : vide (aucun écho possible) si la
        // queue gardée est trop courte pour valoir le texte entier.
        let attendu = if texte_comparable(&edite, self.edite_tronque).is_some() {
            edite
        } else {
            String::new()
        };
        let (invite, echo, nb) = (self.invite_vue, self.echo_vu, self.nb_tapes);
        let debut = self.debut.take();
        let fin = self.fin;
        self.nb_tapes = 0;
        self.echo_vu = false;
        self.invite_vue = false;
        self.edite_tronque = false;
        self.fin = 0;
        self.octets_avant_evenement = 0;
        let (from_seq, from_byte) = debut?;
        if nb == 0 {
            return None;
        }
        let mut plage = PlageSecrete {
            from_seq,
            from_byte,
            to_byte: fin,
            origine: OrigineSecret::Prompt,
        };
        if invite {
            // L'invite est l'information la plus précise, même avec un écho
            // d'étoiles.
            return Some(plage);
        }
        if echo {
            return None;
        }
        plage.origine = OrigineSecret::NoEcho;
        if definitif {
            return Some(plage);
        }
        self.en_attente.push(EnAttente { plage, attendu });
        None
    }

    /// Tranche les lignes en attente d'après la sortie venue depuis l'Entrée
    /// (règle 3) : une ligne affichée qui finit par le texte tapé, dans
    /// l'ordre, la blanchit ; sinon c'est un secret.
    fn trancher_en_attente(&mut self) -> Vec<PlageSecrete> {
        if self.en_attente.is_empty() {
            return Vec::new();
        }
        let mut lignes = std::mem::take(&mut self.lignes_apres);
        self.apres_taille = 0;
        // La ligne courante compte au moment du verdict.
        if !self.affichage.is_empty() {
            lignes.push(self.affichage.clone());
        }
        // Ancrage : l'écho de chaque ligne est la première ligne non vide qui
        // suit l'écho précédent ; aucune recherche plus loin.
        let mut suivante = 0;
        let mut secrets = Vec::new();
        for ligne in self.en_attente.drain(..) {
            let cible = ligne.attendu.trim_end();
            let echo = !cible.is_empty()
                && lignes
                    .get(suivante)
                    .is_some_and(|l| l.trim_end().ends_with(cible));
            if echo {
                suivante += 1;
            } else {
                secrets.push(ligne.plage);
            }
        }
        secrets
    }
}

/// Texte tapé à comparer à l'écho, sans les espaces de fin ; `None` si
/// aucun écho ne peut le blanchir : texte vide, ou queue d'une longue ligne
/// que des effacements ont réduite au point qu'une coïncidence deviendrait
/// possible (la queue n'est qu'un suffixe du texte réel).
fn texte_comparable(edite: &str, tronque: bool) -> Option<&str> {
    let tape = edite.trim_end();
    let assez = if tronque {
        tape.len() >= LIGNE_MAX / 2
    } else {
        !tape.is_empty()
    };
    assez.then_some(tape)
}

/// Longueur d'une séquence d'échappement tapée au début de `s` (qui commence
/// par ESC), ou `None` si ce n'est pas une séquence complète et valide :
/// l'appelant ignore alors le seul ESC et compte la suite comme tapée.
///
/// Relecture du tour 3 : `ESC [` suivi d'une lettre (Alt+[ puis la frappe
/// suivante, ou Échap puis la saisie) était pris pour une CSI et la lettre,
/// peut-être le premier caractère d'un secret, était avalée. Une CSI n'est
/// reconnue que bien formée : paramètres `0-9;:?<=>`, intermédiaires, puis
/// une finale ; sans paramètre, la finale doit être une majuscule (flèches,
/// Origine, Fin, F1 à F4, Maj+Tab, focus), seules envoyées par un clavier.
/// De même `ESC O` n'est une SS3 que suivi d'une majuscule, et une chaîne
/// (`ESC ]`, `ESC P`, `ESC _`, `ESC ^`, `ESC X`, réponses du terminal) n'est
/// avalée que si elle se termine dans l'événement et en moins de
/// `LIGNE_MAX` octets. Tout autre `ESC x` est Alt+x : `x` est tapé, et
/// Alt+Entrée (`ESC \r`) ferme la ligne comme Entrée.
fn longueur_sequence_entree(s: &[u8]) -> Option<usize> {
    match *s.get(1)? {
        b'[' => {
            let mut j = 2;
            while s
                .get(j)
                .is_some_and(|b| matches!(b, b'0'..=b'9' | b';' | b':' | b'?' | b'<' | b'=' | b'>'))
            {
                j += 1;
            }
            let avec_parametres = j > 2;
            while s.get(j).is_some_and(|b| (0x20..=0x2f).contains(b)) {
                j += 1;
            }
            let finale = *s.get(j)?;
            let valide = if avec_parametres {
                (0x40..=0x7e).contains(&finale)
            } else {
                finale.is_ascii_uppercase()
            };
            valide.then_some(j + 1)
        }
        b'O' => s.get(2).is_some_and(u8::is_ascii_uppercase).then_some(3),
        b']' | b'P' | b'_' | b'^' | b'X' => {
            let mut j = 2;
            while j < LIGNE_MAX {
                match *s.get(j)? {
                    0x07 => return Some(j + 1),
                    0x1b if s.get(j + 1) == Some(&b'\\') => return Some(j + 2),
                    _ => j += 1,
                }
            }
            None
        }
        _ => None,
    }
}

/// Mots qui annoncent une saisie secrète, en minuscules.
const MOTS_INVITE: [&str; 6] = [
    "password",
    "passphrase",
    "mot de passe",
    "passwort",
    "contraseña",
    "pin",
];

/// La dernière ligne affichée est-elle une invite de mot de passe ? Un mot
/// clé n'importe où dans la ligne, qui se termine par `:` (espaces et
/// guillemets de fin tolérés : `[sudo] Mot de passe de avalon : `).
fn invite_de_mot_de_passe(ligne: &str) -> bool {
    let minuscule = ligne.to_lowercase();
    let fin = minuscule.trim_end_matches(|c: char| c.is_whitespace() || c == '\'' || c == '"');
    let Some(avant) = fin.strip_suffix(':') else {
        return false;
    };
    MOTS_INVITE.iter().any(|mot| {
        if *mot == "pin" {
            contient_mot_entier(avant, mot)
        } else {
            avant.contains(mot)
        }
    })
}

/// `mot` apparaît-il sans lettre ni chiffre collé (« spin » ne compte pas) ?
fn contient_mot_entier(texte: &str, mot: &str) -> bool {
    texte.match_indices(mot).any(|(debut, _)| {
        let avant = texte[..debut].chars().next_back();
        let apres = texte[debut + mot.len()..].chars().next();
        !avant.is_some_and(char::is_alphanumeric) && !apres.is_some_and(char::is_alphanumeric)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tape un caractère à la fois, l'écho arrivant après chaque frappe.
    fn taper_avec_echo(d: &mut DetecteurSecrets, debut_seq: u64, texte: &str) {
        for (i, c) in texte.chars().enumerate() {
            d.entree(debut_seq + i as u64, &c.to_string());
            d.sortie(&c.to_string());
        }
    }

    #[test]
    fn une_saisie_sans_echo_apres_une_invite_sudo_est_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("\x1b[1m[sudo] password for avalon:\x1b[0m ");
        assert_eq!(d.entree(10, "h"), vec![]);
        assert_eq!(d.entree(11, "u"), vec![]);
        let plages = d.entree(12, "\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].from_seq, 10);
        assert_eq!(plages[0].from_byte, 0);
        assert_eq!(plages[0].to_byte, 2);
    }

    #[test]
    fn une_saisie_sans_echo_ni_invite_est_un_secret_au_verdict_differe() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        d.entree(1, "ab");
        assert_eq!(d.entree(2, "\r"), vec![]);
        d.sortie("\r\n");
        let plages = d.entree(3, "x");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        assert_eq!((plages[0].from_seq, plages[0].to_byte), (1, 2));
    }

    #[test]
    fn une_commande_ordinaire_avec_echo_n_est_pas_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("avalon@h:~$ ");
        taper_avec_echo(&mut d, 1, "ls");
        assert_eq!(d.entree(9, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn un_secret_puis_une_commande_normale_seul_le_premier_est_marque() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Password: ");
        let premier = d.entree(1, "secret\r");
        assert_eq!(premier.len(), 1);
        assert_eq!(premier[0].origine, OrigineSecret::Prompt);
        d.sortie("\r\navalon@h:~$ ");
        taper_avec_echo(&mut d, 2, "ls");
        assert_eq!(d.entree(5, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn une_invite_mot_de_passe_avec_etoiles_en_echo_est_un_secret_par_l_invite() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Enter Passphrase: ");
        for (i, c) in "abc".chars().enumerate() {
            d.entree(1 + i as u64, &c.to_string());
            d.sortie("*");
        }
        let plages = d.entree(9, "\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::Prompt);
        assert_eq!((plages[0].from_seq, plages[0].from_byte), (1, 0));
    }

    #[test]
    fn une_saisie_repartie_sur_plusieurs_evenements_couvre_toute_la_plage() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Mot de passe : ");
        assert_eq!(d.entree(4, "abc"), vec![]);
        assert_eq!(d.entree(5, "défg"), vec![]);
        let plages = d.entree(6, "hi\r");
        // 3 octets + « défg » (5 octets) + 2 = 10, comptés depuis l'événement 4.
        assert_eq!(
            plages,
            vec![PlageSecrete {
                from_seq: 4,
                from_byte: 0,
                to_byte: 10,
                origine: OrigineSecret::Prompt,
            }]
        );
    }

    #[test]
    fn un_retour_arriere_ne_casse_pas_la_plage() {
        let mut d = DetecteurSecrets::new();
        d.sortie("something> ");
        d.entree(1, "abc");
        d.entree(2, "\x7f");
        d.entree(3, "d");
        assert_eq!(d.entree(4, "\r"), vec![]);
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        assert_eq!((plages[0].from_seq, plages[0].from_byte), (1, 0));
        // « abc » (3) + Retour arrière (1) + « d » (1) = 5 octets.
        assert_eq!(plages[0].to_byte, 5);
    }

    #[test]
    fn une_entree_vide_n_est_pas_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Password: ");
        assert_eq!(d.entree(1, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn les_fleches_et_sequences_d_echappement_ne_comptent_pas_comme_frappes() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        d.entree(1, "\x1b[D\x1b[A");
        assert_eq!(d.entree(2, "\r"), vec![]);
        d.sortie("Password: ");
        let plages = d.entree(3, "\x1b[Dx\r");
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (3, 4));
    }

    /// Passe tous les appels et rassemble les plages rendues, dans l'ordre.
    #[derive(Default)]
    struct Session {
        d: DetecteurSecrets,
        plages: Vec<PlageSecrete>,
    }

    impl Session {
        fn sortie(&mut self, data: &str) {
            let p = self.d.sortie(data);
            self.plages.extend(p);
        }
        fn entree(&mut self, seq: u64, data: &str) {
            let p = self.d.entree(seq, data);
            self.plages.extend(p);
        }
        fn fin(mut self) -> Vec<PlageSecrete> {
            let p = self.d.fin();
            self.plages.extend(p);
            self.plages
        }
    }

    /// Une clé PEM ou un jeton de 10 Kio collé d'un bloc.
    fn collage_de_10_kio() -> String {
        "k".repeat(10 * 1024)
    }

    #[test]
    fn un_collage_de_10_kio_a_une_invite_de_mot_de_passe_est_un_secret_entier() {
        // Relecture du tour 3 : au-delà de 4096 octets la ligne était
        // abandonnée sans plage, une clé collée à l'invite restait en clair.
        let mut s = Session::default();
        s.sortie("Password: ");
        s.entree(1, &collage_de_10_kio());
        s.entree(2, "\r");
        assert_eq!(
            s.fin(),
            vec![PlageSecrete {
                from_seq: 1,
                from_byte: 0,
                to_byte: 10 * 1024,
                origine: OrigineSecret::Prompt,
            }]
        );
    }

    #[test]
    fn un_collage_de_10_kio_sans_echo_a_une_invite_inconnue_est_un_secret_entier() {
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, &collage_de_10_kio());
        s.entree(2, "\r");
        s.sortie("\r\n");
        assert_eq!(
            s.fin(),
            vec![PlageSecrete {
                from_seq: 1,
                from_byte: 0,
                to_byte: 10 * 1024,
                origine: OrigineSecret::NoEcho,
            }]
        );
    }

    #[test]
    fn un_collage_de_10_kio_ouvert_a_la_fermeture_est_un_secret_entier() {
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "ab");
        s.entree(2, &collage_de_10_kio());
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_seq, plages[0].to_byte), (1, 2 + 10 * 1024));
    }

    #[test]
    fn un_collage_de_10_kio_en_echo_au_shell_n_est_pas_un_secret() {
        let mut s = Session::default();
        s.sortie("$ ");
        let long = collage_de_10_kio();
        s.entree(1, &long);
        s.sortie(&long);
        s.entree(2, "\r");
        s.sortie("\r\n$ ");
        // La mémoire reste bornée : on ne garde que la queue du texte tapé.
        assert!(s.d.edite.len() <= 2 * LIGNE_MAX);
        assert_eq!(s.fin(), vec![]);
    }

    #[test]
    fn la_queue_d_un_long_collage_doit_etre_en_echo_apres_la_derniere_frappe() {
        // Le collage est en écho, puis un mot de passe est tapé sur la même
        // ligne sans écho : la ligne entière est un secret.
        let mut s = Session::default();
        s.sortie("$ ");
        let long = collage_de_10_kio();
        s.entree(1, &long);
        s.sortie(&long);
        s.entree(2, "hunter2");
        s.entree(3, "\r");
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].to_byte, 10 * 1024 + 7);
    }

    #[test]
    fn alt_crochet_puis_des_lettres_compte_les_lettres_comme_tapees() {
        // Relecture du tour 3 : `ESC [` suivi d'une lettre était pris pour
        // une CSI et la lettre, peut-être le début du secret, était avalée.
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "\x1b[abc");
        s.entree(2, "\r");
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        // Le `[` (octet 1) et les lettres sont tapés ; ESC ne l'est pas.
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (1, 5));
    }

    #[test]
    fn alt_lettre_compte_la_lettre_comme_tapee() {
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "\x1bab\r");
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (1, 3));
    }

    #[test]
    fn alt_entree_ferme_la_ligne_comme_entree() {
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "abc\x1b\r");
        s.sortie("\r\n$ ");
        for (i, c) in "ls".chars().enumerate() {
            s.entree(2 + i as u64, &c.to_string());
            s.sortie(&c.to_string());
        }
        s.entree(9, "\r");
        s.sortie("\r\n$ ");
        assert_eq!(
            s.fin(),
            vec![PlageSecrete {
                from_seq: 1,
                from_byte: 0,
                to_byte: 3,
                origine: OrigineSecret::NoEcho,
            }]
        );
    }

    #[test]
    fn les_sequences_valides_du_clavier_ne_sont_pas_des_frappes() {
        // Flèche avec modificateur, souris SGR (finale minuscule après
        // paramètres), réponse OSC de couleur, touche SS3 : rien de tapé.
        let mut s = Session::default();
        s.sortie("Password: ");
        let prefixe = "\x1b[1;5D\x1b[<0;10;5m\x1b]11;rgb:0000/0000/0000\x07\x1bOA\x1b[Z";
        s.entree(1, &format!("{prefixe}x\r"));
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        let debut = prefixe.len() as u64;
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (debut, debut + 1));
    }

    #[test]
    fn une_sequence_inachevee_en_fin_d_evenement_compte_comme_tapee() {
        // Alt+[ seul dans son événement : le `[` est une frappe.
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "\x1b[");
        s.entree(2, "\x1b]x");
        s.entree(3, "\r");
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_seq, plages[0].from_byte), (1, 1));
        // `[` (2 octets depuis l'événement 1) + `]x` dans l'événement 2.
        assert_eq!(plages[0].to_byte, 2 + 3);
    }

    #[test]
    fn le_contenu_d_une_dcs_ou_apc_en_sortie_n_est_pas_un_echo() {
        // Relecture du tour 3 : seul l'octet après `ESC P` était avalé, le
        // contenu de la chaîne de contrôle passait pour un écho.
        for chaine in [
            "\x1bPab\x1b\\",
            "\x1b_ab\x1b\\",
            "\x1b^ab\x07",
            "\x1bXab\x1b\\",
        ] {
            let mut s = Session::default();
            s.sortie("secret> ");
            s.entree(1, "ab");
            s.sortie(chaine);
            s.entree(2, "\r");
            assert_eq!(s.fin().len(), 1, "{chaine:?}");
        }
        // Découpée entre deux blocs de sortie.
        let mut s = Session::default();
        s.sortie("secret> ");
        s.entree(1, "ab");
        s.sortie("\x1bP1$r");
        s.sortie("ab\x1b");
        s.sortie("\\");
        s.entree(2, "\r");
        assert_eq!(s.fin().len(), 1);
    }

    #[test]
    fn les_lignes_gardees_apres_l_entree_sont_bornees_dans_un_seul_bloc() {
        // Un `cat` massif d'un seul bloc : les lignes closes ne s'accumulent
        // pas (le verdict ancré n'en lit qu'une par ligne en attente).
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        d.entree(1, "abc\r");
        for _ in 0..10_000 {
            d.afficher('x');
            d.clore_ligne_affichee();
        }
        assert!(d.lignes_apres.len() <= d.en_attente.len());
        assert!(d.apres_taille >= 10_000);
    }

    #[test]
    fn une_sortie_massive_d_un_bloc_garde_l_echo_de_la_premiere_ligne() {
        let mut s = Session::default();
        s.sortie("$ ");
        s.entree(1, "cat gros\r");
        s.sortie(&format!("cat gros\r\n{}", "ligne\r\n".repeat(50_000)));
        s.entree(2, "\r");
        assert_eq!(s.fin(), vec![]);
    }

    #[test]
    fn la_reconnaissance_de_l_invite_couvre_les_langues_et_les_outils() {
        for ligne in [
            "PASSWORD:  ",
            "Enter PIN :",
            "Contraseña:",
            "[sudo] password for avalon:",
            "[sudo] Mot de passe de avalon : ",
            "[sudo] Passwort für avalon: ",
            "[sudo] contraseña para avalon: ",
            "Enter passphrase for key '/home/a/.ssh/id_ed25519': ",
            "Enter passphrase for /dev/sda2: ",
            "Enter PIN for 'PIV Card Holder pin (PIV_II)': ",
            "avalon@h's password: ",
        ] {
            assert!(invite_de_mot_de_passe(ligne), "{ligne}");
        }
        for ligne in [
            "Password ok",
            "spin:",
            "avalon@h:~$",
            "pinned: ",
            "Mot de passe",
        ] {
            assert!(!invite_de_mot_de_passe(ligne), "{ligne}");
        }
    }

    #[test]
    fn un_echo_qui_arrive_apres_l_entree_n_est_pas_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(1, "l"), vec![]);
        assert_eq!(d.entree(2, "s"), vec![]);
        assert_eq!(d.entree(3, "\r"), vec![]);
        // Latence : l'écho n'arrive qu'après l'Entrée.
        assert_eq!(d.sortie("ls\r\n"), vec![]);
        assert_eq!(d.entree(4, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn un_collage_de_deux_commandes_a_echo_tardif_n_est_pas_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(1, "cmd1\rcmd2\r"), vec![]);
        d.sortie("cmd1\r\n$ cmd2\r\n");
        assert_eq!(d.entree(2, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn l_invite_francaise_de_sudo_sans_echo_est_reconnue() {
        let mut d = DetecteurSecrets::new();
        d.sortie("[sudo] Mot de passe de avalon : ");
        let plages = d.entree(1, "x\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::Prompt);
    }

    #[test]
    fn un_texte_entre_sauvegarde_et_restauration_du_curseur_n_est_pas_un_echo() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        d.entree(1, "a");
        // Barre d'état de tmux : contient les caractères tapés.
        d.sortie("\x1b7\x1b[24;1Hstatus a b\x1b8");
        d.entree(2, "b");
        d.sortie("\x1b[s\x1b[1;1Hab\x1b[u");
        assert_eq!(d.entree(3, "\r"), vec![]);
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].to_byte, 2);
    }

    #[test]
    fn une_saisie_en_avance_sur_l_invite_est_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ sudo ls\r\n");
        assert_eq!(d.entree(1, "hunter2"), vec![]);
        // L'invite arrive après les frappes ; elle contient des lettres tapées.
        d.sortie("Password: ");
        let plages = d.entree(2, "\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::Prompt);
    }

    #[test]
    fn ctrl_c_ferme_la_ligne_et_seul_le_bout_de_mot_de_passe_est_marque() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        assert_eq!(d.entree(1, "abc\x03"), vec![]);
        d.sortie("^C\r\n$ ");
        let plages = d.entree(2, "l");
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_seq, plages[0].to_byte), (1, 3));
        d.sortie("l");
        assert_eq!(d.entree(3, "s"), vec![]);
        d.sortie("s");
        assert_eq!(d.entree(4, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn la_fin_de_session_tranche_une_ligne_en_attente_en_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        assert_eq!(d.entree(1, "zz\r"), vec![]);
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn une_longue_ligne_de_redessin_puis_une_invite_reste_reconnue() {
        let mut d = DetecteurSecrets::new();
        d.sortie(&"x".repeat(5000));
        d.sortie("Password: ");
        let plages = d.entree(1, "p\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::Prompt);
    }

    #[test]
    fn un_esc_isole_en_fin_d_evenement_n_avale_pas_le_suivant() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        d.entree(1, "\x1b");
        d.entree(2, "x\r");
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_seq, plages[0].from_byte), (2, 0));
    }

    #[test]
    fn une_commande_qui_parle_de_mot_de_passe_n_est_pas_une_invite() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        d.entree(1, "echo password:");
        d.sortie("echo password:");
        assert_eq!(d.entree(2, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn un_mot_de_passe_n_est_pas_blanchi_par_une_sortie_qui_contient_ses_lettres() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        d.entree(1, "hunter2");
        d.sortie("nothing here, hunt up\r\nhumming\r\n");
        assert_eq!(d.entree(2, "\r"), vec![]);
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_seq, plages[0].to_byte), (1, 7));
    }

    #[test]
    fn un_message_d_erreur_qui_cite_le_texte_sans_le_terminer_ne_blanchit_pas() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        assert_eq!(d.entree(1, "hunter2\r"), vec![]);
        d.sortie("\r\nhunter2 is not a command");
        assert_eq!(d.fin().len(), 1);
    }

    #[test]
    fn un_echo_tardif_ancre_en_fin_de_ligne_blanchit() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(1, "foo\r"), vec![]);
        d.sortie("foo\r\n");
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn un_redessin_zsh_avant_l_echo_blanchit() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(1, "ls\r"), vec![]);
        d.sortie("\r\x1b[K$ ls");
        d.sortie("\r\n");
        assert_eq!(d.entree(2, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn les_sequences_du_clavier_kitty_ne_restaurent_pas_le_curseur() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        d.entree(1, "ab");
        d.sortie("\x1b[s");
        d.sortie("\x1b[>1u\x1b[?u\x1b[<u\x1b[?1s");
        d.sortie("ab");
        d.sortie("\x1b[u");
        assert_eq!(d.entree(2, "\r"), vec![]);
        assert_eq!(d.fin().len(), 1);
    }

    #[test]
    fn une_ligne_ouverte_a_la_fermeture_apres_une_invite_est_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("[sudo] password for x: ");
        assert_eq!(d.entree(1, "abc"), vec![]);
        let plages = d.fin();
        assert_eq!(
            plages,
            vec![PlageSecrete {
                from_seq: 1,
                from_byte: 0,
                to_byte: 3,
                origine: OrigineSecret::Prompt,
            }]
        );
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn une_ligne_ouverte_sans_invite_ni_echo_est_un_secret_a_la_fermeture() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        assert_eq!(d.entree(1, "abc"), vec![]);
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
    }

    #[test]
    fn une_ligne_ouverte_avec_echo_n_est_pas_un_secret_a_la_fermeture() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        taper_avec_echo(&mut d, 1, "ls -l");
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn le_retour_arriere_et_ctrl_u_s_appliquent_au_texte_compare_a_l_echo() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        d.entree(1, "lx");
        d.sortie("lx");
        d.entree(2, "\x7f");
        d.sortie("\x08 \x08");
        d.entree(3, "s");
        d.sortie("s");
        assert_eq!(d.entree(4, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn la_saisie_en_avance_avec_un_prefixe_deja_affiche_reste_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        d.entree(1, "sudo -s\r");
        d.entree(2, "s");
        // L'écho de la commande arrive, puis l'invite ; le préfixe « s »
        // tapé en avance ne doit pas valoir pour « secret ».
        d.sortie("sudo -s\r\n[sudo] password for x: ");
        d.entree(3, "ecret");
        let plages = d.entree(4, "\r");
        assert!(plages.iter().any(|p| p.from_seq == 2 && p.to_byte >= 6));
    }

    #[test]
    fn un_prefixe_en_echo_ne_vaut_pas_pour_les_frappes_suivantes() {
        // Relecture du tour 3 : supprimer la remise à zéro de l'écho à chaque
        // frappe imprimable laissait tous les tests verts. Ici le « s » tapé
        // en avance est affiché en fin de ligne (écho de `sudo -s`), puis
        // l'invite polonaise (langue inconnue) arrive et « ecret » est tapé
        // sans écho : l'écho du préfixe ne doit pas blanchir le mot de passe.
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        d.entree(1, "sudo -s\r");
        d.entree(2, "s");
        d.sortie("sudo -s");
        d.sortie("\r\nHasło: ");
        d.entree(3, "ecret");
        d.entree(4, "\r");
        let plages = d.fin();
        assert!(
            plages
                .iter()
                .any(|p| p.from_seq == 2 && p.from_byte == 0 && p.to_byte == 6),
            "{plages:?}"
        );
    }

    #[test]
    fn une_barre_d_etat_en_positionnement_absolu_n_est_pas_un_echo() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Hasło: ");
        d.entree(1, "4");
        d.sortie("\x1b[24;1H4 status\x1b[1;8H");
        d.entree(2, "secret");
        d.sortie("\x1b[24;1H4secret");
        assert_eq!(d.entree(3, "\r"), vec![]);
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].to_byte, 7);
    }

    #[test]
    fn l_exclusion_de_l_invite_avec_un_seul_caractere_tape_reste_une_invite() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ sudo ls\r\n");
        d.entree(1, "a");
        d.sortie("Password: ");
        let plages = d.entree(2, "\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::Prompt);
    }

    #[test]
    fn l_echo_tardif_doit_etre_la_premiere_ligne_non_vide() {
        let mut d = DetecteurSecrets::new();
        d.sortie("secret> ");
        assert_eq!(d.entree(1, "abc\r"), vec![]);
        d.sortie("\r\nerror\r\nxyzabc\r\n");
        assert_eq!(d.fin().len(), 1);
    }

    #[test]
    fn la_deuxieme_commande_d_un_collage_apres_une_ligne_etrangere_est_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(1, "cmd1\rcmd2\r"), vec![]);
        d.sortie("cmd1\r\nsortie un\r\n$ cmd2\r\n");
        let plages = d.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (5, 9));
    }
}
