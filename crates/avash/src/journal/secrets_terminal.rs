//! Repérage des secrets tapés au terminal (conception, 6.4).
//!
//! Une saisie validée par Entrée dont aucun caractère ne revient en écho dans
//! la sortie est un mot de passe (`sudo`, `ssh`, `passwd`). Le détecteur est
//! une machine à états pure : il ne fait aucune entrée-sortie et ne connaît ni
//! Tauri ni le format du journal. L'appelant lui passe chaque événement `In`
//! (`entree`) et chaque bloc de sortie (`sortie`) dans l'ordre où ils arrivent.
//!
//! Choix de prudence : le détecteur préfère marquer trop que pas assez. Un
//! caractère effacé (Retour arrière, Ctrl+U) peut être un bout de mot de
//! passe : il reste donc dans la plage. Faute de pouvoir reprendre un
//! journal déjà écrit, un secret non marqué serait une fuite définitive,
//! alors qu'un faux positif ne cache qu'une frappe.

use super::OrigineSecret;

/// Au-delà de ce nombre de caractères tapés, la ligne n'est plus un mot de
/// passe (c'est un collage) : on cesse de la suivre jusqu'à la prochaine
/// Entrée, ce qui borne la mémoire.
const LIGNE_MAX: usize = 4096;
/// Plafond de la sortie gardée entre deux frappes (cherche l'écho).
const TAMPON_SORTIE_MAX: usize = 64 * 1024;
/// Plafond de la dernière ligne de sortie gardée (cherche l'invite).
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
    /// Fait avancer l'automate ; renvoie `true` si `c` fait partie d'une
    /// séquence d'échappement (donc n'est pas un caractère visible).
    fn avance(&mut self, c: char) -> bool {
        match *self {
            Self::Aucun => {
                if c == '\x1b' {
                    *self = Self::Debut;
                    true
                } else {
                    false
                }
            }
            Self::Debut => {
                *self = match c {
                    '[' => Self::Csi,
                    ']' => Self::Osc,
                    'O' | '(' | ')' => Self::Un,
                    _ => Self::Aucun,
                };
                true
            }
            Self::Csi => {
                if ('@'..='~').contains(&c) {
                    *self = Self::Aucun;
                }
                true
            }
            Self::Osc => {
                *self = match c {
                    '\x07' => Self::Aucun,
                    '\x1b' => Self::OscEsc,
                    _ => Self::Osc,
                };
                true
            }
            Self::OscEsc => {
                *self = if c == '\\' { Self::Aucun } else { Self::Osc };
                true
            }
            Self::Un => {
                *self = Self::Aucun;
                true
            }
        }
    }
}

/// Un caractère tapé dont l'écho n'est pas encore tranché.
#[derive(Debug, Clone, Copy)]
struct Frappe {
    c: char,
}

/// Détecteur de secrets pour un terminal.
#[derive(Debug, Default)]
pub struct DetecteurSecrets {
    // --- côté sortie ---
    esc_sortie: Echappement,
    /// Dernière ligne de sortie affichée (sans séquences d'échappement).
    ligne_sortie: String,
    /// Texte visible reçu depuis la dernière frappe.
    tampon_sortie: String,
    // --- côté entrée ---
    esc_entree: Echappement,
    /// Caractères tapés sur la ligne, pas encore comparés à l'écho.
    non_resolus: Vec<Frappe>,
    /// Nombre de caractères imprimables tapés depuis la dernière Entrée.
    tapes: usize,
    /// Au moins un caractère tapé est revenu en écho.
    echo_vu: bool,
    /// Ligne trop longue : plus suivie jusqu'à la prochaine Entrée.
    abandonnee: bool,
    /// L'invite reconnue précédait la première frappe de la ligne.
    invite_vue: bool,
    /// Début de la plage : (numéro d'événement `In`, décalage dans celui-ci).
    debut: Option<(u64, u64)>,
    /// Fin (exclue) de la dernière frappe, comptée depuis le début de
    /// l'événement `debut`.
    fin: u64,
    /// Octets des événements `In` entiers vus depuis l'événement de début.
    octets_avant_evenement: u64,
    /// Dernier événement traité et sa taille, pour cumuler les décalages.
    dernier_evenement: Option<(u64, u64)>,
}

impl DetecteurSecrets {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reçoit un bloc de sortie du serveur (écho, invite...).
    pub fn sortie(&mut self, data: &str) {
        for c in data.chars() {
            if self.esc_sortie.avance(c) {
                continue;
            }
            match c {
                '\n' | '\r' => self.ligne_sortie.clear(),
                c if c.is_control() => {}
                c => {
                    if self.ligne_sortie.len() < LIGNE_SORTIE_MAX {
                        self.ligne_sortie.push(c);
                    }
                    if self.tampon_sortie.len() < TAMPON_SORTIE_MAX {
                        self.tampon_sortie.push(c);
                    }
                }
            }
        }
    }

    /// Reçoit les frappes d'un événement `In` (`seq_evenement` est son
    /// numéro dans le journal). Renvoie les plages à marquer, une par
    /// Entrée trouvée dans `data` qui ferme une saisie secrète.
    pub fn entree(&mut self, seq_evenement: u64, data: &str) -> Vec<PlageSecrete> {
        let mut plages = Vec::new();
        self.demarrer_evenement(seq_evenement, data.len());
        let mut octet: u64 = 0;
        for c in data.chars() {
            let debut_car = octet;
            octet += c.len_utf8() as u64;
            if self.esc_entree.avance(c) {
                continue;
            }
            match c {
                '\r' | '\n' => {
                    if let Some(p) = self.valider(seq_evenement) {
                        plages.push(p);
                    }
                }
                // Retour arrière, Ctrl+U, Ctrl+C, Ctrl+W : sans effet sur la
                // plage, voir l'en-tête (un caractère effacé reste suspect).
                c if c.is_control() => {}
                c => self.frappe(seq_evenement, c, debut_car, octet),
            }
        }
        plages
    }

