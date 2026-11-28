//! Repérage des secrets tapés au terminal (conception, 6.4).
//!
//! Une saisie validée par Entrée dont aucun caractère ne revient en écho dans
//! la sortie est un mot de passe (`sudo`, `ssh`, `passwd`). Le détecteur est
//! une machine à états pure : il ne fait aucune entrée-sortie et ne connaît ni
//! Tauri ni le format du journal.
//!
//! # Contrat pour l'appelant
//!
//! L'appelant passe chaque événement `In` à `entree` et chaque bloc de sortie
//! à `sortie`, dans l'ordre d'arrivée, puis appelle `fin` à la fermeture de la
//! session. Ces trois appels renvoient les plages à marquer, et **le verdict
//! peut venir d'un autre appel que celui de l'Entrée** : une ligne sans écho
//! et sans invite reconnue reste « en attente » jusqu'à ce qu'on voie ce que
//! le serveur écrit après l'Entrée (un écho tardif, typique d'un collage
//! `ls\r` ou d'une latence forte, la blanchit). L'attente se termine au
//! prochain `entree`, à 4 Kio de sortie, ou à `fin` (prudence : secret).
//!
//! # Choix de prudence
//!
//! Le détecteur préfère marquer trop que pas assez. Un caractère effacé
//! (Retour arrière, Ctrl+U) peut être un bout de mot de passe : il reste donc
//! dans la plage et dans le texte comparé à l'écho. Un secret non marqué serait
//! une fuite définitive, alors qu'un faux positif ne cache qu'une frappe.

use super::OrigineSecret;

/// Au-delà de cette taille (octets tapés), la ligne n'est plus un mot de
/// passe (c'est un collage) : on cesse de la suivre jusqu'à la prochaine
/// Entrée, ce qui borne la mémoire.
const LIGNE_MAX: usize = 4096;
/// Sortie gardée après une Entrée sans écho : au-delà, on tranche.
const APRES_ENTREE_MAX: usize = 4096;
/// Queue conservée de la dernière ligne de sortie (cherche l'invite).
const LIGNE_SORTIE_MAX: usize = 1024;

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
    /// Sauvegarde du curseur (`ESC 7`, `CSI s`).
    Sauve,
    /// Restauration du curseur (`ESC 8`, `CSI u`).
    Restaure,
}

/// État d'analyse d'une séquence d'échappement, conservé d'un bloc à l'autre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Echappement {
    #[default]
    Aucun,
    /// Après `ESC`, en attente du type de séquence.
    Debut,
    /// Séquence CSI (`ESC [`), finie par un octet `@`..`~`.
    Csi,
    /// Séquence OSC (`ESC ]`), finie par `BEL` ou `ESC \`.
    Osc,
    /// `ESC` rencontré dans une OSC (peut être le début de `ESC \`).
    OscEsc,
    /// `ESC O` ou `ESC (` : un seul octet encore à avaler.
    Un,
}

impl Echappement {
    fn avance(&mut self, c: char) -> Pas {
        match *self {
            Self::Aucun => {
                if c == '\x1b' {
                    *self = Self::Debut;
                    Pas::Sequence
                } else {
                    Pas::Texte
                }
            }
            Self::Debut => {
                let (suite, pas) = match c {
                    '[' => (Self::Csi, Pas::Sequence),
                    ']' => (Self::Osc, Pas::Sequence),
                    'O' | '(' | ')' => (Self::Un, Pas::Sequence),
                    '7' => (Self::Aucun, Pas::Sauve),
                    '8' => (Self::Aucun, Pas::Restaure),
                    _ => (Self::Aucun, Pas::Sequence),
                };
                *self = suite;
                pas
            }
            Self::Csi => {
                if ('@'..='~').contains(&c) {
                    *self = Self::Aucun;
                    return match c {
                        's' => Pas::Sauve,
                        'u' => Pas::Restaure,
                        _ => Pas::Sequence,
                    };
                }
                Pas::Sequence
            }
            Self::Osc => {
                *self = match c {
                    '\x07' => Self::Aucun,
                    '\x1b' => Self::OscEsc,
                    _ => Self::Osc,
                };
                Pas::Sequence
            }
            Self::OscEsc => {
                *self = if c == '\\' { Self::Aucun } else { Self::Osc };
                Pas::Sequence
            }
            Self::Un => {
                *self = Self::Aucun;
                Pas::Sequence
            }
        }
    }
}

