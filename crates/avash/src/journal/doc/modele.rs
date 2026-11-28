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
//! 1. sa **ligne** touche une plage secrète, enregistrée (`secret` du
//!    journal) ou recalculée (rejeu de [`DetecteurSecrets`] puis `fin()`).
//!    Le rejeu rattrape un verdict différé jamais écrit (plantage, arrêt
//!    dépassé, disque plein : Review Focus 1) ;
//! 2. sa commande, sa sortie ou son titre **montre le texte** d'un secret de
//!    4 caractères au moins, où qu'il ait été tapé (un mot de passe tapé avec
//!    écho, puis réaffiché par `history`) ;
//! 3. quelle que soit la longueur du secret : sa **commande finit par** un
//!    secret tapé depuis le début de la ligne de la commande précédente (le
//!    front note une `cmd` pour une ligne tapée avec écho à une invite :
//!    `813` après `PIN: `), ou une ligne de sa **sortie finit par** un secret
//!    dont l'écho a pu y paraître (voir « Zone d'écho ») ;
//! 4. le texte affiché d'un secret est **inconnu** (sa ligne contient, avant
//!    sa fin, autre chose que des caractères imprimables, Retour arrière,
//!    Ctrl+U, Ctrl+W et les marques de collage : liste blanche, voir
//!    `texte_inconnu`) et la commande a été notée juste après lui (depuis
//!    l'Entrée de la commande précédente), ou sa sortie croise la zone
//!    d'écho du secret et une ligne s'y clôt ;
//! 5. une **perte d'événements** (« N events lost ») est notée entre le début
//!    de sa ligne et la commande suivante : la note arrive au vidage, après
//!    ce qui a été perdu, et ce qui manque ne se juge plus.
//!
//! Le texte d'un secret est jugé sur ses octets **et** sur toute sa ligne
//! jusqu'à sa fin (Entrée, Ctrl+C, Ctrl+D), effacements appliqués : la plage s'arrête à la dernière
//! frappe imprimable, et `8135 ⌫` affiche `813` (relecture adverse du tour 2).
//!
//! **Session tronquée ou altérée.** [`super::super::relire`] s'arrête au
//! premier lot qui manque ou ne s'authentifie pas : les événements relus sont
//! un préfixe authentique et chaîné du journal, sans trou, et la
//! numérotation des `in` n'y est jamais décalée. Le seul `secret` qu'on ne
//! sait pas recalculer, `injected`, est poussé dans la même file, sous le
//! même verrou, juste après les `in` qu'il couvre ; s'il manque, tout ce qui
//! le suivait manque aussi : ces `in` sont en queue du préfixe, après la
//! dernière `cmd` et la dernière sortie, et n'entrent dans aucune étape.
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
//! - **Ligne d'une `cmd`** : une ligne est faite des `in` entre deux fins
//!   de ligne (un `in` qui porte `\r`, `\n`, Ctrl+C ou Ctrl+D, comme dans
//!   le détecteur). Le front note la `cmd` une
//!   fois l'écho revenu, donc après l'`in` de son Entrée ; mais l'ordre entre
//!   la `cmd` (une commande Tauri) et les `in` suivants (d'autres commandes)
//!   n'est pas garanti, et deux `cmd` peuvent arriver en retard l'une
//!   derrière l'autre. La `cmd` est donc rapprochée par son **contenu** : sa
//!   ligne est, parmi les 16 dernières closes avant elle, la plus récente
//!   dont le texte édité la termine, à condition que ce texte ait au moins
//!   deux caractères (un leurre `3` ou `y` termine presque tout). Ses
//!   frappes vont de cette ligne à la `cmd`, lignes suivantes et frappes
//!   encore ouvertes comprises (fermé par défaut) ; toute autre candidate
//!   qui la termine est vérifiée elle aussi. Le mot de passe tapé à
//!   `sudo` est sur une ligne d'avant, et la commande qui suit reste. Sans
//!   ligne qui convienne (rappel de l'historique, Tab, édition au curseur,
//!   leurre, frappes perdues), ses frappes deviennent tout ce qui suit la
//!   ligne de la commande précédente. Une `cmd` sans frappe du tout reprend
//!   celles de la `cmd` précédente.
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
//! - **Zone d'écho d'un secret** : de son premier `in` jusqu'à la première
//!   ligne affichée non vide après son Entrée (la règle du détecteur pour un
//!   écho tardif), au plus 4 Kio de sortie, quelle que soit l'étape à
//!   laquelle ces `out` reviennent : sur une liaison lente, l'écho d'un code
//!   tapé avant la commande suivante tombe dans la sortie de celle-ci.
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

