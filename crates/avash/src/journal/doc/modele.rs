//! Le modèle d'étapes d'une session : ce que les documents (procédure, doc
//! client, audit) racontent, tiré des événements relus, et les plages
//! secrètes **recalculées** (conception, 6.4 et 6.15).
//!
//! # Fermé par défaut
//!
//! C'est le cœur de sécurité de la génération : aucun mot de passe ne doit
//! atteindre la procédure ni la doc client. Le modèle garde tout en clair
//! (l'audit en a besoin) et **marque** ce qui ne doit pas sortir ailleurs,
//! par `retiree_secret` ; le nettoyage (tâche 3) ne reprend jamais une étape
//! marquée. Une étape est marquée quand :
//!
//! 1. ses **frappes** touchent une plage secrète, enregistrée (`secret` du
//!    journal) ou recalculée (rejeu de [`DetecteurSecrets`] puis `fin()`).
//!    Le rejeu rattrape un verdict différé jamais écrit (plantage, arrêt
//!    dépassé, disque plein : Review Focus 1) ;
//! 2. sa commande, sa sortie ou son titre **montre le texte** d'un secret de
//!    4 caractères au moins (un mot de passe tapé avec écho à une invite
//!    reconnue, puis réaffiché par `history`) ;
//! 3. une ligne de sa sortie, parmi celles reçues pendant qu'un secret était
//!    tapé, **finit par** ce secret, quelle que soit sa longueur (l'écho à
//!    l'invite, `Password: 1234`).
//!
//! # Numérotation des `in`
//!
//! Celle de la phase 1 (`avash-ui::journal_session`, « Numérotation des
//! secrets ») : `from_seq` est le rang de l'événement `in` parmi les `in` du
//! fichier, depuis 0 ; `out`, `cmd`, `secret` et le reste ne comptent pas. Le
//! rejeu passe chaque `in` au détecteur sous ce rang, et chaque `out`, dans
//! l'ordre du fichier : c'est l'ordre de la file de l'onglet, tenue sous un
//! seul verrou, donc un ordre total (l'heure `t`, à la milliseconde, n'a pas
//! à départager). Un `in` jeté sur le vif faute de place n'a été ni compté ni
//! montré au détecteur : absent du fichier, il ne décale rien. Un `out` jeté,
//! lui, a été montré au détecteur mais manque au rejeu : un écho manquant ne
//! peut que faire marquer davantage.
//!
//! # Étapes
//!
//! Une étape par `cmd` et par `marker`, dans l'ordre du fichier.
//!
//! - **Frappes d'une `cmd`** : les `in` venus après la `cmd` précédente
//!   jusqu'à la sienne. Le front note la `cmd` une fois l'écho revenu, donc
//!   après l'`in` de son Entrée. Une `cmd` sans frappe à elle (deuxième ligne
//!   d'un collage : tout est parti dans le même `in`) reprend celles de la
//!   `cmd` précédente, et donc son marquage. Les frappes ne s'arrêtent pas à
//!   un `marker` : il ne coupe rien.
//! - **Code** : le premier `exit` qui suit la `cmd`, avant la `cmd`
//!   suivante.
//! - **Sortie** : les `out` entre l'Entrée de la commande (le dernier `in`
//!   de ses frappes qui porte un retour chariot ; à défaut la `cmd`
//!   elle-même) et l'Entrée de la commande suivante. L'Entrée plutôt que la
//!   `cmd` : le front note la `cmd` après avoir lu l'écho, souvent après la
//!   sortie d'une commande brève, qui serait sinon tombée dans l'étape
//!   précédente. Avec l'intégration du shell (OSC 133), la sortie va de `C`
//!   à `D` (ou au premier `A`/`B`) ; sans elle, la dernière ligne
//!   inachevée, l'invite suivante et l'écho de la commande suivante, est
//!   écartée.
//! - **Collage** : un `collage` (`in` avec `paste`) de plusieurs lignes,
//!   jugé sur tous les morceaux d'un même appel (découpage à 64 Kio : `in`
//!   collés consécutifs de même `t`), marque les `cmd` qui l'ont dans leurs
//!   frappes.
//! - **Machine** : l'alias de la connexion, sinon `utilisateur@hôte`.
//! - **`cwd`** (OSC 7) : donnée du serveur, non fiable ; gardée telle
//!   quelle, pour l'affichage seulement.
//!
//! Les lignes de sortie sont nettoyées : séquences ANSI (CSI, OSC, DCS, APC,
//! PM, SOS, en 7 et 8 bits) retirées, retour chariot qui ramène le curseur
//! en début de ligne (le texte suivant réécrit par-dessus), retour arrière
//! qui le recule, effacement de ligne (`CSI K`) et déplacements horizontaux
//! (`CSI C`, `D`, `G`) appliqués, découpage sur `\n`. Rien n'est tronqué
//! ici (tâche 3).

