//! Repérage des secrets tapés au terminal.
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
//!    clôt la ligne telle qu'elle était) ; LF passe à la ligne suivante. Les
//!    séquences ANSI sont retirées : le contenu des chaînes OSC, DCS, APC, PM
//!    et SOS est avalé jusqu'à `ESC \` ou BEL, et comme dans xterm.js un ESC
//!    d'une autre séquence, CAN ou SUB l'interrompt. Le texte entre
//!    sauvegarde et restauration du curseur (`ESC 7`/`ESC 8`, `ESC[s`/`ESC[u`
//!    sans paramètre, jamais `CSI ? s` ni `CSI > n u` du clavier kitty) est
//!    exclu. Un positionnement absolu (`CSI H`, `f`, `d`, `G`) suit la
//!    rangée de la ligne affichée (`positionner`) : vers la même
//!    ligne, il la ramène à sa colonne ; sans frappe en cours, vers une
//!    colonne d'une autre rangée, il commence une nouvelle ligne (l'invite
//!    que `ConPTY` ou tmux posent) ; sinon le texte qui suit est dessiné
//!    ailleurs et exclu jusqu'au prochain CR/LF, la restauration ou le
//!    retour sur la ligne : barre d'état de tmux, messages du noyau. `CSI n
//!    C` juste après un CR restaure ce qui était à gauche du curseur, si la
//!    ligne a reçu du texte depuis la dernière frappe (fish,
//!    `avancer_apres_cr`) ;
//!    `CSI 1 K` et `CSI 2 K` effacent la ligne. L'écran alterné est jugé
//!    comme le reste ; le prendre ou le rendre tranche la ligne ouverte
//!    (`basculer_plein_ecran`).
//! 2. **Texte tapé édité.** Le texte de la ligne en cours, avec Retour
//!    arrière, Ctrl+U et Ctrl+W appliqués. La ligne est « en écho » dès que,
//!    lors de l'arrivée d'une sortie ou à l'Entrée, la ligne affichée se
//!    termine par ce texte (espaces de fin ignorés des deux côtés, texte non
//!    vide). Ce n'est pas la présence d'un caractère isolé qui compte. Chaque
//!    frappe imprimable remet l'écho à zéro : il doit être revu après la
//!    DERNIÈRE frappe (il reste acquis à travers les touches de contrôle,
//!    Tab par exemple). Après Tab, Ctrl+E, Ctrl+F ou une touche de
//!    déplacement, si le texte tapé est en écho, le shell peut écrire un
//!    texte que le clavier n'a pas envoyé (complétion, suggestion acceptée) :
//!    à la frappe suivante, le texte tapé devient ce que la ligne affichée
//!    montre après le même début (`Completion`). Un effacement alors que
//!    l'écho n'a pas été revu clôt tout de suite la plage en cours comme
//!    secret (`Prompt` si une invite a été vue sur la ligne, sinon
//!    `NoEcho`) : un texte effacé ne peut plus être blanchi par l'écho de ce
//!    qui le remplace. La ligne continue dans une nouvelle plage.
//! 3. **Fermeture de ligne** (Entrée, Alt+Entrée, Ctrl+C, Ctrl+D sur une
//!    ligne vide) : invite reconnue = `Prompt` tout de suite, même avec des
//!    étoiles en écho ; sinon écho vu = commande ordinaire ; sinon la ligne est « en attente »
//!    et son verdict est différé jusqu'au prochain `entree`, à 4 Kio de
//!    sortie, ou à `fin` : un écho tardif la blanchit seulement si, dans la
//!    sortie venue après l'Entrée, la **première ligne affichée non vide** se
//!    termine par le texte tapé (close par CR/LF, ou courante au moment du
//!    verdict). Pour les lignes suivantes d'un collage, c'est la première
//!    ligne non vide après la ligne d'écho précédente. Aucune recherche plus
//!    loin ; sinon c'est un `NoEcho`. Un redessin d'invite avant l'écho (zsh,
//!    fish) convient : la ligne finit par la commande.
//! 4. **Invite.** Un mot clé (`password`, `passphrase`, `mot de passe`,
//!    `passwort`, `contraseña`, `pin` en mot entier) n'importe où dans la
//!    dernière ligne affichée, qui finit par `:` (espaces et guillemets de
//!    fin tolérés), évaluée à chaque bloc de sortie tant que la ligne est
//!    ouverte, sauf si la ligne affichée se termine par le texte tapé (c'est
//!    alors l'écho d'une commande qui parle de mot de passe). Une invite
//!    d'une langue inconnue n'est pas reconnue : elle repose sur la voie
//!    sans écho.
//! 5. **`fin`** tranche les lignes en attente, puis ferme la ligne encore
//!    ouverte (tapée sans Entrée : onglet fermé, connexion perdue) avec les
//!    mêmes règles, sans attente puisqu'aucun écho ne peut plus venir.
//! 6. **Frappes.** Seules les séquences de touche qu'envoie le clavier de
//!    xterm.js sont avalées, complètes dans leur événement (voir
//!    `longueur_sequence_entree`) ; tout autre ESC est ignoré seul et la
//!    suite compte comme tapée (Alt+touche, chaînes `ESC ]` et `ESC P`).
//!    Une ligne de plus de `2 * LIGNE_MAX` octets (clé PEM, jeton collé)
//!    garde sa plage entière ; seul le texte comparé à l'écho est réduit à
//!    sa queue.
//!
//! # Faux positifs connus (voulus)
//!
//! Le détecteur préfère marquer trop que pas assez : un secret non marqué est
//! une fuite définitive. Sont marqués à tort :
//!
//! - une saisie en avance sur son écho au point de tomber dans le prochain
//!   `entree` avant que le serveur n'ait répondu, ou corrigée (Retour
//!   arrière) avant l'arrivée de son écho ;
//! - une commande dont l'écho n'est pas redessiné en fin de ligne affichée :
//!   ce qu'on tape dans une application plein écran (vim, less : le `q`
//!   qui la quitte, tranché quand l'écran alterné est rendu, et sous tmux,
//!   collé à la commande suivante), édition au milieu de la ligne
//!   (flèches, non modélisées dans le texte édité), effacement de
//!   caractères (`CSI P`, non modélisé), retour à la ligne automatique
//!   d'une longue commande que readline redessine par CR ;
//! - les redessins par positionnement absolu que `positionner` ne rattache
//!   pas à la ligne (vers une autre rangée pendant une saisie, ou vers la
//!   première colonne d'une rangée inconnue) : rafraîchissement de la barre
//!   d'état de tmux qui tombe entre une frappe et son écho ;
//! - les réponses du terminal passées par l'entrée hors de leurs formes
//!   exactes (souris SGR, toute chaîne `ESC ]` ou `ESC P` autre qu'une
//!   couleur) : leurs octets comptent comme tapés. La couleur OSC 10/11/12
//!   et 4, la position, DA1, DA2, DECRPM et l'état sont avalés (fish 4 les
//!   demande à chaque invite) ;
//! - une complétion dont l'écho des dernières frappes arrive dans le même
//!   bloc de sortie que le texte complété (Tab tapé en avance sur l'écho) ;
//! - la deuxième commande d'un collage séparée de la première par une ligne
//!   de sortie ;
//! - un caractère effacé reste dans la plage d'octets.
//!
//! # Faux négatifs résiduels connus
//!
//! - **Blanchiment par coïncidence** : un secret tapé sans écho est pris
//!   pour une commande si, par hasard, la ligne affichée (après sa dernière
//!   frappe) ou la première ligne non vide après l'Entrée (écho tardif) se
//!   termine par le même texte. Le risque est réel pour un secret court
//!   (code PIN) tapé à une invite d'une langue inconnue, donc non reconnue,
//!   suivi d'une sortie asynchrone qui finit par ces caractères (compteur,
//!   horloge, journal). Une invite reconnue n'a pas ce risque : elle marque
//!   la saisie même avec écho.
//! - **Rangée repeinte** : un repeint de toute la rangée par `ConPTY` ou
//!   tmux (positionnement en colonne 1, sans frappe en cours) remet
//!   `ancien` à zéro ; si l'invite repeinte finit par le code, collée au
//!   curseur, puis que le code est tapé sans écho, il passe pour un écho.
//! - **`OSC 133 ; C ; cmdline_url=`** : n'importe quelle sortie peut porter
//!   ce marqueur ; un serveur hostile qui connaît le code tapé peut le
//!   blanchir ainsi (il le pourrait aussi par un écho).
//! - **Séquences de touche ambiguës** : Alt+[ suivi, dans le même
//!   événement, de 0 à 8 chiffres ou `;` puis d'une des finales
//!   `A-F H P-S Z ~ u` a les octets exacts d'une touche (`ESC [ 12 ~` est
//!   F2... ou Alt+[ puis « 12~ ») ; de même Alt+Maj+O suivi d'une des
//!   lettres `A-D F H P-S`. Ces caractères (au plus dix) sont avalés comme
//!   touche. Hors de ces formes, tout caractère qui suit un ESC est compté.

use super::OrigineSecret;
use zeroize::{Zeroize as _, Zeroizing};

/// Queue du texte tapé gardée pour la comparaison à l'écho quand une ligne
/// dépasse le double de cette taille (collage).
const LIGNE_MAX: usize = 4096;
/// Sortie gardée après une Entrée sans écho : au-delà, on tranche.
const APRES_ENTREE_MAX: usize = 4096;
/// Taille maximale de la ligne affichée virtuelle (on garde la queue).
const AFFICHAGE_MAX: usize = 16 * 1024;
/// Lignes en attente dont la place est gardée d'un verdict à l'autre : au
/// delà, elle est rendue (collage de milliers de lignes).
const EN_ATTENTE_GARDEES: usize = 16;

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
    /// Curseur avancé de `n` colonnes (`ESC[nC`).
    Droite(usize),
    /// Positionnement absolu du curseur : ligne et colonne de l'écran,
    /// comptées depuis 1 (`CSI l;c H` et `f` : les deux ; `CSI c G` : la
    /// colonne ; `CSI l d` : la ligne).
    Absolu {
        ligne: Option<usize>,
        colonne: Option<usize>,
    },
    /// Effacement dans la ligne (`CSI n K`) : 0 vers la fin, 1 vers le
    /// début, 2 toute la ligne.
    EffaceLigne(usize),
    /// Entrée (`true`) ou sortie de l'écran alterné des applications plein
    /// écran (`CSI ? 1049 h`, `1047`, `47` ; `l` pour en sortir).
    EcranAlterne(bool),
    /// Une invite du shell ou la fin d'une commande (OSC 133 `A`, `B` ou
    /// `D`, intégration du shell).
    Invite,
    /// Une commande part (OSC 133 `C`) : fish y joint sa ligne de commande.
    Lancee,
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
#[derive(Debug, Clone, Default)]
struct Echappement {
    etat: Etat,
    /// Premier paramètre numérique de la CSI en cours.
    param: usize,
    /// Deuxième paramètre (après le premier `;`).
    param2: usize,
    /// Nombre de `;` vus dans la CSI en cours.
    separateurs: usize,
    /// La CSI porte un paramètre, un préfixe privé (`?`, `>`, `<`, `=`) ou un
    /// intermédiaire : `ESC[s` et `ESC[u` ne valent sauvegarde et restauration
    /// que nus.
    decoree: bool,
    /// La CSI porte le préfixe privé `?` (modes DEC).
    prive: bool,
    /// Le contenu de la chaîne OSC en cours (de quoi y lire `133;X` et la
    /// ligne de commande que fish joint à `C`), borné à `OSC_MAX` ; `None`
    /// pour une autre chaîne ou une OSC trop longue.
    osc: Option<Vec<u8>>,
}

/// Ce qu'on garde au plus d'une chaîne OSC : la ligne de commande que fish
/// joint au marqueur `C`, encodée en URL.
const OSC_MAX: usize = 3 * LIGNE_MAX;

impl Echappement {
    /// La chaîne OSC qui se termine est-elle un marqueur `133;A`, `133;B` ou
    /// `133;D` (seul ou suivi de `;…`), ou le `133;C` de fish qui porte la
    /// ligne de commande lancée (`cmdline_url=`, voir `ligne_lancee`) ?
    fn fin_de_chaine(&mut self) -> Pas {
        let Some(osc) = &self.osc else {
            return Pas::Sequence;
        };
        let genre = osc.strip_prefix(b"133;").and_then(|r| {
            let (lettre, suite) = r.split_first()?;
            matches!(suite.first(), None | Some(b';')).then_some(*lettre)
        });
        match genre {
            Some(b'A' | b'B' | b'D') => {
                self.osc = None;
                Pas::Invite
            }
            Some(b'C') => Pas::Lancee,
            _ => {
                self.osc = None;
                Pas::Sequence
            }
        }
    }

    /// La ligne de commande que fish 4 joint au marqueur qui vient de finir
    /// (`133;C;cmdline_url=…`, encodée en URL), décodée ; `None` sans elle ou
    /// illisible. Une fois lue, elle n'est plus gardée.
    fn ligne_lancee(&mut self) -> Option<String> {
        let osc = self.osc.take()?;
        let valeur = osc
            .split(|&b| b == b';')
            .skip(2)
            .find_map(|p| p.strip_prefix(b"cmdline_url="))?;
        let mut octets = Vec::with_capacity(valeur.len());
        let mut i = 0;
        while i < valeur.len() {
            if valeur[i] == b'%' {
                let hex = std::str::from_utf8(valeur.get(i + 1..i + 3)?).ok()?;
                octets.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            } else {
                octets.push(valeur[i]);
                i += 1;
            }
        }
        String::from_utf8(octets).ok()
    }

    /// Ce que fait la CSI qui finit par `c`.
    fn finale_csi(&self, c: char) -> Pas {
        match c {
            's' if !self.decoree => Pas::Sauve,
            'u' if !self.decoree => Pas::Restaure,
            'D' => Pas::Gauche(self.param.max(1)),
            'C' => Pas::Droite(self.param.max(1)),
            // Les modes privés (`CSI ? … h`) ne sont jamais un
            // positionnement.
            'H' | 'f' if !self.prive => Pas::Absolu {
                ligne: Some(self.param.max(1)),
                colonne: Some(self.param2.max(1)),
            },
            'G' if !self.prive => Pas::Absolu {
                ligne: None,
                colonne: Some(self.param.max(1)),
            },
            'd' if !self.prive => Pas::Absolu {
                ligne: Some(self.param.max(1)),
                colonne: None,
            },
            'K' if !self.prive => Pas::EffaceLigne(self.param),
            'h' | 'l' if self.prive && matches!(self.param, 47 | 1047 | 1049) => {
                Pas::EcranAlterne(c == 'h')
            }
            _ => Pas::Sequence,
        }
    }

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
                    // Toute la chaîne est avalée : le contenu d'une DCS
                    // (réponse DECRQSS, passage de tmux) passerait sinon pour
                    // du texte, donc pour un écho.
                    ']' | 'P' | '_' | '^' | 'X' => {
                        // Seule une OSC peut être un marqueur : une DCS ne
                        // garde rien.
                        self.osc = (c == ']').then(Vec::new);
                        (Etat::Chaine, Pas::Sequence)
                    }
                    'O' | '(' | ')' => (Etat::Un, Pas::Sequence),
                    '7' => (Etat::Aucun, Pas::Sauve),
                    '8' => (Etat::Aucun, Pas::Restaure),
                    _ => (Etat::Aucun, Pas::Sequence),
                };
                self.etat = suite;
                self.param = 0;
                self.param2 = 0;
                self.separateurs = 0;
                self.decoree = false;
                self.prive = false;
                pas
            }
            Etat::Csi => {
                match c {
                    '0'..='9' => {
                        let chiffre = c as usize - '0' as usize;
                        // Les chiffres d'après `;` forment le deuxième
                        // paramètre, pas la suite du premier : `CSI 1;2 C`
                        // n'avance pas de 12 colonnes.
                        let p = match self.separateurs {
                            0 => &mut self.param,
                            1 => &mut self.param2,
                            _ => {
                                self.decoree = true;
                                return Pas::Sequence;
                            }
                        };
                        *p = (*p * 10 + chiffre).min(LIGNE_MAX);
                        self.decoree = true;
                    }
                    ';' => {
                        self.separateurs = self.separateurs.saturating_add(1);
                        self.decoree = true;
                    }
                    '?' => {
                        self.decoree = true;
                        self.prive = true;
                    }
                    ' '..='>' => self.decoree = true,
                    // CAN et SUB interrompent la séquence, ESC en commence
                    // une autre (comme xterm.js).
                    '\x18' | '\x1a' => self.etat = Etat::Aucun,
                    '\x1b' => self.etat = Etat::Debut,
                    '@'..='~' => {
                        self.etat = Etat::Aucun;
                        return self.finale_csi(c);
                    }
                    _ => {}
                }
                Pas::Sequence
            }
            Etat::Chaine => {
                self.etat = match c {
                    '\x07' => {
                        self.etat = Etat::Aucun;
                        return self.fin_de_chaine();
                    }
                    '\x18' | '\x1a' => Etat::Aucun,
                    '\x1b' => Etat::ChaineEsc,
                    _ => {
                        if let Some(osc) = &mut self.osc {
                            if osc.len() + c.len_utf8() > OSC_MAX || !c.is_ascii() {
                                self.osc = None;
                            } else {
                                osc.push(c as u8);
                            }
                        }
                        Etat::Chaine
                    }
                };
                Pas::Sequence
            }
            Etat::ChaineEsc => {
                if c == '\\' {
                    self.etat = Etat::Aucun;
                    return self.fin_de_chaine();
                }
                // Une chaîne jamais terminée (`cat` d'un binaire contenant
                // `ESC P`) ne doit pas aveugler le détecteur : comme xterm.js,
                // un ESC qui n'est pas suivi de `\` clôt la chaîne et commence
                // une nouvelle séquence, dont ce caractère est le deuxième
                // octet.
                self.etat = Etat::Debut;
                self.avance(c)
            }
            Etat::Un => {
                self.etat = Etat::Aucun;
                Pas::Sequence
            }
        }
    }
}

/// L'écran alterné suivi sur la sortie comme le fait le détecteur, avec le même
/// analyseur d'échappement, conservé d'un `out` à l'autre : le modèle des
/// documents s'en sert pour clore les lignes et accorder l'exception de sa
/// règle 4. Une séquence coupée entre deux `out` (`ESC [ ? 10` puis `49 l`)
/// doit y être lue comme le détecteur la lit, sinon l'exception serait accordée
/// à tort.
#[derive(Debug, Default)]
pub(crate) struct SuiviEcranAlterne {
    esc: Echappement,
    pris: bool,
}