use super::super::export_asciicast::est_une_perte;
use super::super::secrets_terminal::{longueur_sequence_entree, DetecteurSecrets, PlageSecrete};
use super::super::{Evenement, OrigineSecret};
use super::lecture::{ResumeSession, SessionLue};
use std::ops::Range;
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
/// Sortie examinée après l'Entrée d'un secret pour y trouver son écho :
/// celle que le détecteur garde lui-même avant de trancher.
const APRES_ENTREE_MAX: usize = 4096;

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

/// Ce qui clôt une ligne tapée, comme dans le détecteur : Entrée (CR ou LF),
/// Ctrl+C (abandon), Ctrl+D (fin de saisie).
const FINS_DE_LIGNE: [char; 4] = ['\r', '\n', '\x03', '\x04'];

/// Un `in` qui clôt une ligne (ou plusieurs : collage).
fn porte_une_entree(data: &str) -> bool {
    data.contains(FINS_DE_LIGNE)
}

/// Une plage rapportée aux `in` relus : les rangs qu'elle touche, le texte
/// qu'elle couvre, découpé en lignes éditées, et les événements où son écho
/// a pu paraître.
struct Secret {
    rangs: Range<usize>,
    textes: Vec<Zeroizing<String>>,
    zone: Range<usize>,
    /// Entre le début du secret et la fin de sa ligne, une frappe hors de la
    /// liste blanche ([`texte_inconnu`]) : le texte affiché ne se déduit pas
    /// des frappes.
    inconnu: bool,
}