use super::super::secrets_terminal::{DetecteurSecrets, PlageSecrete};
use super::super::{Evenement, OrigineSecret};
use super::lecture::{ResumeSession, SessionLue};
use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;
use zeroize::{Zeroize as _, Zeroizing};

/// Longueur (en caractères) à partir de laquelle le texte d'un secret est
/// cherché partout (règle 2) : en dessous, un code de 3 caractères se
/// retrouverait dans la moitié des sorties.
const SECRET_CHERCHE_PARTOUT: usize = 4;
/// Colonne au-delà de laquelle un déplacement du curseur est borné : une
/// séquence `CSI 99999999 C` suivie d'un caractère ne doit pas faire
/// allouer des millions d'espaces.
const COLONNE_MAX: usize = 4096;
/// Ce qu'on garde du contenu d'une chaîne OSC pour y reconnaître `133;X`.
const OSC_GARDE: usize = 16;

/// Une étape d'une session : une commande lue à l'écran, ou un repère posé à
/// la main (`repere`, sans commande).
///
/// Tout est en clair (l'audit garde tout) et effacé de la mémoire à la
/// libération, comme les événements dont l'étape vient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Etape {
    /// L'heure de la `cmd` ou du `marker`, en millisecondes depuis
    /// l'ouverture de la session.
    pub t: u64,
    pub machine: String,
    pub commande: Option<String>,
    /// Le répertoire courant annoncé par le serveur (OSC 7) : non fiable,
    /// affiché seulement.
    pub cwd: Option<String>,
    pub code: Option<i32>,
    /// Lignes de sortie, nettoyées (voir le module), non tronquées.
    pub sortie: Vec<String>,
    pub repere: Option<String>,
    /// La commande vient d'un bloc de plusieurs lignes collé d'un coup.
    pub collage: bool,
    /// L'étape touche un secret : jamais dans la procédure ni la doc client.
    pub retiree_secret: bool,
}

impl Drop for Etape {
    fn drop(&mut self) {
        self.machine.zeroize();
        self.commande.zeroize();
        self.cwd.zeroize();
        self.sortie.zeroize();
        self.repere.zeroize();
    }
}

/// Une session mise en étapes, avec toutes ses plages secrètes (enregistrées
/// ∪ recalculées), rangées et sans doublon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEtapes {
    pub resume: ResumeSession,
    pub etapes: Vec<Etape>,
    pub plages_secretes: Vec<PlageSecrete>,
}

/// Les plages que le détecteur trouve en rejouant les `in` et `out` de la
/// session dans l'ordre, avec la numérotation de la phase 1, puis `fin()`.
#[must_use]
pub fn plages_recalculees(evenements: &[Evenement]) -> Vec<PlageSecrete> {
    let mut d = DetecteurSecrets::new();
    let mut plages = Vec::new();
    let mut seq = 0u64;
    for e in evenements {
        match e {
            Evenement::In { data, .. } => {
                plages.extend(d.entree(seq, data));
                seq += 1;
            }
            Evenement::Out { data, .. } => plages.extend(d.sortie(data)),
            _ => {}
        }
    }
    plages.extend(d.fin());
    plages
}