impl SuiviEcranAlterne {
    /// Lit un bloc de sortie ; `true` si l'écran alterné a été pris ou rendu
    /// au moins une fois (là où le détecteur tranche la ligne ouverte).
    pub(crate) fn sortie(&mut self, data: &str) -> bool {
        let mut bascule = false;
        for c in data.chars() {
            if let Pas::EcranAlterne(entre) = self.esc.avance(c) {
                if entre != self.pris {
                    self.pris = entre;
                    bascule = true;
                }
            }
        }
        bascule
    }

    /// L'écran alterné est-il tenu après ce qui a été lu ?
    pub(crate) fn pris(&self) -> bool {
        self.pris
    }
}

/// Ligne validée sans écho ni invite : le verdict attend la suite.
#[derive(Debug)]
struct EnAttente {
    plage: PlageSecrete,
    /// Texte tapé édité (pour reconnaître un écho tardif) : peut-être un mot
    /// de passe, effacé de la mémoire à sa libération.
    attendu: Zeroizing<String>,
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
    /// Le texte affiché avant les replis de la ligne en cours (voir
    /// `noter_repli`), vidé au saut de ligne et à l'Entrée.
    avant_repli: String,
    /// Lignes affichées closes (CR/LF) depuis la dernière Entrée en attente.
    lignes_apres: Vec<String>,
    /// Taille cumulée de `lignes_apres`.
    apres_taille: usize,
    /// Une application plein écran tient l'écran alterné (vim, less, tmux). Le
    /// repérage y reste actif (tmux et screen y font tourner le shell) ; seule
    /// la sortie de l'écran alterné clôt ce qui a été tapé pour l'application
    /// (voir `basculer_plein_ecran`).
    plein_ecran: bool,
    /// La ligne de l'écran (depuis 1) où se trouve la ligne affichée, quand un
    /// positionnement absolu l'a dite ; `None` après un saut de ligne (le
    /// défilement la rend inconnue). Voir `positionner`.
    rangee: Option<usize>,
    /// Indice (en caractères) dans `affichage` à partir duquel le texte a été
    /// dessiné **depuis la dernière frappe** ; `None` si rien ne l'a été.
    frais: Option<usize>,
    /// `frais` de la ligne qu'un CR a mise dans `avant_cr`.
    avant_cr_frais: Option<usize>,
    /// Nombre de caractères en tête de `affichage` affichés **avant** le début
    /// de la saisie en cours : ils ne peuvent pas être l'écho de ce qui est
    /// tapé (voir `est_echo_de_la_saisie`), même gardés par un positionnement
    /// par colonne.
    ancien: usize,
    /// `ancien` de la ligne qu'un CR a mise dans `avant_cr`.
    avant_cr_ancien: usize,
    /// Longueur (en caractères) de la ligne affichée à l'Entrée d'une ligne
    /// mise en attente : elle ne vaut écho tardif que si du texte y a été
    /// dessiné **après** l'Entrée. Sinon une sortie asynchrone repliée pendant
    /// la saisie (« Telechargement 1234 ») blanchirait à l'Entrée le `1234`
    /// tapé sans écho.
    entree_ici: Option<usize>,
    /// `entree_ici` de la ligne qu'un CR a mise dans `avant_cr`.
    avant_cr_entree: Option<usize>,
    /// Le dernier élément de sortie est un CR qui a rempli `avant_cr` : seule
    /// une avance `CSI n C` qui le suit immédiatement restaure la ligne.
    juste_apres_cr: bool,
    // --- côté entrée : la ligne en cours ---
    /// Octets imprimables tapés depuis la dernière Entrée (saturé).
    nb_tapes: usize,
    /// Texte tapé édité (Retour arrière, Ctrl+U, Ctrl+W appliqués).
    edite: Zeroizing<String>,
    /// La ligne affichée a fini par le texte tapé (règle 2).
    echo_vu: bool,
    /// Une invite de mot de passe a été vue pendant la saisie.
    invite_vue: bool,
    /// Une touche a pu faire écrire au shell un texte que le clavier n'a pas
    /// envoyé (voir `Completion`).
    completion: Completion,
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

/// Ce qu'une touche de complétion laisse en suspens sur la ligne en cours.
///
/// Tab, la flèche droite ou Fin font écrire au shell un texte que le clavier
/// n'a jamais envoyé : la complétion (`cd /va` devient `cd /var/`), la
/// suggestion grisée de fish ou de zsh acceptée. Le texte tapé ne peut plus
/// être la fin de la ligne affichée, et tout ce qui serait tapé ensuite
/// passerait pour une saisie sans écho.
///
/// Le remède ne vaut que pour un texte DÉJÀ vu en écho : ce qui précède la
/// saisie sur la ligne affichée est retenu, et à la frappe suivante le texte
/// tapé devient ce que la ligne montre après ce même début. Une saisie sans
/// écho (mot de passe) n'y a pas droit, et les frappes qui suivent doivent
/// toujours revenir en écho à la fin de la ligne.
#[derive(Debug, Default, PartialEq, Eq)]
enum Completion {
    #[default]
    Aucune,
    /// La touche est partie avant l'écho des dernières frappes (saisie
    /// rapide) : la base se prend au premier bloc de sortie qui finit par
    /// cet écho. Jamais au milieu d'un bloc : juger l'écho caractère par
    /// caractère blanchirait un code tapé sans écho dès qu'une sortie
    /// passait par lui (« 4242 refuse »). Si l'écho et la complétion
    /// arrivent dans le même bloc, la commande reste marquée à tort.
    Demandee,
    /// Ce que la ligne affichée portait avant le texte tapé.
    Base(String),
}

impl DetecteurSecrets {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reçoit un bloc de sortie du serveur (écho, invite...). Peut trancher
    /// les lignes en attente quand la sortie dépasse 4 Kio.
    pub fn sortie(&mut self, data: &str) -> Vec<PlageSecrete> {
        let mut plages = Vec::new();
        for c in data.chars() {
            let pas = self.esc_sortie.avance(c);
            // La ligne qu'un CR a quittée ne revient que par une avance qui le
            // suit immédiatement ; tout autre caractère ou séquence achevée
            // l'oublie.
            let apres_cr = std::mem::take(&mut self.juste_apres_cr);
            if pas == Pas::Sequence && self.esc_sortie.etat != Etat::Aucun {
                // Séquence en cours : rien d'achevé.
                self.juste_apres_cr = apres_cr;
            }
            match pas {
                Pas::Texte => {}
                Pas::EcranAlterne(entre) => {
                    plages.extend(self.basculer_plein_ecran(entre));
                    continue;
                }
                Pas::Invite => {
                    plages.extend(self.invite_du_shell());
                    continue;
                }
                Pas::Lancee => {
                    if let Some(ligne) = self.esc_sortie.ligne_lancee() {
                        self.blanchir_lancee(&ligne);
                    }
                    continue;
                }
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
                Pas::Absolu { ligne, colonne } => {
                    if !self.sauvegarde {
                        self.positionner(ligne, colonne);
                    }
                    continue;
                }
                Pas::EffaceLigne(genre) => {
                    if !self.sauvegarde && !self.deplace {
                        self.effacer_ligne(genre);
                    }
                    continue;
                }
                Pas::Gauche(n) => {
                    if !self.sauvegarde && !self.deplace {
                        self.reculer(n);
                    }
                    continue;
                }
                Pas::Droite(n) => {
                    if apres_cr && !self.sauvegarde && !self.deplace {
                        self.avancer_apres_cr(n);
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
                    self.noter_repli();
                    if !self.affichage.is_empty() {
                        self.avant_cr = std::mem::take(&mut self.affichage);
                        self.avant_cr_frais = self.frais.take();
                        self.avant_cr_ancien = std::mem::take(&mut self.ancien);
                        self.avant_cr_entree = self.entree_ici.take();
                        self.juste_apres_cr = true;
                    }
                }
                '\n' => {
                    self.avant_repli.clear();
                    self.rangee = None;
                    self.clore_ligne_affichee();
                }
                '\x08' => self.reculer(1),
                c if c.is_control() => {}
                c => self.afficher(c),
            }
        }
        plages.extend(self.apres_un_bloc());
        plages
    }

    /// Fin d'un bloc de sortie : le texte tapé et l'invite sont réévalués à
    /// chaque bloc (l'invite peut arriver après les frappes : saisie en
    /// avance), et les lignes en attente tranchées au-delà de 4 Kio.
    fn apres_un_bloc(&mut self) -> Vec<PlageSecrete> {
        if self.completion == Completion::Demandee {
            self.prendre_la_base();
        }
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

    /// Une application plein écran prend (`entre`) ou rend l'écran alterné.
    ///
    /// Le repérage reste actif dans l'écran alterné : tmux et screen y font
    /// tourner le shell entier, et `read -s` ou `sudo` dans tmux doivent rester
    /// marqués.
    ///
    /// En sortant de l'écran alterné, ce qui a été tapé pour l'application et
    /// n'est pas encore jugé est tranché tout de suite (fermé par défaut : sans
    /// écho vu, c'est un secret, comme le `q` de `top` à l'invite suivante), et
    /// la ligne repart de zéro pour le shell : sinon le `q` qui quitte `less`
    /// resterait en tête de la ligne suivante (`qecho fin`) et ferait partir
    /// les commandes suivantes en secret. En entrant, la ligne encore ouverte
    /// est tranchée de même. Dans les deux sens, l'affichage repart de zéro :
    /// l'autre écran ne montre plus la même ligne.
    fn basculer_plein_ecran(&mut self, entre: bool) -> Vec<PlageSecrete> {
        if entre == self.plein_ecran {
            return Vec::new();
        }
        let mut plages = Vec::new();
        if !entre {
            // Les lignes validées dans l'application (`:q` de vim) se jugent
            // sur ce que l'écran alterné a montré, avant qu'il ne disparaisse.
            plages.extend(self.trancher_en_attente());
        }
        plages.extend(self.fermer_ligne(true));
        self.plein_ecran = entre;
        self.affichage.clear();
        self.avant_cr.clear();
        self.avant_repli.clear();
        self.frais = None;
        self.avant_cr_frais = None;
        self.ancien = 0;
        self.avant_cr_ancien = 0;
        self.entree_ici = None;
        self.avant_cr_entree = None;
        self.juste_apres_cr = false;
        self.rangee = None;
        self.deplace = false;
        self.sauvegarde = false;
        plages
    }

    /// fish annonce la ligne de commande qu'il lance (OSC 133 `C`,
    /// `cmdline_url`) : si c'est exactement le texte tapé de la dernière ligne
    /// en attente, c'est son écho, dit par le shell. fish redessine une ligne
    /// plus large que le terminal en remontant d'une ligne (`CSI A`), que la
    /// ligne affichée virtuelle ne suit pas : sans ce marqueur, toute commande
    /// repliée passerait pour un mot de passe. Ce n'est pas plus fiable que
    /// l'écho lui-même, venu du même serveur, et rien d'autre n'est blanchi :
    /// une ligne différente d'un caractère reste en attente.
    fn blanchir_lancee(&mut self, ligne: &str) {
        let egale = self.en_attente.last().is_some_and(|l| {
            !l.attendu.trim_end().is_empty() && l.attendu.trim_end() == ligne.trim_end()
        });
        if egale {
            self.en_attente.pop();
        }
    }

    /// Le shell annonce une invite ou la fin d'une commande (OSC 133 `A`, `B`,
    /// `D`) : ce qui a été tapé sans Entrée depuis appartenait au programme qui
    /// vient de finir (le `q` qui quitte `top`, qui dessine sur l'écran
    /// normal), pas à la ligne qui commence. La ligne est close, son verdict
    /// différé comme à une Entrée : un écho tardif (frappe en avance sur
    /// l'invite) la blanchit encore, sinon c'est un secret (fermé par défaut).
    /// Sans cela, le `q` de `top` ferait de `echo fin`, tapé ensuite, un mot de
    /// passe `qecho fin`. Un serveur qui envoie ces marqueurs ne peut que
    /// couper une ligne en deux : chaque morceau garde son verdict par l'écho,
    /// aucun texte non affiché n'est blanchi.
    fn invite_du_shell(&mut self) -> Vec<PlageSecrete> {
        // L'invite s'écrit là où est le curseur : ce qu'un programme a
        // dessiné par positionnement avant elle (`top`) est fini.
        self.deplace = false;
        if self.nb_tapes == 0 {
            return Vec::new();
        }
        self.fermer_ligne(false).into_iter().collect()
    }

    /// Un CR juste après une espace : readline (et zsh, qui ajoute `CSI K`)
    /// replie ainsi une ligne plus large que le terminal, l'espace passant à la
    /// ligne suivante, que le CR ramène en colonne 0. Ce qui précède le repli
    /// est gardé à part : l'écho d'une commande plus large que le terminal se
    /// lit sur les deux. Seuls comptent les replis faits depuis la première
    /// frappe (`frappe` vide `avant_repli` en début de saisie), et seulement
    /// avec du texte écrit après le repli, sur la ligne affichée
    /// (`est_echo_de_la_saisie`) : un texte replié avant la saisie (« Code
    /// 4242 », CR) ou une sortie asynchrone repliée pendant la saisie
    /// (« Telechargement 1234 », CR) ne doit pas blanchir le code tapé sans
    /// écho.
    fn noter_repli(&mut self) {
        if self.affichage.ends_with(' ') && !self.affichage.trim().is_empty() {
            let texte = &self.affichage[..self.affichage.len() - 1];
            self.avant_repli.push_str(texte);
            if self.avant_repli.len() > AFFICHAGE_MAX {
                let mut coupe = self.avant_repli.len() - AFFICHAGE_MAX / 2;
                while !self.avant_repli.is_char_boundary(coupe) {
                    coupe += 1;
                }
                self.avant_repli.drain(..coupe);
            }
        }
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
                let touche = longueur_sequence_entree(&data.as_bytes()[i..]);
                if touche.is_some() {
                    // Flèche droite, Fin : la suggestion acceptée.
                    self.demander_la_completion();
                }
                i += touche.unwrap_or(1);
                continue;
            }
            let Some(c) = data[i..].chars().next() else {
                break;
            };
            let debut_car = i as u64;
            i += c.len_utf8();
            let octet = i as u64;
            match c {
                // Entrée et Ctrl+C ferment la ligne en cours ; Ctrl+D aussi,
                // mais sur une ligne vide seulement (fin de fichier). En milieu
                // de ligne, readline efface le caractère sous le curseur : la
                // ligne continue, comme dans le modèle des documents.
                '\r' | '\n' | '\x03' => plages.extend(self.fermer_ligne(false)),
                '\x04' if self.edite.is_empty() => plages.extend(self.fermer_ligne(false)),
                // Retour arrière : le texte édité recule. Un texte effacé sans
                // avoir été vu en écho est d'abord clos comme secret.
                '\x7f' | '\x08' => {
                    self.appliquer_la_completion();
                    plages.extend(self.clore_avant_effacement());
                    self.edite.pop();
                }
                '\x15' => {
                    self.appliquer_la_completion();
                    plages.extend(self.clore_avant_effacement());
                    self.edite.zeroize();
                    // Toute la ligne est effacée : la queue gardée redevient
                    // le texte entier.
                    self.edite_tronque = false;
                }
                '\x17' => {
                    self.appliquer_la_completion();
                    plages.extend(self.clore_avant_effacement());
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
                // Tab, Ctrl+E et Ctrl+F : complétion, suggestion acceptée.
                '\t' | '\x05' | '\x06' => self.demander_la_completion(),
                c if c.is_control() => {}
                c => {
                    self.appliquer_la_completion();
                    self.frappe(seq_evenement, c, debut_car, octet);
                }
            }
        }
        plages
    }

    /// Fermeture de la session : tranche les lignes en attente, puis ferme la
    /// ligne encore ouverte (aucun écho ne peut plus arriver).
    pub fn fin(&mut self) -> Vec<PlageSecrete> {
        self.trancher()
    }

    /// Tranche tout de suite tout ce qui attend un verdict, sans attendre
    /// l'Entrée ni la sortie à venir : les lignes en attente, puis la ligne
    /// ouverte, close là où elle en est (sans écho vu, c'est un secret). La
    /// suite de la saisie est une nouvelle ligne. Après cet appel,
    /// `premier_indecis` rend `None`.
    ///
    /// Pour l'appelant qui retient les frappes jusqu'à leur verdict et ne
    /// peut pas en retenir davantage : mieux vaut un verdict prudent sur ce
    /// qui est retenu que des frappes jetées sans que le détecteur les voie.
    pub fn trancher(&mut self) -> Vec<PlageSecrete> {
        let mut plages = self.trancher_en_attente();
        plages.extend(self.fermer_ligne(true));
        plages
    }

    /// Le rang du premier événement `In` dont un octet attend encore son
    /// verdict : le début de la plus ancienne ligne en attente, à défaut celui
    /// de la plage ouverte. `None` : tout ce qui a été tapé est jugé.
    ///
    /// Aucune plage rendue plus tard ne commence avant lui : une plage naît à
    /// la première frappe imprimable de sa ligne et les lignes en attente se
    /// tranchent dans l'ordre. L'appelant peut donc tenir pour définitif le
    /// sort des événements de rang inférieur, une fois appliquées les plages
    /// que l'appel vient de rendre.
    #[must_use]
    pub fn premier_indecis(&self) -> Option<u64> {
        self.en_attente
            .first()
            .map(|l| l.plage.from_seq)
            .or(self.debut.map(|(seq, _)| seq))
    }

    /// Mémoire que le détecteur retient entre deux appels, en octets (capacités
    /// des tampons et lignes en attente) : la cible de fuzzing
    /// `journal_secrets_terminal` vérifie qu'elle reste bornée quelle que soit
    /// la sortie reçue. Une session dure des heures ; un tampon qui ne rend
    /// jamais ce qu'il prend finirait par peser sur la mémoire.
    #[cfg(any(test, fuzzing))]
    #[doc(hidden)]
    #[must_use]
    pub fn octets_retenus(&self) -> usize {
        let lignes: usize = self.lignes_apres.iter().map(String::capacity).sum();
        let attente: usize = self
            .en_attente
            .iter()
            .map(|l| l.attendu.capacity() + std::mem::size_of::<EnAttente>())
            .sum();
        self.affichage.capacity()
            + self.avant_cr.capacity()
            + self.avant_repli.capacity()
            + self.edite.capacity()
            + lignes
            + self.lignes_apres.capacity() * std::mem::size_of::<String>()
            + attente
            + (self.en_attente.capacity() - self.en_attente.len())
                * std::mem::size_of::<EnAttente>()
    }

    fn afficher(&mut self, c: char) {
        self.avant_cr.clear();
        self.avant_cr_frais = None;
        self.avant_cr_entree = None;
        if self.frais.is_none() {
            self.frais = Some(self.affichage.chars().count());
        }
        self.affichage.push(c);
        if self.affichage.len() > AFFICHAGE_MAX {
            // On garde la queue : l'invite et l'écho sont en fin de ligne.
            let mut coupe = self.affichage.len() - AFFICHAGE_MAX / 2;
            while !self.affichage.is_char_boundary(coupe) {
                coupe += 1;
            }
            let partis = self.affichage[..coupe].chars().count();
            self.affichage.drain(..coupe);
            self.ancien = self.ancien.saturating_sub(partis);
            // Le début frais a pu partir avec la tête : la queue gardée est
            // tout entière comptée fraîche (de quoi restaurer, pas blanchir).
            if self.frais.is_some() {
                self.frais = Some(0);
            }
        }
    }

    /// `CSI n C` juste après un CR : le curseur revient sur la ligne que le CR
    /// a quittée, sans l'effacer. fish replace ainsi son curseur après chaque
    /// redessin (CR, puis avancer jusqu'à la fin du texte tapé, la suggestion
    /// grisée restant à droite) : la ligne affichée redevient ses `n`
    /// premiers caractères, ce qui est à gauche du curseur. Prendre ce CR pour
    /// un effacement ferait de toute commande tapée sous fish un secret sans
    /// écho.
    ///
    /// Trois conditions : l'avance suit le CR **immédiatement** (vérifié par
    /// l'appelant) ; rien ne l'a effacée entre-temps (`CSI K`, positionnement
    /// absolu : `avant_cr` est vidé) ; et la ligne quittée portait du texte
    /// dessiné **depuis la dernière frappe**. Sans cette dernière, une invite
    /// qui montre déjà le code attendu (`Exemple 4242, puis Entrée. Clé : `)
    /// suivie de `\r CSI 12 C` blanchirait un `4242` tapé sans écho : le
    /// texte restauré était d'avant la frappe, ce n'est pas un écho. Ailleurs
    /// (curseur déjà au bout de la ligne), l'avance ne change rien au texte.
    ///
    /// Le texte frais peut être tout entier à droite du curseur : une
    /// suggestion de fish arrivée après la frappe suivante. La gauche revient
    /// alors sans compter pour fraîche, et ce qui datait d'avant la saisie
    /// reste `ancien` : elle ne blanchit rien, mais l'écho qui suit s'écrit à
    /// sa suite, comme à l'écran.
    fn avancer_apres_cr(&mut self, n: usize) {
        if !self.affichage.is_empty() || self.avant_cr.is_empty() {
            return;
        }
        let Some(frais) = self.avant_cr_frais.take() else {
            self.avant_cr.clear();
            return;
        };
        let mut ligne = std::mem::take(&mut self.avant_cr);
        if let Some((coupe, _)) = ligne.char_indices().nth(n) {
            ligne.truncate(coupe);
        }
        self.affichage = ligne;
        // Tout le texte frais est à droite du curseur (la suggestion grisée
        // de fish, arrivée après la frappe suivante) : la gauche revient
        // telle que l'écran la garde, mais elle date d'avant la frappe et ne
        // compte pas pour fraîche.
        self.frais = (frais < n).then_some(frais);
        self.ancien = std::mem::take(&mut self.avant_cr_ancien).min(n);
        self.entree_ici = self.avant_cr_entree.take().map(|e| e.min(n));
    }

    /// Ramène la ligne affichée à `colonne` (depuis 1) : ce qui est à droite
    /// est tronqué (modèle « on tronque au curseur »), ce qui manque à gauche
    /// est comblé par des NUL, qu'aucune frappe ne produit (les caractères de
    /// contrôle ne sont jamais du texte tapé) : rien d'invisible ne blanchit.
    fn mettre_colonne(&mut self, colonne: usize) {
        let voulu = colonne.saturating_sub(1).min(AFFICHAGE_MAX);
        let mut nb = 0usize;
        for (i, _) in self.affichage.char_indices() {
            if nb == voulu {
                self.affichage.truncate(i);
                if self.frais.is_some_and(|f| f >= voulu) {
                    self.frais = None;
                }
                // Ce qui reste à gauche garde son âge : affiché avant la
                // saisie, il ne devient pas un écho parce que le curseur y
                // revient.
                self.ancien = self.ancien.min(voulu);
                self.entree_ici = self.entree_ici.map(|e| e.min(voulu));
                return;
            }
            nb += 1;
        }
        self.affichage.extend(std::iter::repeat_n('\0', voulu - nb));
    }

    /// Positionnement absolu du curseur (`CSI l;c H`, `CSI c G`, `CSI l d`).
    ///
    /// `ConPTY` (OpenSSH pour Windows) place chaque invite par `CSI l;1 H`, et
    /// `PSReadLine` repeint la ligne tapée par `CSI l;c H` à chaque frappe ;
    /// tmux place de même son invite par `CSI 1;1 H`. Exclure de l'écho tout
    /// texte dessiné après un positionnement ferait passer presque toutes les
    /// commandes PowerShell et cmd.exe pour des mots de passe.
    ///
    /// Le positionnement suit donc la ligne de l'écran (`rangee`) :
    ///
    /// - vers la ligne de la ligne affichée (`CSI c G`, ou la même `l`), ou,
    ///   ligne inconnue, vers une colonne au-delà de la première et au plus
    ///   juste après la ligne affichée (là où un repeint de la même ligne
    ///   peut atterrir) : c'est la même ligne, ramenée à cette colonne ;
    /// - ailleurs, quand rien n'est tapé sur la ligne en cours et que la
    ///   colonne est dite : une nouvelle ligne commence là (l'invite que
    ///   `ConPTY` ou tmux pose) ; l'ancienne est close comme par un saut de
    ///   ligne (elle compte pour un écho tardif) ;
    /// - sinon le texte est dessiné ailleurs (barre d'état de tmux, message
    ///   du noyau), jamais un écho, jusqu'au prochain CR/LF ou
    ///   jusqu'au retour sur la ligne.
    ///
    /// Rien n'est montré qui ne l'ait été : seul du texte dessiné par le
    /// serveur après le positionnement peut finir la ligne, et il faut
    /// toujours qu'il finisse par le texte tapé après la dernière frappe.
    fn positionner(&mut self, ligne: Option<usize>, colonne: Option<usize>) {
        self.avant_cr.clear();
        self.avant_cr_frais = None;
        let meme_ligne = match ligne {
            None => !self.deplace,
            Some(l) => {
                self.rangee == Some(l)
                    || (self.rangee.is_none()
                        && !self.deplace
                        && colonne
                            .is_some_and(|c| c > 1 && c <= self.affichage.chars().count() + 1))
            }
        };
        if meme_ligne {
            if let Some(c) = colonne {
                self.mettre_colonne(c);
            }
            if ligne.is_some() {
                self.rangee = ligne;
            }
            self.deplace = false;
        } else if let (Some(l), Some(c), 0) = (ligne, colonne, self.nb_tapes) {
            self.avant_repli.clear();
            self.clore_ligne_affichee();
            self.frais = None;
            self.mettre_colonne(c);
            self.rangee = Some(l);
            self.deplace = false;
        } else {
            self.deplace = true;
        }
    }

    /// `CSI n K` : effacer vers le début ou toute la ligne remplace ce qui
    /// est à gauche du curseur par des NUL (plus rien d'affiché ne peut finir
    /// la ligne) ; vers la fin, rien ne change dans le modèle « on tronque au
    /// curseur ». Dans les trois cas, la ligne qu'un CR a quittée est effacée
    /// à l'écran : une avance qui suit ne la restaure plus.
    fn effacer_ligne(&mut self, genre: usize) {
        self.avant_cr.clear();
        self.avant_cr_frais = None;
        if genre == 1 || genre == 2 {
            let n = self.affichage.chars().count();
            self.affichage.clear();
            self.affichage.extend(std::iter::repeat_n('\0', n));
            self.frais = None;
        }
    }

    fn reculer(&mut self, n: usize) {
        for _ in 0..n {
            if self.affichage.pop().is_none() {
                break;
            }
        }
        let reste = self.affichage.chars().count();
        self.ancien = self.ancien.min(reste);
        self.entree_ici = self.entree_ici.map(|e| e.min(reste));
    }

    /// LF dans la sortie : la ligne affichée (ou celle qu'un CR vient de
    /// vider) est close.
    fn clore_ligne_affichee(&mut self) {
        self.frais = None;
        self.avant_cr_frais = None;
        let ancien = std::mem::take(&mut self.ancien);
        let avant_cr_ancien = std::mem::take(&mut self.avant_cr_ancien);
        let entree = self.entree_ici.take();
        let avant_cr_entree = self.avant_cr_entree.take();
        let ligne = std::mem::take(&mut self.affichage);
        let ligne = if ligne.is_empty() {
            let l = std::mem::take(&mut self.avant_cr);
            let n = l.chars().count();
            sans_l_ancien(l, ancien_a_l_entree(avant_cr_ancien, avant_cr_entree, n))
        } else {
            self.avant_cr.clear();
            let n = ligne.chars().count();
            sans_l_ancien(ligne, ancien_a_l_entree(ancien, entree, n))
        };
        if ligne.is_empty() {
            return;
        }
        if !self.en_attente.is_empty() {
            // La taille compte toujours (elle déclenche le verdict à 4 Kio),
            // mais on ne garde que les lignes que le verdict ancré peut lire :
            // une par ligne en attente au plus. Sans cette borne, un `cat`
            // massif reçu d'un seul bloc garderait toutes ses lignes jusqu'à la
            // fin du bloc.
            self.apres_taille = self.apres_taille.saturating_add(ligne.len());
            if self.lignes_apres.len() < self.en_attente.len() {
                self.lignes_apres.push(ligne);
            }
        }
    }

    /// La ligne affichée se termine-t-elle par le texte tapé (non vide) ?
    ///
    /// Le texte qui finit la ligne doit avoir été dessiné depuis le début de
    /// la saisie : ce qui était affiché avant (une invite qui montre déjà le
    /// code, gardée par un positionnement ou un recul) n'est pas un écho.
    fn est_echo_de_la_saisie(&self) -> bool {
        texte_comparable(&self.edite, self.edite_tronque).is_some_and(|tape| {
            let affiche = self.affichage.trim_end();
            (affiche.ends_with(tape)
                && affiche.chars().count() - tape.chars().count() >= self.ancien)
                || (self.ancien == 0
                    && !affiche.is_empty()
                    && !self.avant_repli.is_empty()
                    && tape.len() > affiche.len()
                    && tape.ends_with(affiche)
                    && self
                        .avant_repli
                        .ends_with(&tape[..tape.len() - affiche.len()]))
        })
    }

    /// Ce que la ligne affichée porte avant le texte tapé, si elle finit par
    /// lui et qu'il a été dessiné depuis le début de la saisie. Le repli
    /// d'une longue ligne et une queue tronquée n'ont pas de début sûr.
    fn debut_de_la_saisie(&self) -> Option<&str> {
        let tape = texte_comparable(&self.edite, self.edite_tronque)?;
        let affiche = self.affichage.trim_end();
        (!self.edite_tronque
            && affiche.ends_with(tape)
            && affiche.chars().count() - tape.chars().count() >= self.ancien)
            .then(|| &affiche[..affiche.len() - tape.len()])
    }

    /// Une touche de complétion vient d'être tapée (voir `Completion`). Sans
    /// rien de tapé ou à une invite de mot de passe, il n'y a rien à suivre ;
    /// une base déjà prise vaut pour toutes les touches jusqu'à la frappe.
    fn demander_la_completion(&mut self) {
        if self.completion != Completion::Aucune || self.nb_tapes == 0 || self.invite_vue {
            return;
        }
        self.completion = Completion::Demandee;
        self.prendre_la_base();
    }

    /// Prend la base si le texte tapé est en écho à cet instant.
    fn prendre_la_base(&mut self) {
        if let Some(debut) = self.debut_de_la_saisie() {
            let debut = debut.to_owned();
            self.echo_vu = true;
            self.completion = Completion::Base(debut);
        }
    }

    /// Avant une frappe, un effacement ou la fermeture : le texte tapé
    /// devient ce que la ligne affichée montre après la base. Si la ligne ne
    /// commence plus par elle (invite changée, ligne réécrite ailleurs), le
    /// texte tapé reste ce qu'il était : au pire une saisie sans écho de trop.
    fn appliquer_la_completion(&mut self) {
        if let Completion::Base(base) = std::mem::take(&mut self.completion) {
            if let Some(suite) = self.affichage.strip_prefix(base.as_str()) {
                if !suite.trim_end().is_empty() {
                    self.edite = Zeroizing::new(suite.to_owned());
                }
            }
        }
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

    /// Effacement (Retour arrière, Ctrl+U, Ctrl+W) alors que l'écho n'a pas
    /// été vu après la dernière frappe : la plage en cours est close tout de
    /// suite comme secret, et la ligne repart d'une nouvelle plage.
    ///
    /// Sans cela, un mot de passe tapé sans Entrée à une invite inconnue, puis
    /// effacé par Ctrl+U après l'arrêt du programme, serait blanchi avec toute
    /// la ligne par un `ls` tapé ensuite en écho. Une frappe rapide corrigée
    /// avant l'arrivée de son écho devient un faux positif, accepté.
    fn clore_avant_effacement(&mut self) -> Option<PlageSecrete> {
        if self.echo_vu || self.nb_tapes == 0 {
            return None;
        }
        let (from_seq, from_byte) = self.debut.take()?;
        let to_byte = self.fin;
        self.nb_tapes = 0;
        self.fin = 0;
        self.octets_avant_evenement = 0;
        // `invite_vue` reste acquise pour la suite de la même ligne.
        Some(PlageSecrete {
            from_seq,
            from_byte,
            to_byte,
            origine: if self.invite_vue {
                OrigineSecret::Prompt
            } else {
                OrigineSecret::NoEcho
            },
        })
    }

    fn frappe(&mut self, seq: u64, c: char, debut_car: u64, fin_car: u64) {
        if self.nb_tapes == 0 {
            // `|=` : une invite vue plus tôt sur la ligne (avant un
            // effacement qui a clos une plage) vaut pour la suite.
            self.invite_vue |= invite_de_mot_de_passe(&self.affichage);
            // Tout ce qui est affiché jusqu'ici l'a été avant la saisie, et
            // un repli d'avant elle n'est l'écho de rien.
            self.ancien = self.affichage.chars().count();
            self.avant_repli.clear();
            self.avant_cr_ancien = self.avant_cr.chars().count();
            self.debut = Some((seq, debut_car));
            self.octets_avant_evenement = 0;
        }
        self.nb_tapes = self.nb_tapes.saturating_add(c.len_utf8());
        self.edite.push(c);
        if self.edite.len() > 2 * LIGNE_MAX {
            // Une ligne de plus de 4 Kio (clé PEM, jeton collé à une invite
            // sans écho) garde le début et la fin de sa plage ; seul le texte
            // comparé à l'écho est réduit à sa queue, ce qui borne la mémoire
            // (coupe amortie).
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
        self.frais = None;
        self.avant_cr_frais = None;
        self.fin = self.octets_avant_evenement + fin_car;
    }

    /// Ferme la ligne : invite reconnue = secret tout de suite, écho vu =
    /// commande ordinaire, sinon le verdict est différé (`definitif` : à la
    /// fermeture de la session, plus rien ne viendra, on tranche).
    fn fermer_ligne(&mut self, definitif: bool) -> Option<PlageSecrete> {
        self.appliquer_la_completion();
        self.evaluer_echo();
        let edite = std::mem::take(&mut self.edite);
        // Texte attendu en écho tardif : vide (aucun écho possible) si la
        // queue gardée est trop courte pour valoir le texte entier.
        let attendu = if texte_comparable(&edite, self.edite_tronque).is_some() {
            edite
        } else {
            Zeroizing::default()
        };
        let (invite, echo, nb) = (self.invite_vue, self.echo_vu, self.nb_tapes);
        self.avant_repli.clear();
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
        // La ligne affichée à l'Entrée, et celle qu'un CR vient de quitter.
        self.entree_ici = Some(self.affichage.chars().count());
        self.avant_cr_entree = Some(self.avant_cr.chars().count());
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
        // La ligne courante compte au moment du verdict, sans ce qu'elle
        // affichait avant la saisie.
        if !self.affichage.is_empty() {
            let n = self.affichage.chars().count();
            let ancien = ancien_a_l_entree(self.ancien, self.entree_ici, n);
            lignes.push(sans_l_ancien(self.affichage.clone(), ancien));
        }
        self.entree_ici = None;
        self.avant_cr_entree = None;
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
        // Un collage de 64 Kio fait de lignes courtes laisse des dizaines de
        // milliers de lignes en attente : `drain` les vide sans rendre leur
        // place (plusieurs mégaoctets). La cible de fuzzing
        // `journal_secrets_terminal` borne la mémoire retenue.
        self.en_attente.shrink_to(EN_ATTENTE_GARDEES);
        secrets
    }
}

/// Ce qui ne compte pas pour un écho tardif dans une ligne de `n` caractères :
/// son âge `ancien`, et toute la ligne si elle était affichée à l'Entrée
/// (`entree`, sa longueur d'alors) sans que rien n'y ait été dessiné au-delà
/// depuis : un écho complet avant l'Entrée aurait été vu à l'Entrée.
fn ancien_a_l_entree(ancien: usize, entree: Option<usize>, n: usize) -> usize {
    match entree {
        Some(e) if n <= e => usize::MAX,
        _ => ancien,
    }
}

/// `ligne` dont les `ancien` premiers caractères, affichés avant le début de
/// la saisie, sont remplacés par des NUL : ils ne finissent plus un écho
/// tardif (règle 3), mais la ligne reste une ligne non vide pour l'ancrage.
/// Sans cela, une invite qui montrait déjà le code (« Code 4242 : »), coupée
/// par un positionnement, blanchirait à l'Entrée le code tapé sans écho.
fn sans_l_ancien(ligne: String, ancien: usize) -> String {
    if ancien == 0 {
        return ligne;
    }
    ligne
        .chars()
        .enumerate()
        .map(|(i, c)| if i < ancien { '\0' } else { c })
        .collect()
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

/// Longueur d'une séquence de touche au début de `s` (qui commence par ESC),
/// ou `None` si ce n'est pas une touche : l'appelant ignore alors le seul ESC
/// et compte la suite comme tapée (Alt+touche ; Alt+Entrée, `ESC` puis CR,
/// ferme donc la ligne comme Entrée).
///
/// Seules les séquences qu'envoie le clavier de xterm.js sont reconnues :
/// CSI de paramètres `0-9;` (8 au plus) et de finale `A B C D E F H P Q R S
/// Z ~ u` (flèches, Origine, Fin, F1 à F12, Suppr, Maj+Tab, clavier kitty),
/// et SS3 (`ESC O` suivi de `A-D F H P-S`). Une chaîne (`ESC ]`, `ESC P`)
/// n'est jamais une touche : ses octets comptent comme tapés, sauf les
/// réponses exactes du terminal (`longueur_reponse_terminal`).
///
/// Une CSI acceptée sur toute finale avalerait la lettre qui suit Alt+[, ou un
/// code PIN (`ESC [ 1234 a`), et une chaîne `ESC ] … BEL` tapée d'un bloc
/// avalerait tout ce qu'elle contient.
///
/// Les signalements de focus (`ESC [ I`, `ESC [ O`, sans paramètre) sont avalés
/// aussi : ce ne sont pas des touches, mais la page les envoie au serveur qui
/// les a demandés (`ESC [ ? 1004 h`, comme le fait `ConPTY`), et le `[I`
/// passerait sinon pour tapé devant la commande suivante. Seule la forme
/// exacte, sans paramètre : une lettre `I` ou `O` tapée juste après Alt+[ dans
/// le même événement est avalée, comme les finales de touche (limite connue,
/// `SECURITY.md`).
pub(crate) fn longueur_sequence_entree(s: &[u8]) -> Option<usize> {
    if est_signalement_de_focus(s) {
        return Some(3);
    }
    if let Some(n) = longueur_reponse_terminal(s) {
        return Some(n);
    }
    match *s.get(1)? {
        b'[' => {
            let mut j = 2;
            while j < 2 + 8 && s.get(j).is_some_and(|b| b.is_ascii_digit() || *b == b';') {
                j += 1;
            }
            matches!(
                s.get(j)?,
                b'A'..=b'F' | b'H' | b'P'..=b'S' | b'Z' | b'~' | b'u'
            )
            .then_some(j + 1)
        }
        b'O' => matches!(s.get(2)?, b'A'..=b'D' | b'F' | b'H' | b'P'..=b'S').then_some(3),
        _ => None,
    }
}

/// Longueur d'une réponse de xterm.js à une question du serveur, au début de
/// `s`, dans sa forme exacte ; `None` sinon.
///
/// fish 4 demande à chaque invite la couleur du fond (OSC 11), la position du
/// curseur et les attributs du terminal (DA1). xterm.js répond par le canal des
/// frappes : sans cette reconnaissance, la couleur et les attributs
/// compteraient comme tapés devant chaque commande. Seules les formes que
/// xterm.js 6 écrit sont reconnues, sans texte libre (chiffres, `;`, et des
/// chiffres hexadécimaux pour une couleur), paramètres bornés :
///
/// - attributs : `CSI ? n;… c` (DA1), `CSI > n;… c` (DA2) ;
/// - état : `CSI 0 n` ; position étendue : `CSI ? l;c R` ; mode :
///   `CSI [?] n;m $ y` (DECRPM) ; fenêtre : `CSI 4|6|8 ; h ; l t` ;
/// - couleur : `ESC ] 10|11|12 ; rgb:h/h/h` et `ESC ] 4 ; n ; rgb:h/h/h`
///   (1 à 4 chiffres hexadécimaux par composante), finie par BEL ou `ESC \`.
///
/// La position simple (`CSI l;c R`) est déjà une forme de touche. Limite
/// connue : un code fait de chiffres tapé juste après Alt+[ ou Alt+] sous
/// l'une de ces formes exactes est avalé (`SECURITY.md`).
pub(crate) fn longueur_reponse_terminal(s: &[u8]) -> Option<usize> {
    const PARAMETRES_MAX: usize = 24;
    // `[0-9;]` à partir de `j`, au plus `PARAMETRES_MAX` : l'indice qui suit.
    let parametres = |mut j: usize| {
        let debut = j;
        while j < debut + PARAMETRES_MAX
            && s.get(j).is_some_and(|b| b.is_ascii_digit() || *b == b';')
        {
            j += 1;
        }
        (j > debut).then_some(j)
    };
    if *s.first()? != 0x1b {
        return None;
    }
    match *s.get(1)? {
        b'[' => match *s.get(2)? {
            p @ (b'?' | b'>') => {
                let j = parametres(3)?;
                match (p, *s.get(j)?) {
                    (_, b'c') | (b'?', b'R') => Some(j + 1),
                    (b'?', b'$') => (s.get(j + 1) == Some(&b'y')).then_some(j + 2),
                    _ => None,
                }
            }
            b'0' if s.get(3) == Some(&b'n') => Some(4),
            // La fenêtre, ou l'état du mode 4, 6 ou 8 (`CSI 4;2$y`).
            b'4' | b'6' | b'8' if s.get(3) == Some(&b';') => {
                let j = parametres(4)?;
                match s.get(j)? {
                    b't' => Some(j + 1),
                    b'$' => (s.get(j + 1) == Some(&b'y')).then_some(j + 2),
                    _ => None,
                }
            }
            _ => {
                let j = parametres(2)?;
                (s.get(j) == Some(&b'$') && s.get(j + 1) == Some(&b'y')).then_some(j + 2)
            }
        },
        b']' => {
            let mut j = 2;
            if s[j..].starts_with(b"4;") {
                j = 4;
                while j < 7 && s.get(j).is_some_and(u8::is_ascii_digit) {
                    j += 1;
                }
                if s.get(j) != Some(&b';') || j == 4 {
                    return None;
                }
                j += 1;
            } else if s[j..].starts_with(b"10;")
                || s[j..].starts_with(b"11;")
                || s[j..].starts_with(b"12;")
            {
                j += 3;
            } else {
                return None;
            }
            if !s[j..].starts_with(b"rgb:") {
                return None;
            }
            j += 4;
            for k in 0..3 {
                let debut = j;
                while j < debut + 4 && s.get(j).is_some_and(u8::is_ascii_hexdigit) {
                    j += 1;
                }
                if j == debut {
                    return None;
                }
                if k < 2 {
                    if s.get(j) != Some(&b'/') {
                        return None;
                    }
                    j += 1;
                }
            }
            match (s.get(j), s.get(j + 1)) {
                (Some(0x07), _) => Some(j + 1),
                (Some(0x1b), Some(b'\\')) => Some(j + 2),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `s` commence-t-il par un signalement de focus (`ESC [ I` ou `ESC [ O`) ?
pub(crate) fn est_signalement_de_focus(s: &[u8]) -> bool {
    matches!(s, [0x1b, b'[', b'I' | b'O', ..])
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
/// guillemets de fin tolérés : `[sudo] Mot de passe de alice : `).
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

    /// La place des lignes d'un grand collage est rendue après leur verdict
    /// (borne de la cible de fuzzing `journal_secrets_terminal`).
    #[test]
    fn un_grand_collage_rend_sa_place_apres_le_verdict() {
        let mut d = DetecteurSecrets::new();
        d.entree(0, &"a\r".repeat(30_000));
        d.entree(1, "b");
        assert!(
            d.octets_retenus() < 16 * 1024,
            "{} octets retenus",
            d.octets_retenus()
        );
    }

    /// La borne que vérifie la cible de fuzzing `journal_secrets_terminal` :
    /// une sortie massive (`cat` d'un journal de plusieurs mégaoctets, sans
    /// saut de ligne ou avec) après une Entrée sans écho ne fait pas grossir
    /// ce que le détecteur retient.
    #[test]
    fn une_sortie_massive_ne_fait_pas_grossir_la_memoire_retenue() {
        let mut d = DetecteurSecrets::new();
        d.entree(0, "secret\r");
        let ligne = "x".repeat(1000);
        for i in 0..2000 {
            if i % 2 == 0 {
                d.sortie(&ligne);
            } else {
                d.sortie(&format!("{ligne}\r\n"));
            }
        }
        assert!(
            d.octets_retenus() < 128 * 1024,
            "{} octets retenus",
            d.octets_retenus()
        );
    }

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
        d.sortie("\x1b[1m[sudo] password for alice:\x1b[0m ");
        assert_eq!(d.entree(10, "h"), vec![]);
        assert_eq!(d.entree(11, "u"), vec![]);
        let plages = d.entree(12, "\r");
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].from_seq, 10);
        assert_eq!(plages[0].from_byte, 0);
        assert_eq!(plages[0].to_byte, 2);
    }

    /// `premier_indecis` suit ce qui attend encore un verdict : la ligne en
    /// cours de frappe, puis la ligne validée sans écho jusqu'à la frappe
    /// suivante ; une commande vue en écho ne retient plus rien dès son
    /// Entrée, ni une touche qui n'est pas une frappe imprimable.
    #[test]
    fn le_premier_indecis_suit_la_ligne_ouverte_et_les_lignes_en_attente() {
        let mut d = DetecteurSecrets::new();
        assert_eq!(d.premier_indecis(), None);
        d.sortie("$ ");
        // Une flèche : rien d'imprimable, rien à juger.
        d.entree(0, "\x1b[A");
        assert_eq!(d.premier_indecis(), None);
        d.entree(1, "l");
        d.sortie("l");
        d.entree(2, "s");
        d.sortie("s");
        assert_eq!(
            d.premier_indecis(),
            Some(1),
            "ligne ouverte depuis l'`in` 1"
        );
        assert_eq!(d.entree(3, "\r"), vec![]);
        assert_eq!(d.premier_indecis(), None, "écho vu : jugée à l'Entrée");
        d.sortie("\r\nCode : ");
        // Sans écho ni invite reconnue : en attente jusqu'à la frappe suivante.
        assert_eq!(d.entree(4, "Zx9\r"), vec![]);
        assert_eq!(d.premier_indecis(), Some(4));
        d.sortie("\r\nrefuse\r\n$ ");
        assert_eq!(d.premier_indecis(), Some(4));
        let plages = d.entree(5, "l");
        assert_eq!(plages.len(), 1);
        assert_eq!(d.premier_indecis(), Some(5), "la nouvelle ligne ouverte");
        assert!(d.fin().len() <= 1);
        assert_eq!(d.premier_indecis(), None);
    }

    #[test]
    fn ctrl_d_en_milieu_de_ligne_ne_ferme_pas_la_ligne() {
        // Ctrl+D ne ferme la ligne que sur une ligne vide (fin de fichier) ; en
        // milieu de ligne, readline efface le caractère sous le curseur, comme
        // le lit le modèle des documents : la plage du mot de passe n'est pas
        // coupée en deux au `^D`.
        let mut d = DetecteurSecrets::new();
        d.sortie("[sudo] password for ada: ");
        assert_eq!(d.entree(10, "abc\x04def"), vec![]);
        let plages = d.entree(11, "\r");
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(
            (plages[0].from_seq, plages[0].from_byte, plages[0].to_byte),
            (10, 0, 7)
        );
        // Sur une ligne vide, Ctrl+D ferme toujours la ligne.
        let mut d = DetecteurSecrets::new();
        d.sortie("[sudo] password for ada: ");
        assert_eq!(d.entree(1, "\x04"), vec![]);
        d.sortie("\r\nsudo: no password was provided\r\n$ ");
        d.entree(2, "l");
        d.sortie("l");
        let plages = d.entree(3, "\r");
        assert!(plages.is_empty(), "{plages:?}");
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
        d.sortie("alice@h:~$ ");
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
        d.sortie("\r\nalice@h:~$ ");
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
        // L'effacement d'un texte sans écho clôt sa plage sur-le-champ ; la
        // suite de la ligne en ouvre une autre.
        let mut d = DetecteurSecrets::new();
        d.sortie("something> ");
        assert_eq!(d.entree(1, "abc"), vec![]);
        let effacee = d.entree(2, "\x7f");
        assert_eq!(
            effacee,
            vec![PlageSecrete {
                from_seq: 1,
                from_byte: 0,
                to_byte: 3,
                origine: OrigineSecret::NoEcho,
            }]
        );
        d.entree(3, "d");
        assert_eq!(d.entree(4, "\r"), vec![]);
        assert_eq!(
            d.fin(),
            vec![PlageSecrete {
                from_seq: 3,
                from_byte: 0,
                to_byte: 1,
                origine: OrigineSecret::NoEcho,
            }]
        );
    }

    #[test]
    fn un_secret_efface_puis_une_commande_en_echo_reste_un_secret() {
        // Mot de passe tapé sans Entrée à une invite inconnue, le programme
        // s'arrête, puis Ctrl+U (ou Ctrl+W, ou des Retour arrière) vide le
        // texte édité et `ls` est tapé en écho : le mot de passe ne doit pas
        // être blanchi avec la ligne.
        for effacement in ["\x15", "\x17", "\x7f\x7f\x7f\x7f\x7f\x7f\x7f"] {
            let mut s = Session::default();
            s.sortie("Hasło: ");
            s.entree(1, "hunter2");
            s.sortie("\r\ntimeout\r\n$ ");
            s.entree(2, effacement);
            for (i, c) in "ls".chars().enumerate() {
                s.entree(3 + i as u64, &c.to_string());
                s.sortie(&c.to_string());
            }
            s.entree(9, "\r");
            s.sortie("\r\nfichier\r\n$ ");
            assert_eq!(
                s.fin(),
                vec![PlageSecrete {
                    from_seq: 1,
                    from_byte: 0,
                    to_byte: 7,
                    origine: OrigineSecret::NoEcho,
                }],
                "{effacement:?}"
            );
        }
    }

    #[test]
    fn un_secret_efface_a_une_invite_reconnue_reste_un_prompt() {
        let mut s = Session::default();
        s.sortie("Password: ");
        s.entree(1, "hunter2");
        s.entree(2, "\x15");
        s.entree(3, "vrai");
        s.entree(4, "\r");
        assert_eq!(
            s.fin(),
            vec![
                PlageSecrete {
                    from_seq: 1,
                    from_byte: 0,
                    to_byte: 7,
                    origine: OrigineSecret::Prompt,
                },
                PlageSecrete {
                    from_seq: 3,
                    from_byte: 0,
                    to_byte: 4,
                    origine: OrigineSecret::Prompt,
                },
            ]
        );
    }

    #[test]
    fn une_commande_en_echo_corrigee_par_retour_arriere_n_est_pas_un_secret() {
        let mut s = Session::default();
        s.sortie("$ ");
        for (i, c) in "lss".chars().enumerate() {
            s.entree(1 + i as u64, &c.to_string());
            s.sortie(&c.to_string());
        }
        s.entree(5, "\x7f");
        s.sortie("\x08\x1b[K");
        s.entree(6, "\r");
        s.sortie("\r\nfichier\r\n$ ");
        assert_eq!(s.fin(), vec![]);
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
        // Au-delà de 4096 octets, la ligne garde sa plage : une clé collée à
        // l'invite ne reste pas en clair.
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
        // `ESC [` suivi d'une lettre n'est pas une CSI : la lettre, peut-être
        // le début du secret, compte comme tapée.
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
        // Touches qu'envoie xterm.js : flèches (avec modificateur), SS3,
        // Maj+Tab, Suppr, F5 avec Maj, clavier kitty : rien de tapé.
        let mut s = Session::default();
        s.sortie("Password: ");
        let prefixe = "\x1b[A\x1b[1;5D\x1bOA\x1bOP\x1b[Z\x1b[3~\x1b[15;2~\x1b[13u";
        s.entree(1, &format!("{prefixe}x\r"));
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        let debut = prefixe.len() as u64;
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (debut, debut + 1));
    }

    #[test]
    fn une_csi_a_finale_inconnue_ne_cache_pas_un_code_pin() {
        // Toute finale n'est pas acceptée après des paramètres : `ESC [ 1234 a`
        // (Alt+[ puis le PIN) n'avale pas le PIN.
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "\x1b[1234a\r");
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (1, 7));
    }

    #[test]
    fn une_chaine_osc_tapee_est_une_frappe() {
        // Le clavier n'envoie jamais de chaîne : `ESC ] secret BEL` tapé dans
        // un seul événement est couvert (une réponse du terminal à une
        // requête de couleur n'est plus qu'un faux positif).
        let mut s = Session::default();
        s.sortie("Hasło: ");
        s.entree(1, "\x1b]secret\x07\r");
        let plages = s.fin();
        assert_eq!(plages.len(), 1);
        assert_eq!((plages[0].from_byte, plages[0].to_byte), (1, 8));
    }

    #[test]
    fn une_chaine_de_controle_inachevee_en_sortie_n_aveugle_pas_le_detecteur() {
        // Un `cat` de binaire contenant `ESC P` sans ST n'avale pas toute la
        // suite. Comme xterm.js, un ESC qui n'est pas suivi de `\` clôt la
        // chaîne et commence une séquence ; CAN et SUB l'interrompent.
        for (chaine, invite) in [
            ("\x1bPgarbage", "\x1b[?2004h$ "),
            ("\x1b_junk\x18", "$ "),
            ("\x1b]0;titre\x1a", "$ "),
        ] {
            let mut s = Session::default();
            s.sortie(chaine);
            s.sortie(invite);
            for (i, c) in "ls".chars().enumerate() {
                s.entree(1 + i as u64, &c.to_string());
                s.sortie(&c.to_string());
            }
            s.entree(5, "\r");
            s.sortie("\r\nfichier\r\n$ ");
            assert_eq!(s.fin(), vec![], "{chaine:?}");
        }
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
        // Tout le contenu de la chaîne de contrôle est avalé : sinon il
        // passerait pour un écho.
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
            "[sudo] password for alice:",
            "[sudo] Mot de passe de alice : ",
            "[sudo] Passwort für alice: ",
            "[sudo] contraseña para alice: ",
            "Enter passphrase for key '/home/a/.ssh/id_ed25519': ",
            "Enter passphrase for /dev/sda2: ",
            "Enter PIN for 'PIV Card Holder pin (PIV_II)': ",
            "alice@h's password: ",
        ] {
            assert!(invite_de_mot_de_passe(ligne), "{ligne}");
        }
        for ligne in [
            "Password ok",
            "spin:",
            "alice@h:~$",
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
        d.sortie("[sudo] Mot de passe de alice : ");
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
    fn un_signalement_de_focus_n_est_pas_tape() {
        // ConPTY demande le focus, la page répond `ESC[I` avant la commande :
        // si `[I` passait pour tapé, l'écho ne finirait plus par le texte édité
        // et la ligne deviendrait un secret.
        let mut d = DetecteurSecrets::new();
        d.sortie("\x1b[?1004hPS C:\\> ");
        let mut plages = d.entree(1, "\x1b[I");
        plages.extend(d.entree(2, "exec env HOME=/ bash"));
        plages.extend(d.entree(3, "\r"));
        d.sortie("exec env HOME=/ bash\r\n> ");
        plages.extend(d.entree(4, "\x1b[O"));
        plages.extend(d.fin());
        assert_eq!(plages, vec![]);
        // La forme exacte seulement : avec un paramètre, ou une autre
        // lettre derrière Alt+[, la suite reste tapée (un secret sans écho
        // le reste).
        for frappes in ["\x1b[1Ipw\r", "\x1b[Jpw\r"] {
            let mut d = DetecteurSecrets::new();
            d.sortie("> ");
            let mut plages = d.entree(1, frappes);
            plages.extend(d.fin());
            assert_eq!(plages.len(), 1, "{frappes:?}");
        }
        assert_eq!(longueur_sequence_entree(b"\x1b[I"), Some(3));
        assert_eq!(longueur_sequence_entree(b"\x1b[Oab"), Some(3));
        assert_eq!(longueur_sequence_entree(b"\x1b[1I"), None);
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
        // Ce test casse si l'on supprime la remise à zéro de l'écho à chaque
        // frappe imprimable. Ici le « s » tapé en avance est affiché en fin de
        // ligne (écho de `sudo -s`), puis l'invite polonaise (langue inconnue)
        // arrive et « ecret » est tapé sans écho : l'écho du préfixe ne doit
        // pas blanchir le mot de passe.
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

    /// Rejoue des frappes et des sorties (`true` : frappe) ; rend les plages,
    /// `fin` comprise.
    ///
    /// Sous bash, `cd /va` Tab complète en `cd /var/` ; la suite tapée (`lo`,
    /// Tab, `g/`) s'affiche après un texte que le clavier n'a jamais envoyé. Le
    /// texte tapé (`cd /valo`) n'est plus la fin de la ligne affichée
    /// (`cd /var/lo`) : sans suivi de la complétion, la commande partirait en
    /// secret sans écho.
    #[test]
    fn une_commande_completee_par_tab_n_est_pas_un_secret() {
        let plages = rejouer(&[
            (false, "alice@poste:~$ "),
            (true, "c"),
            (false, "c"),
            (true, "d"),
            (false, "d"),
            (true, " "),
            (false, " "),
            (true, "/"),
            (false, "/"),
            (true, "v"),
            (false, "v"),
            (true, "a"),
            (false, "a"),
            (true, "\t"),
            (false, "r/"),
            (true, "l"),
            (false, "l"),
            (true, "o"),
            (false, "o"),
            (true, "\t"),
            (false, "g/"),
            (true, "\r"),
            (false, "\r\nalice@poste:/var/log$ "),
        ]);
        assert_eq!(
            plages,
            vec![],
            "une complétion n'est pas une saisie sans écho"
        );
    }

    /// Octets exacts de bash 5 (`--norc`, pty de 80 colonnes) : `cd /va` Tab,
    /// `lo` Tab (ambigu : sonnette), Entrée, puis `ls /us` Tab et `sha` Tab
    /// tapés par blocs, Entrée.
    const BASH_TAB: &[(bool, &str)] = &[
        (false, "\x1b[?2004hu@h:/tmp/t$ "),
        (true, "c"),
        (false, "c"),
        (true, "d"),
        (false, "d"),
        (true, " "),
        (false, " "),
        (true, "/"),
        (false, "/"),
        (true, "v"),
        (false, "v"),
        (true, "a"),
        (false, "a"),
        (true, "\t"),
        (false, "r/"),
        (true, "l"),
        (false, "l"),
        (true, "o"),
        (false, "o"),
        (true, "\t"),
        (false, "\x07"),
        (true, "\r"),
        (false, "\r\n\x1b[?2004l\r"),
        (
            false,
            "bash: cd: /var/lo: Aucun fichier ou dossier de ce nom\r\n",
        ),
        (false, "\x1b[?2004hu@h:/tmp/t$ "),
        (true, "l"),
        (false, "l"),
        (true, "s"),
        (false, "s"),
        (true, " "),
        (false, " "),
        (true, "/u"),
        (false, "/u"),
        (true, "s\t"),
        (false, "s"),
        (false, "r/"),
        (true, "sha\t"),
        (false, "sha"),
        (false, "re/"),
        (true, "\r"),
        (false, "\r\n\x1b[?2004l\r"),
    ];

    /// Les mêmes frappes sous zsh 5.9 (`-f`) : il liste les candidats sous
    /// la ligne puis la redessine par CR et `CSI 8 C`, et repasse sur la
    /// barre oblique finale à la frappe suivante.
    const ZSH_TAB: &[(bool, &str)] = &[
        (false, "\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m                                                                               \r \r"),
        (false, "\r\x1b[0m\x1b[27m\x1b[24m\x1b[Ju@h:\\w$ \x1b[K\x1b[?2004h"),
        (true, "c"),
        (false, "c"),
        (true, "d"),
        (false, "\x08cd"),
        (true, " "),
        (false, " "),
        (true, "/"),
        (false, "/"),
        (true, "v"),
        (false, "v"),
        (true, "a"),
        (false, "a"),
        (true, "\t"),
        (false, "r\x1b[1m/\x1b[0m"),
        (true, "l"),
        (false, "\x08\x1b[0m/l"),
        (true, "o"),
        (false, "o"),
        (true, "\t"),
        (false, "\x07"),
        (false, "\r\r\n"),
        (false, "\x1b[Jlocal/  lock@   log/\x1b[A\x1b[0m\x1b[27m\x1b[24m\r\x1b[8Ccd /var/lo\x1b[K"),
        (true, "\r"),
        (false, "\x1b[?2004l\r\r\n\x1b[J"),
        (false, "cd: aucun fichier ou dossier de ce nom: /var/lo\r\n"),
        (false, "\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m                                                                               \r \r"),
        (false, "\r\x1b[0m\x1b[27m\x1b[24m\x1b[Ju@h:\\w$ \x1b[K"),
        (false, "\x1b[?2004h"),
        (true, "l"),
        (false, "l"),
        (true, "s"),
        (false, "\x08ls"),
        (true, " "),
        (false, " "),
        (true, "/u"),
        (false, "/u"),
        (true, "s\t"),
        (false, "s"),
        (false, "r\x1b[1m/\x1b[0m"),
        (true, "sha\t"),
        (false, "\x08\x1b[0m/sh"),
        (false, "a"),
        (false, "re\x1b[1m/\x1b[0m"),
        (true, "\r"),
        (false, "\x08\x1b[0m \x08\x1b[?2004l\r\r\n"),
    ];

    #[test]
    fn les_completions_reelles_de_bash_et_de_zsh_ne_sont_pas_des_secrets() {
        assert_eq!(rejouer(BASH_TAB), vec![], "bash");
        assert_eq!(rejouer(ZSH_TAB), vec![], "zsh");
    }

    /// La complétion ne blanchit rien : elle ne suit qu'un texte déjà vu en
    /// écho, et ce qui est tapé ensuite doit toujours revenir en écho.
    #[test]
    fn un_secret_tape_apres_une_completion_reste_marque() {
        // `mysql -p` complété, puis le mot de passe tapé sur la même ligne
        // sans écho (invite inconnue du détecteur).
        let plages = rejouer(&[
            (false, "u@h:~$ "),
            (true, "my"),
            (false, "my"),
            (true, "\t"),
            (false, "sql "),
            (true, "hunter2"),
            (true, "\r"),
            (false, "\r\nu@h:~$ "),
        ]);
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
    }

    /// Tab tapé à une invite sans écho : aucun écho n'a été vu, il n'y a pas
    /// de base, et une sortie qui suit ne devient pas le texte tapé.
    #[test]
    fn tab_dans_une_saisie_sans_echo_ne_la_blanchit_pas() {
        let plages = rejouer(&[
            (false, "Code : "),
            (true, "4242"),
            (true, "\t"),
            (false, "4242 refuse"),
            (true, "\r"),
            (false, "\r\nu@h:~$ "),
        ]);
        assert_eq!(plages.len(), 1);
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
    }

    /// Saisie rapide : la touche Tab part avant l'écho des dernières lettres,
    /// et l'écho arrive dans le même bloc que la complétion.
    #[test]
    fn une_completion_demandee_avant_l_echo_est_suivie() {
        let plages = rejouer(&[
            (false, "u@h:~$ "),
            (true, "cd /va\t"),
            (false, "cd /va"),
            (false, "r/"),
            (true, "log"),
            (false, "log"),
            (true, "\r"),
            (false, "\r\nu@h:/var/log$ "),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Limite voulue : si l'écho et la complétion arrivent dans un seul bloc,
    /// le texte tapé n'est jamais la fin de la ligne à la fin d'un bloc. La
    /// commande reste marquée, plutôt que de juger l'écho au milieu d'un
    /// bloc (voir `Completion::Demandee`).
    #[test]
    fn une_completion_fondue_avec_son_echo_reste_marquee() {
        let plages = rejouer(&[
            (false, "u@h:~$ "),
            (true, "cd /va\t"),
            (false, "cd /var/"),
            (true, "\r"),
            (false, "\r\nu@h:/var$ "),
        ]);
        assert_eq!(plages.len(), 1);
    }

    /// Retour arrière après une complétion : c'est le texte complété qui
    /// recule, comme à l'écran.
    #[test]
    fn un_retour_arriere_apres_une_completion_suit_la_ligne_affichee() {
        let plages = rejouer(&[
            (false, "u@h:~$ "),
            (true, "cd /va"),
            (false, "cd /va"),
            (true, "\t"),
            (false, "r/"),
            (true, "\x7f"),
            (false, "\x08\x1b[K"),
            (true, "\r"),
            (false, "\r\nu@h:/var$ "),
        ]);
        assert_eq!(plages, vec![]);
    }

    fn rejouer(pas: &[(bool, &str)]) -> Vec<PlageSecrete> {
        let mut d = DetecteurSecrets::new();
        let mut plages = Vec::new();
        for (seq, &(frappe, data)) in pas.iter().enumerate() {
            if frappe {
                plages.extend(d.entree(seq as u64, data));
            } else {
                plages.extend(d.sortie(data));
            }
        }
        plages.extend(d.fin());
        plages
    }

    /// Octets de fish 4 (pty 100 colonnes, invite `$`, sortie de `ls`
    /// fictive) pour `cd /var/log` puis `ls -la` tapés lettre à lettre : fish
    /// redessine après chaque frappe, puis replace le curseur par CR suivi de
    /// `CSI n C` (avancer de n colonnes) ; la suggestion grisée (`/`, `1 `)
    /// s'écrit après le curseur. Ce CR n'est pas un effacement de la ligne, et
    /// `CSI C` doit être suivi : sinon la ligne affichée resterait vide ou
    /// réduite à la dernière lettre, l'écho ne serait jamais vu, et une
    /// commande tapée sous fish passerait pour un mot de passe tapé sans écho.
    const FISH_CD_VAR_LOG: &[(bool, &str)] = &[
        (false, "\x1b[K\x1b]133;A;click_events=1\x1b\\\x1b[34m~\r\n\x1b[35m$\x1b[m \x1b]133;B\x1b\\\x1b[K\r\x1b[2C"),
        (true, "c"),
        (false, "c\r\x1b[3C"),
        (false, "\x08\x1b[91mc\x1b[39m\r\x1b[3C"),
        (false, "\x1b[90m++ \x1b[39m\r\x1b[3C"),
        (true, "d"),
        (false, "\x1b[91md\x1b[39m\x1b[K\r\x1b[4C"),
        (false, "\x1b[2Dcd\r\x1b[4C"),
        (false, "\x1b[90m \x1b[39m\r\x1b[4C"),
        (true, " "),
        (false, " \r\x1b[5C"),
        (false, "\x08 \r\x1b[5C"),
        (true, "/"),
        (false, "/\r\x1b[6C"),
        (false, "\x08\x1b[36;4m/\x1b[39;24m\r\x1b[6C"),
        (false, "\x1b[90mbin/\x1b[39m\r\x1b[6C"),
        (true, "v"),
        (false, "\x1b[36;4mv\x1b[39;24m\x1b[K\r\x1b[7C"),
        (false, "\x1b[90mar/\x1b[39m\r\x1b[7C"),
        (true, "a"),
        (false, "\x1b[36;4ma\x1b[90;24mr/\x1b[39m\r\x1b[8C"),
        (true, "r"),
        (false, "\x1b[36;4mr\x1b[90;24m/\x1b[39m\r\x1b[9C"),
        (true, "/"),
        (false, "\x1b[36;4m/\x1b[39;24m\r\x1b[10C"),
        (false, "\x1b[90mcache/\x1b[39m\r\x1b[10C"),
        (true, "l"),
        (false, "\x1b[36;4ml\x1b[39;24m\x1b[K\r\x1b[11C"),
        (false, "\x1b[90mib/\x1b[39m\r\x1b[11C"),
        (true, "o"),
        (false, "\x1b[36;4mo\x1b[39;24m\x1b[K\r\x1b[12C"),
        (false, "\x1b[90mcal/\x1b[39m\r\x1b[12C"),
        (true, "g"),
        (false, "\x1b[36;4mg\x1b[39;24m\x1b[K\r\x1b[13C"),
        (false, "\x1b[90m/\x1b[39m\r\x1b[13C"),
        (true, "\r"),
        (false, "\x1b[?2004l\x1b[?2031l\x1b[>4;0m\x1b>"),
        (false, "\x1b[K\r\x1b[13C\r\n\x1b[m"),
        (false, "\x1b]133;C;cmdline_url=cd%20/var/log\x1b\\"),
        (false, "\x1b]0;~: cd /var/log - cd\x1b\\\x1b[m\r"),
        (false, "\x1b]7;file://localhost/var/log\x07"),
        (false, "\x1b]133;D;0\x1b\\\x1b[?25h\x1b[2m\u{23ce}\x1b[m   \r\u{23ce} \r\x1b[K"),
        (false, "\r\x1b[K\r\n"),
        (false, "\x1b[K\x1b]133;A;click_events=1\x1b\\\x1b[34m/var/log\r\n\x1b[35m$\x1b[m \x1b]133;B\x1b\\\x1b[K\r\x1b[2C"),
        (true, "l"),
        (false, "l\r\x1b[3C"),
        (false, "\x1b[90ms\x1b[39m\r\x1b[3C\x08\x1b[91ml\x1b[90ms\x1b[39m\r\x1b[3C"),
        (true, "s"),
        (false, "\x1b[91ms\x1b[39m\r\x1b[4C\r\x1b[4C"),
        (false, "\x1b[2Dls\r\x1b[4C"),
        (true, " "),
        (false, " \r\x1b[5C"),
        (false, "\x08 \r\x1b[5C"),
        (true, "-"),
        (false, "-\r\x1b[6C"),
        (false, "\x08\x1b[36m-\x1b[39m\r\x1b[6C"),
        (false, "\x1b[90m1 \x1b[39m\r\x1b[6C"),
        (true, "l"),
        (false, "\x1b[36ml\x1b[39m\x1b[K\r\x1b[7C"),
        (false, "\x1b[90m1 \x1b[39m\r\x1b[7C"),
        (true, "a"),
        (false, "\x1b[36ma\x1b[39m\x1b[K\r\x1b[8C"),
        (false, "\x1b[90m1 \x1b[39m\r\x1b[8C"),
        (true, "\r"),
        (false, "\x1b[?2004l\x1b[?2031l\x1b[>4;0m\x1b>"),
        (false, "\x1b[K\r\x1b[8C\r\n\x1b[m"),
        (false, "\x1b]133;C;cmdline_url=ls%20-la\x1b\\"),
        (false, "total 8\r\n-rw-r--r-- 1 root root 0 Jan 15 09:30 example.log\r\n"),
        (false, "\x1b]133;D;0\x1b\\\x1b[?25h"),
        (false, "\x1b[K\x1b]133;A;click_events=1\x1b\\\x1b[34m/var/log\r\n\x1b[35m$\x1b[m \x1b]133;B\x1b\\\x1b[K\r\x1b[2C"),
        (true, "p"),
    ];

    #[test]
    fn les_commandes_tapees_sous_fish_ne_sont_pas_des_secrets() {
        let plages = rejouer(FISH_CD_VAR_LOG);
        // La seule plage : `p`, tapé sans Entrée à la fermeture et jamais
        // revenu en écho (le rejeu s'arrête là).
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].from_seq, FISH_CD_VAR_LOG.len() as u64 - 1);
    }

    #[test]
    fn un_mot_de_passe_sans_echo_sous_fish_reste_un_secret() {
        // Le replacement du curseur de fish (CR puis `CSI n C`) ne doit pas
        // faire passer pour un écho ce qui n'a pas été affiché : un secret
        // tapé à une invite inconnue, sans écho, reste marqué.
        let plages = rejouer(&[
            (false, "\x1b[35m$\x1b[m \x1b]133;B\x1b\\\x1b[K\r\x1b[2C"),
            (true, "./outil\r"),
            (false, "\x1b[K\r\x1b[9C\r\n"),
            (false, "Code : "),
            (true, "h"),
            (false, "\r\x1b[7C"),
            (true, "u"),
            (false, "\r\x1b[7C"),
            (true, "\r"),
            (false, "\r\nok\r\n"),
            (true, "x"),
        ]);
        let secret: Vec<_> = plages.iter().filter(|p| p.from_seq == 4).collect();
        assert_eq!(secret.len(), 1, "{plages:?}");
        assert_eq!((secret[0].from_byte, secret[0].to_byte), (0, 2));
        assert_eq!(secret[0].origine, OrigineSecret::NoEcho);
    }

    /// Octets de fish 3 pour `echo juste` tapé lettre à lettre dans
    /// `/var/log`, après un `echo maison` resté dans l'historique : fish
    /// propose en gris la fin de l'historique puis, après `j`, le dossier
    /// `journal/`. Cette suggestion de chemin, calculée à part, arrive ici
    /// après la frappe suivante (`u`) : tout le texte frais est alors à droite
    /// du curseur que `CR`, `CSI 9 C` replace. La gauche (`$ echo j`) doit
    /// rester, sinon l'écho de la suite ne porte plus le début de la commande
    /// et la ligne passe pour une saisie sans écho.
    #[test]
    fn une_suggestion_de_fish_arrivee_apres_la_frappe_suivante_ne_fait_pas_un_secret() {
        let plages = rejouer(&[
            (false, "\r\x1b[K$ \x1b[K\r\x1b[2C"),
            (true, "e"),
            (false, "e\r\x1b[3C"),
            (false, "cho maison\r\x1b[3C"),
            (false, "\x08echo maison\r\x1b[3C"),
            (true, "c"),
            (false, "cho maison\r\x1b[4C"),
            (true, "h"),
            (false, "ho maison\r\x1b[5C"),
            (true, "o"),
            (false, "o maison\r\x1b[6C"),
            (false, "\x08\x08\x08\x08echo maison\r\x1b[6C"),
            (true, " "),
            (false, " maison\r\x1b[7C"),
            (false, "\x08 maison\r\x1b[7C"),
            (true, "j"),
            (false, "j\x1b[K\r\x1b[8C"),
            (false, "\x08j\r\x1b[8C"),
            (true, "u"),
            (false, "ournal/\r\x1b[8C"),
            (false, "u\x1b[K\r\x1b[9C"),
            (false, "\x08\x08ju\r\x1b[9C"),
            (true, "s"),
            (true, "t"),
            (false, "st\r\x1b[11C"),
            (true, "e"),
            (false, "e\r\x1b[12C"),
            (true, "\r"),
            (
                false,
                "\r\n\x1b]0;echo juste /v/log\x07\x1b[30m\x1b(B\x1b[m\r",
            ),
            (false, "juste\r\n"),
            (false, "\u{23ce}   \r\u{23ce} \r\x1b[K$ \x1b[K\r\x1b[2C"),
        ]);
        assert_eq!(plages, vec![], "{plages:?}");
    }

    /// fish 4 interroge le terminal à chaque invite (couleur du fond OSC 11,
    /// position du curseur, attributs DA1) et xterm.js répond par le même canal
    /// que les frappes. La position (`CSI r;c R`) passe pour une touche ; la
    /// couleur (`ESC ] 11 ; rgb:… ESC \`) et les attributs (`ESC [ ? 1 ; 2 c`)
    /// doivent être avalés aussi, sinon la commande ne finit jamais la ligne
    /// affichée : `NoEcho`.
    #[test]
    fn les_reponses_du_terminal_aux_questions_de_fish_ne_sont_pas_tapees() {
        let reponses = "\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b[3;3R\x1b[?1;2c";
        let mut pas: Vec<(bool, &str)> = vec![
            (false, "\x1b]11;?\x1b\\\x1b[6n\x1b[0c"),
            (true, reponses),
            (false, "\x1b]133;A\x1b\\> \x1b]133;B\x1b\\\x1b[K\r\x1b[2C"),
        ];
        for (c, echo) in [
            ("e", "e\r\x1b[3C"),
            ("c", "c\r\x1b[4C"),
            ("h", "h\r\x1b[5C"),
            ("o", "o\r\x1b[6C"),
        ] {
            pas.push((true, c));
            pas.push((false, echo));
        }
        pas.extend([
            (true, "\r"),
            (
                false,
                "\x1b[K\r\x1b[6C\r\n\x1b]133;C\x1b\\\r\n\x1b]133;D;0\x1b\\",
            ),
            (false, "\x1b]11;?\x1b\\\x1b[6n\x1b[0c"),
            (true, reponses),
            (false, "> \x1b]133;B\x1b\\"),
            (true, "x"),
        ]);
        let plages = rejouer(&pas);
        // Seule la frappe `x`, jamais revenue en écho, reste.
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].from_seq, pas.len() as u64 - 1);
    }

    /// Les seules formes exactes des réponses de xterm.js sont avalées : un
    /// texte libre derrière `ESC ]` ou `ESC [ ?` compte toujours comme tapé.
    #[test]
    fn seules_les_formes_exactes_des_reponses_sont_avalees() {
        // Chaque réponse est avalée en entier, et rien de ce qui la suit.
        for r in [
            "\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\",
            "\x1b]10;rgb:ff/ff/ff\x07",
            "\x1b]4;12;rgb:1/2/3\x07",
            "\x1b[?1;2c",
            "\x1b[>0;276;0c",
            "\x1b[0n",
            "\x1b[?2026;2$y",
            "\x1b[?12;4R",
            "\x1b[4;600;800t",
        ] {
            let suivi = format!("{r}ls");
            assert_eq!(
                longueur_sequence_entree(suivi.as_bytes()),
                Some(r.len()),
                "{r:?}"
            );
        }
        for r in [
            "\x1b]11;hunter2\x07",
            "\x1b]11;rgb:zz/00/00\x07",
            "\x1b]11;rgb:1/2/3",
            "\x1b]2;titre\x07",
            "\x1b[?secretc",
            "\x1bP1$rhunter\x1b\\",
            "\x1b[1234n",
        ] {
            assert_eq!(longueur_sequence_entree(r.as_bytes()), None, "{r:?}");
        }
        // Un mot de passe tapé derrière une réponse reste un secret.
        let plages = rejouer(&[
            (false, "Code : "),
            (true, "\x1b[?1;2c4242"),
            (true, "\r"),
            (false, "\r\n$ "),
            (true, "x"),
        ]);
        let p = plages.iter().find(|p| p.from_seq == 1).expect("le code");
        assert_eq!((p.from_byte, p.to_byte), (7, 11), "{plages:?}");
    }

    /// Toutes les plages d'une suite d'appels, `fin()` comprise.
    fn tout(d: &mut DetecteurSecrets, pas: &[(&str, &str)]) -> Vec<PlageSecrete> {
        let mut v = Vec::new();
        let mut seq = 0;
        for (genre, texte) in pas {
            if *genre == "i" {
                v.extend(d.entree(seq, texte));
                seq += 1;
            } else {
                v.extend(d.sortie(texte));
            }
        }
        v.extend(d.fin());
        v
    }

    /// bash replie une commande plus large que le terminal par « dernière
    /// lettre, espace, CR », et écrit la suite en colonne 0 : la commande ne
    /// passe pas pour un mot de passe sans écho.
    #[test]
    fn une_commande_repliee_par_readline_n_est_pas_un_secret() {
        // Repli après « abc » : l'espace part sur la ligne suivante, CR.
        let mut d = DetecteurSecrets::new();
        let mut pas: Vec<(&str, String)> = vec![("o", "$ ".into())];
        for c in "echo abc".chars() {
            pas.push(("i", c.to_string()));
            pas.push(("o", c.to_string()));
        }
        pas.push(("o", " \r".into()));
        for c in "def".chars() {
            pas.push(("i", c.to_string()));
            pas.push(("o", c.to_string()));
        }
        pas.push(("i", "\r".into()));
        pas.push(("o", "\r\nabcdef\r\n$ ".into()));
        let pas: Vec<(&str, &str)> = pas.iter().map(|(g, t)| (*g, t.as_str())).collect();
        assert_eq!(tout(&mut d, &pas), vec![]);
        // Le repli ne blanchit pas un texte que l'écran n'a pas montré : sans
        // écho de la suite, c'est un secret.
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "PIN abc \r"),
                ("i", "x"),
                ("i", "y"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
    }

    /// Le `q` qui quitte `less` (écran alterné) ne reste pas en tête de la
    /// ligne suivante. Ce qui est tapé dans l'écran alterné est jugé : le `q`,
    /// sans écho, est tranché comme secret d'un caractère quand l'écran alterné
    /// est rendu, et la commande suivante repart d'une ligne neuve.
    #[test]
    fn en_rendant_l_ecran_alterne_ce_qui_y_a_ete_tape_est_tranche() {
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "$ "),
                ("i", "l"),
                ("o", "l"),
                ("i", "\r"),
                ("o", "\r\n\x1b[?1049h\x1b[Hligne 1\r\nligne 2"),
                ("i", "q"),
                ("o", "\x1b[?1049l$ "),
                ("i", "p"),
                ("o", "p"),
                ("i", "\r"),
                ("o", "\r\n/srv\r\n$ "),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(
            (plages[0].from_seq, plages[0].from_byte, plages[0].to_byte),
            (2, 0, 1),
            "{plages:?}"
        );
    }

    /// tmux et screen font tourner le shell dans l'écran alterné : un code tapé
    /// sans écho à `read -s` dans tmux reste marqué. tmux pose son invite par
    /// `CSI 1;1 H` : les commandes tapées en écho y restent des commandes.
    #[test]
    fn le_reperage_reste_actif_dans_l_ecran_alterne() {
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "\x1b[?1049h\x1b[H\x1b[2J\x1b[1;1H$ "),
                ("i", "l"),
                ("o", "l"),
                ("i", "s"),
                ("o", "s"),
                ("i", "\r"),
                ("o", "\r\nnotes.txt\r\n$ "),
                ("i", "r"),
                ("o", "r"),
                ("i", "\r"),
                ("o", "\r\nCode : "),
                ("i", "4242"),
                ("i", "\r"),
                ("o", "\r\n$ "),
                ("i", "x"),
            ],
        );
        assert_eq!(plages.len(), 2, "{plages:?}");
        assert_eq!(
            (plages[0].from_seq, plages[0].to_byte),
            (5, 4),
            "{plages:?}"
        );
        // Le `x` tapé sans Entrée, tranché à la fin : rien d'autre.
        assert_eq!(plages[1].from_seq, 7, "{plages:?}");
    }