impl Secret {
    /// Un `in` de la plage tombe dans les événements `evenements`.
    fn tape_dans(&self, entrees: &[Entree<'_>], evenements: &Range<usize>) -> bool {
        self.rangs
            .clone()
            .any(|r| evenements.contains(&entrees[r].indice))
    }

    /// `texte` finit par le texte de la plage.
    fn termine(&self, texte: &str) -> bool {
        let texte = texte.trim_end();
        self.textes.iter().any(|s| texte.ends_with(s.as_str()))
    }
}

/// Les `in` que la plage touche et les octets qu'elle couvre. `None` si son
/// premier `in` n'a pas été relu (parti avec la fin du journal) : rien ne
/// reste à cacher. Fermé par défaut : une plage vide ou inversée touche au
/// moins son premier `in`, une plage qui déborde des frappes relues touche
/// tout ce qui suit.
fn couvrir(
    plage: &PlageSecrete,
    entrees: &[Entree<'_>],
    evenements: &[Evenement],
) -> Option<Secret> {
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
    // Le texte affiché se juge jusqu'à l'Entrée : la plage s'arrête à la
    // dernière frappe imprimable, et un effacement tapé ensuite (`8135 ⌫`)
    // change ce que l'écran montre (relecture adverse du tour 2, A1).
    let ligne = jusqu_a_l_entree(entrees, debut, de, jusqu_a);
    let mut textes = textes_edites(&octets);
    for t in textes_edites(&ligne) {
        if !textes.iter().any(|d| d.as_str() == t.as_str()) {
            textes.push(t);
        }
    }
    let rangs = debut..fin;
    Some(Secret {
        zone: zone_d_echo(evenements, entrees, &rangs),
        rangs,
        textes,
        inconnu: texte_inconnu(&ligne),
    })
}

/// Les octets tapés depuis le début d'une plage (`de`, compté depuis l'`in`
/// de rang `debut`) jusqu'à la fin de sa ligne comprise : la première Entrée,
/// Ctrl+C ou Ctrl+D qui n'est pas avant sa fin (`jusqu_a`), au plus
/// [`JUSQU_A_L_ENTREE_MAX`] octets.
fn jusqu_a_l_entree(
    entrees: &[Entree<'_>],
    debut: usize,
    de: u64,
    jusqu_a: u64,
) -> Zeroizing<Vec<u8>> {
    let mut ligne = Zeroizing::new(Vec::new());
    let mut cumul = 0u64;
    for e in entrees.iter().skip(debut) {
        let octets = e.data.as_bytes();
        let avant = cumul;
        cumul += octets.len() as u64;
        if cumul <= de {
            continue;
        }
        let premier = usize::try_from(de.saturating_sub(avant)).unwrap_or(0);
        for (k, &b) in octets.iter().enumerate().skip(premier) {
            ligne.push(b);
            let position = avant + k as u64;
            // Ctrl+C et Ctrl+D aussi (relecture adverse du tour 3, D1) : une
            // invite abandonnée avalait sinon la ligne suivante, et `uptime`
            // devenait le texte d'un secret.
            if matches!(b, b'\r' | b'\n' | 0x03 | 0x04) && position + 1 >= jusqu_a {
                return ligne;
            }
            if ligne.len() >= JUSQU_A_L_ENTREE_MAX {
                return ligne;
            }
        }
    }
    ligne
}

/// Le texte affiché d'une ligne tapée est-il **inconnu** ? Il n'est connu,
/// donc déductible des frappes, que si la ligne n'est faite que de
/// caractères imprimables, de Retour arrière (`^H`, DEL), de Ctrl+U et
/// Ctrl+W, des marques de collage entre crochets (`ESC[200~`, `ESC[201~`),
/// et de sa fin (Entrée, Ctrl+C, Ctrl+D) en dernier. Tout autre octet de
/// contrôle ou séquence d'échappement la rend inconnue.
///
/// Une liste blanche, et non la liste des touches qui déplacent le curseur :
/// readline en a bien d'autres qui changent l'affichage sans que le texte
/// calculé ne suive (Ctrl+T transpose, Ctrl+Y recolle, Alt+⌫ efface un mot,
/// ↑ rappelle l'historique, Tab complète, Ctrl+K coupe, `ESC d/t/u/l/c/y`),
/// et chacune laissait passer un code (relecture adverse du tour 3).
fn texte_inconnu(octets: &[u8]) -> bool {
    let texte = Zeroizing::new(String::from_utf8_lossy(octets).into_owned());
    let mut reste: &str = &texte;
    while let Some(c) = reste.chars().next() {
        if let Some(apres) = reste
            .strip_prefix("\x1b[200~")
            .or_else(|| reste.strip_prefix("\x1b[201~"))
        {
            reste = apres;
            continue;
        }
        reste = &reste[c.len_utf8()..];
        match c {
            '\x08' | '\x7f' | '\x15' | '\x17' => {}
            '\r' | '\n' | '\x03' | '\x04' => return !reste.is_empty(),
            c if c.is_control() => return true,
            _ => {}
        }
    }
    false
}

/// Les événements où l'écho d'une saisie (les `in` de rangs `rangs`) a pu
/// paraître : de son premier `in` jusqu'à la sortie qui clôt la première
/// ligne affichée non vide après son Entrée, cherchée dans les
/// [`APRES_ENTREE_MAX`] premiers octets de sortie ; faute d'Entrée ou de
/// ligne trouvée, jusqu'à la fin du journal.
fn zone_d_echo(
    evenements: &[Evenement],
    entrees: &[Entree<'_>],
    rangs: &Range<usize>,
) -> Range<usize> {
    let debut = entrees[rangs.start].indice;
    let dernier = rangs.end - 1;
    let entree = entrees[dernier..]
        .iter()
        .find(|e| porte_une_entree(e.data))
        .map(|e| e.indice);
    let depart = entree.unwrap_or(entrees[dernier].indice);
    let mut texte = Zeroizing::new(String::new());
    // Pour chaque `out` lu : l'octet de `texte` où il finit, et sa place.
    let mut bornes: Vec<(usize, usize)> = Vec::new();
    // Sans ligne trouvée (pas d'Entrée, borne de recherche atteinte), la
    // zone court jusqu'à la fin du journal : l'écho a pu se clore plus loin.
    let mut fin = evenements.len();
    for (k, e) in evenements.iter().enumerate().skip(depart + 1) {
        if let Evenement::Out { data, .. } = e {
            texte.push_str(data);
            bornes.push((texte.len(), k));
            if texte.len() >= APRES_ENTREE_MAX {
                break;
            }
        }
    }
    if entree.is_some() {
        // Sans l'intégration du shell : un `D` ou un `A` n'arrête pas la
        // recherche, seule une ligne non vide le fait.
        let mut ecran = Ecran::default();
        if let Some(octet) = ecran.avaler(&texte, true) {
            if let Some(&(_, k)) = bornes.iter().find(|(f, _)| *f >= octet) {
                fin = k + 1;
            }
        }
    }
    debut..fin.max(debut + 1)
}

/// Une sortie peut-elle montrer l'écho d'un secret au texte inconnu ? Sa
/// fenêtre croise la zone d'écho, et une ligne s'y clôt : un `out` commun
/// porte un retour à la ligne, ou un marqueur OSC 133 (qui fait garder la
/// ligne en cours). Sans cela, l'écho reste sur la dernière ligne inachevée,
/// que le rendu écarte : la commande précédente, dont la sortie court
/// jusqu'à l'Entrée de la ligne du secret, n'a pas à partir (relecture du
/// tour 3). La zone court jusqu'à la fin du journal quand elle n'a pas trouvé
/// la ligne de l'écho : toute clôture qui suit le secret y est.
fn peut_montrer(s: &Secret, fenetre: &Range<usize>, evenements: &[Evenement]) -> bool {
    let commun = s.zone.start.max(fenetre.start)..s.zone.end.min(fenetre.end);
    evenements.get(commun).unwrap_or_default().iter().any(|e| {
        matches!(e, Evenement::Out { data, .. }
                if data.contains(['\n', '\u{9d}']) || data.contains("\x1b]133"))
    })
}

/// Le texte d'une saisie tel qu'il a été tapé : touches de xterm.js avalées
/// exactement comme le détecteur (`longueur_sequence_entree` : CSI de
/// paramètres `0-9;` et de finale de touche, SS3 des flèches en mode
/// application), un ESC d'une autre forme ignoré seul et la suite comptée
/// comme tapée (Alt+touche, Alt+[ suivi de chiffres) ; Retour arrière,
/// Ctrl+U et Ctrl+W appliqués ; une entrée par ligne (collage de plusieurs
/// lignes), espaces de bord retirés, lignes vides écartées.
pub(super) fn textes_edites(octets: &[u8]) -> Vec<Zeroizing<String>> {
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
    let mut i = 0;
    while i < texte.len() {
        if texte.as_bytes()[i] == 0x1b {
            // Une touche de xterm.js est avalée entière ; tout autre ESC est
            // ignoré seul (la longueur est faite d'octets ASCII : `i` reste
            // sur une frontière de caractère).
            i += longueur_sequence_entree(&texte.as_bytes()[i..]).unwrap_or(1);
            continue;
        }
        let Some(c) = texte.get(i..).and_then(|r| r.chars().next()) else {
            break;
        };
        i += c.len_utf8();
        match c {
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
    /// Rangs des `in` de ses frappes (voir « Ligne d'une `cmd` »).
    frappes: Range<usize>,
    /// Toutes les lignes candidates dont le texte la termine, quelle que soit
    /// leur longueur : chacune est vérifiée.
    semblables: Vec<Range<usize>>,
    /// Premier événement de ses frappes (la `cmd` elle-même, faute de
    /// frappes) : le début de la fenêtre où une perte la touche.
    debut_frappes: usize,
    /// L'événement après lequel commence sa sortie : son Entrée.
    ancre: usize,
}

/// Les plages enregistrées ∪ recalculées, rangées, sans doublon.
fn plages_unies(evenements: &[Evenement]) -> Vec<PlageSecrete> {
    let mut plages: Vec<PlageSecrete> = plages_enregistrees(evenements)
        .chain(plages_recalculees(evenements))
        .collect();
    plages.sort_by_key(|p| (p.from_seq, p.from_byte, p.to_byte, rang_origine(p.origine)));
    plages.dedup();
    plages
}

/// Les `in` de la session, à leur rang.
fn entrees_relues(evenements: &[Evenement]) -> Vec<Entree<'_>> {
    evenements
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
        .collect()
}

/// La session `session` mise en étapes (voir le module).
#[must_use]
pub fn etapes(session: &SessionLue) -> SessionEtapes {
    let evenements = &session.evenements;
    let plages = plages_unies(evenements);
    let entrees = entrees_relues(evenements);
    let secrets: Vec<Secret> = plages
        .iter()
        .filter_map(|p| couvrir(p, &entrees, evenements))
        .collect();
    let mut touche = vec![false; entrees.len()];
    for s in &secrets {
        touche[s.rangs.clone()].fill(true);
    }
    let colle = rangs_de_collage(&entrees);
    let pertes: Vec<usize> = evenements
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Evenement::Note { text, .. } if est_une_perte(text)))
        .map(|(i, _)| i)
        .collect();

    let brouillons = brouillons(evenements, &entrees);
    let machine = if session.resume.alias.is_empty() {
        format!("{}@{}", session.resume.utilisateur, session.resume.hote)
    } else {
        session.resume.alias.clone()
    };
    // Pour chaque commande : sa place, son ancre et le début de ses frappes.
    let cmds: Vec<(usize, usize, usize)> = brouillons
        .iter()
        .filter_map(|b| b.cmd.as_ref().map(|c| (b.indice, c.ancre, c.debut_frappes)))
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
        let suivante = cmds.get(rang_cmd + 1);
        let fin = suivante.map_or(evenements.len(), |&(_, ancre, _)| ancre);
        let fenetre = c.ancre + 1..fin.max(c.ancre + 1);
        // Règle 3, commande : depuis le début de la ligne de la commande
        // précédente (son Entrée ne suffit pas : sa `cmd` peut être notée
        // après l'Entrée d'une saisie qui la suit).
        let depuis = rang_cmd
            .checked_sub(1)
            .map_or(0, |r| cmds[r].2)
            .min(b.indice);
        let tape_avant = depuis..b.indice;
        // Depuis l'Entrée de la commande précédente : ce qui a été tapé juste
        // avant elle (l'ancre et non la `cmd`, qui peut être notée après les
        // frappes qui la suivent : relecture adverse du tour 3, B5).
        let juste_avant = rang_cmd
            .checked_sub(1)
            .map_or(0, |r| cmds[r].1 + 1)
            .min(b.indice)..b.indice;
        rang_cmd += 1;
        let sortie = rendre_sortie(evenements.get(fenetre.clone()).unwrap_or_default());
        // Ses frappes, et toute ligne candidate qui la termine aussi (deux
        // lignes identiques : seule la plus récente fait ses frappes, mais
        // si l'autre touche un secret, la commande part).
        let mut retiree = touche[c.frappes.clone()].contains(&true)
            || c.semblables
                .iter()
                .any(|r| touche[r.clone()].contains(&true));
        // Règle 3 : la commande, ou une ligne de sortie où son écho a pu
        // paraître, finit par un secret.
        // Un secret dont le texte affiché est inconnu (ligne éditée au
        // curseur) : on ne sait pas ce qu'il faut chercher, la commande tapée
        // avant lui et toute sortie qui croise sa zone d'écho sont retirées.
        retiree |= secrets.iter().any(|s| {
            let zone_croisee = s.zone.start < fenetre.end && fenetre.start < s.zone.end;
            (s.tape_dans(&entrees, &tape_avant) && s.termine(&c.ligne))
                || (s.inconnu && s.tape_dans(&entrees, &juste_avant))
                || (s.inconnu && peut_montrer(s, &fenetre, evenements))
                || (zone_croisee && sortie.iter().any(|l| s.termine(l)))
        });
        // Règle 4 : une perte entre le début de la ligne et la commande
        // suivante.
        let jusqu_a = suivante.map_or(evenements.len(), |&(indice, _, _)| indice);
        retiree |= pertes
            .iter()
            .any(|&p| (c.debut_frappes..jusqu_a).contains(&p));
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

/// Lignes candidates d'une `cmd`, les plus récentes avant elle : de quoi
/// retrouver la sienne quand plusieurs `cmd` arrivent en retard, sans aller
/// la chercher dans toute la session.
const LIGNES_CANDIDATES: usize = 16;
/// Longueur (en caractères) en dessous de laquelle une ligne qui termine une
/// commande ne suffit pas à la désigner.
const LIGNE_SUFFISANTE: usize = 2;
/// Octets lus après le début d'un secret pour trouver son Entrée.
const JUSQU_A_L_ENTREE_MAX: usize = 64 * 1024;

/// Une Entrée : le rang de l'`in` qui la porte, et l'octet qui suit son
/// dernier retour à la ligne (ce qui vient après est déjà la ligne suivante,
/// tapée d'avance).
#[derive(Clone, Copy)]
struct Retour {
    rang: usize,
    apres: usize,
}

/// Une ligne tapée : les rangs de ses `in` et son texte édité (une entrée
/// par ligne d'un collage).
struct Ligne {
    rangs: Range<usize>,
    textes: Vec<Zeroizing<String>>,
}

/// Les lignes tapées, dans l'ordre de leur Entrée. Une ligne commence après
/// la dernière Entrée de l'`in` qui clôt la précédente : ce qui suit cette
/// Entrée dans le même `in` (une ligne tapée d'avance) en fait partie, la
/// seule fin d'un collage entre crochets (`ESC[201~`) non.
fn lignes(entrees: &[Entree<'_>]) -> Vec<Ligne> {
    let mut v = Vec::new();
    let mut precedente: Option<Retour> = None;
    for (rang, e) in entrees.iter().enumerate() {
        let Some(fin_de_ligne) = e.data.rfind(FINS_DE_LIGNE) else {
            continue;
        };
        let derniere = Retour {
            rang,
            apres: fin_de_ligne + 1,
        };
        let mut octets = Zeroizing::new(Vec::new());
        let mut debut = precedente.map_or(0, |p| p.rang + 1);
        if let Some(p) = precedente {
            let reste = &entrees[p.rang].data.as_bytes()[p.apres..];
            if !textes_edites(reste).is_empty() {
                octets.extend_from_slice(reste);
                debut = p.rang;
            }
        }
        for e in &entrees[precedente.map_or(0, |p| p.rang + 1)..rang] {
            octets.extend_from_slice(e.data.as_bytes());
        }
        octets.extend_from_slice(&e.data.as_bytes()[..derniere.apres]);
        v.push(Ligne {
            rangs: debut..rang + 1,
            textes: textes_edites(&octets),
        });
        precedente = Some(derniere);
    }
    v
}

/// Les étapes dans l'ordre, avec leurs frappes, leur ancre et leur code.
fn brouillons(evenements: &[Evenement], entrees: &[Entree<'_>]) -> Vec<Brouillon> {
    let lignes = lignes(entrees);
    let mut v: Vec<Brouillon> = Vec::new();
    let mut seq = 0usize;
    // Lignes closes avant l'événement courant.
    let mut closes = 0usize;
    // Rang du premier `in` après la `cmd` précédente.
    let mut apres_cmd = 0usize;
    // Fin (exclue) des frappes de la commande précédente.
    let mut fin_precedente = 0usize;
    let mut frappes_precedentes = 0..0;
    let mut derniere_entree: Option<usize> = None;
    // L'étape (commande) qui attend encore son code.
    let mut sans_code: Option<usize> = None;
    for (i, e) in evenements.iter().enumerate() {
        match e {
            Evenement::In { data, .. } => {
                if porte_une_entree(data) {
                    derniere_entree = Some(i);
                    closes += 1;
                }
                seq += 1;
            }
            Evenement::Cmd { t, line, cwd } => {
                let commande = line.trim_end();
                let candidates = &lignes[closes.saturating_sub(LIGNES_CANDIDATES)..closes];
                // Sa ligne : la plus récente dont le texte édité la termine,
                // si ce texte a au moins deux caractères (un leurre d'un
                // caractère, `3` ou `y`, termine presque tout). Avec elle,
                // tout ce qui a été tapé ensuite avant la `cmd` (lignes et
                // frappes encore ouvertes) : fermé par défaut.
                let la_termine =
                    |l: &Ligne| l.textes.iter().any(|t| commande.ends_with(t.as_str()));
                let semblables: Vec<Range<usize>> = candidates
                    .iter()
                    .filter(|l| la_termine(l))
                    .map(|l| l.rangs.clone())
                    .collect();
                let sienne = candidates.iter().rposition(la_termine).filter(|&k| {
                    candidates[k].textes.iter().any(|t| {
                        t.chars().count() >= LIGNE_SUFFISANTE && commande.ends_with(t.as_str())
                    })
                });
                let mut frappes = match sienne {
                    Some(k) => candidates[k].rangs.start..seq,
                    // Aucune (ligne rappelée de l'historique, complétée par
                    // Tab, éditée au curseur, leurre trop court, frappes
                    // perdues) : tout ce qui suit la commande précédente,
                    // dernière ligne comprise.
                    None => {
                        candidates
                            .last()
                            .map_or(seq, |l| l.rangs.start)
                            .min(fin_precedente)
                            .min(apres_cmd)..seq
                    }
                };
                if frappes.is_empty() {
                    frappes = frappes_precedentes.clone();
                }
                frappes_precedentes = frappes.clone();
                fin_precedente = frappes.end.max(fin_precedente.min(frappes.start));
                apres_cmd = seq;
                let debut_frappes = entrees.get(frappes.start).map_or(i, |e| e.indice.min(i));
                sans_code = Some(v.len());
                v.push(Brouillon {
                    indice: i,
                    t: *t,
                    cmd: Some(BrouillonCmd {
                        ligne: line.clone(),
                        cwd: cwd.clone(),
                        frappes,
                        semblables,
                        debut_frappes,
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
    ecran.osc133 = true;
    ecran.avaler(&texte, false);
    ecran.finir()
}

/// Un curseur sur un texte, qui sait à quel octet il en est (la zone d'écho
/// s'arrête à un octet précis de la sortie).
struct Curseur<'a> {
    texte: &'a str,
    pos: usize,
}

impl<'a> Curseur<'a> {
    fn new(texte: &'a str) -> Self {
        Self { texte, pos: 0 }
    }

    fn voir(&self) -> Option<char> {
        self.texte.get(self.pos..)?.chars().next()
    }

    fn prendre(&mut self) -> Option<char> {
        let c = self.voir()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn prendre_si(&mut self, f: impl FnOnce(char) -> bool) -> Option<char> {
        let c = self.voir()?;
        if !f(c) {
            return None;
        }
        self.pos += c.len_utf8();
        Some(c)
    }
}

/// Le contenu d'une chaîne OSC, DCS, APC, PM ou SOS, jusqu'à son terminateur
/// (BEL, `ESC \`, ST), interrompue comme dans xterm.js par un autre ESC, CAN
/// ou SUB. Seul le début est rendu (de quoi reconnaître `133;X`), avec l'ESC
/// qui l'a interrompue s'il n'était pas suivi de `\` : il ouvre la séquence
/// suivante, que l'appelant doit traiter.
fn chaine(it: &mut Curseur<'_>) -> (String, Option<char>) {
    let mut garde = String::new();
    while let Some(c) = it.prendre() {
        match c {
            '\x07' | '\u{9c}' | '\x18' | '\x1a' => break,
            '\x1b' => {
                if it.prendre_si(|n| n == '\\').is_none() {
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
/// les lignes closes, effacées à la libération (la zone d'écho y rend le
/// texte d'un secret).
#[derive(Default)]
struct Ecran {
    lignes: Vec<String>,
    ligne: Vec<char>,
    col: usize,
    /// Les marqueurs OSC 133 bornent la sortie (rendu d'une étape ; pas pour
    /// la recherche d'un écho).
    osc133: bool,
    /// Fin de la commande vue (OSC 133 `D`, `A` ou `B`) : la suite est
    /// l'invite suivante.
    arrete: bool,
}

impl Drop for Ecran {
    fn drop(&mut self) {
        self.lignes.zeroize();
        self.ligne.zeroize();
    }
}

impl Ecran {
    /// Passe `texte` à l'écran. Avec `premiere_ligne`, s'arrête à la première
    /// ligne close non vide et rend l'octet qui suit son retour à la ligne.
    fn avaler(&mut self, texte: &str, premiere_ligne: bool) -> Option<usize> {
        let mut it = Curseur::new(texte);
        // Un ESC qui a interrompu une chaîne : il ouvre la séquence suivante.
        let mut repris: Option<char> = None;
        while let Some(c) = repris.take().or_else(|| it.prendre()) {
            if self.arrete {
                break;
            }
            match c {
                '\x1b' => match it.voir() {
                    Some('[') => {
                        it.prendre();
                        self.csi(&mut it);
                    }
                    Some(']') => {
                        it.prendre();
                        let (contenu, interrompue) = chaine(&mut it);
                        self.osc(&contenu);
                        repris = interrompue;
                    }
                    Some('P' | '_' | '^' | 'X') => {
                        it.prendre();
                        repris = chaine(&mut it).1;
                    }
                    Some(_) => {
                        // ESC, intermédiaires (`ESC ( B`), puis la finale.
                        while it.prendre_si(|n| ('\x20'..='\x2f').contains(&n)).is_some() {}
                        it.prendre_si(|n| ('\x30'..='\x7e').contains(&n));
                    }
                    None => {}
                },
                '\u{9b}' => self.csi(&mut it),
                '\u{9d}' => {
                    let (contenu, interrompue) = chaine(&mut it);
                    self.osc(&contenu);
                    repris = interrompue;
                }
                '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => repris = chaine(&mut it).1,
                '\r' => self.col = 0,
                '\n' => {
                    self.saut();
                    if premiere_ligne && self.lignes.last().is_some_and(|l| !l.is_empty()) {
                        return Some(it.pos);
                    }
                }
                '\x08' => self.col = self.col.saturating_sub(1),
                '\t' => self.col = ((self.col / 8 + 1) * 8).min(COLONNE_MAX),
                c if c.is_control() => {}
                c => self.ecrire(c),
            }
        }
        None
    }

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
    fn csi(&mut self, it: &mut Curseur<'_>) {
        let mut prive = false;
        let mut n: Option<usize> = None;
        let mut autre_parametre = false;
        let finale = loop {
            let Some(c) = it.voir() else {
                return;
            };
            match c {
                '0'..='9' if !autre_parametre => {
                    it.prendre();
                    let chiffre = c as usize - '0' as usize;
                    n = Some(
                        n.unwrap_or(0)
                            .saturating_mul(10)
                            .saturating_add(chiffre)
                            .min(COLONNE_MAX),
                    );
                }
                '0'..='9' | ':' | '\x20'..='\x2f' => {
                    it.prendre();
                }
                ';' => {
                    it.prendre();
                    autre_parametre = true;
                }
                '<' | '=' | '>' | '?' => {
                    it.prendre();
                    prive = true;
                }
                '\x40'..='\x7e' => {
                    it.prendre();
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
    /// changent quelque chose, et seulement au rendu d'une étape. `C` : la
    /// commande part, la sortie commence ici (ce qui précède est le redessin
    /// de la ligne par le shell). `D`, `A` ou `B` : elle est finie.
    fn osc(&mut self, contenu: &str) {
        if !self.osc133 {
            return;
        }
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
        let mut lignes = std::mem::take(&mut self.lignes);
        while lignes.last().is_some_and(String::is_empty) {
            lignes.pop();
        }
        let vides = lignes.iter().take_while(|l| l.is_empty()).count();
        lignes.drain(..vides);
        lignes
    }
}