/// Les plages notées dans le journal (événements `secret`).
fn plages_enregistrees(evenements: &[Evenement]) -> impl Iterator<Item = PlageSecrete> + '_ {
    evenements.iter().filter_map(|e| match e {
        Evenement::Secret {
            from_seq,
            from_byte,
            to_byte,
            origin,
            ..
        } => Some(PlageSecrete {
            from_seq: *from_seq,
            from_byte: *from_byte,
            to_byte: *to_byte,
            origine: *origin,
        }),
        _ => None,
    })
}

fn rang_origine(o: OrigineSecret) -> u8 {
    match o {
        OrigineSecret::NoEcho => 0,
        OrigineSecret::Prompt => 1,
        OrigineSecret::Injected => 2,
    }
}

/// Un `in` relu, à son rang.
struct Entree<'a> {
    /// Sa place parmi tous les événements.
    indice: usize,
    t: u64,
    data: &'a str,
    paste: bool,
}

/// Une plage rapportée aux `in` relus : les rangs qu'elle touche et le texte
/// qu'elle couvre, découpé en lignes éditées.
struct Secret {
    rangs: Range<usize>,
    textes: Vec<Zeroizing<String>>,
}

/// Les `in` que la plage touche et les octets qu'elle couvre. `None` si son
/// premier `in` n'a pas été relu (parti avec la fin du journal) : rien ne
/// reste à cacher. Fermé par défaut : une plage vide ou inversée touche au
/// moins son premier `in`, une plage qui déborde des frappes relues touche
/// tout ce qui suit.
fn couvrir(plage: &PlageSecrete, entrees: &[Entree<'_>]) -> Option<Secret> {
    let debut = usize::try_from(plage.from_seq).ok()?;
    if debut >= entrees.len() {
        return None;
    }
    let de = plage.from_byte;
    let jusqu_a = plage.to_byte.max(de.saturating_add(1));
    let mut octets = Zeroizing::new(Vec::new());
    let mut fin = debut + 1;
    let mut cumul = 0u64;
    for (rang, e) in entrees.iter().enumerate().skip(debut) {
        if cumul >= jusqu_a {
            break;
        }
        let (avant, apres) = (cumul, cumul + e.data.len() as u64);
        if avant < jusqu_a && apres > de {
            fin = rang + 1;
            // Bornes dans l'événement : `avant <= max(avant, de) < min(apres,
            // jusqu_a) <= apres`, toutes deux dans sa taille.
            let premier = usize::try_from(de.max(avant) - avant).unwrap_or(0);
            let dernier = usize::try_from(jusqu_a.min(apres) - avant).unwrap_or(0);
            if let Some(tranche) = e.data.as_bytes().get(premier..dernier) {
                octets.extend_from_slice(tranche);
            }
        }
        cumul = apres;
    }
    Some(Secret {
        rangs: debut..fin,
        textes: textes_edites(&octets),
    })
}

/// Le texte d'un secret tel qu'il a été tapé : séquences de touche avalées,
/// Retour arrière, Ctrl+U et Ctrl+W appliqués, une entrée par ligne (un
/// collage de plusieurs lignes), espaces de bord retirés, lignes vides
/// écartées.
fn textes_edites(octets: &[u8]) -> Vec<Zeroizing<String>> {
    let texte = Zeroizing::new(String::from_utf8_lossy(octets).into_owned());
    let mut lignes = Vec::new();
    let mut ligne = Zeroizing::new(String::new());
    let mut clore = |ligne: &mut Zeroizing<String>| {
        let net = ligne.trim();
        if !net.is_empty() {
            lignes.push(Zeroizing::new(net.to_owned()));
        }
        ligne.zeroize();
    };
    let mut it = texte.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => {
                if it.peek() == Some(&'[') {
                    it.next();
                    for n in it.by_ref() {
                        if ('\x40'..='\x7e').contains(&n) {
                            break;
                        }
                    }
                } else {
                    it.next();
                }
            }
            '\r' | '\n' | '\x03' | '\x04' => clore(&mut ligne),
            '\x7f' | '\x08' => {
                ligne.pop();
            }
            '\x15' => ligne.zeroize(),
            '\x17' => {
                let sans_blancs = ligne.trim_end().len();
                ligne.truncate(sans_blancs);
                while ligne
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_whitespace())
                {
                    ligne.pop();
                }
            }
            c if c.is_control() => {}
            c => ligne.push(c),
        }
    }
    clore(&mut ligne);
    lignes
}