    /// Une ligne tapée sans écho avant l'écran alterné reste un secret :
    /// elle est tranchée en entrant, sans attendre.
    #[test]
    fn une_saisie_sans_echo_avant_l_ecran_alterne_reste_un_secret() {
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "Code : "),
                ("i", "4"),
                ("i", "2"),
                ("o", "\x1b[?1049h"),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
    }

    /// `top` dessine sur l'écran normal ; son `q`, tapé sans Entrée, ne fait
    /// pas de `echo fin` un secret `qecho fin`. La nouvelle invite (OSC 133)
    /// clôt la ligne : seul `q` est tranché.
    #[test]
    fn l_invite_du_shell_clot_ce_qui_a_ete_tape_pour_le_programme_fini() {
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "\x1b]133;C\x07\x1b[?25l\x1b[Htop - 10:00"),
                ("i", "q"),
                ("o", "\x1b[?25h\x1b]133;D;0\x07$ "),
                ("i", "e"),
                ("o", "e"),
                ("i", "c"),
                ("o", "c"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(
            (plages[0].from_seq, plages[0].to_byte),
            (0, 1),
            "{plages:?}"
        );
        // Un marqueur reçu ne blanchit rien : la ligne tapée sans écho avant
        // lui reste un secret.
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("i", "s"),
                ("i", "3"),
                ("o", "\x1b]133;A\x07$ \x1b]133;B\x07"),
                ("i", "\r"),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
    }

    /// fish redessine une commande plus large que le terminal en remontant
    /// d'une ligne (`CSI A`), que la ligne affichée ne suit pas ; il dit la
    /// ligne qu'il lance dans son `C` (`cmdline_url`), exactement celle qui
    /// a été tapée : c'est son écho.
    #[test]
    fn la_ligne_que_fish_annonce_lancee_blanchit_la_meme_ligne_seulement() {
        let lancer = |tape: &str, annonce: &str| {
            let mut d = DetecteurSecrets::new();
            let mut pas: Vec<(&str, String)> = Vec::new();
            for c in tape.chars() {
                pas.push(("i", c.to_string()));
            }
            pas.push(("i", "\r".into()));
            pas.push((
                "o",
                format!("\r\n\x1b]133;C;cmdline_url={annonce}\x1b\\ok\r\n"),
            ));
            let pas: Vec<(&str, &str)> = pas.iter().map(|(g, t)| (*g, t.as_str())).collect();
            tout(&mut d, &pas)
        };
        assert_eq!(lancer("echo a b", "echo%20a%20b"), vec![]);
        assert_eq!(lancer("echo a b", "echo%20a%20c").len(), 1);
        assert_eq!(lancer("echo a b", "echo a b%2").len(), 1);
        assert_eq!(lancer("echo a b", "%ZZ").len(), 1);
    }

    /// Sondes de la restauration de fish (`avancer_apres_cr`) : chacune doit
    /// rester un secret sans écho.
    #[test]
    fn la_restauration_apres_cr_ne_blanchit_que_ce_qui_vient_d_etre_dessine() {
        let sonde = |pas: &[(&str, &str)]| {
            let mut d = DetecteurSecrets::new();
            tout(&mut d, pas)
        };
        // L'invite montre déjà le code ; `CSI 12 C` suit le CR, mais rien
        // n'a été dessiné depuis la frappe : ce n'est pas un écho.
        let plages = sonde(&[
            ("o", "Exemple 4242, puis Entree. Cle : "),
            ("i", "4242"),
            ("o", "\r\x1b[12C"),
            ("i", "\r"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        // Effacée entre le CR et l'avance : rien à restaurer.
        let plages = sonde(&[
            ("o", "$ "),
            ("i", "4242"),
            ("o", "4242\r\x1b[2K\x1b[6C"),
            ("i", "\r"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        // Une autre ligne de l'écran entre le CR et l'avance : la ligne quittée
        // ne revient pas.
        let plages = sonde(&[
            ("o", "$ "),
            ("i", "4242"),
            ("o", "4242\r\x1b[1A\x1b[6C"),
            ("i", "\r"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        let plages = sonde(&[
            ("o", "$ "),
            ("i", "4242"),
            ("o", "4242\r\x1b[3;1H\x1b[6C"),
            ("i", "\r"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        // Du texte frais à droite du curseur seulement : la gauche revient,
        // mais elle date d'avant la saisie et ne blanchit rien.
        let plages = sonde(&[
            ("o", "Exemple 4242, puis Entree. Cle : "),
            ("i", "4242"),
            ("o", "****\r\x1b[12C"),
            ("i", "\r"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        let plages = sonde(&[
            ("o", "Code : "),
            ("i", "h"),
            ("o", "indice\r\x1b[7C"),
            ("i", "u"),
            ("o", "\r\x1b[7C"),
            ("i", "\r"),
            ("o", "\r\nok\r\n"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        // Le cas de fish, lui, reste un écho.
        let plages = sonde(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "l\r\x1b[3C"),
            ("i", "s"),
            ("o", "s\x1b[K\r\x1b[4C"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![], "{plages:?}");
    }

    /// Les chiffres d'après `;` forment le deuxième paramètre : `CSI 2;9 C`
    /// n'avance pas de 29 colonnes et ne restaure que deux caractères, pas la
    /// ligne entière.
    #[test]
    fn le_deuxieme_parametre_d_une_csi_ne_s_ajoute_pas_au_premier() {
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[("o", "$ "), ("i", "l"), ("o", "l\r\x1b[2;9C"), ("i", "\r")],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
    }

    /// `ConPTY` pose l'invite par `CSI l;1 H` (cmd.exe), et `PSReadLine`
    /// repeint la ligne par `CSI l;c H`.
    /// Une commande tapée en écho n'est pas un secret ; un code tapé sans
    /// écho ou en étoiles l'est toujours, invite connue ou non.
    #[test]
    fn l_echo_repeint_par_conpty_est_un_echo() {
        let echo = |pas: &[(&str, &str)]| {
            let mut d = DetecteurSecrets::new();
            tout(&mut d, pas)
        };
        // cmd.exe : invite posée, écho écrit tel quel.
        assert_eq!(
            echo(&[
                ("o", "\x1b[?25l\x1b[7;1HC:\\>\x1b[?25h"),
                ("i", "d"),
                ("o", "d"),
                ("i", "i"),
                ("o", "i"),
                ("i", "r"),
                ("o", "r"),
                ("i", "\r"),
                ("o", "\r\n"),
            ]),
            vec![]
        );
        // PowerShell : ligne repeinte depuis la colonne de fin d'invite,
        // couleurs et curseur caché compris, après un saut de ligne (rangée
        // inconnue).
        assert_eq!(
            echo(&[
                ("o", "\r\nPS C:\\> "),
                ("i", "e"),
                ("o", "\x1b[?25l\x1b[93me\x1b[?25h"),
                ("i", "c"),
                ("o", "\x1b[m\x1b[?25l\x1b[93m\x1b[8;7Hec\x1b[?25h"),
                ("i", "h"),
                ("o", "\x1b[m\x1b[?25l\x1b[93m\x1b[8;7Hech\x1b[?25h"),
                ("i", "\r"),
                ("o", "\x1b[m\r\n"),
            ]),
            vec![]
        );
        // Un code sans écho, sous une invite inconnue posée par ConPTY.
        let plages = echo(&[
            ("o", "\x1b[9;1HCode: "),
            ("i", "4242"),
            ("o", "\x1b[?25l\x1b[?25h"),
            ("i", "\r"),
            ("o", "\r\n\x1b[11;1HPS C:\\> "),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        // En étoiles, repeintes par positionnement.
        let plages = echo(&[
            ("o", "\x1b[9;1HCode: "),
            ("i", "42"),
            ("o", "\x1b[9;7H**"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
        // Un positionnement vers une autre rangée pendant la saisie (barre
        // d'état) n'est pas la ligne : même s'il y dessine le texte tapé.
        let plages = echo(&[
            ("o", "\x1b[9;1HCode: "),
            ("i", "4242"),
            ("o", "\x1b[30;1H4242\x1b[9;7H"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages.len(), 1, "{plages:?}");
    }

    /// Un positionnement par colonne (`CSI n G`, `CSI l;c H`) garde à gauche du
    /// curseur un texte affiché **avant** la saisie : un code tapé sans écho
    /// qui finit ce texte ne doit pas passer pour un écho. Seul du texte
    /// dessiné depuis le début de la saisie peut la blanchir.
    #[test]
    fn un_positionnement_ne_blanchit_pas_un_texte_affiche_avant_la_saisie() {
        let cas: [&[(&str, &str)]; 3] = [
            &[
                ("o", "Code 4242 : "),
                ("i", "4242"),
                ("o", "\x1b[10G"),
                ("i", "\r"),
            ],
            &[
                ("o", "\x1b[5;1HCode 4242 : "),
                ("i", "4242"),
                ("o", "\x1b[?25l\x1b[5;10H\x1b[?25h"),
                ("i", "\r"),
            ],
            &[
                ("o", "\x1b[5;1HCode 4242 : "),
                ("i", "42"),
                ("i", "42"),
                ("o", "\x1b[5;10H"),
                ("i", "\r"),
            ],
        ];
        for pas in cas {
            let mut d = DetecteurSecrets::new();
            let plages = tout(&mut d, pas);
            assert_eq!(plages.len(), 1, "{pas:?} : {plages:?}");
            assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        }
        // Le prompt affiché avant ne gêne pas l'écho : repeint après la
        // frappe, il blanchit.
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "\x1b[5;1HPS> "),
                ("i", "l"),
                ("o", "\x1b[5;5Hl"),
                ("i", "s"),
                ("o", "\x1b[5;5Hls"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
        );
        assert_eq!(plages, vec![]);
    }

    /// L'écho lu de part et d'autre d'un repli (`avant_repli`) a un âge : un
    /// texte replié avant la saisie, ou une sortie asynchrone repliée pendant
    /// la saisie sans rien derrière, ne blanchit pas le code tapé sans écho qui
    /// le finit.
    #[test]
    fn un_repli_ne_blanchit_ni_un_texte_d_avant_la_saisie_ni_une_sortie_seule() {
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "Code 4242 "),
                ("o", "\r"),
                ("i", "4242"),
                ("i", "\r"),
                ("o", "\r\nok\r\n"),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
        assert_eq!(plages[0].origine, OrigineSecret::NoEcho);
        let mut d = DetecteurSecrets::new();
        let plages = tout(
            &mut d,
            &[
                ("o", "Code : "),
                ("i", "12"),
                ("i", "34"),
                ("o", "Telechargement 1234 \r"),
                ("i", "\r"),
                ("o", "\r\nok\r\n"),
            ],
        );
        assert_eq!(plages.len(), 1, "{plages:?}");
    }

    // --- Formes de saisie et de sortie aux limites des règles ---

    /// Les plages d'un échange joué sur un détecteur neuf, `fin()` comprise.
    fn jouer(pas: &[(&str, &str)]) -> Vec<PlageSecrete> {
        tout(&mut DetecteurSecrets::new(), pas)
    }

    fn plage(from_seq: u64, from_byte: u64, to_byte: u64, origine: OrigineSecret) -> PlageSecrete {
        PlageSecrete {
            from_seq,
            from_byte,
            to_byte,
            origine,
        }
    }

    /// Une horloge ou une barre d'état dessinée entre sauvegarde et
    /// restauration du curseur (`ESC 7`/`ESC 8`, `ESC[s`/`ESC[u` nus), par
    /// déplacements relatifs, n'est pas sur la ligne : le code qu'elle montre
    /// par hasard ne blanchit pas le même code tapé sans écho.
    #[test]
    fn un_texte_dessine_ailleurs_sous_sauvegarde_ne_blanchit_pas_la_saisie() {
        for (sauve, restaure) in [("\x1b7", "\x1b8"), ("\x1b[s", "\x1b[u")] {
            let barre = format!("{sauve}\x1b[5A\x1b[60Csession 4242{restaure}");
            let plages = jouer(&[
                ("o", "Code : "),
                ("i", "4242"),
                ("o", &barre),
                ("i", "\r"),
                ("o", "\r\nok\r\n"),
            ]);
            assert_eq!(
                plages,
                vec![plage(0, 0, 4, OrigineSecret::NoEcho)],
                "{sauve:?}"
            );
        }
    }

    /// La restauration du curseur rend la ligne : l'écho écrit après elle
    /// compte de nouveau. Et une CSI `s` décorée (`CSI ? 2004 s`, sauvegarde
    /// d'un mode privé) n'est pas une sauvegarde du curseur. Sinon toute
    /// commande tapée ensuite passerait pour une saisie sans écho.
    #[test]
    fn apres_la_restauration_du_curseur_l_echo_compte_de_nouveau() {
        for (sauve, restaure) in [("\x1b7", "\x1b8"), ("\x1b[s", "\x1b[u")] {
            let echo = format!("{sauve}\x1b[5A\x1b[60C12:00{restaure}l");
            let plages = jouer(&[
                ("o", "$ "),
                ("i", "l"),
                ("o", &echo),
                ("i", "s"),
                ("o", "s"),
                ("i", "\r"),
                ("o", "\r\nnotes.txt\r\n$ "),
            ]);
            assert_eq!(plages, vec![], "{sauve:?}");
        }
        let plages = jouer(&[
            ("o", "$ \x1b[?2004s"),
            ("i", "l"),
            ("o", "l"),
            ("i", "s"),
            ("o", "s"),
            ("i", "\r"),
            ("o", "\r\nnotes.txt\r\n$ "),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Une séquence à préfixe privé (`CSI ? …`) n'est jamais un positionnement
    /// ni un effacement, quelle que soit sa finale : elle ne retire pas de la
    /// ligne l'écho qui la précède, ni n'écarte celui qui la suit.
    #[test]
    fn une_sequence_privee_ne_deplace_ni_n_efface_la_ligne() {
        for privee in [
            "\x1b[?5;1H",
            "\x1b[?5;1f",
            "\x1b[?1G",
            "\x1b[?30d",
            "\x1b[?2K",
        ] {
            let l = format!("l{privee}");
            let s = format!("s{privee}");
            let plages = jouer(&[
                ("o", "$ "),
                ("i", "l"),
                ("o", &l),
                ("i", "s"),
                ("o", &s),
                ("i", "\r"),
                ("o", "\r\n"),
            ]);
            assert_eq!(plages, vec![], "{privee:?}");
        }
    }

    /// Une suggestion grisée écrite à droite du curseur, que le shell replace
    /// ensuite par `CSI n G` : la ligne affichée est ramenée à cette colonne
    /// et finit par le texte tapé. Sans ce suivi, toute commande tapée avec
    /// des suggestions passerait pour une saisie sans écho.
    #[test]
    fn un_curseur_replace_par_colonne_apres_une_suggestion_laisse_l_echo() {
        let plages = jouer(&[
            ("o", "> "),
            ("i", "l"),
            ("o", "l\x1b[90ms -la\x1b[39m\x1b[4G"),
            ("i", "s"),
            ("o", "s\x1b[90m -la\x1b[39m\x1b[5G"),
            ("i", "\r"),
            ("o", "\x1b[K\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Un replacement par colonne qui laisse du texte frais à gauche du
    /// curseur ne le vieillit pas : le `CR`, `CSI n C` qui suit restaure
    /// encore la ligne, et l'écho est vu.
    #[test]
    fn un_replacement_par_colonne_garde_frais_ce_qui_reste_a_gauche() {
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "l\x1b[90ms -la\x1b[39m\x1b[4G\r\x1b[3C"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// `CSI l d` change de rangée sans dire la colonne : ce qui est dessiné sur
    /// une autre rangée n'est pas un écho, même si c'est le code tapé ; revenu
    /// sur la rangée de la ligne, l'écho compte de nouveau.
    #[test]
    fn un_changement_de_rangee_seul_ecarte_le_texte_de_la_ligne() {
        let plages = jouer(&[
            ("o", "\x1b[9;1HCode : "),
            ("i", "4242"),
            ("o", "\x1b[30d4242"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![plage(0, 0, 4, OrigineSecret::NoEcho)]);
        let plages = jouer(&[
            ("o", "\x1b[9;1H$ "),
            ("i", "l"),
            ("o", "\x1b[30d\x1b[9dl"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// `tput sgr0` écrit `ESC ( B` (jeu de caractères) derrière chaque
    /// couleur : la lettre qui suit `ESC (` appartient à la séquence. Affichée,
    /// elle s'intercalerait dans l'écho et ferait de chaque commande colorée
    /// une saisie sans écho.
    #[test]
    fn la_designation_du_jeu_de_caracteres_n_est_pas_du_texte() {
        let plages = jouer(&[
            ("o", "\x1b[32m$\x1b(B\x1b[m "),
            ("i", "l"),
            ("o", "\x1b[1ml\x1b(B\x1b[m"),
            ("i", "s"),
            ("o", "\x1b[1ms\x1b(B\x1b[m"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Une CSI coupée par CAN ou SUB s'arrête là : l'écho qui suit n'est pas
    /// avalé comme sa finale. Coupée par un ESC, elle laisse la place à la
    /// séquence qui commence : le titre de fenêtre (OSC) qui suit reste avalé,
    /// et le code qu'il contient ne blanchit pas le même code tapé sans écho.
    #[test]
    fn une_csi_interrompue_rend_la_main_a_ce_qui_suit() {
        for coupee in ["\x1b[12\x18", "\x1b[12\x1a"] {
            let echo = format!("{coupee}ls");
            let plages = jouer(&[
                ("o", "$ "),
                ("i", "ls"),
                ("o", &echo),
                ("i", "\r"),
                ("o", "\r\n"),
            ]);
            assert_eq!(plages, vec![], "{coupee:?}");
        }
        let plages = jouer(&[
            ("o", "Code : "),
            ("i", "4242"),
            ("o", "\x1b[1\x1b]0;session 4242\x07"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![plage(0, 0, 4, OrigineSecret::NoEcho)]);
    }

    /// La ligne de commande que fish annonce (`133;C;cmdline_url=`) est lue
    /// jusqu'à `OSC_MAX` octets, pas un de plus : une longue commande collée
    /// n'est pas marquée à tort, et la mémoire prise par une annonce reste
    /// bornée. Un caractère hors ASCII (fish les encode tous en `%XX`) rend
    /// l'annonce illisible : tronqué à un octet, « š » se lirait « a » et
    /// blanchirait une autre ligne que celle annoncée.
    #[test]
    fn la_ligne_annoncee_par_fish_est_lue_jusqu_a_sa_borne() {
        let lancer = |tape: &str, annonce: &str| {
            let mut d = DetecteurSecrets::new();
            d.entree(0, &format!("{tape}\r"));
            d.sortie(&format!("\r\n\x1b]133;C;cmdline_url={annonce}\x1b\\"));
            d.fin()
        };
        let entete = "133;C;cmdline_url=".len();
        // « a%20 » : quatre octets annoncés pour deux tapés.
        let paires = 3000;
        let reste = OSC_MAX - entete - 4 * paires;
        let tape = format!("{}{}", "a ".repeat(paires), "b".repeat(reste));
        let annonce = format!("{}{}", "a%20".repeat(paires), "b".repeat(reste));
        assert_eq!(lancer(&tape, &annonce), vec![]);
        let plages = lancer(&format!("{tape}b"), &format!("{annonce}b"));
        assert_eq!(plages.len(), 1);
        let plages = lancer("cat a", "cat%20\u{161}");
        assert_eq!(plages.len(), 1);
    }

    /// Un texte effacé de la ligne (`CSI 2 K`, `CSI 1 K`) n'est plus à
    /// l'écran : il ne vaut pas écho. `CSI K` (vers la fin) ne retire rien à
    /// gauche du curseur. Et une ligne quittée par CR puis effacée n'est pas
    /// close en écho tardif par le saut de ligne qui suit.
    #[test]
    fn un_texte_efface_de_la_ligne_n_est_plus_un_echo() {
        for efface in ["\x1b[2K", "\x1b[1K"] {
            let montre = format!("4242{efface}");
            let plages = jouer(&[
                ("o", "Code : "),
                ("i", "4242"),
                ("o", &montre),
                ("i", "\r"),
                ("o", "\r\n"),
            ]);
            assert_eq!(
                plages,
                vec![plage(0, 0, 4, OrigineSecret::NoEcho)],
                "{efface:?}"
            );
        }
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "ls"),
            ("o", "ls\x1b[K"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
        let plages = jouer(&[("o", "Code : "), ("i", "4242\r"), ("o", "4242\r\x1b[K\r\n")]);
        assert_eq!(plages, vec![plage(0, 0, 4, OrigineSecret::NoEcho)]);
    }

    /// La barre d'état de tmux efface sa rangée et recule son curseur, entre
    /// sauvegarde et restauration ou après un positionnement sur sa rangée :
    /// ces effacements et ces reculs ne touchent pas la ligne de commande,
    /// dont l'écho reste vu.
    #[test]
    fn une_barre_d_etat_qui_efface_et_recule_ne_touche_pas_la_ligne() {
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "l"),
            ("i", "s"),
            ("o", "s\x1b7\x1b[24;1H\x1b[2K[0] bash\x1b[3D\x1b8"),
            ("i", "\r"),
            ("o", "\r\nnotes.txt\r\n$ "),
        ]);
        assert_eq!(plages, vec![]);
        let plages = jouer(&[
            ("o", "\x1b[9;1H$ "),
            ("i", "l"),
            ("o", "l"),
            ("i", "s"),
            ("o", "s\x1b[24;1H\x1b[2K[0] bash\x1b[3D\x1b[9;5H"),
            ("i", "\r"),
            ("o", "\r\nnotes.txt\r\n$ "),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Les caractères de contrôle de la sortie ne s'affichent pas : `tput
    /// sgr0` sous `TERM=screen` finit par SI (0x0f), et la cloche suit une
    /// complétion ambiguë. Comptés dans la ligne, ils sépareraient l'écho de
    /// la fin de la ligne et la commande serait marquée.
    #[test]
    fn un_caractere_de_controle_en_sortie_ne_s_affiche_pas() {
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "\x1b[1ml\x1b[m\x0f"),
            ("i", "s"),
            ("o", "\x1b[1ms\x1b[m\x0f\x07"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Une invite de mot de passe restée sans réponse (délai de `sudo`
    /// dépassé) ne vaut que pour une saisie faite devant elle : la commande
    /// tapée ensuite, en écho, à l'invite du shell n'est pas marquée.
    #[test]
    fn une_invite_de_mot_de_passe_sans_reponse_ne_marque_pas_la_suite() {
        let mut d = DetecteurSecrets::new();
        d.sortie("[sudo] password for alice: ");
        d.sortie("\r\nsudo: timed out reading password\r\n$ ");
        taper_avec_echo(&mut d, 0, "ls");
        let mut plages = d.entree(2, "\r");
        plages.extend(d.sortie("\r\n$ "));
        plages.extend(d.fin());
        assert_eq!(plages, vec![]);
    }

    /// Après `APRES_ENTREE_MAX` octets de sortie sans l'écho attendu, le
    /// verdict tombe dans l'appel `sortie` qui atteint la borne, que la sortie
    /// tienne en une longue ligne ou en lignes closes : l'appelant qui retient
    /// les frappes jusqu'à leur verdict n'attend pas la frappe suivante.
    #[test]
    fn le_verdict_tombe_a_la_borne_de_sortie_apres_une_entree_sans_echo() {
        let secret = vec![plage(0, 0, 4, OrigineSecret::NoEcho)];
        let mut d = DetecteurSecrets::new();
        d.sortie("Code : ");
        assert_eq!(d.entree(0, "4242\r"), vec![]);
        let presque = "x".repeat(APRES_ENTREE_MAX - "Code : ".len() - 1);
        assert_eq!(d.sortie(&presque), vec![]);
        assert_eq!(d.premier_indecis(), Some(0));
        assert_eq!(d.sortie("x"), secret);
        assert_eq!(d.premier_indecis(), None);

        let mut d = DetecteurSecrets::new();
        d.sortie("Code : ");
        assert_eq!(d.entree(0, "4242\r"), vec![]);
        let ligne = format!("{}\r\n", "y".repeat(100));
        let mut plages = Vec::new();
        for _ in 0..=APRES_ENTREE_MAX / 100 {
            plages.extend(d.sortie(&ligne));
        }
        assert_eq!(plages, secret);
    }

    /// Prendre l'écran alterné tranche tout de suite la ligne ouverte, dans
    /// l'appel `sortie` même : le code tapé sans écho juste avant qu'un
    /// programme plein écran ne démarre n'attend pas la fin de la session.
    #[test]
    fn prendre_l_ecran_alterne_tranche_la_ligne_ouverte_sans_attendre() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Code : ");
        assert_eq!(d.entree(0, "42"), vec![]);
        assert_eq!(
            d.sortie("\x1b[?1049h\x1b[H\x1b[2J"),
            vec![plage(0, 0, 2, OrigineSecret::NoEcho)]
        );
        assert_eq!(d.premier_indecis(), None);
    }

    /// Rendre un écran alterné qui n'était pas pris ne tranche rien : une
    /// invite qui remet le terminal en état (`CSI ? 1049 l`) entre une frappe
    /// et son écho ne fait pas de la commande une saisie sans écho.
    #[test]
    fn rendre_un_ecran_alterne_qui_n_etait_pas_pris_ne_tranche_rien() {
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "\x1b[?1049l\x1b[?25hl"),
            ("i", "s"),
            ("o", "s"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Une ligne validée dans un programme plein écran (`:q` de vim, tapé
    /// d'un trait) se juge sur ce que l'écran alterné a montré, avant qu'il ne
    /// disparaisse : son écho, encore sur la ligne courante quand l'écran est
    /// rendu, la blanchit.
    #[test]
    fn une_ligne_validee_en_plein_ecran_se_juge_avant_que_l_ecran_ne_soit_rendu() {
        let plages = jouer(&[
            ("o", "\x1b[?1049h\x1b[24;1H"),
            ("i", ":q\r"),
            ("o", ":q"),
            ("o", "\x1b[?1049l$ "),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Une barre de progression redessinée par CR, dont chaque état finit par
    /// une espace, a la forme d'un repli de readline : le texte gardé pour
    /// lire un écho de part et d'autre d'un repli reste borné, quelle que soit
    /// la durée du téléchargement.
    #[test]
    fn une_barre_de_progression_ne_fait_pas_grossir_le_texte_replie() {
        let mut d = DetecteurSecrets::new();
        for i in 0..20_000 {
            d.sortie(&format!("Telechargement {:>3} % \r", i % 101));
        }
        assert!(
            d.octets_retenus() < 64 * 1024,
            "{} octets retenus",
            d.octets_retenus()
        );
    }

    /// Ce que readline écrit pour une ligne plus large que le terminal :
    /// chaque rangée pleine est suivie de « espace, CR ».
    fn replie(ligne: &str, largeur: usize) -> String {
        let cars: Vec<char> = ligne.chars().collect();
        let rangees: Vec<String> = cars
            .chunks(largeur)
            .map(|rangee| rangee.iter().collect())
            .collect();
        rangees.join(" \r")
    }

    /// Une commande de 6 Kio collée, repliée sur 76 rangées puis redessinée
    /// deux fois par readline : le texte replié dépasse sa borne et n'en garde
    /// que la queue, qui suffit à lire l'écho de la frappe suivante. Vidé à la
    /// coupe, il ferait de la commande une saisie sans écho.
    #[test]
    fn une_longue_commande_repliee_puis_redessinee_reste_en_echo() {
        let commande = format!("echo {}", "0123456789".repeat(600));
        let ecran = replie(&format!("$ {commande}"), 80);
        let rangees = ecran.matches('\r').count();
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(0, &commande), vec![]);
        d.sortie(&ecran["$ ".len()..]);
        // Redessin : remontée à la première rangée, CR, la ligne entière.
        for _ in 0..2 {
            d.sortie(&format!("\x1b[{rangees}A\r{ecran}"));
        }
        assert_eq!(d.entree(1, "9"), vec![]);
        d.sortie("9");
        let mut plages = d.entree(2, "\r");
        plages.extend(d.sortie("\r\n"));
        plages.extend(d.fin());
        assert_eq!(plages, vec![]);
    }

    /// La coupe du texte replié tombe dans un caractère accentué (noms de
    /// fichiers listés par une barre de progression) : la queue gardée
    /// commence au caractère entier suivant et tient dans la moitié de la
    /// borne, sans boucle ni panique.
    #[test]
    fn la_coupe_du_texte_replie_tombe_sur_un_caractere_entier() {
        let mut d = DetecteurSecrets::new();
        d.sortie(&format!("a{} \r", "é".repeat(5000)));
        d.sortie(&format!("{}b \r", "é".repeat(4000)));
        assert!(
            d.avant_repli.len() <= AFFICHAGE_MAX / 2,
            "{} octets gardés",
            d.avant_repli.len()
        );
        assert!(d.avant_repli.ends_with("éb"));
    }

    /// Ctrl+D sur une ligne vidée par Ctrl+U la ferme (fin de fichier : le
    /// shell distant rend la main). Le mot de passe demandé ensuite a sa
    /// propre plage, qui ne remonte pas jusqu'à la commande effacée.
    #[test]
    fn ctrl_d_sur_une_ligne_videe_ferme_la_ligne() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        taper_avec_echo(&mut d, 0, "ab");
        assert_eq!(d.entree(2, "\x15"), vec![]);
        d.sortie("\x08\x08\x1b[K");
        assert_eq!(d.entree(3, "\x04"), vec![]);
        d.sortie("exit\r\nConnection to bastion closed.\r\nalice@serveur's password: ");
        assert_eq!(
            d.entree(4, "hunter2\r"),
            vec![plage(4, 0, 7, OrigineSecret::Prompt)]
        );
    }

    /// La mémoire retenue, que borne la cible de fuzzing
    /// `journal_secrets_terminal`, compte chaque tampon pour sa capacité : un
    /// tampon oublié ou mal compté laisserait passer une fuite de mémoire.
    #[test]
    fn la_memoire_retenue_compte_chaque_tampon_pour_sa_capacite() {
        // Deux lignes en attente, une saisie ouverte, une ligne close après
        // l'Entrée, un repli et une ligne quittée par CR.
        let mut d = DetecteurSecrets::new();
        d.sortie("Code : ");
        d.entree(0, "4242\r5151\rxy");
        d.sortie("ok\r\nsuite \rreste\rfin");
        assert_eq!(d.en_attente.len(), 2);
        assert_eq!(d.lignes_apres.len(), 1);
        for tampon in [
            d.affichage.capacity(),
            d.avant_cr.capacity(),
            d.avant_repli.capacity(),
            d.edite.capacity(),
        ] {
            assert!(tampon > 1, "{tampon}");
        }

        // Chaque texte compte pour la capacité qu'il prend.
        macro_rules! grossit_d_autant {
            ($($texte:tt)+) => {{
                let (total, capacite) = (d.octets_retenus(), d.$($texte)+.capacity());
                d.$($texte)+.reserve(1000);
                assert_eq!(
                    d.octets_retenus() - total,
                    d.$($texte)+.capacity() - capacite,
                    stringify!($($texte)+)
                );
            }};
        }
        grossit_d_autant!(affichage);
        grossit_d_autant!(avant_cr);
        grossit_d_autant!(avant_repli);
        grossit_d_autant!(edite);
        grossit_d_autant!(lignes_apres[0]);
        grossit_d_autant!(en_attente[0].attendu);

        // Chaque place réservée dans les deux listes compte pour la taille
        // d'un élément.
        let (total, capacite) = (d.octets_retenus(), d.lignes_apres.capacity());
        d.lignes_apres.reserve(100);
        assert_eq!(
            d.octets_retenus() - total,
            (d.lignes_apres.capacity() - capacite) * std::mem::size_of::<String>()
        );
        let (total, capacite) = (d.octets_retenus(), d.en_attente.capacity());
        d.en_attente.reserve(100);
        assert_eq!(
            d.octets_retenus() - total,
            (d.en_attente.capacity() - capacite) * std::mem::size_of::<EnAttente>()
        );

        // Une ligne en attente de plus, dans la place déjà réservée, n'ajoute
        // que son texte.
        let total = d.octets_retenus();
        let attendu = Zeroizing::new(String::from("1234"));
        let capacite = attendu.capacity();
        let plage = d.en_attente[0].plage;
        d.en_attente.push(EnAttente { plage, attendu });
        assert_eq!(d.octets_retenus() - total, capacite);
    }

    /// La ligne affichée garde `AFFICHAGE_MAX` octets entiers : une invite de
    /// mot de passe suivie d'un long redessin y est encore lue. Un octet de
    /// plus et seule la queue reste : une invite restée en tête n'est plus
    /// lue et la saisie repose sur la voie sans écho, une invite en fin de
    /// ligne l'est toujours.
    #[test]
    fn la_ligne_affichee_garde_sa_borne_entiere_puis_sa_queue() {
        let verdict = |ligne: &str| {
            let mut d = DetecteurSecrets::new();
            d.sortie(ligne);
            let mut plages = d.entree(0, "x\r");
            plages.extend(d.fin());
            plages
        };
        let invite = "Enter your password";
        let points = AFFICHAGE_MAX - invite.len() - 1;
        let entiere = format!("{invite}{}:", ".".repeat(points));
        assert_eq!(entiere.len(), AFFICHAGE_MAX);
        assert_eq!(
            verdict(&entiere),
            vec![plage(0, 0, 1, OrigineSecret::Prompt)]
        );
        let en_tete = format!("{invite}{}:", ".".repeat(points + 1));
        assert_eq!(
            verdict(&en_tete),
            vec![plage(0, 0, 1, OrigineSecret::NoEcho)]
        );
        let en_queue = format!("{}{invite}:", ".".repeat(points + 1));
        assert_eq!(
            verdict(&en_queue),
            vec![plage(0, 0, 1, OrigineSecret::Prompt)]
        );
    }

    /// La coupe de la ligne affichée tombe dans un caractère accentué : la
    /// queue gardée commence au caractère entier suivant et tient dans la
    /// moitié de la borne, et l'invite écrite ensuite reste reconnue.
    #[test]
    fn la_coupe_de_la_ligne_affichee_tombe_sur_un_caractere_entier() {
        let mut d = DetecteurSecrets::new();
        d.sortie(&format!("{}M", "é".repeat(AFFICHAGE_MAX / 2)));
        assert!(
            d.affichage.len() <= AFFICHAGE_MAX / 2,
            "{} octets gardés",
            d.affichage.len()
        );
        assert!(d.affichage.ends_with("éM"));
        d.sortie("ot de passe : ");
        assert_eq!(
            d.entree(0, "x\r"),
            vec![plage(0, 0, 1, OrigineSecret::Prompt)]
        );
    }

    /// fish replace parfois son curseur deux fois de suite (`CR`, `CSI n C`,
    /// deux fois) : la ligne restaurée, qui porte l'écho de la frappe, revient
    /// aussi la seconde fois. Oubliée, elle ferait de la commande une saisie
    /// sans écho.
    #[test]
    fn un_curseur_replace_deux_fois_de_suite_garde_l_echo() {
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "l\r\x1b[3C\r\x1b[3C"),
            ("i", "s"),
            ("o", "s\r\x1b[4C\r\x1b[4C"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Sous fish, une correction tapée d'un trait (deux Retour arrière, une
    /// lettre) croise une suggestion tardive, dessinée à droite du curseur
    /// puis quittée par `CR`, `CSI n C`. La ligne revenue alors ne compte pas
    /// pour fraîche ; l'écho de la correction, écrit plus à gauche, l'est, et
    /// il revient aux deux replacements du curseur qui le suivent. Compté
    /// d'après l'ancienne suggestion, il serait oublié au second et la
    /// commande passerait pour une saisie sans écho.
    #[test]
    fn une_correction_apres_une_suggestion_tardive_garde_l_echo() {
        let plages = jouer(&[
            ("o", "$ "),
            ("i", "l"),
            ("o", "l\r\x1b[3C"),
            ("i", "x"),
            ("o", "x\r\x1b[4C"),
            ("i", "\x7f\x7fs"),
            ("o", "\x1b[90myz\x1b[39m\r\x1b[4C"),
            ("o", "\x08\x08\x1b[Ks\r\x1b[3C\r\x1b[3C"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// `PSReadLine` repeint la ligne avec sa prédiction grisée, puis replace
    /// le curseur derrière le texte tapé par `CSI l;c H` : la ligne affichée
    /// est ramenée à cette colonne. Une commande d'une seule lettre, repeinte
    /// une seule fois, est en écho elle aussi.
    #[test]
    fn la_prediction_de_psreadline_ne_cache_pas_l_echo() {
        let plages = jouer(&[
            ("o", "\r\nPS C:\\> "),
            ("i", "e"),
            (
                "o",
                "\x1b[?25l\x1b[8;9He\x1b[97;2;3mcho bonjour\x1b[m\x1b[8;10H\x1b[?25h",
            ),
            ("i", "c"),
            (
                "o",
                "\x1b[?25l\x1b[8;9Hec\x1b[97;2;3mho bonjour\x1b[m\x1b[8;11H\x1b[?25h",
            ),
            ("i", "\r"),
            ("o", "\x1b[K\r\n"),
        ]);
        assert_eq!(plages, vec![]);
        let plages = jouer(&[
            ("o", "\r\nPS C:\\> "),
            ("i", "h"),
            ("o", "\x1b[?25l\x1b[8;9Hh\x1b[?25h"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![]);
    }

    /// Une barre d'état dessinée par positionnement pendant une saisie sans
    /// écho n'est jamais rattachée à la ligne, quelle que soit la forme :
    /// première colonne d'une rangée inconnue, second positionnement sur une
    /// colonne que la ligne couvre, autre rangée que celle de la ligne, ou
    /// `CSI c G` une fois sur la rangée de la barre. Le code qu'elle montre ne
    /// blanchit pas le même code tapé sans écho.
    #[test]
    fn une_barre_d_etat_positionnee_ne_blanchit_pas_une_saisie_sans_echo() {
        let cas: [&[(&str, &str)]; 4] = [
            &[
                ("o", "\r\nCode : "),
                ("i", "4242"),
                ("o", "\x1b[24;1H4242"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
            &[
                ("o", "\r\nCode : "),
                ("i", "4242"),
                ("o", "\x1b[24;1H[0]\x1b[24;5H4242"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
            &[
                ("o", "\x1b[9;1HCode : "),
                ("i", "4242"),
                ("o", "\x1b[24;3H4242"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
            &[
                ("o", "\r\nCode : "),
                ("i", "4242"),
                ("o", "\x1b[24;1H\x1b[10Gsession 4242"),
                ("i", "\r"),
                ("o", "\r\n"),
            ],
        ];
        for pas in cas {
            assert_eq!(
                jouer(pas),
                vec![plage(0, 0, 4, OrigineSecret::NoEcho)],
                "{pas:?}"
            );
        }
    }

    /// Tab ou la flèche droite devant une invite qui montre déjà le code
    /// attendu : le texte affiché avant la saisie ne sert pas de base à une
    /// complétion, et le code tapé sans écho reste un secret.
    #[test]
    fn une_touche_de_completion_ne_blanchit_pas_un_code_deja_affiche() {
        for touche in ["\t", "\x1b[C"] {
            let plages = jouer(&[
                ("o", "Exemple 4242 "),
                ("i", "4242"),
                ("i", touche),
                ("i", "\r"),
                ("o", "\r\n"),
            ]);
            assert_eq!(
                plages,
                vec![plage(0, 0, 4, OrigineSecret::NoEcho)],
                "{touche:?}"
            );
        }
    }

    /// Tab deux fois de suite (compléter, puis lister les choix) : la base
    /// prise à la première touche vaut jusqu'à la frappe suivante. Reprise à
    /// la seconde, elle serait perdue et la commande complétée passerait pour
    /// une saisie sans écho.
    #[test]
    fn deux_tab_de_suite_gardent_la_base_de_la_completion() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        taper_avec_echo(&mut d, 0, "cd /va");
        assert_eq!(d.entree(6, "\t"), vec![]);
        d.sortie("r/");
        assert_eq!(d.entree(7, "\t"), vec![]);
        d.sortie("\x07");
        taper_avec_echo(&mut d, 8, "log");
        let mut plages = d.entree(11, "\r");
        plages.extend(d.sortie("\r\n$ "));
        plages.extend(d.fin());
        assert_eq!(plages, vec![]);
    }

    /// À une invite reconnue, Tab n'ouvre pas de complétion : le texte tapé
    /// reste celui du clavier, pas ce que la ligne affiche (ici une
    /// tabulation étendue en espaces par le serveur). La ligne effacée est
    /// donc vide, Ctrl+D la ferme, et la plage s'arrête au texte tapé au lieu
    /// de s'étendre à la commande suivante.
    #[test]
    fn tab_a_une_invite_reconnue_ne_change_pas_le_texte_tape() {
        let mut d = DetecteurSecrets::new();
        d.sortie("Fichier de mot de passe : ");
        assert_eq!(d.entree(0, "ab"), vec![]);
        d.sortie("ab");
        assert_eq!(d.entree(1, "\t"), vec![]);
        d.sortie("      ");
        for seq in [2, 3] {
            assert_eq!(d.entree(seq, "\x7f"), vec![]);
            d.sortie("\x08 \x08");
        }
        assert_eq!(
            d.entree(4, "\x04"),
            vec![plage(0, 0, 2, OrigineSecret::Prompt)]
        );
        d.sortie("\r\n$ ");
        taper_avec_echo(&mut d, 5, "ls");
        assert_eq!(d.entree(7, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    /// Une ligne d'exactement `2 * LIGNE_MAX` octets est encore comparée en
    /// entier à l'écho : une sortie qui n'en reprend que la fin ne blanchit
    /// pas le jeton collé à une invite inconnue.
    #[test]
    fn une_ligne_a_la_borne_est_comparee_en_entier_a_l_echo() {
        let fin_du_jeton = "b".repeat(6000);
        let jeton = format!(
            "{}{fin_du_jeton}",
            "A".repeat(2 * LIGNE_MAX - fin_du_jeton.len())
        );
        let mut d = DetecteurSecrets::new();
        d.sortie("Jeton : ");
        assert_eq!(d.entree(0, &jeton), vec![]);
        d.sortie(&fin_du_jeton);
        let mut plages = d.entree(1, "\r");
        plages.extend(d.sortie("\r\n"));
        plages.extend(d.fin());
        assert_eq!(
            plages,
            vec![plage(0, 0, 2 * LIGNE_MAX as u64, OrigineSecret::NoEcho)]
        );
    }

    /// La queue gardée d'une ligne de plus de `2 * LIGNE_MAX` octets, réduite
    /// par un effacement (Ctrl+W) à moins de `LIGNE_MAX / 2`, ne prouve plus
    /// un écho : une coïncidence deviendrait possible. La ligne reste marquée
    /// en entier, même revue à l'écran (faux positif voulu).
    #[test]
    fn une_queue_trop_reduite_par_un_effacement_ne_vaut_plus_echo() {
        let dernier_mot = "y".repeat(2099);
        let colle = format!(
            "{} {dernier_mot}",
            "x".repeat(2 * LIGNE_MAX - dernier_mot.len())
        );
        assert_eq!(colle.len(), 2 * LIGNE_MAX + 1);
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(0, &colle), vec![]);
        d.sortie(&colle);
        assert_eq!(d.entree(1, "\x17"), vec![]);
        d.sortie(&format!("{}\x1b[K", "\x08".repeat(dernier_mot.len())));
        assert_eq!(d.entree(2, "z"), vec![]);
        d.sortie("z");
        let mut plages = d.entree(3, "\r");
        plages.extend(d.sortie("\r\n$ "));
        plages.extend(d.fin());
        assert_eq!(
            plages,
            vec![plage(0, 0, colle.len() as u64 + 2, OrigineSecret::NoEcho)]
        );
    }

    /// La coupe du texte tapé tombe dans un caractère accentué : la queue
    /// gardée commence au caractère entier suivant et tient dans `LIGNE_MAX`,
    /// et l'écho du collage est toujours reconnu.
    #[test]
    fn la_coupe_du_texte_tape_tombe_sur_un_caractere_entier() {
        let colle = format!("{}x", "é".repeat(LIGNE_MAX));
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(0, &colle), vec![]);
        assert!(
            d.edite.len() <= LIGNE_MAX,
            "{} octets gardés",
            d.edite.len()
        );
        assert!(d.edite.ends_with("éx"));
        d.sortie(&colle);
        let mut plages = d.entree(1, "\r");
        plages.extend(d.sortie("\r\n"));
        plages.extend(d.fin());
        assert_eq!(plages, vec![]);
    }

    /// L'écho tardif d'une commande tapée en avance, arrivé sans son saut de
    /// ligne (bloc réseau coupé là), est encore sur la ligne courante quand la
    /// frappe suivante demande le verdict : il compte.
    #[test]
    fn un_echo_tardif_encore_sur_la_ligne_courante_blanchit() {
        let mut d = DetecteurSecrets::new();
        d.sortie("$ ");
        assert_eq!(d.entree(0, "ls\r"), vec![]);
        d.sortie("ls");
        assert_eq!(d.entree(1, "\r"), vec![]);
        assert_eq!(d.fin(), vec![]);
    }

    /// Bornes exactes des séquences avalées dans les frappes : huit
    /// paramètres au plus pour une touche, vingt-quatre pour une réponse du
    /// terminal, trois chiffres d'indice et quatre chiffres hexadécimaux par
    /// composante pour une couleur. Au-delà, ou sous une forme voisine, les
    /// caractères comptent comme tapés : un code saisi derrière Alt+[ ou
    /// Alt+] ne disparaît pas de la plage.
    #[test]
    fn les_sequences_avalees_dans_les_frappes_ont_des_bornes_exactes() {
        let vingt_quatre = "1".repeat(24);
        for avalee in [
            "\x1b[12345678~".to_owned(),
            "\x1b[12;2$y".to_owned(),
            "\x1b[4;2$y".to_owned(),
            "\x1b[8;24;80t".to_owned(),
            format!("\x1b[?{vingt_quatre}c"),
            "\x1b]4;255;rgb:1/2/3\x07".to_owned(),
            "\x1b]11;rgb:ffff/ffff/ffff\x07".to_owned(),
        ] {
            let suivie = format!("{avalee}ls");
            assert_eq!(
                longueur_sequence_entree(suivie.as_bytes()),
                Some(avalee.len()),
                "{avalee:?}"
            );
        }
        for tapee in [
            "\x1b[123456789~".to_owned(),
            "\x1b[?c".to_owned(),
            "\x1b[>c".to_owned(),
            "\x1b[$y".to_owned(),
            format!("\x1b[?{vingt_quatre}1c"),
            "\x1b[0q".to_owned(),
            "\x1b[4x1t".to_owned(),
            "\x1b[12;2$z".to_owned(),
            "\x1b]4;1234;rgb:1/2/3\x07".to_owned(),
            "\x1b]4;;rgb:1/2/3\x07".to_owned(),
            "\x1b]4;12xrgb:1/2/3\x07".to_owned(),
            "\x1b]11;rgb:12345/1/1\x07".to_owned(),
        ] {
            assert_eq!(
                longueur_sequence_entree(tapee.as_bytes()),
                None,
                "{tapee:?}"
            );
        }
        // Un code de neuf chiffres tapé derrière Alt+[ : seul ESC est ignoré.
        let plages = jouer(&[
            ("o", "Code : "),
            ("i", "\x1b[123456789~"),
            ("i", "\r"),
            ("o", "\r\n"),
        ]);
        assert_eq!(plages, vec![plage(0, 1, 12, OrigineSecret::NoEcho)]);
    }

    /// Un script qui met son invite entre guillemets (`'Password:' `) : les
    /// guillemets de fin sont tolérés derrière les deux-points, et la saisie
    /// est marquée par l'invite, même revue en écho.
    #[test]
    fn une_invite_entre_guillemets_est_reconnue() {
        for invite in ["'Password:' ", "\"Mot de passe :\" "] {
            let mut d = DetecteurSecrets::new();
            d.sortie(invite);
            taper_avec_echo(&mut d, 0, "ab");
            assert_eq!(
                d.entree(2, "\r"),
                vec![plage(0, 0, 2, OrigineSecret::Prompt)],
                "{invite:?}"
            );
        }
    }
}