    /// Ouvre un nouvel événement : tranche l'écho de ce qui précède et cumule
    /// la taille de l'événement précédent dans les décalages.
    fn demarrer_evenement(&mut self, seq: u64, taille: usize) {
        self.trancher_echo();
        // Ce qui arrive ensuite ne peut être l'écho que de ce qui suit.
        self.tampon_sortie.clear();
        if let Some((precedent, longueur)) = self.dernier_evenement {
            if precedent != seq && self.debut.is_some() {
                self.octets_avant_evenement += longueur;
            }
        }
        self.dernier_evenement = Some((seq, taille as u64));
    }

    /// Compare les caractères en attente à la sortie reçue depuis.
    fn trancher_echo(&mut self) {
        for f in self.non_resolus.drain(..) {
            if self.tampon_sortie.contains(f.c) {
                self.echo_vu = true;
            }
        }
    }

    fn frappe(&mut self, seq: u64, c: char, debut_car: u64, fin_car: u64) {
        if self.abandonnee {
            return;
        }
        if self.tapes >= LIGNE_MAX {
            // Un collage, pas un mot de passe : on libère tout.
            self.abandonnee = true;
            self.non_resolus = Vec::new();
            self.debut = None;
            return;
        }
        if self.tapes == 0 {
            self.invite_vue = invite_de_mot_de_passe(&self.ligne_sortie);
            self.debut = Some((seq, debut_car));
            self.octets_avant_evenement = 0;
        }
        self.tapes += 1;
        self.fin = self.octets_avant_evenement + fin_car;
        self.non_resolus.push(Frappe { c });
    }

    /// Entrée : décide si la ligne était un secret, puis repart à zéro.
    fn valider(&mut self, _seq: u64) -> Option<PlageSecrete> {
        self.trancher_echo();
        let plage = match self.debut {
            Some((from_seq, from_byte))
                if !self.abandonnee && self.tapes > 0 && (self.invite_vue || !self.echo_vu) =>
            {
                Some(PlageSecrete {
                    from_seq,
                    from_byte,
                    to_byte: self.fin,
                    // L'invite est l'information la plus précise : elle gagne.
                    origine: if self.invite_vue {
                        OrigineSecret::Prompt
                    } else {
                        OrigineSecret::NoEcho
                    },
                })
            }
            _ => None,
        };
        self.tapes = 0;
        self.echo_vu = false;
        self.abandonnee = false;
        self.invite_vue = false;
        self.debut = None;
        self.fin = 0;
        self.octets_avant_evenement = 0;
        self.non_resolus.clear();
        self.tampon_sortie.clear();
        plage
    }
}

/// La ligne se termine-t-elle par une invite de mot de passe connue ?
fn invite_de_mot_de_passe(ligne: &str) -> bool {
    let minuscule = ligne.to_lowercase();
    let Some(sans_deux_points) = minuscule.trim_end().strip_suffix(':') else {
        return false;
    };
    let fin = sans_deux_points.trim_end();
    // « [sudo] password for avalon: » : le nom d'utilisateur suit le mot.
    if fin.contains("password for ") {
        return true;
    }
    [
        "password",
        "passphrase",
        "mot de passe",
        "passwort",
        "contraseña",
        "pin",
    ]
    .iter()
    .any(|mot| {
        fin.strip_suffix(mot).is_some_and(|avant| {
            // « pin » ne doit pas se coller à un mot (« spin: »).
            *mot != "pin" || !avant.chars().next_back().is_some_and(char::is_alphanumeric)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tape un caractère à la fois avec l'écho donné après chaque frappe.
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
    fn une_commande_ordinaire_avec_echo_n_est_pas_un_secret() {
        let mut d = DetecteurSecrets::new();
        d.sortie("avalon@h:~$ ");
        taper_avec_echo(&mut d, 1, "ls");
        assert_eq!(d.entree(9, "\r"), vec![]);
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
        assert_eq!(plages.len(), 1);
        // 3 octets + « défg » (5 octets) + 2 = 10, comptés depuis l'événement 4.
        assert_eq!(
            plages[0],
            PlageSecrete {
                from_seq: 4,
                from_byte: 0,
                to_byte: 10,
                origine: OrigineSecret::Prompt,
            }
        );
    }

    #[test]
    fn un_retour_arriere_ne_casse_pas_la_plage() {
        let mut d = DetecteurSecrets::new();
        d.sortie("something:");
        d.entree(1, "abc");
        d.entree(2, "\x7f");
        d.entree(3, "d");
        let plages = d.entree(4, "\r");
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
        assert_eq!(d.non_resolus.len(), 0);
    }

    #[test]
    fn la_reconnaissance_de_l_invite_tolere_casse_et_espaces() {
        assert!(invite_de_mot_de_passe("PASSWORD:  "));
        assert!(invite_de_mot_de_passe("Enter PIN :"));
        assert!(invite_de_mot_de_passe("Contraseña:"));
        assert!(invite_de_mot_de_passe("[sudo] password for avalon:"));
        assert!(!invite_de_mot_de_passe("Password ok"));
        assert!(!invite_de_mot_de_passe("spin:"));
        assert!(!invite_de_mot_de_passe("avalon@h:~$"));
    }
}