/// Un brouillon d'étape, avant que sa sortie ne soit connue.
struct Brouillon {
    /// Place de la `cmd` ou du `marker` parmi les événements.
    indice: usize,
    t: u64,
    /// `None` pour un repère.
    cmd: Option<BrouillonCmd>,
    repere: Option<String>,
    code: Option<i32>,
}

struct BrouillonCmd {
    ligne: String,
    cwd: Option<String>,
    /// Rangs des `in` de ses frappes (ceux de la `cmd` précédente si elle
    /// n'en a pas à elle).
    frappes: Range<usize>,
    /// L'événement après lequel commence sa sortie : son Entrée.
    ancre: usize,
}

/// La session `session` mise en étapes (voir le module).
#[must_use]
pub fn etapes(session: &SessionLue) -> SessionEtapes {
    let evenements = &session.evenements;
    let mut plages: Vec<PlageSecrete> = plages_enregistrees(evenements)
        .chain(plages_recalculees(evenements))
        .collect();
    plages.sort_by_key(|p| (p.from_seq, p.from_byte, p.to_byte, rang_origine(p.origine)));
    plages.dedup();

    let entrees: Vec<Entree<'_>> = evenements
        .iter()
        .enumerate()
        .filter_map(|(indice, e)| match e {
            Evenement::In { t, data, paste } => Some(Entree {
                indice,
                t: *t,
                data,
                paste: *paste,
            }),
            _ => None,
        })
        .collect();
    let secrets: Vec<Secret> = plages.iter().filter_map(|p| couvrir(p, &entrees)).collect();
    let mut touche = vec![false; entrees.len()];
    for s in &secrets {
        for r in s.rangs.clone() {
            touche[r] = true;
        }
    }
    let colle = rangs_de_collage(&entrees);

    let brouillons = brouillons(evenements);
    let machine = if session.resume.alias.is_empty() {
        format!("{}@{}", session.resume.utilisateur, session.resume.hote)
    } else {
        session.resume.alias.clone()
    };
    let ancres: Vec<usize> = brouillons
        .iter()
        .filter_map(|b| b.cmd.as_ref().map(|c| c.ancre))
        .collect();
    let mut rang_cmd = 0;
    let mut etapes = Vec::with_capacity(brouillons.len());
    for b in brouillons {
        let Some(c) = b.cmd else {
            etapes.push(Etape {
                t: b.t,
                machine: machine.clone(),
                commande: None,
                cwd: None,
                code: None,
                sortie: Vec::new(),
                repere: b.repere,
                collage: false,
                retiree_secret: false,
            });
            continue;
        };
        rang_cmd += 1;
        let fin = ancres.get(rang_cmd).copied().unwrap_or(evenements.len());
        let fenetre = c.ancre + 1..fin.max(c.ancre + 1);
        let sortie = rendre_sortie(evenements.get(fenetre.clone()).unwrap_or_default());
        let mut retiree = touche[c.frappes.clone()].contains(&true);
        // Règle 3 : l'écho d'un secret tapé pendant cette sortie.
        for s in &secrets {
            let tape_ici = s
                .rangs
                .clone()
                .any(|r| fenetre.contains(&entrees[r].indice));
            if tape_ici
                && sortie.iter().any(|l| {
                    s.textes
                        .iter()
                        .any(|secret| l.trim_end().ends_with(secret.as_str()))
                })
            {
                retiree = true;
            }
        }
        etapes.push(Etape {
            t: b.t,
            machine: machine.clone(),
            commande: Some(c.ligne),
            cwd: c.cwd,
            code: b.code,
            sortie,
            repere: None,
            collage: colle[c.frappes].contains(&true),
            retiree_secret: retiree,
        });
    }
    retirer_ce_qui_montre_un_secret(&mut etapes, &secrets);

    SessionEtapes {
        resume: session.resume.clone(),
        etapes,
        plages_secretes: plages,
    }
}