/// Ligne validée sans écho ni invite : le verdict attend la suite.
#[derive(Debug)]
struct EnAttente {
    plage: PlageSecrete,
    /// Ce qui a été tapé (pour reconnaître un écho tardif).
    attendu: String,
}

/// Détecteur de secrets pour un terminal.
///
/// Les quatre drapeaux sont des faits indépendants de la ligne en cours
/// (pas des états exclusifs) : une machine à états les compliquerait.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default)]
pub struct DetecteurSecrets {
    // --- côté sortie ---
    esc_sortie: Echappement,
    /// Entre une sauvegarde et une restauration du curseur : texte étranger
    /// à la ligne (barre d'état de tmux, message du noyau), jamais un écho.
    sauvegarde: bool,
    /// Queue de la dernière ligne de sortie affichée (sans échappements).
    ligne_sortie: String,
    /// Sortie visible reçue depuis la dernière Entrée sans écho.
    apres_entree: String,
    // --- côté entrée : la ligne en cours ---
    /// Caractères imprimables tapés depuis la dernière Entrée.
    tapes: String,
    /// Un caractère tapé est revenu en écho dans une sortie arrivée après lui.
    echo_vu: bool,
    /// Une invite de mot de passe a été vue pendant la saisie.
    invite_vue: bool,
    /// Ligne trop longue : plus suivie jusqu'à la prochaine Entrée.
    abandonnee: bool,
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
    /// une ligne en attente quand la sortie dépasse 4 Kio.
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
                    continue;
                }
                Pas::Sequence => continue,
            }
            if c == '\n' {
                // Garde-fou : une sauvegarde jamais restaurée ne doit pas
                // aveugler le détecteur pour toujours.
                self.sauvegarde = false;
            }
            if self.sauvegarde {
                continue;
            }
            match c {
                '\n' | '\r' => {
                    self.noter_apres_entree(c);
                    self.ligne_sortie.clear();
                }
                c if c.is_control() => {}
                c => {
                    self.noter_apres_entree(c);
                    self.ajouter_a_la_ligne_de_sortie(c);
                    if !self.echo_vu && self.tapes.contains(c) {
                        self.echo_vu = true;
                    }
                }
            }
        }
        // L'invite est réévaluée à chaque bloc : elle peut arriver après les
        // frappes (saisie en avance). Si la ligne affichée contient ce qu'on a
        // tapé, c'est l'écho d'une commande qui parle de mot de passe, pas
        // une invite.
        if !self.tapes.is_empty()
            && !self.invite_vue
            && invite_de_mot_de_passe(&self.ligne_sortie)
            && !self.ligne_sortie.contains(self.tapes.as_str())
        {
            self.invite_vue = true;
        }
        if !self.en_attente.is_empty() && self.apres_entree.len() >= APRES_ENTREE_MAX {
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
        // Un ESC isolé en fin d'événement ne doit pas avaler le début du
        // suivant : l'état d'échappement ne traverse pas les événements.
        let mut esc = Echappement::default();
        let mut octet: u64 = 0;
        for c in data.chars() {
            let debut_car = octet;
            octet += c.len_utf8() as u64;
            if esc.avance(c) != Pas::Texte {
                continue;
            }
            match c {
                // Entrée, Ctrl+C, Ctrl+D ferment la ligne en cours.
                '\r' | '\n' | '\x03' | '\x04' => plages.extend(self.fermer_ligne()),
                // Retour arrière, Ctrl+U, Ctrl+W : sans effet sur la plage,
                // voir l'en-tête (un caractère effacé reste suspect).
                c if c.is_control() => {}
                c => self.frappe(seq_evenement, c, debut_car, octet),
            }
        }
        plages
    }

    /// Fermeture de la session : tranche tout ce qui attend (sans écho vu,
    /// par prudence, c'est un secret).
    pub fn fin(&mut self) -> Vec<PlageSecrete> {
        self.trancher_en_attente()
    }

    fn noter_apres_entree(&mut self, c: char) {
        if !self.en_attente.is_empty() && self.apres_entree.len() < 2 * APRES_ENTREE_MAX {
            self.apres_entree.push(c);
        }
    }

    fn ajouter_a_la_ligne_de_sortie(&mut self, c: char) {
        self.ligne_sortie.push(c);
        if self.ligne_sortie.len() > 2 * LIGNE_SORTIE_MAX {
            // On garde la queue : l'invite est à la fin de la ligne.
            let mut coupe = self.ligne_sortie.len() - LIGNE_SORTIE_MAX;
            while !self.ligne_sortie.is_char_boundary(coupe) {
                coupe += 1;
            }
            self.ligne_sortie.drain(..coupe);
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
        if self.abandonnee {
            return;
        }
        if self.tapes.len() >= LIGNE_MAX {
            // Un collage, pas un mot de passe : on libère tout.
            self.abandonnee = true;
            self.tapes = String::new();
            self.debut = None;
            return;
        }
        if self.tapes.is_empty() {
            self.invite_vue = invite_de_mot_de_passe(&self.ligne_sortie);
            self.debut = Some((seq, debut_car));
            self.octets_avant_evenement = 0;
        }
        self.tapes.push(c);
        self.fin = self.octets_avant_evenement + fin_car;
    }

    /// Ferme la ligne : invite reconnue = secret tout de suite, écho vu =
    /// commande ordinaire, sinon le verdict est différé.
    fn fermer_ligne(&mut self) -> Option<PlageSecrete> {
        let tapes = std::mem::take(&mut self.tapes);
        let (invite, echo, abandonnee) = (self.invite_vue, self.echo_vu, self.abandonnee);
        let debut = self.debut.take();
        let fin = self.fin;
        self.echo_vu = false;
        self.invite_vue = false;
        self.abandonnee = false;
        self.fin = 0;
        self.octets_avant_evenement = 0;
        let (from_seq, from_byte) = debut?;
        if abandonnee || tapes.is_empty() {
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
        self.en_attente.push(EnAttente {
            plage,
            attendu: tapes,
        });
        None
    }

    /// Tranche les lignes en attente d'après la sortie reçue depuis l'Entrée.
    /// Un écho tardif (`ls` répété par le serveur après l'Entrée) blanchit la
    /// ligne ; sinon c'est un secret.
    fn trancher_en_attente(&mut self) -> Vec<PlageSecrete> {
        if self.en_attente.is_empty() {
            return Vec::new();
        }
        let tampon = std::mem::take(&mut self.apres_entree);
        let mut reste: &str = &tampon;
        let mut secrets = Vec::new();
        for (i, ligne) in self.en_attente.drain(..).enumerate() {
            let propre = reste.trim_start_matches(['\r', '\n']);
            // La première ligne doit ouvrir la sortie ; les suivantes d'un
            // collage multiple passent après la sortie des précédentes.
            let suite = if i == 0 {
                propre.strip_prefix(ligne.attendu.as_str())
            } else {
                propre
                    .find(ligne.attendu.as_str())
                    .map(|p| &propre[p + ligne.attendu.len()..])
            };
            match suite {
                Some(suite) => reste = suite,
                None => secrets.push(ligne.plage),
            }
        }
        secrets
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

    #[test]
    fn une_ligne_trop_longue_n_est_pas_suivie() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        let long = "a".repeat(LIGNE_MAX + 10);
        assert_eq!(d.entree(1, &long), vec![]);
        assert_eq!(d.entree(2, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
        assert_eq!(d.tapes.len(), 0);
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
        assert_eq!(d.entree(4, "x"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    #[test]
    fn un_collage_de_deux_commandes_a_echo_tardif_n_est_pas_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(1, "cmd1\rcmd2\r"), vec![]);
        d.sortie("cmd1\r\nsortie un\r\n$ cmd2\r\n");
        assert_eq!(d.entree(2, "x"), vec![]);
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
}