/// Règle 2 : une étape dont la commande, la sortie ou le titre montre le
/// texte d'un secret assez long est retirée, où qu'elle soit.
fn retirer_ce_qui_montre_un_secret(etapes: &mut [Etape], secrets: &[Secret]) {
    let cherches: Vec<&str> = secrets
        .iter()
        .flat_map(|s| s.textes.iter())
        .filter(|t| t.chars().count() >= SECRET_CHERCHE_PARTOUT)
        .map(|t| t.as_str())
        .collect();
    if cherches.is_empty() {
        return;
    }
    for e in etapes {
        let montre = e
            .commande
            .iter()
            .chain(e.sortie.iter())
            .chain(e.repere.iter())
            .any(|texte| cherches.iter().any(|secret| texte.contains(secret)));
        e.retiree_secret |= montre;
    }
}

/// Les `in` qui appartiennent à un collage de plusieurs lignes. Les morceaux
/// d'un même collage (découpé à 64 Kio par `noter_entree`) sont des `in`
/// collés de rangs consécutifs et de même `t` : ils se jugent ensemble.
fn rangs_de_collage(entrees: &[Entree<'_>]) -> Vec<bool> {
    let mut colle = vec![false; entrees.len()];
    let mut debut = 0;
    while debut < entrees.len() {
        if !entrees[debut].paste {
            debut += 1;
            continue;
        }
        let mut fin = debut + 1;
        while fin < entrees.len() && entrees[fin].paste && entrees[fin].t == entrees[debut].t {
            fin += 1;
        }
        let mut texte = Zeroizing::new(String::new());
        for e in &entrees[debut..fin] {
            texte.push_str(e.data);
        }
        let sans_crochets = Zeroizing::new(texte.replace("\x1b[200~", "").replace("\x1b[201~", ""));
        if sans_crochets
            .trim_end_matches(['\r', '\n'])
            .contains(['\r', '\n'])
        {
            colle[debut..fin].fill(true);
        }
        debut = fin;
    }
    colle
}

/// Les étapes dans l'ordre, avec leurs frappes, leur ancre et leur code.
fn brouillons(evenements: &[Evenement]) -> Vec<Brouillon> {
    let mut v: Vec<Brouillon> = Vec::new();
    let mut seq = 0usize;
    let mut debut_frappes = 0usize;
    let mut frappes_precedentes = 0..0;
    let mut derniere_entree: Option<usize> = None;
    // L'étape (commande) qui attend encore son code.
    let mut sans_code: Option<usize> = None;
    for (i, e) in evenements.iter().enumerate() {
        match e {
            Evenement::In { data, .. } => {
                seq += 1;
                if data.contains(['\r', '\n']) {
                    derniere_entree = Some(i);
                }
            }
            Evenement::Cmd { t, line, cwd } => {
                let mut frappes = debut_frappes..seq;
                if frappes.is_empty() {
                    frappes = frappes_precedentes.clone();
                }
                frappes_precedentes = frappes.clone();
                debut_frappes = seq;
                sans_code = Some(v.len());
                v.push(Brouillon {
                    indice: i,
                    t: *t,
                    cmd: Some(BrouillonCmd {
                        ligne: line.clone(),
                        cwd: cwd.clone(),
                        frappes,
                        ancre: derniere_entree.take().unwrap_or(i),
                    }),
                    repere: None,
                    code: None,
                });
            }
            Evenement::Exit { code, .. } => {
                if let Some(k) = sans_code.take() {
                    v[k].code = Some(*code);
                }
            }
            Evenement::Marker { t, title, .. } => v.push(Brouillon {
                indice: i,
                t: *t,
                cmd: None,
                repere: Some(title.clone()),
                code: None,
            }),
            _ => {}
        }
    }
    debug_assert!(v.windows(2).all(|w| w[0].indice < w[1].indice));
    v
}

/// Les lignes que les `out` de `evenements` affichent (voir le module).
fn rendre_sortie(evenements: &[Evenement]) -> Vec<String> {
    let mut texte = Zeroizing::new(String::new());
    for e in evenements {
        if let Evenement::Out { data, .. } = e {
            texte.push_str(data);
        }
    }
    let mut ecran = Ecran::default();
    let mut it = texte.chars().peekable();
    // Un ESC qui a interrompu une chaîne : il ouvre la séquence suivante.
    let mut repris: Option<char> = None;
    while let Some(c) = repris.take().or_else(|| it.next()) {
        if ecran.arrete {
            break;
        }
        match c {
            '\x1b' => match it.peek().copied() {
                Some('[') => {
                    it.next();
                    ecran.csi(&mut it);
                }
                Some(']') => {
                    it.next();
                    let (contenu, interrompue) = chaine(&mut it);
                    ecran.osc(&contenu);
                    repris = interrompue;
                }
                Some('P' | '_' | '^' | 'X') => {
                    it.next();
                    repris = chaine(&mut it).1;
                }
                Some(_) => {
                    // ESC, intermédiaires (`ESC ( B`), puis la finale.
                    while it.next_if(|n| ('\x20'..='\x2f').contains(n)).is_some() {}
                    it.next_if(|n| ('\x30'..='\x7e').contains(n));
                }
                None => {}
            },
            '\u{9b}' => ecran.csi(&mut it),
            '\u{9d}' => {
                let (contenu, interrompue) = chaine(&mut it);
                ecran.osc(&contenu);
                repris = interrompue;
            }
            '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => repris = chaine(&mut it).1,
            '\r' => ecran.col = 0,
            '\n' => ecran.saut(),
            '\x08' => ecran.col = ecran.col.saturating_sub(1),
            '\t' => ecran.col = ((ecran.col / 8 + 1) * 8).min(COLONNE_MAX),
            c if c.is_control() => {}
            c => ecran.ecrire(c),
        }
    }
    ecran.finir()
}

/// Le contenu d'une chaîne OSC, DCS, APC, PM ou SOS, jusqu'à son terminateur
/// (BEL, `ESC \`, ST), interrompue comme dans xterm.js par un autre ESC, CAN
/// ou SUB. Seul le début est rendu (de quoi reconnaître `133;X`), avec l'ESC
/// qui l'a interrompue s'il n'était pas suivi de `\` : il ouvre la séquence
/// suivante, que l'appelant doit traiter.
fn chaine(it: &mut Peekable<Chars<'_>>) -> (String, Option<char>) {
    let mut garde = String::new();
    while let Some(c) = it.next() {
        match c {
            '\x07' | '\u{9c}' | '\x18' | '\x1a' => break,
            '\x1b' => {
                if it.next_if_eq(&'\\').is_none() {
                    return (garde, Some('\x1b'));
                }
                break;
            }
            c => {
                if garde.len() < OSC_GARDE {
                    garde.push(c);
                }
            }
        }
    }
    (garde, None)
}

/// L'écran virtuel d'une sortie : la ligne en cours (avec son curseur) et
/// les lignes closes.
#[derive(Default)]
struct Ecran {
    lignes: Vec<String>,
    ligne: Vec<char>,
    col: usize,
    /// Fin de la commande vue (OSC 133 `D`, `A` ou `B`) : la suite est
    /// l'invite suivante.
    arrete: bool,
}

impl Ecran {
    fn ecrire(&mut self, c: char) {
        if self.col < self.ligne.len() {
            self.ligne[self.col] = c;
        } else {
            self.ligne.resize(self.col, ' ');
            self.ligne.push(c);
        }
        self.col += 1;
    }

    fn saut(&mut self) {
        let mut s: String = self.ligne.iter().collect();
        let net = s.trim_end().len();
        s.truncate(net);
        self.lignes.push(s);
        self.ligne.zeroize();
        self.col = 0;
    }

    /// Une séquence CSI, introducteur déjà lu : paramètres, intermédiaires,
    /// finale. Seuls l'effacement de ligne et les déplacements horizontaux
    /// changent la ligne ; le reste (couleurs, modes privés) est retiré.
    fn csi(&mut self, it: &mut Peekable<Chars<'_>>) {
        let mut prive = false;
        let mut n: Option<usize> = None;
        let mut autre_parametre = false;
        let finale = loop {
            let Some(&c) = it.peek() else {
                return;
            };
            match c {
                '0'..='9' if !autre_parametre => {
                    it.next();
                    let chiffre = c as usize - '0' as usize;
                    n = Some(
                        n.unwrap_or(0)
                            .saturating_mul(10)
                            .saturating_add(chiffre)
                            .min(COLONNE_MAX),
                    );
                }
                '0'..='9' | ':' => {
                    it.next();
                }
                ';' => {
                    it.next();
                    autre_parametre = true;
                }
                '<' | '=' | '>' | '?' => {
                    it.next();
                    prive = true;
                }
                '\x20'..='\x2f' => {
                    it.next();
                }
                '\x40'..='\x7e' => {
                    it.next();
                    break c;
                }
                // Séquence interrompue : le caractère est traité à part.
                _ => return,
            }
        };
        if prive {
            return;
        }
        match finale {
            'K' => match n.unwrap_or(0) {
                0 => self.ligne.truncate(self.col),
                1 => {
                    let jusqu_a = (self.col + 1).min(self.ligne.len());
                    self.ligne[..jusqu_a].fill(' ');
                }
                2 => self.ligne.zeroize(),
                _ => {}
            },
            'C' => self.col = (self.col + n.unwrap_or(1).max(1)).min(COLONNE_MAX),
            'D' => self.col = self.col.saturating_sub(n.unwrap_or(1).max(1)),
            'G' => self.col = n.unwrap_or(1).max(1) - 1,
            _ => {}
        }
    }

    /// Une chaîne OSC : seules celles de l'intégration du shell (133)
    /// changent quelque chose. `C` : la commande part, la sortie commence
    /// ici (ce qui précède est le redessin de la ligne par le shell). `D`,
    /// `A` ou `B` : elle est finie.
    fn osc(&mut self, contenu: &str) {
        let Some(genre) = contenu.strip_prefix("133;").and_then(|r| r.chars().next()) else {
            return;
        };
        match genre {
            'C' => {
                self.lignes.zeroize();
                self.ligne.zeroize();
                self.col = 0;
            }
            'A' | 'B' | 'D' => self.arrete = true,
            _ => {}
        }
    }

    /// Les lignes rendues. Sans marqueur de fin, la dernière ligne
    /// inachevée est l'invite suivante (et l'écho de la commande suivante) :
    /// écartée. Avec, elle est la fin de la sortie (`printf` sans retour à
    /// la ligne). Lignes vides de début et de fin retirées.
    fn finir(mut self) -> Vec<String> {
        if self.arrete && self.ligne.iter().any(|c| !c.is_whitespace()) {
            self.saut();
        }
        self.ligne.zeroize();
        let mut lignes = std::mem::take(&mut self.lignes);
        while lignes.last().is_some_and(String::is_empty) {
            lignes.pop();
        }
        let vides = lignes.iter().take_while(|l| l.is_empty()).count();
        lignes.drain(..vides);
        lignes
    }
}
