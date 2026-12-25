//! Le modèle d'étapes d'une session : ce que les documents (procédure, compte
//! rendu, audit) racontent, tiré des événements relus, et les plages
//! secrètes **recalculées**.
//!
//! # Fermé par défaut
//!
//! C'est le cœur de sécurité de la génération : aucun mot de passe ne doit
//! atteindre la procédure ni le compte rendu. Le modèle garde tout en clair
//! (l'audit en a besoin) et **marque** ce qui ne doit pas sortir ailleurs,
//! par `retiree_secret` ; le nettoyage ne reprend jamais une étape
//! marquée. Une étape est marquée quand :
//!
//! 1. sa **ligne** touche une plage secrète, enregistrée (`secret` du
//!    journal) ou recalculée (rejeu de [`DetecteurSecrets`] puis `fin()`).
//!    Le rejeu rattrape un verdict différé jamais écrit (plantage, arrêt
//!    dépassé, disque plein) ;
//! 2. sa commande, sa sortie ou son titre **montre le texte** d'un secret de
//!    4 caractères au moins, où qu'il ait été tapé (un mot de passe tapé avec
//!    écho, puis réaffiché par `history`) ;
//! 3. quelle que soit la longueur du secret : sa **commande finit par** un
//!    secret tapé depuis le début de la ligne de la commande précédente (le
//!    front note une `cmd` pour une ligne tapée avec écho à une invite :
//!    `813` après `PIN: `), ou une ligne de sa **sortie finit par** un secret
//!    dont l'écho a pu y paraître (voir « Zone d'écho »). « Finit par »
//!    accepte l'écho d'une touche de contrôle derrière le secret, espaces
//!    entre eux permis (`PIN: 813^C`, `PIN: 813 ^C`, saisie abandonnée) ;
//! 4. le texte affiché d'un secret est **inconnu** (sa ligne contient, de son
//!    début à sa fin, autre chose que des caractères imprimables, Retour
//!    arrière, Ctrl+U, Ctrl+W et les marques de collage : liste blanche, voir
//!    `texte_inconnu` ; ou elle a été lue tronquée, sans sa fin) et la
//!    commande a été notée juste après lui (depuis l'Entrée de la ligne
//!    rapprochée de la commande précédente, la plus ancienne de celles qui
//!    la terminent), ou sa sortie croise la zone
//!    d'écho du secret et une ligne s'y clôt (dans le rendu de la sortie,
//!    marqueurs coupés entre deux `out` compris) ;
//! 5. une **perte d'événements** (« N events lost ») est notée entre le début
//!    de sa ligne et la commande suivante : la note arrive au vidage, après
//!    ce qui a été perdu, et ce qui manque ne se juge plus.
//!
//! Le texte d'un secret est jugé sur ses octets **et** sur toute sa ligne
//! jusqu'à sa fin (Entrée, Ctrl+C, Ctrl+D sur une ligne vide), effacements
//! appliqués : la plage s'arrête à la dernière frappe imprimable, et
//! `8135 ⌫` affiche `813`.
//!
//! **Retraits volontairement excessifs** (fermé par défaut) :
//! - un secret d'un caractère (`y` tapé sans écho) retire les commandes
//!   notées ensuite qui finissent par lui (`python3 app.py`), par la règle 3
//!   sur la commande ;
//! - un secret au texte inconnu suivi d'une sortie sans retour à la ligne sur
//!   plus de 4 Kio (appli plein écran) : sa zone d'écho court jusqu'à la fin
//!   du journal, et toutes les étapes suivantes partent ;
//! - un secret au texte inconnu retire la commande notée juste après lui, même
//!   quand c'est la suivante tapée au shell : la ligne du code n'a pas
//!   forcément de `cmd`, et l'on ne sait pas laquelle est la sienne.
//!
//! **Saisie retirée du journal.** Depuis la retenue des frappes
//! ([`super::super::retenue`]), le texte d'une saisie repérée n'est plus
//! écrit : son `secret` porte `removed` et ses octets sont du remplissage.
//! Une plage, enregistrée ou recalculée, qui touche une saisie retirée n'a
//! donc **aucun texte** : les règles 2 et 3, qui le cherchent, ne valent que
//! pour les journaux qui le gardaient. Ce qu'elles protégeaient se juge en
//! deux temps :
//!
//! - **à l'écriture**, texte en main, juste avant le retrait
//!   ([`saisie_montree`]) : l'écran a-t-il montré la saisie dans sa zone
//!   d'écho ? Quand le texte est connu, la zone close, et qu'aucune ligne
//!   affichée n'y finit par lui ni ne le contient, le `secret` porte
//!   `not_shown`, et la plage n'est pas tenue pour inconnue. Reste une
//!   précaution : la commande notée juste après elle ne reste que si elle
//!   est exactement une ligne tapée, relue en clair (elle pourrait sinon
//!   être la saisie elle-même, relevée à l'écran par l'interface) ;
//! - **sans `not_shown`** (saisie montrée, texte inconnu, zone jamais close,
//!   session coupée avant le jugement, plage recalculée qui ne coïncide pas
//!   avec celle du journal) : la plage est jugée comme un secret au texte
//!   inconnu (règle 4, fermé par défaut).
//!
//! Ce que le serveur réaffiche **plus tard**, hors de la zone d'écho
//! (`history`, un `cat`), n'est plus reconnu comme le texte d'un secret tapé :
//! seul le masquage des sorties s'y applique. Des frappes restées sans leur
//! texte (session coupée avant le verdict) se relisent comme une saisie
//! retirée, sans `not_shown`. Le rejeu du détecteur passe sur le remplissage
//! comme sur des frappes : il retrouve les mêmes lignes, et ne peut que
//! marquer davantage.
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
//! Celle d'`avash-ui::journal_session` (« Numérotation des secrets ») :
//! `from_seq` est le rang de l'événement `in` parmi les `in` du fichier, depuis
//! 0 ; `out`, `cmd`, `secret` et le reste ne comptent pas. Le rejeu passe
//! chaque `in` au détecteur sous ce rang, et chaque `out`, dans l'ordre du
//! fichier : c'est l'ordre de la file de l'onglet, tenue sous un seul verrou,
//! donc un ordre total (l'heure `t`, à la milliseconde, n'a pas à départager).
//! Un `in` jeté sur le vif faute de place n'a été ni compté ni montré au
//! détecteur : absent du fichier, il ne décale rien. Un `out` jeté, lui, a été
//! montré au détecteur mais manque au rejeu : un écho manquant ne peut que
//! faire marquer davantage.
//!
//! # Étapes
//!
//! Une étape par `cmd` et par `marker`, dans l'ordre du fichier.
//!
//! - **Ligne d'une `cmd`** : une ligne est faite des `in` entre deux fins
//!   de ligne (un `in` qui porte `\r`, `\n`, Ctrl+C, ou Ctrl+D sur une ligne
//!   vide : ailleurs readline efface vers l'avant, voir
//!   `marquer_fins_de_ligne`). Le front note la `cmd` une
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
//!   suivante. Un `exit` noté juste avant une `cmd` (rien d'autre entre
//!   eux qu'un `secret`, un `resize` ou une note), quand aucune commande
//!   n'attend de code, est celui de cette `cmd` : les journaux écrits avant
//!   que le front ne remette ses notes dans l'ordre ont cette forme.
//! - **Sortie** : les `out` entre l'Entrée de la commande (le dernier `in`
//!   de ses frappes qui porte un retour chariot ; à défaut la `cmd`
//!   elle-même) et l'Entrée de la commande suivante. L'Entrée plutôt que la
//!   `cmd` : le front note la `cmd` après avoir lu l'écho, souvent après la
//!   sortie d'une commande brève, qui serait sinon tombée dans l'étape
//!   précédente. Avec l'intégration du shell (OSC 133), la sortie va de `C`
//!   à `D` (ou au premier `A`/`B`) ; sans elle, la dernière ligne
//!   inachevée, l'invite suivante et l'écho de la commande suivante, est
//!   écartée. Quand le lancement de la commande (son `C` et sa fin, voir
//!   [`super::lancements`]) ne tombe pas dans cette fenêtre, la sortie
//!   montrée est celle du lancement, à l'octet près : c'est le cas d'une
//!   commande tapée en avance, et de celle pendant laquelle on l'a tapée.
//!   Un shell qui dit la fin des commandes sans leur début (`D` sans `C` :
//!   bash avant 4.4, dont celui de macOS) n'a pas de lancement : pour ces
//!   commandes-là, la ligne qu'il réaffiche en les prenant en tient lieu
//!   ([`Lances::sans_debut`]), et la fin qui la suit porte leur code.
//!   L'écho brut des lignes tapées en avance, devenues
//!   depuis des commandes, en est retiré. Les deux fenêtres sont alors
//!   jugées pour les secrets : la seconde ne peut que marquer davantage.
//! - **Ligne écartée** : une ligne tapée précédée d'une espace (le moyen
//!   documenté de passer une commande sans trace), hors écran alterné. Rien
//!   de ce qu'elle montre n'entre dans une étape : la fenêtre de la commande
//!   d'avant s'arrête à sa première frappe, son lancement n'est donné à
//!   aucune `cmd`, et son écho est retiré du lancement pendant lequel elle a
//!   été tapée (voir [`Ecartee`]).
//! - **Sans relevé** : un lancement resté sans `cmd`, hors écran alterné,
//!   après une ligne tapée qui ne commence pas par une espace, est une
//!   commande que le front n'a pas su relever. Elle est comptée
//!   (`sans_releve`) et le document le dit, sans rien en montrer.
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
//! ici.

use super::super::export_asciicast::est_une_perte;
use super::super::retenue::REMPLISSAGE;
use super::super::secrets_terminal::{
    est_signalement_de_focus, longueur_reponse_terminal, longueur_sequence_entree,
    DetecteurSecrets, PlageSecrete, SuiviEcranAlterne,
};
use super::super::{Evenement, OrigineSecret};
use super::couleurs::{a_du_style, Style};
use super::lancements::{attribuer, lancements, marques, Lancement, Marque, Reperes};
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
/// Espaces de comblement permis au-delà des octets reçus : un déplacement
/// du curseur (`CSI 4096 G`, 9 octets) comble la ligne d'espaces jusqu'à sa
/// colonne. Sans borne commune, une sortie distante qui le répète à chaque
/// ligne ferait rendre 450 fois ce qu'elle envoie. Au-delà, le curseur
/// reste au bout de la ligne : le texte n'est pas perdu, seulement décalé.
const COMBLEMENT_MIN: usize = COLONNE_MAX;

/// Au-delà, ce qui suit la fin d'une commande n'est pas une invite et la
/// commande suivante ([`apres_la_ligne`]).
const LIGNE_REAFFICHEE_MAX: usize = 2048;
/// Ce qu'on garde du contenu d'une chaîne OSC pour y reconnaître `133;X`.
const OSC_GARDE: usize = 16;
/// Paramètres lus au plus d'une séquence SGR : au-delà, elle est ignorée.
const PARAMETRES_SGR: usize = 16;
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
    /// Le style de chaque caractère de chaque ligne de `sortie` (option
    /// « Couleurs ») : vide quand aucun caractère n'a de style, sinon une
    /// entrée par ligne, un style par caractère ou aucun pour une ligne sans
    /// style.
    pub couleurs: Vec<Vec<Style>>,
    /// Une application plein écran (vim, less, top) a tourné : ce qu'elle a
    /// dessiné n'est pas dans `sortie`, le document le dit.
    pub plein_ecran: bool,
    pub repere: Option<String>,
    /// La commande vient d'un bloc de plusieurs lignes collé d'un coup.
    pub collage: bool,
    /// L'étape touche un secret : jamais dans la procédure ni le compte rendu.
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
    /// Le texte tapé de chaque plage qui tombe dans les `in` relus, dans
    /// l'ordre des plages : **pour l'audit seulement**, qui relève les
    /// secrets saisis tels qu'enregistrés (le mot de passe tapé à `sudo`
    /// n'est dans aucune étape). La procédure et le compte rendu ne le lisent
    /// jamais.
    pub saisies_secretes: Vec<SaisieSecrete>,
    /// Les commandes que le shell dit avoir lancées (OSC 133) et que le
    /// front n'a pas relevées : aucune étape ne les porte, le document dit
    /// combien, pour qu'une étape manquante se voie.
    pub sans_releve: usize,
}

/// Un secret tapé, en clair, effacé de la mémoire à la libération.
///
/// Calculé pour chaque session, quel que soit le document demandé : le
/// modèle ne connaît pas le profil, et la génération rend
/// plusieurs profils à partir des mêmes étapes. Ces octets sont déjà en
/// mémoire, en clair, dans les événements relus ; ils ne sortent que par
/// l'audit, et jamais par `Debug` (voir son implémentation).
#[derive(Clone, PartialEq, Eq)]
pub struct SaisieSecrete {
    /// L'heure de son premier `in`, en millisecondes depuis l'ouverture.
    pub t: u64,
    pub origine: OrigineSecret,
    /// Les octets de la plage tels qu'enregistrés (UTF-8 approché), touches
    /// de contrôle comprises : l'audit les montre bruts. Vide quand la saisie
    /// a été retirée du journal.
    pub texte: Zeroizing<String>,
    /// La saisie a été retirée du journal à l'écriture : il n'en reste que
    /// cette longueur, en octets. `None` : le journal garde son texte.
    pub retires: Option<u64>,
}

/// Le texte n'est jamais écrit : une trace, un `{:?}` dans un message
/// d'erreur ou une assertion ratée ne doivent pas montrer un mot de passe.
impl std::fmt::Debug for SaisieSecrete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaisieSecrete")
            .field("t", &self.t)
            .field("origine", &self.origine)
            .field(
                "texte",
                &format_args!("<{} octets masqués>", self.texte.len()),
            )
            .field("retires", &self.retires)
            .finish()
    }
}

/// Les plages que le détecteur trouve en rejouant les `in` et `out` de la
/// session dans l'ordre, avec la numérotation du module, puis `fin()`.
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
    /// Les octets de `data` qui closent une ligne ([`marquer_fins_de_ligne`]).
    fins: Vec<usize>,
    /// Le shell a annoncé une invite ou la fin d'une commande (OSC 133 `A`,
    /// `B` ou `D`), ou l'écran alterné a été pris ou rendu, depuis l'`in`
    /// précédent.
    apres_invite: bool,
    /// L'écran alterné (vim, less, tmux) est tenu quand cet `in` est tapé.
    dans_alterne: bool,
}

impl Entree<'_> {
    /// L'`in` clôt une ligne (ou plusieurs : collage).
    fn porte_une_entree(&self) -> bool {
        !self.fins.is_empty()
    }
}

/// Début de ligne au-delà duquel un Ctrl+D ne la trouve plus vide : de quoi
/// ne pas rejouer l'édition d'une ligne immense à chaque Ctrl+D.
const LIGNE_VIDE_MAX: usize = 4096;

/// Les fins de ligne de chaque `in`. Entrée (CR ou LF) et Ctrl+C (abandon)
/// closent toujours une ligne. Ctrl+D ne la clôt que si elle est **vide**
/// (fin de saisie) : sur une ligne qui porte du texte, readline efface le
/// caractère sous le curseur, et un terminal en mode canonique transmet la
/// ligne sans la finir. Le compter comme une fin couperait `mysql -pZx9 ⌃D
/// base` en deux lignes, et la commande `mysql -pZx9 base` resterait gardée.
/// Vide : rien que des touches de la
/// liste blanche, dont l'édition ne laisse aucun caractère, espaces compris.
/// Dans le doute (début de ligne trop long, touche hors de la liste), elle
/// n'est pas vide : la ligne continue, ce qui ne peut que marquer davantage.
///
/// Une invite du shell (OSC 133 `A`, `B`, `D`) clôt aussi la ligne en cours
/// quand elle porte du texte, sur le dernier octet de l'`in` qui la précède,
/// comme le fait le détecteur (`DetecteurSecrets`) : le
/// `q` qui quitte `top` appartient au programme fini, pas à la commande tapée
/// ensuite, qui partait sinon avec lui. L'écran alterné pris ou rendu
/// (`CSI ? 1049 h` et `l`, `1047`, `47`) clôt de même la ligne, comme le fait
/// le détecteur, qui juge l'écran alterné : le `q` qui quitte `less` n'est pas
/// le début de la commande suivante.
fn marquer_fins_de_ligne(entrees: &mut [Entree<'_>]) {
    let mut ligne = Zeroizing::new(Vec::new());
    for i in 0..entrees.len() {
        if entrees[i].apres_invite && i > 0 && !editer(&ligne, false).is_empty() {
            let precedente = &mut entrees[i - 1];
            if let Some(dernier) = precedente.data.len().checked_sub(1) {
                if precedente.fins.last() != Some(&dernier) {
                    precedente.fins.push(dernier);
                }
            }
            ligne.zeroize();
        }
        let e = &mut entrees[i];
        for (k, &b) in e.data.as_bytes().iter().enumerate() {
            let fin = match b {
                b'\r' | b'\n' | 0x03 => true,
                0x04 => {
                    ligne.len() <= LIGNE_VIDE_MAX
                        && !hors_liste_blanche(&ligne)
                        && editer(&ligne, false).is_empty()
                }
                _ => false,
            };
            if fin {
                e.fins.push(k);
                ligne.zeroize();
            } else if ligne.len() <= LIGNE_VIDE_MAX {
                ligne.push(b);
            }
        }
    }
}

/// Une plage rapportée aux `in` relus : les rangs qu'elle touche, le texte
/// qu'elle couvre, découpé en lignes éditées, et les événements où son écho
/// a pu paraître.
struct Secret {
    /// L'heure du premier `in` de la plage.
    t: u64,
    origine: OrigineSecret,
    /// Les octets de la plage, bruts (pour l'audit).
    brut: Zeroizing<String>,
    rangs: Range<usize>,
    textes: Vec<Zeroizing<String>>,
    zone: Range<usize>,
    /// Entre le début du secret et la fin de sa ligne, une frappe hors de la
    /// liste blanche ([`texte_inconnu`]) : le texte affiché ne se déduit pas
    /// des frappes.
    inconnu: bool,
    /// Toutes ses frappes ont été tapées dans l'écran alterné (voir
    /// `etapes`, règle 4).
    alterne: bool,
    /// La plage touche une saisie retirée du journal : sa longueur en octets.
    /// Elle n'a alors ni texte ni octets bruts, et son texte est inconnu.
    retires: Option<u64>,
}

impl Secret {
    /// Un `in` de la plage tombe dans les événements `evenements`.
    fn tape_dans(&self, entrees: &[Entree<'_>], evenements: &Range<usize>) -> bool {
        self.rangs
            .clone()
            .any(|r| evenements.contains(&entrees[r].indice))
    }

    /// `texte` finit par le texte de la plage, ou le montre suivi de l'écho
    /// d'une touche de contrôle (`PIN: 813^C`, `813^\\Quit (core dumped)`) :
    /// le terminal affiche `^C` derrière ce qui a été tapé quand on abandonne
    /// une saisie, et le texte ne finit alors plus la ligne.
    fn termine(&self, texte: &str) -> bool {
        let texte = texte.trim_end();
        self.textes
            .iter()
            .any(|s| texte.ends_with(s.as_str()) || suivi_d_un_controle(texte, s))
    }
}

/// `texte` montre `secret` suivi de l'écho d'un caractère de contrôle en
/// notation `^X` (ECHOCTL : `^@` à `^_`, et `^?`).
///
/// Des espaces peuvent les séparer : `8 1 3 espace ^C` s'affiche
/// `PIN: 813 ^C`. Chaque position est essayée, occurrences qui se
/// chevauchent comprises : `match_indices` ne verrait dans `12121^C` que le
/// `121` de tête.
fn suivi_d_un_controle(texte: &str, secret: &str) -> bool {
    !secret.is_empty()
        && texte.char_indices().any(|(i, _)| {
            texte[i..].strip_prefix(secret).is_some_and(|apres| {
                let mut apres = apres.trim_start().chars();
                apres.next() == Some('^')
                    && apres.next().is_some_and(|c| matches!(c, '@'..='_' | '?'))
            })
        })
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
    retirees: &Retirees,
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
    // change ce que l'écran montre.
    let (ligne, ligne_entiere) = jusqu_a_l_entree(entrees, debut, de, jusqu_a);
    let (avant, debut_entier) = debut_de_ligne(entrees, debut, de);
    let mut textes = textes_edites(&octets);
    for t in textes_edites(&ligne) {
        if !textes.iter().any(|d| d.as_str() == t.as_str()) {
            textes.push(t);
        }
    }
    let rangs = debut..fin;
    // Une saisie retirée n'a laissé que du remplissage : rien à chercher, rien
    // à montrer, et ce que l'écran a pu en afficher est inconnu.
    let longueur_retiree = retirees
        .touche(debut, de, jusqu_a)
        .then_some(octets.len() as u64);
    if longueur_retiree.is_some() {
        textes.clear();
        octets.zeroize();
        octets.clear();
    }
    Some(Secret {
        t: entrees[debut].t,
        origine: plage.origine,
        brut: Zeroizing::new(String::from_utf8_lossy(&octets).into_owned()),
        zone: zone_d_echo(evenements, entrees, &rangs),
        alterne: entrees[rangs.clone()].iter().all(|e| e.dans_alterne),
        rangs,
        textes,
        // Retirée : son texte est inconnu, sauf si l'écriture a vérifié que
        // l'écran ne l'a pas montrée (la plage exacte du `secret` écrit, pas
        // une plage recalculée qui la déborde).
        inconnu: (longueur_retiree.is_some()
            && !retirees.non_montree(debut, plage.from_byte, plage.to_byte))
            || !ligne_entiere
            || !debut_entier
            || hors_liste_blanche(&avant)
            || texte_inconnu(&ligne),
        retires: longueur_retiree,
    })
}

/// [`couvrir`] pour chaque plage ; celles dont le premier `in` n'a pas été
/// relu sont écartées.
fn couvrir_toutes(
    plages: &[PlageSecrete],
    entrees: &[Entree<'_>],
    evenements: &[Evenement],
    retirees: &Retirees,
) -> Vec<Secret> {
    plages
        .iter()
        .filter_map(|p| couvrir(p, entrees, evenements, retirees))
        .collect()
}

/// Les saisies retirées du journal (`secret` qui porte `removed`), en octets
/// comptés sur tous les `in` relus mis bout à bout.
struct Retirees {
    /// Le décalage du premier octet de chaque `in`, à son rang.
    debuts: Vec<u64>,
    intervalles: Vec<Range<u64>>,
    /// Celles dont l'écriture a vérifié, texte en main, que l'écran ne les a
    /// pas montrées dans leur zone d'écho (`not_shown`).
    non_montrees: Vec<Range<u64>>,
}

impl Retirees {
    /// Aucune : un journal qui garde le texte de ses saisies.
    fn aucune() -> Self {
        Self {
            debuts: Vec::new(),
            intervalles: Vec::new(),
            non_montrees: Vec::new(),
        }
    }

    fn relever(evenements: &[Evenement], entrees: &[Entree<'_>]) -> Self {
        let mut cumul = 0u64;
        let debuts: Vec<u64> = entrees
            .iter()
            .map(|e| {
                let debut = cumul;
                cumul += e.data.len() as u64;
                debut
            })
            .collect();
        let mut intervalles = Vec::new();
        let mut non_montrees = Vec::new();
        for e in evenements {
            let Evenement::Secret {
                from_seq,
                from_byte,
                to_byte,
                removed: true,
                not_shown,
                ..
            } = e
            else {
                continue;
            };
            let Some(&base) = usize::try_from(*from_seq).ok().and_then(|r| debuts.get(r)) else {
                continue;
            };
            let i = base.saturating_add(*from_byte)..base.saturating_add(*to_byte);
            if i.start >= i.end {
                continue;
            }
            if *not_shown {
                non_montrees.push(i.clone());
            }
            intervalles.push(i);
        }
        Self {
            debuts,
            intervalles,
            non_montrees,
        }
    }

    /// Les octets `de..jusqu_a`, comptés depuis l'`in` de rang `rang`, sont
    /// exactement ceux d'une saisie retirée que l'écran n'a pas montrée.
    fn non_montree(&self, rang: usize, de: u64, jusqu_a: u64) -> bool {
        let Some(&base) = self.debuts.get(rang) else {
            return false;
        };
        let cherchee = base.saturating_add(de)..base.saturating_add(jusqu_a);
        self.non_montrees.contains(&cherchee)
    }

    /// L'`in` de rang `rang` porte des octets d'une saisie retirée.
    fn touche_le_rang(&self, entrees: &[Entree<'_>], rang: usize) -> bool {
        entrees
            .get(rang)
            .is_some_and(|e| self.touche(rang, 0, e.data.len() as u64))
    }

    /// Les octets `de..jusqu_a`, comptés depuis l'`in` de rang `rang`,
    /// croisent une saisie retirée.
    fn touche(&self, rang: usize, de: u64, jusqu_a: u64) -> bool {
        let Some(&base) = self.debuts.get(rang) else {
            return false;
        };
        let (debut, fin) = (base.saturating_add(de), base.saturating_add(jusqu_a));
        self.intervalles
            .iter()
            .any(|i| i.start < fin && debut < i.end)
    }
}

/// Les octets tapés depuis le début d'une plage (`de`, compté depuis l'`in`
/// de rang `debut`) jusqu'à la fin de sa ligne comprise : la première fin
/// de ligne ([`marquer_fins_de_ligne`]) qui n'est pas avant sa fin
/// (`jusqu_a`), au plus [`JUSQU_A_L_ENTREE_MAX`] octets. Le booléen dit si
/// la fin a été trouvée : une ligne tronquée à la borne, ou coupée par la
/// fin du journal, a un texte inconnu.
fn jusqu_a_l_entree(
    entrees: &[Entree<'_>],
    debut: usize,
    de: u64,
    jusqu_a: u64,
) -> (Zeroizing<Vec<u8>>, bool) {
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
            if ligne.len() >= JUSQU_A_L_ENTREE_MAX {
                return (ligne, false);
            }
            ligne.push(b);
            let position = avant + k as u64;
            // Ctrl+C aussi : une invite abandonnée avalerait sinon la ligne
            // suivante, et `uptime` deviendrait le texte d'un secret.
            if position + 1 >= jusqu_a && e.fins.binary_search(&k).is_ok() {
                return (ligne, true);
            }
        }
    }
    (ligne, false)
}

/// Les octets de la ligne d'une plage **avant** elle : depuis la fin de ligne
/// qui précède son premier octet (`de`, compté depuis l'`in` de rang `debut`).
/// Une touche hors de la liste blanche tapée là (Ctrl+R avant la première
/// frappe imprimable) change aussi ce que l'écran montre. Le booléen dit si ce
/// début a été lu en entier (au plus [`JUSQU_A_L_ENTREE_MAX`] octets).
fn debut_de_ligne(entrees: &[Entree<'_>], debut: usize, de: u64) -> (Zeroizing<Vec<u8>>, bool) {
    // L'`in` et l'octet où la plage commence.
    let mut rang = debut;
    let mut decalage = de;
    while let Some(e) = entrees.get(rang) {
        let taille = e.data.len() as u64;
        if decalage < taille {
            break;
        }
        decalage -= taille;
        rang += 1;
    }
    let Some(e) = entrees.get(rang) else {
        return (Zeroizing::new(Vec::new()), true);
    };
    let mut fin = usize::try_from(decalage).unwrap_or(e.data.len());
    // Les morceaux, du plus proche au plus lointain.
    let mut morceaux: Vec<&[u8]> = Vec::new();
    let mut lus = 0usize;
    let mut entier = false;
    for e in entrees[..=rang].iter().rev() {
        let octets = &e.data.as_bytes()[..fin.min(e.data.len())];
        let depart = e
            .fins
            .iter()
            .rev()
            .find(|&&k| k < octets.len())
            .map(|&k| k + 1);
        let morceau = &octets[depart.unwrap_or(0)..];
        lus += morceau.len();
        morceaux.push(morceau);
        if lus > JUSQU_A_L_ENTREE_MAX {
            break;
        }
        if depart.is_some() {
            entier = true;
            break;
        }
        fin = usize::MAX;
    }
    // Arrivé au premier `in` du journal sans fin de ligne : la ligne commence
    // avec lui, lue en entière si la borne n'a pas été passée.
    entier |= lus <= JUSQU_A_L_ENTREE_MAX;
    let mut avant = Zeroizing::new(Vec::with_capacity(lus));
    for m in morceaux.iter().rev() {
        avant.extend_from_slice(m);
    }
    (avant, entier)
}

/// Le texte affiché d'une ligne tapée est-il **inconnu** ? Il n'est connu,
/// donc déductible des frappes, que si la ligne n'est faite que de touches
/// de la liste blanche ([`hors_liste_blanche`]), puis de sa fin (Entrée,
/// Ctrl+C, Ctrl+D) en dernier. Une fin au milieu (plage qui couvre plusieurs
/// lignes), un Ctrl+D qui ne clôt pas la ligne, tout autre octet de
/// contrôle ou séquence d'échappement la rendent inconnue.
///
/// Une liste blanche, et non la liste des touches qui déplacent le curseur :
/// readline en a bien d'autres qui changent l'affichage sans que le texte
/// calculé ne suive (Ctrl+T transpose, Ctrl+Y recolle, Alt+⌫ efface un mot,
/// ↑ rappelle l'historique, Tab complète, Ctrl+K coupe, `ESC d/t/u/l/c/y`),
/// et chacune laisserait passer un code.
fn texte_inconnu(ligne: &[u8]) -> bool {
    let sans_fin = match ligne.last() {
        Some(b'\r' | b'\n' | 0x03 | 0x04) => &ligne[..ligne.len() - 1],
        _ => ligne,
    };
    hors_liste_blanche(sans_fin)
}

/// Des octets tapés contiennent-ils autre chose que des caractères
/// imprimables, Retour arrière (`^H`, DEL), Ctrl+U, Ctrl+W, les marques de
/// collage entre crochets (`ESC[200~`, `ESC[201~`), les signalements de
/// focus (`ESC[I`, `ESC[O`, que `ConPTY` demande) et les réponses exactes du
/// terminal (`longueur_reponse_terminal`) ?
fn hors_liste_blanche(octets: &[u8]) -> bool {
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
        if est_signalement_de_focus(reste.as_bytes()) {
            reste = &reste[3..];
            continue;
        }
        // Les réponses du terminal aux questions du serveur (fish 4 : couleur,
        // position, attributs à chaque invite), comme au repérage.
        if let Some(n) = longueur_reponse_terminal(reste.as_bytes()) {
            reste = &reste[n..];
            continue;
        }
        reste = &reste[c.len_utf8()..];
        match c {
            '\x08' | '\x7f' | '\x15' | '\x17' => {}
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
    zone_et_cloture(evenements, entrees, rangs).0
}

/// Où en est la recherche de la ligne qui clôt une zone d'écho.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cloture {
    /// La première ligne affichée non vide après l'Entrée est close.
    Trouvee,
    /// Pas encore : moins de [`APRES_ENTREE_MAX`] octets de sortie depuis
    /// l'Entrée, la suite peut la clore.
    Attendue,
    /// Aucune Entrée, ou aucune ligne dans la borne de recherche : la zone
    /// court jusqu'à la fin du journal.
    Absente,
}

/// [`zone_d_echo`], et si sa ligne de clôture a été trouvée.
fn zone_et_cloture(
    evenements: &[Evenement],
    entrees: &[Entree<'_>],
    rangs: &Range<usize>,
) -> (Range<usize>, Cloture) {
    let debut = entrees[rangs.start].indice;
    let dernier = rangs.end - 1;
    let entree = entrees[dernier..]
        .iter()
        .find(|e| e.porte_une_entree())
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
    let mut cloture = Cloture::Absente;
    if entree.is_some() {
        if texte.len() < APRES_ENTREE_MAX {
            cloture = Cloture::Attendue;
        }
        // Sans l'intégration du shell : un `D` ou un `A` n'arrête pas la
        // recherche, seule une ligne non vide le fait.
        let mut ecran = Ecran::default();
        if let Some(octet) = ecran.avaler(&texte, true) {
            if let Some(&(_, k)) = bornes.iter().find(|(f, _)| *f >= octet) {
                fin = k + 1;
                cloture = Cloture::Trouvee;
            }
        }
    }
    (debut..fin.max(debut + 1), cloture)
}

/// Le verdict d'écriture sur une saisie secrète qu'on s'apprête à retirer du
/// journal : l'écran l'a-t-il montrée dans sa zone d'écho ?
///
/// Une fois la saisie retirée, son texte n'est plus là pour que la génération
/// le cherche (règles 2 et 3 du module). La question se pose donc à
/// l'écriture, texte en main, avec le rendu et les règles du modèle :
/// `evenements` porte les `in` de la ligne de la saisie, tels que tapés, et
/// les `out` reçus depuis sa première frappe ; `plage` la désigne, comptée
/// depuis le premier de ces `in`.
///
/// - `Some(false)` : le texte est connu (ligne lue en entier, touches de la
///   liste blanche seulement), sa zone d'écho est close, et aucune ligne
///   affichée dans cette zone ne finit par lui ni ne le contient (4
///   caractères au moins). Le `secret` peut porter `not_shown`.
/// - `Some(true)` : montrée, ou impossible à dire (texte inconnu, ligne sans
///   Entrée, aucune ligne close dans la borne de recherche) : fermé par
///   défaut.
/// - `None` : la zone n'est pas close, la sortie à venir peut encore la
///   montrer. `definitif` (fermeture de la session : plus rien ne viendra)
///   tranche sur ce qui a été reçu.
///
/// Le rendu est le plus large : tout ce que la zone affiche, écran alterné
/// et dernière ligne inachevée compris, sans égard aux marqueurs OSC 133 qui
/// bornent la sortie d'une étape.
#[must_use]
pub(crate) fn saisie_montree(
    evenements: &[Evenement],
    plage: &PlageSecrete,
    definitif: bool,
) -> Option<bool> {
    let entrees = entrees_relues(evenements);
    let Some(secret) = couvrir(plage, &entrees, evenements, &Retirees::aucune()) else {
        return Some(true);
    };
    if secret.inconnu || secret.textes.is_empty() {
        return Some(true);
    }
    let (zone, cloture) = zone_et_cloture(evenements, &entrees, &secret.rangs);
    match cloture {
        Cloture::Trouvee => {}
        Cloture::Attendue if !definitif => return None,
        Cloture::Attendue => {}
        Cloture::Absente => return Some(true),
    }
    let mut texte = Zeroizing::new(String::new());
    for e in evenements.get(zone).unwrap_or_default() {
        if let Evenement::Out { data, .. } = e {
            texte.push_str(data);
        }
    }
    let mut ecran = Ecran::default();
    ecran.avaler(&texte, false);
    // La ligne en cours aussi : un écho resté sans retour à la ligne.
    ecran.saut();
    let montree = ecran.lignes.iter().any(|l| {
        secret.termine(l)
            || secret
                .textes
                .iter()
                .any(|t| t.chars().count() >= SECRET_CHERCHE_PARTOUT && l.contains(t.as_str()))
    });
    Some(montree)
}

/// Une sortie peut-elle montrer l'écho d'un secret au texte inconnu ? Sa
/// fenêtre croise la zone d'écho, et une ligne se clôt après le début de la
/// partie commune : un retour à la ligne, ou un marqueur OSC 133 (qui fait
/// garder la ligne en cours). Sans cela, l'écho reste sur la dernière ligne
/// inachevée, que le rendu écarte : la commande précédente, dont la sortie
/// court jusqu'à l'Entrée de la ligne du secret, n'a pas à partir. La zone
/// court jusqu'à la fin du journal quand elle n'a pas trouvé la ligne de l'écho
/// : toute clôture qui suit le secret y est.
///
/// Les clôtures se cherchent dans le rendu même de la fenêtre, et non `out`
/// par `out` : un marqueur coupé entre deux `out` (`ESC` dans l'un, `]133;D`
/// dans l'autre) ne serait vu par aucun, et `PIN: 813` resterait dans la
/// sortie.
///
/// Une clôture plus loin dans la fenêtre, même hors de la zone, compte aussi :
/// elle garde tout autant la ligne où l'écho a pu s'écrire. C'est ce qui
/// permet de rendre chaque fenêtre une seule fois ([`Rendu`]) : la rendre
/// pour chaque secret jusqu'à la fin de la partie commune serait quadratique.
fn peut_montrer(s: &Secret, fenetre: &Range<usize>, rendu: &Rendu) -> bool {
    let commun = s.zone.start.max(fenetre.start)..s.zone.end.min(fenetre.end);
    if commun.is_empty() {
        return false;
    }
    let debut_commun = rendu
        .debuts
        .get(commun.start - fenetre.start)
        .copied()
        .unwrap_or(0);
    rendu
        .derniere_cloture
        .is_some_and(|octet| octet > debut_commun)
}

/// Le texte d'une saisie tel qu'il a été tapé : touches de xterm.js avalées
/// exactement comme le détecteur (`longueur_sequence_entree` : CSI de
/// paramètres `0-9;` et de finale de touche, SS3 des flèches en mode
/// application), un ESC d'une autre forme ignoré seul et la suite comptée
/// comme tapée (Alt+touche, Alt+[ suivi de chiffres) ; Retour arrière,
/// Ctrl+U et Ctrl+W appliqués ; une entrée par ligne (collage de plusieurs
/// lignes), espaces de bord retirés, lignes vides écartées. Ctrl+D n'y est
/// pas une fin de ligne : sur une ligne vide, il n'y a rien à séparer ;
/// ailleurs, au bout de la ligne, il ne change rien.
pub(super) fn textes_edites(octets: &[u8]) -> Vec<Zeroizing<String>> {
    editer(octets, true)
}

/// [`textes_edites`], espaces de bord retirés (`rogner`) ou gardés (une
/// ligne d'espaces n'est pas vide pour readline).
fn editer(octets: &[u8], rogner: bool) -> Vec<Zeroizing<String>> {
    let texte = Zeroizing::new(String::from_utf8_lossy(octets).into_owned());
    let mut lignes = Vec::new();
    let mut ligne = Zeroizing::new(String::new());
    let mut clore = |ligne: &mut Zeroizing<String>| {
        let net = if rogner { ligne.trim() } else { ligne.as_str() };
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
            '\r' | '\n' | '\x03' => clore(&mut ligne),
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
    /// Le premier événement de ce qui a été tapé après sa ligne : après
    /// l'Entrée de la ligne qui lui a été rapprochée, au repli après la
    /// première Entrée de ses frappes, à défaut le début de ses frappes.
    apres_sa_ligne: usize,
    /// Sa ligne lui a été rapprochée et son texte édité est exactement la
    /// commande : elle ne montre rien que ces frappes ne disent déjà.
    ligne_tapee: bool,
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
    let mut invite = false;
    let mut ecran = SuiviEcranAlterne::default();
    let mut entrees: Vec<Entree<'_>> = evenements
        .iter()
        .enumerate()
        .filter_map(|(indice, e)| match e {
            Evenement::In { t, data, paste } => Some(Entree {
                indice,
                t: *t,
                data,
                paste: *paste,
                fins: Vec::new(),
                apres_invite: std::mem::take(&mut invite),
                dans_alterne: ecran.pris(),
            }),
            Evenement::Out { data, .. } => {
                invite |= porte_une_invite(data);
                // Le même analyseur que le détecteur, à travers les `out`.
                invite |= ecran.sortie(data);
                None
            }
            _ => None,
        })
        .collect();
    marquer_fins_de_ligne(&mut entrees);
    entrees
}

/// La sortie porte-t-elle un marqueur d'invite ou de fin de commande (OSC
/// 133 `A`, `B` ou `D`, seul ou suivi de `;`, fini par BEL ou `ESC \`) ?
/// Un marqueur coupé entre deux `out` n'est pas vu : la ligne continue, ce
/// qui ne peut que marquer davantage.
fn porte_une_invite(data: &str) -> bool {
    data.match_indices("\x1b]133;").any(|(i, motif)| {
        let reste = data.as_bytes().get(i + motif.len()..).unwrap_or_default();
        matches!(reste.first(), Some(b'A' | b'B' | b'D'))
            && matches!(reste.get(1), Some(b';' | 0x07 | 0x1b))
    })
}

/// La session `session` mise en étapes (voir le module).
#[must_use]
pub fn etapes(session: &SessionLue) -> SessionEtapes {
    let evenements = &session.evenements;
    let plages = plages_unies(evenements);
    let entrees = entrees_relues(evenements);
    let retirees = Retirees::relever(evenements, &entrees);
    let secrets = couvrir_toutes(&plages, &entrees, evenements, &retirees);
    let mut touche = vec![false; entrees.len()];
    for s in &secrets {
        touche[s.rangs.clone()].fill(true);
    }
    let colle = rangs_de_collage(&entrees);
    let pertes = pertes(evenements);

    let brouillons = brouillons(evenements, &entrees, &retirees);
    let machine = if session.resume.alias.is_empty() {
        format!("{}@{}", session.resume.utilisateur, session.resume.hote)
    } else {
        session.resume.alias.clone()
    };
    // Pour chaque commande : sa place, son ancre, le début de ses frappes et
    // celui de ce qui a été tapé après sa ligne.
    let cmds: Vec<(usize, usize, usize, usize)> = brouillons
        .iter()
        .filter_map(|b| {
            b.cmd
                .as_ref()
                .map(|c| (b.indice, c.ancre, c.debut_frappes, c.apres_sa_ligne))
        })
        .collect();
    let lances = Lances::relever(evenements, &entrees, &brouillons, &cmds);
    let mut rang_cmd = 0;
    let mut etapes = Vec::with_capacity(brouillons.len());
    for b in brouillons {
        let Some(c) = b.cmd else {
            etapes.push(etape_repere(b.t, &machine, b.repere));
            continue;
        };
        let suivante = cmds.get(rang_cmd + 1);
        let fin = suivante.map_or(evenements.len(), |&(_, ancre, _, _)| ancre);
        let fin = avant_les_ecartees(&lances.ecartees, c.ancre, fin);
        let fenetre = c.ancre + 1..fin.max(c.ancre + 1);
        // Règle 3, commande : depuis le début de la ligne de la commande
        // précédente (son Entrée ne suffit pas : sa `cmd` peut être notée
        // après l'Entrée d'une saisie qui la suit).
        let depuis = rang_cmd
            .checked_sub(1)
            .map_or(0, |r| cmds[r].2)
            .min(b.indice);
        let tape_avant = depuis..b.indice;
        // Ce qui a été tapé juste avant elle : depuis l'Entrée de la ligne
        // rapprochée de la commande précédente, et non depuis sa `cmd`, qui
        // peut être notée après les frappes qui la suivent, ni depuis son
        // ancre, la dernière Entrée vue avant sa `cmd`, qui peut être celle du
        // secret lui-même.
        let juste_avant = rang_cmd
            .checked_sub(1)
            .map_or(0, |r| cmds[r].3.min(cmds[r].1 + 1))
            .min(b.indice)..b.indice;
        let rang = rang_cmd;
        rang_cmd += 1;
        let mut rendu = rendre_sortie(evenements.get(fenetre.clone()).unwrap_or_default());
        // Son lancement, quand la fenêtre ne tombe pas dessus.
        let du_lancement = lances.rendu_de(evenements, rang, &fenetre);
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
        // Déjà retirée : rien de plus à chercher (une zone d'écho qui court
        // jusqu'à la fin du journal croise toutes les fenêtres suivantes).
        //
        // Un secret tapé tout entier dans l'écran alterné (flèches de `less`,
        // réponse du terminal à vim) n'a pas cette règle-là : ce que l'écran
        // alterné montre n'entre dans aucun document (la sortie est résumée),
        // sa ligne est close au plus tard quand l'écran alterné est rendu (le
        // détecteur et `marquer_fins_de_ligne` le font), et le front n'y note
        // aucune commande qui pourrait être la sienne. Les règles 1 à 3 lui
        // restent (texte réaffiché plus tard, commande qui finit par lui).
        // Sans cette exception, juger l'écran alterné retirerait `less` et la
        // commande tapée après lui.
        // Jugée sur sa fenêtre et, s'il est rendu à part, sur son lancement
        // (les événements entiers de son `C` à sa fin) : ce qui est montré a
        // toujours été jugé, et la seconde fenêtre ne peut que retirer.
        let juge = Juge {
            secrets: &secrets,
            entrees: &entrees,
            tape_avant,
            juste_avant,
            ligne: &c.ligne,
            ligne_tapee: c.ligne_tapee,
        };
        retiree = retiree
            || juge.montre_un_secret(&fenetre, &rendu)
            || du_lancement
                .as_ref()
                .is_some_and(|(f, r)| juge.montre_un_secret(f, r));
        // Règle 4 : une perte entre le début de la ligne et la commande
        // suivante.
        let jusqu_a = suivante.map_or(evenements.len(), |&(indice, _, _, _)| indice);
        retiree |= pertes
            .iter()
            .any(|&p| (c.debut_frappes..jusqu_a).contains(&p));
        retirer_l_echo_de_la_commande(&mut rendu, &c.ligne, evenements.get(fenetre.clone()));
        if let Some((f, mut r)) = du_lancement {
            lances.retirer_les_echos(&cmds, rang, &f, &mut r);
            rendu = r;
        }
        etapes.push(Etape {
            t: b.t,
            machine: machine.clone(),
            commande: Some(c.ligne),
            cwd: c.cwd,
            code: lances.code(evenements, rang).or(b.code),
            sortie: std::mem::take(&mut rendu.lignes),
            couleurs: std::mem::take(&mut rendu.couleurs),
            plein_ecran: rendu.plein_ecran,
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
        saisies_secretes: saisies(&secrets),
        sans_releve: lances.sans_releve,
    }
}

/// La place des notes de perte d'événements (« N events lost »).
fn pertes(evenements: &[Evenement]) -> Vec<usize> {
    evenements
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Evenement::Note { text, .. } if est_une_perte(text)))
        .map(|(i, _)| i)
        .collect()
}

/// De quoi juger si la sortie d'une commande, rendue sur une fenêtre
/// d'événements, montre un secret (règles 3 et 4 du module).
struct Juge<'a> {
    secrets: &'a [Secret],
    entrees: &'a [Entree<'a>],
    /// Depuis le début de la ligne de la commande précédente.
    tape_avant: Range<usize>,
    /// Depuis l'Entrée de la ligne de la commande précédente.
    juste_avant: Range<usize>,
    /// La ligne de la commande.
    ligne: &'a str,
    /// Cette ligne est exactement celle de frappes relues (voir
    /// `BrouillonCmd::ligne_tapee`).
    ligne_tapee: bool,
}

impl Juge<'_> {
    fn montre_un_secret(&self, fenetre: &Range<usize>, rendu: &Rendu) -> bool {
        self.secrets.iter().any(|s| {
            let zone_croisee = s.zone.start < fenetre.end && fenetre.start < s.zone.end;
            let inconnu = s.inconnu && !s.alterne;
            (inconnu && peut_montrer(s, fenetre, rendu))
                || (s.tape_dans(self.entrees, &self.tape_avant) && s.termine(self.ligne))
                || (inconnu && s.tape_dans(self.entrees, &self.juste_avant))
                // Une saisie retirée du journal, même dite non montrée par
                // l'écriture : la commande notée juste après elle ne reste
                // que si elle est exactement une ligne tapée, relue en clair.
                // Sinon elle pourrait être la saisie elle-même, relevée à
                // l'écran par l'interface, et son texte n'est plus là pour
                // le vérifier.
                || (s.retires.is_some()
                    && !s.alterne
                    && !self.ligne_tapee
                    && s.tape_dans(self.entrees, &self.juste_avant))
                || (zone_croisee && rendu.lignes.iter().any(|l| s.termine(l)))
        })
    }
}

/// Les lancements d'une session (voir [`super::lancements`]), celui de
/// chaque commande, et ce qu'il faut pour rendre leur sortie.
struct Lances {
    tous: Vec<Lancement>,
    /// Pour chaque `cmd`, dans l'ordre, le rang de son lancement.
    de: Vec<Option<usize>>,
    /// La ligne de chaque `cmd`, espaces de bord retirés.
    lignes: Vec<Zeroizing<String>>,
    sans_releve: usize,
    /// Les lignes tapées précédées d'une espace (voir [`Ecartee`]).
    ecartees: Vec<Ecartee>,
    /// `tous` vient de [`Lances::sans_debut`], pas de marqueurs `C`.
    reconstruits: bool,
}

impl Lances {
    /// Les lancements d'un shell qui n'écrit que la fin de ses commandes, pour
    /// celles tapées en avance et celles pendant lesquelles on les a tapées ; la
    /// fenêtre par événements suffit aux autres.
    ///
    /// Une commande d'avance commence après la ligne que le shell réaffiche en
    /// la prenant (invite, puis la commande) juste après la fin de la précédente.
    /// Sans cette ligne, ou si une ligne écartée a pu passer avant elle, rien
    /// n'est attribué, ni à elle ni à la précédente si rien ne l'avait confirmée :
    /// la sortie d'une autre ne doit pas leur revenir. Le fil reprend à la
    /// première commande qu'une fin sépare de la précédente.
    fn sans_debut(
        evenements: &[Evenement],
        marques: &[Marque],
        reperes: &[Reperes],
        lignes: &[Zeroizing<String>],
        ecartees: &[usize],
    ) -> (Vec<Lancement>, Vec<Option<usize>>) {
        let mut tous = Vec::new();
        let mut de = vec![None; reperes.len()];
        // La fin de la commande précédente, parmi les marqueurs ; `None` quand
        // on ne la connaît pas.
        let mut finie: Option<usize> = None;
        // Le shell l'avait réaffichée.
        let mut confirmee = false;
        for (k, r) in reperes.iter().enumerate() {
            let precedente = k.checked_sub(1).map(|p| reperes[p].entree);
            let avant = marques.partition_point(|m| m.ev < r.entree);
            let depuis = finie.map_or(avant, |n| n + 1);
            // La précédente a fini après l'Entrée de celle-ci.
            let en_avance = finie.filter(|&n| n >= avant);
            let debut = if let (Some(invite), Some(precedente)) = (en_avance, precedente) {
                let invite = &marques[invite];
                let doute = ecartees
                    .iter()
                    .any(|&e| (precedente..=invite.ev).contains(&e));
                let trouve = (!doute && !lignes[k].is_empty())
                    .then(|| apres_la_ligne(evenements, invite, &lignes[k]))
                    .flatten();
                if trouve.is_none() {
                    finie = None;
                    if !std::mem::take(&mut confirmee) {
                        de[k - 1] = None;
                    }
                    continue;
                }
                trouve
            } else {
                let separee = precedente
                    .is_none_or(|p| avant.checked_sub(1).is_some_and(|n| marques[n].ev > p));
                (finie.is_some() || separee).then_some(Marque {
                    ev: r.entree,
                    fin: 0,
                    genre: b'C',
                    alterne: false,
                })
            };
            let fin = debut.and_then(|d| {
                (depuis..marques.len()).find(|&n| {
                    marques[n].genre == b'D' && (marques[n].ev, marques[n].fin) > (d.ev, d.fin)
                })
            });
            finie = fin;
            confirmee = en_avance.is_some();
            let (Some(debut), Some(fin)) = (debut, fin) else {
                continue;
            };
            // La suivante a été tapée pendant que celle-ci tournait.
            let coupee = reperes
                .get(k + 1)
                .is_some_and(|s| s.entree <= marques[fin].ev);
            if en_avance.is_some() || coupee {
                de[k] = Some(tous.len());
                tous.push(Lancement {
                    c: debut,
                    fin: Some(marques[fin]),
                });
            }
        }
        (tous, de)
    }

    /// Le code que porte la fin du lancement reconstruit de la commande `rang`.
    fn code(&self, evenements: &[Evenement], rang: usize) -> Option<i32> {
        if !self.reconstruits {
            return None;
        }
        let fin = self.tous.get((*self.de.get(rang)?)?)?.fin?;
        let Some(Evenement::Out { data, .. }) = evenements.get(fin.ev) else {
            return None;
        };
        let (_, code) = data.get(..fin.fin)?.rsplit_once("133;D;")?;
        code.trim_end_matches(['\x07', '\x1b', '\\', '\u{9c}'])
            .parse()
            .ok()
    }

    /// `cmds` : pour chaque commande, sa place, son ancre, le début de ses
    /// frappes et celui de ce qui a été tapé après sa ligne.
    fn relever(
        evenements: &[Evenement],
        entrees: &[Entree<'_>],
        brouillons: &[Brouillon],
        cmds: &[(usize, usize, usize, usize)],
    ) -> Self {
        let ecartees = lignes_ecartees(entrees);
        let marques = marques(evenements);
        let reperes: Vec<Reperes> = cmds
            .iter()
            .map(|&(indice, _, _, apres_sa_ligne)| Reperes {
                indice,
                entree: apres_sa_ligne.saturating_sub(1).min(indice),
            })
            .collect();
        let entrees_ecartees: Vec<usize> = ecartees.iter().map(|l| l.entree).collect();
        let lignes: Vec<Zeroizing<String>> = brouillons
            .iter()
            .filter_map(|b| b.cmd.as_ref())
            .map(|c| Zeroizing::new(c.ligne.trim().to_owned()))
            .collect();
        let reconstruits = !marques.iter().any(|m| m.genre == b'C');
        let (tous, de, sans_releve) = if reconstruits {
            let (tous, de) =
                Self::sans_debut(evenements, &marques, &reperes, &lignes, &entrees_ecartees);
            (tous, de, 0)
        } else {
            let tous = lancements(&marques);
            let (de, pris) = attribuer(&tous, &reperes, &entrees_ecartees);
            let sans_releve = sans_releve(&tous, &pris, entrees);
            (tous, de, sans_releve)
        };
        Self {
            tous,
            de,
            lignes,
            sans_releve,
            ecartees,
            reconstruits,
        }
    }

    /// Le rendu du lancement de la commande de rang `rang`, quand sa fenêtre
    /// par événements ne tombe pas dessus (commande tapée en avance, ou
    /// pendant laquelle on a tapé la suivante).
    fn rendu_de(
        &self,
        evenements: &[Evenement],
        rang: usize,
        fenetre: &Range<usize>,
    ) -> Option<(Range<usize>, Rendu)> {
        self.de
            .get(rang)
            .copied()
            .flatten()
            .and_then(|n| self.tous.get(n))
            .filter(|l| self.reconstruits || !fenetre_sur_le_lancement(&self.tous, fenetre, l))
            .map(|l| rendre_lancement(evenements, l))
    }

    /// Retire du rendu `r` du lancement de la commande `rang` (fenêtre `f`)
    /// l'écho brut des commandes tapées pendant qu'elle tournait (lignes
    /// écartées comprises) : le terminal distant l'écrit au fil de la frappe,
    /// ce n'est pas sa sortie. À faire après le repérage des secrets, qui
    /// doit avoir vu ces lignes.
    fn retirer_les_echos(
        &self,
        cmds: &[(usize, usize, usize, usize)],
        rang: usize,
        f: &Range<usize>,
        r: &mut Rendu,
    ) {
        for (suivante, ligne) in cmds.iter().zip(&self.lignes).skip(rang + 1) {
            if suivante.2 >= f.end {
                break;
            }
            let entree = suivante.3.saturating_sub(1);
            if f.contains(&entree) && suivante.3 > suivante.2 {
                retirer_une_ligne(r, ligne);
            }
        }
        retirer_les_echos_ecartes(&self.ecartees, f, r);
        if self.reconstruits {
            // Parti de l'Entrée, faute de `C` : son propre écho peut le suivre.
            r.marquee = false;
            retirer_l_echo_de_la_commande(r, &self.lignes[rang], None);
        }
    }
}

/// Où commence la sortie d'une commande que le shell réaffiche après la fin
/// `depuis` : l'octet qui suit cette ligne, si elle finit bien par `ligne`.
fn apres_la_ligne(evenements: &[Evenement], depuis: &Marque, ligne: &str) -> Option<Marque> {
    let mut texte = Zeroizing::new(String::new());
    for (ev, e) in evenements.iter().enumerate().skip(depuis.ev) {
        let Evenement::Out { data, .. } = e else {
            continue;
        };
        let de = if ev == depuis.ev { depuis.fin } else { 0 };
        let avant = texte.len();
        texte.push_str(data.get(de..)?);
        let mut ecran = Ecran::default();
        if let Some(pos) = ecran.avaler(&texte, true) {
            return ecran
                .lignes
                .last()
                .is_some_and(|l| l.trim_end().ends_with(ligne))
                .then(|| Marque {
                    ev,
                    fin: de + pos.saturating_sub(avant),
                    genre: b'C',
                    alterne: depuis.alterne,
                });
        }
        // Une invite et une commande tiennent dans bien moins.
        if texte.len() > LIGNE_REAFFICHEE_MAX {
            return None;
        }
    }
    None
}

/// La fenêtre par événements rend-elle déjà ce lancement ? Son `C` est le
/// premier de la fenêtre, et sa fin y est aussi.
fn fenetre_sur_le_lancement(lances: &[Lancement], fenetre: &Range<usize>, l: &Lancement) -> bool {
    let premier = lances.iter().find(|x| x.c.ev >= fenetre.start);
    premier.is_some_and(|p| p.c == l.c && fenetre.contains(&p.c.ev))
        && l.fin.is_none_or(|fin| fin.ev < fenetre.end)
}

/// La sortie d'un lancement, de l'octet qui suit son `C` à sa fin (marqueur
/// de fin compris, qui arrête le rendu), et les événements qu'elle couvre.
/// Sans fin, la commande tournait encore à la fin du journal.
fn rendre_lancement(evenements: &[Evenement], l: &Lancement) -> (Range<usize>, Rendu) {
    let dernier = l.fin.map_or(evenements.len().saturating_sub(1), |f| f.ev);
    let fenetre = l.c.ev..(dernier + 1).max(l.c.ev + 1);
    let mut texte = Zeroizing::new(String::new());
    let mut debuts = Vec::with_capacity(fenetre.len());
    for k in fenetre.clone() {
        debuts.push(texte.len());
        let Some(Evenement::Out { data, .. }) = evenements.get(k) else {
            continue;
        };
        let de = if k == l.c.ev { l.c.fin } else { 0 };
        let a = match l.fin {
            Some(f) if f.ev == k => f.fin,
            _ => data.len(),
        };
        texte.push_str(data.get(de..a.max(de)).unwrap_or_default());
    }
    let mut ecran = Ecran::default();
    ecran.osc133 = true;
    ecran.resumer_applis = true;
    ecran.c_vu = true;
    ecran.avaler(&texte, false);
    let derniere_cloture = ecran.clotures;
    let plein_ecran = ecran.appli_vue;
    let (lignes, styles) = ecran.finir();
    let rendu = Rendu {
        marquee: true,
        couleurs: if styles.iter().any(|l| a_du_style(l)) {
            styles
        } else {
            Vec::new()
        },
        lignes,
        debuts,
        derniere_cloture,
        plein_ecran,
    };
    (fenetre, rendu)
}

/// Retire la première ligne du rendu qui est exactement `ligne`.
fn retirer_une_ligne(rendu: &mut Rendu, ligne: &str) {
    if ligne.is_empty() || ligne.contains('\n') {
        return;
    }
    if let Some(k) = rendu.lignes.iter().position(|l| l.trim() == ligne) {
        let mut l = rendu.lignes.remove(k);
        l.zeroize();
        if k < rendu.couleurs.len() {
            rendu.couleurs.remove(k);
        }
    }
}

/// Les lancements que le front n'a pas relevés : sans `cmd`, hors écran
/// alterné (le front n'y note rien, et le shell d'un tmux a ses propres
/// marqueurs), et précédés d'une ligne tapée qui ne commence pas par une
/// espace. Sans ligne tapée pour lui, le marqueur n'est que la parole du
/// serveur ; avec une espace en tête, la ligne est écartée exprès
/// (`HISTCONTROL=ignorespace`) et n'a pas à être signalée.
fn sans_releve(lances: &[Lancement], pris: &[bool], entrees: &[Entree<'_>]) -> usize {
    // Pour chaque ligne tapée : l'événement de sa fin, et si elle se voit.
    // Une par fin de ligne, et non une par `in` : un `in` de trois lignes
    // (collage non encadré, frappes groupées) en lance trois.
    let mut tapees: Vec<(usize, bool)> = Vec::new();
    let mut octets = Zeroizing::new(Vec::new());
    for e in entrees {
        let mut depuis = 0;
        for &fin in &e.fins {
            octets.extend_from_slice(e.data.as_bytes().get(depuis..=fin).unwrap_or_default());
            let texte = editer(&octets, false);
            let visible = texte
                .first()
                .is_some_and(|t| !t.starts_with(char::is_whitespace));
            tapees.push((e.indice, visible));
            octets.zeroize();
            depuis = fin + 1;
        }
        octets.extend_from_slice(e.data.as_bytes().get(depuis..).unwrap_or_default());
    }
    let mut n = 0;
    for (k, l) in lances.iter().enumerate() {
        if pris[k] || l.c.alterne {
            continue;
        }
        // Plus de lignes tapées que de lancements avant lui : l'une d'elles
        // peut être la sienne, même tapée bien avant (en avance, pendant un
        // lancement précédent).
        let avant = tapees.partition_point(|&(ev, _)| ev < l.c.ev);
        let derniere = avant.checked_sub(1).map(|i| tapees[i]);
        if avant > k && derniere.is_some_and(|(_, visible)| visible) {
            n += 1;
        }
    }
    n
}

/// Sans marqueur `C`, la sortie commence à l'Entrée. Sa première ligne
/// n'est pas sa sortie dans deux cas : elle est exactement la commande (son
/// écho, revenu après l'Entrée sur une liaison lente), ou la fenêtre commence
/// par un repeint (`ConPTY`, sous PowerShell et cmd.exe, repeint la ligne de
/// la commande, invite comprise, quand elle a été envoyée d'un bloc) et la
/// ligne finit par la commande. Hors de ces deux cas, une sortie qui finit
/// par le texte de la commande (`ls` qui affiche `tools`) reste. Fait
/// après le repérage des secrets, qui a vu toutes les lignes : retirer une
/// ligne ne montre rien.
fn retirer_l_echo_de_la_commande(rendu: &mut Rendu, commande: &str, fenetre: Option<&[Evenement]>) {
    let commande = commande.trim();
    if rendu.marquee || commande.is_empty() || commande.contains('\n') {
        return;
    }
    let repeint = commence_par_un_repeint(fenetre.unwrap_or_default());
    if rendu.lignes.first().is_some_and(|l| {
        let l = l.trim();
        l == commande || (repeint && l.ends_with(commande)) || echo_repeint(l, commande)
    }) {
        let mut l = rendu.lignes.remove(0);
        l.zeroize();
        if !rendu.couleurs.is_empty() {
            rendu.couleurs.remove(0);
        }
    }
}

/// La ligne est-elle l'écho de `commande` repeint frappe par frappe, comme le
/// fait `PSReadLine` : des débuts non vides de la commande, collés, puis la
/// commande entière ? Une vraie sortie n'a pas cette forme : il lui faudrait
/// ne contenir que des débuts de la commande.
fn echo_repeint(ligne: &str, commande: &str) -> bool {
    let Some(avant) = ligne.strip_suffix(commande) else {
        return false;
    };
    if avant.is_empty() {
        return false;
    }
    // `possible[i]` : les `i` premiers octets de `avant` se découpent en
    // débuts de la commande. Bornée par la longueur de la ligne rendue.
    let mut possible = vec![false; avant.len() + 1];
    possible[0] = true;
    for i in 0..avant.len() {
        if !possible[i] || !avant.is_char_boundary(i) {
            continue;
        }
        let reste = &avant[i..];
        for (fin, _) in commande
            .char_indices()
            .skip(1)
            .chain([(commande.len(), ' ')])
        {
            if fin <= reste.len() && reste.as_bytes()[..fin] == commande.as_bytes()[..fin] {
                possible[i + fin] = true;
            }
        }
    }
    possible[avant.len()]
}

/// Octets examinés au début d'une fenêtre pour y trouver un repeint.
const REPEINT_MAX: usize = 256;

/// La fenêtre commence-t-elle par un repeint de l'écran, avant tout texte
/// imprimable : curseur caché (`CSI ? 25 l`) ou positionné (`CSI l;c H`) ?
/// C'est ce que fait `ConPTY` avant de redessiner la ligne de la commande.
fn commence_par_un_repeint(evenements: &[Evenement]) -> bool {
    let mut debut = String::new();
    for e in evenements {
        if debut.len() >= REPEINT_MAX {
            break;
        }
        if let Evenement::Out { data, .. } = e {
            let reste = REPEINT_MAX - debut.len();
            let mut coupe = reste.min(data.len());
            while !data.is_char_boundary(coupe) {
                coupe -= 1;
            }
            debut.push_str(&data[..coupe]);
        }
    }
    let mut it = debut.chars().peekable();
    let mut repeint = false;
    while let Some(c) = it.next() {
        match c {
            '\r' | '\n' => {}
            '\x1b' if it.peek() == Some(&'[') => {
                it.next();
                let mut parametres = String::new();
                let finale = loop {
                    match it.next() {
                        Some(p) if ('\x20'..='\x3f').contains(&p) => parametres.push(p),
                        autre => break autre,
                    }
                };
                repeint |= finale == Some('H') || (finale == Some('l') && parametres == "?25");
            }
            _ => return repeint,
        }
    }
    repeint
}

/// Une ligne tapée qui commence par une espace (`HISTCONTROL=ignorespace`,
/// le moyen documenté de passer une commande sans trace) : hors de l'écran
/// alterné, son texte édité commence par un blanc et n'est pas fait que de
/// blancs. Le front ne la note pas ; ce qu'elle montre ne doit entrer dans
/// la sortie d'aucune étape.
struct Ecartee {
    /// L'événement de sa première frappe.
    debut: usize,
    /// L'événement de son Entrée.
    entree: usize,
    /// Ses lignes éditées, espaces de bord retirés (pour retirer leur écho
    /// d'un lancement).
    textes: Vec<Zeroizing<String>>,
}

/// Les lignes écartées de la session, dans l'ordre (voir [`Ecartee`]). Un
/// collage de plusieurs lignes l'est dès que l'une d'elles commence par un
/// blanc (fermé par défaut).
fn lignes_ecartees(entrees: &[Entree<'_>]) -> Vec<Ecartee> {
    let mut v = Vec::new();
    // Rang du premier `in` de la ligne en cours, et ce que l'`in` qui a clos
    // la précédente portait après sa dernière fin de ligne.
    let mut debut = 0;
    let mut reste: Option<(usize, usize)> = None;
    for (rang, e) in entrees.iter().enumerate() {
        let Some(&derniere_fin) = e.fins.last() else {
            continue;
        };
        let mut octets = Zeroizing::new(Vec::new());
        let mut premier = entrees.get(debut).map_or(e.indice, |x| x.indice);
        if let Some((r, apres)) = reste {
            let bout = entrees[r].data.as_bytes().get(apres..).unwrap_or_default();
            if !bout.is_empty() {
                octets.extend_from_slice(bout);
                premier = entrees[r].indice;
            }
        }
        for x in &entrees[debut..=rang] {
            octets.extend_from_slice(x.data.as_bytes());
        }
        let alterne = entrees[debut..=rang].iter().any(|x| x.dans_alterne);
        let textes = editer(&octets, false);
        let ecartee = !alterne
            && textes
                .iter()
                .any(|t| t.starts_with(char::is_whitespace) && !t.trim().is_empty());
        if ecartee {
            v.push(Ecartee {
                debut: premier,
                entree: e.indice,
                textes: textes
                    .iter()
                    .map(|t| Zeroizing::new(t.trim().to_owned()))
                    .filter(|t| !t.is_empty())
                    .collect(),
            });
        }
        debut = rang + 1;
        reste = Some((rang, derniere_fin + 1));
    }
    v
}

/// La fin de la fenêtre d'une commande d'ancre `ancre`, bornée à la première
/// frappe d'une ligne écartée validée après son Entrée : ce que celle-ci
/// montre (son écho, sa sortie) n'est pas la sortie de la commande, et ne
/// doit sortir nulle part.
fn avant_les_ecartees(ecartees: &[Ecartee], ancre: usize, fin: usize) -> usize {
    ecartees
        .iter()
        .find(|l| l.entree > ancre && l.debut < fin)
        .map_or(fin, |l| l.debut)
}

/// Retire du rendu `r` d'un lancement (fenêtre `f`) l'écho des lignes
/// écartées validées pendant qu'il tournait : le terminal distant l'écrit au
/// fil de la frappe. Un écho mêlé sur une même ligne à la sortie du
/// programme n'est pas reconnu (limite écrite dans `SECURITY.md`).
fn retirer_les_echos_ecartes(ecartees: &[Ecartee], f: &Range<usize>, r: &mut Rendu) {
    for l in ecartees.iter().filter(|l| f.contains(&l.entree)) {
        for t in &l.textes {
            retirer_une_ligne(r, t);
        }
    }
}

/// L'étape d'un repère posé à la main : un titre, sans commande.
fn etape_repere(t: u64, machine: &str, repere: Option<String>) -> Etape {
    Etape {
        t,
        machine: machine.to_owned(),
        commande: None,
        cwd: None,
        code: None,
        sortie: Vec::new(),
        couleurs: Vec::new(),
        plein_ecran: false,
        repere,
        collage: false,
        retiree_secret: false,
    }
}

/// Le texte tapé de chaque secret, pour l'audit.
fn saisies(secrets: &[Secret]) -> Vec<SaisieSecrete> {
    secrets
        .iter()
        .map(|s| SaisieSecrete {
            t: s.t,
            origine: s.origine,
            texte: s.brut.clone(),
            retires: s.retires,
        })
        .collect()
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
    for e in etapes.iter_mut().filter(|e| !e.retiree_secret) {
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
        let Some(&fin_de_ligne) = e.fins.last() else {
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

/// La ligne tapée rapprochée d'une `cmd`, parmi les lignes `candidates`.
struct Rapprochee {
    /// L'indice de sa ligne dans `candidates`.
    sienne: Option<usize>,
    /// Les rangs de toutes les lignes dont le texte la termine.
    semblables: Vec<Range<usize>>,
    /// Voir `BrouillonCmd::ligne_tapee`.
    ligne_tapee: bool,
}

/// Rapproche la commande `commande` de sa ligne : la plus récente dont le
/// texte édité la termine, si ce texte a au moins deux caractères (un leurre
/// d'un caractère, `3` ou `y`, termine presque tout). Avec elle, tout ce qui
/// a été tapé ensuite avant la `cmd` (lignes et frappes encore ouvertes) :
/// fermé par défaut.
///
/// Aucune ligne ne la termine : si la plus récente ligne dont la saisie a été
/// retirée du journal (il n'en reste que du remplissage) a sa longueur, c'est
/// la sienne (`813` relevé à l'écran après une saisie de trois octets). Elle
/// part avec ce secret, et la commande d'après n'est plus tenue pour notée
/// juste après lui.
fn rapprocher(
    commande: &str,
    candidates: &[Ligne],
    entrees: &[Entree<'_>],
    retirees: &Retirees,
) -> Rapprochee {
    let la_termine = |l: &Ligne| l.textes.iter().any(|t| commande.ends_with(t.as_str()));
    let semblables: Vec<Range<usize>> = candidates
        .iter()
        .filter(|l| la_termine(l))
        .map(|l| l.rangs.clone())
        .collect();
    let sienne = candidates.iter().rposition(la_termine).filter(|&k| {
        candidates[k]
            .textes
            .iter()
            .any(|t| t.chars().count() >= LIGNE_SUFFISANTE && commande.ends_with(t.as_str()))
    });
    let ligne_tapee = sienne.is_some_and(|k| {
        candidates[k]
            .textes
            .iter()
            .any(|t| t.trim() == commande.trim())
    });
    let longueur = commande.chars().count();
    let sienne = sienne.or_else(|| {
        candidates.iter().rposition(|l| {
            l.rangs.clone().any(|r| retirees.touche_le_rang(entrees, r))
                && l.textes.iter().any(|t| {
                    longueur >= LIGNE_SUFFISANTE
                        && t.chars().count() == longueur
                        && t.bytes().all(|b| b == REMPLISSAGE)
                })
        })
    });
    Rapprochee {
        sienne,
        semblables,
        ligne_tapee,
    }
}

/// Les étapes dans l'ordre, avec leurs frappes, leur ancre et leur code.
fn brouillons(
    evenements: &[Evenement],
    entrees: &[Entree<'_>],
    retirees: &Retirees,
) -> Vec<Brouillon> {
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
    // Un code noté juste avant la `cmd` qui le suit (voir `Exit`).
    let mut code_en_avance: Option<i32> = None;
    for (i, e) in evenements.iter().enumerate() {
        match e {
            Evenement::In { .. } => {
                if entrees.get(seq).is_some_and(Entree::porte_une_entree) {
                    derniere_entree = Some(i);
                    closes += 1;
                }
                seq += 1;
            }
            Evenement::Cmd { t, line, cwd } => {
                let commande = line.trim_end();
                let candidates = &lignes[closes.saturating_sub(LIGNES_CANDIDATES)..closes];
                let Rapprochee {
                    sienne,
                    semblables,
                    ligne_tapee,
                } = rapprocher(commande, candidates, entrees, retirees);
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
                // Ce qui suit sa ligne : après l'Entrée de celle qui lui a été
                // rapprochée ; au repli, après la première Entrée de ses
                // frappes. Les `cmd` arrivent dans l'ordre de leurs lignes :
                // la sienne est l'une de ses frappes, et les lignes qui la
                // suivent ne peuvent être que celles des commandes d'après.
                // Partir de la première Entrée n'exclut donc qu'une ligne qui
                // est la sienne, ou qui précède la sienne et n'a pas de `cmd`.
                let entree_de_sa_ligne = match sienne {
                    // La plus ancienne des lignes qui la terminent, et non la
                    // plus récente : `./pin.sh` retapée avant que les `cmd`
                    // n'arrivent, la première `cmd` prendrait la seconde
                    // ligne, et le code tapé entre les deux ne serait plus
                    // « juste avant » `813`.
                    Some(k) => entrees.get(
                        semblables
                            .first()
                            .map_or(candidates[k].rangs.end, |r| r.end)
                            - 1,
                    ),
                    None => entrees
                        .get(frappes.clone())
                        .and_then(|f| f.iter().find(|e| e.porte_une_entree())),
                };
                let apres_sa_ligne = entree_de_sa_ligne.map_or(debut_frappes, |e| e.indice + 1);
                let code = code_en_avance.take();
                sans_code = code.is_none().then_some(v.len());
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
                        apres_sa_ligne,
                        ligne_tapee,
                    }),
                    repere: None,
                    code,
                });
            }
            Evenement::Exit { code, .. } => {
                if let Some(k) = sans_code.take() {
                    v[k].code = Some(*code);
                } else if cmd_qui_suit(evenements, i) {
                    // Aucune commande n'attend de code, et la `cmd` suit
                    // aussitôt (journaux écrits avant que le front ne remette
                    // ses notes dans l'ordre) : c'est le sien.
                    code_en_avance = Some(*code);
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

/// L'`exit` de rang `i` est-il suivi d'une `cmd` sans frappe, sortie,
/// autre code ni repère entre eux ?
fn cmd_qui_suit(evenements: &[Evenement], i: usize) -> bool {
    evenements
        .get(i + 1..)
        .unwrap_or_default()
        .iter()
        .find(|e| {
            !matches!(
                e,
                Evenement::Secret { .. } | Evenement::Resize { .. } | Evenement::Note { .. }
            )
        })
        .is_some_and(|e| matches!(e, Evenement::Cmd { .. }))
}

/// Le rendu d'une fenêtre de sortie, fait une seule fois par étape.
struct Rendu {
    /// Les lignes affichées (voir le module).
    lignes: Vec<String>,
    /// Le style de chaque caractère de chaque ligne (vecteur vide pour une
    /// ligne sans style) ; vide si aucune n'a de style.
    couleurs: Vec<Vec<Style>>,
    /// Une application plein écran a tourné : sa sortie n'est pas rendue.
    plein_ecran: bool,
    /// La sortie a commencé à un marqueur `C` (OSC 133).
    marquee: bool,
    /// Pour chaque événement de la fenêtre, l'octet du texte rendu où il
    /// commence.
    debuts: Vec<usize>,
    /// L'octet qui suit la dernière clôture de ligne vue ([`Ecran::clotures`]).
    derniere_cloture: Option<usize>,
}

impl Drop for Rendu {
    fn drop(&mut self) {
        self.lignes.zeroize();
    }
}

/// Les lignes que les `out` de `evenements` affichent (voir le module), et
/// de quoi y situer les clôtures de ligne.
fn rendre_sortie(evenements: &[Evenement]) -> Rendu {
    let mut texte = Zeroizing::new(String::new());
    let mut debuts = Vec::with_capacity(evenements.len());
    for e in evenements {
        debuts.push(texte.len());
        if let Evenement::Out { data, .. } = e {
            texte.push_str(data);
        }
    }
    let mut ecran = Ecran::default();
    ecran.osc133 = true;
    ecran.resumer_applis = true;
    ecran.attend_c = porte_un_c(&texte);
    ecran.avaler(&texte, false);
    let derniere_cloture = ecran.clotures;
    let plein_ecran = ecran.appli_vue;
    let marquee = ecran.c_vu;
    let (lignes, styles) = ecran.finir();
    Rendu {
        marquee,
        couleurs: if styles.iter().any(|l| a_du_style(l)) {
            styles
        } else {
            Vec::new()
        },
        lignes,
        debuts,
        derniere_cloture,
        plein_ecran,
    }
}

/// Les lignes d'une sortie brute et le style de chacun de leurs caractères,
/// comme une étape les rend (sans marqueur OSC 133) : pour la cible
/// cargo-fuzz `journal_couleurs`. Une ligne sans style a un vecteur vide
/// (voir `Ecran::saut`), une ligne stylée un style par caractère.
#[doc(hidden)]
#[must_use]
pub fn lignes_stylees(sortie: &str) -> (Vec<String>, Vec<Vec<Style>>) {
    let mut ecran = Ecran::default();
    ecran.osc133 = true;
    ecran.avaler(sortie, false);
    ecran.finir()
}

/// Le texte porte-t-il un marqueur `C` (OSC 133) ?
fn porte_un_c(texte: &str) -> bool {
    texte
        .match_indices("133;C")
        .any(|(i, _)| texte[..i].ends_with("\x1b]") || texte[..i].ends_with('\u{9d}'))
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
///
/// Ses drapeaux sont des faits indépendants que les séquences posent et
/// retirent chacune de son côté (marqueurs, écran alterné, curseur, clavier) :
/// une machine à états les compliquerait.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Ecran {
    lignes: Vec<String>,
    ligne: Vec<char>,
    /// Le style de chaque caractère de `ligne` et de chaque ligne de
    /// `lignes` (option « Couleurs »).
    styles: Vec<Style>,
    lignes_styles: Vec<Vec<Style>>,
    /// Le style courant (dernière séquence SGR).
    style: Style,
    col: usize,
    /// Rendu d'une étape : une application plein écran (écran alterné, ou
    /// dessin par positionnement du curseur caché) est résumée, pas rendue.
    resumer_applis: bool,
    /// L'écran alterné est pris (`CSI ? 1049 h`, `1047`, `47`).
    alterne: bool,
    /// Le curseur est caché (`CSI ? 25 l`).
    curseur_cache: bool,
    /// Le clavier en mode application (`CSI ? 1 h`, `ESC =`), que posent les
    /// programmes plein écran.
    clavier_appli: bool,
    /// Curseur caché, clavier en mode application, puis curseur ramené en
    /// haut à gauche (`CSI H`) : la commande dessine l'écran sans écran
    /// alterné (`top`), jusqu'à la fin de la fenêtre. `ConPTY` cache le
    /// curseur et le positionne à chaque repeint, mais ne pose pas le mode
    /// application : ses sorties restent rendues.
    dessin: bool,
    /// Une application plein écran a tourné dans cette sortie.
    appli_vue: bool,
    /// Les marqueurs OSC 133 bornent la sortie (rendu d'une étape ; pas pour
    /// la recherche d'un écho).
    osc133: bool,
    /// Fin de la commande vue (OSC 133 `D`, `A` ou `B`) : la suite est
    /// l'invite suivante.
    arrete: bool,
    /// La fenêtre porte un `C` qui n'est pas encore passé : un `D`, `A` ou
    /// `B` avant lui est le redessin de l'invite, pas une fin (bash, dont le
    /// PS1 porte `D`, redessine son invite avant d'exécuter un collage de
    /// plusieurs lignes).
    attend_c: bool,
    /// Un `C` est passé : les suivants (bash écrit PS0 avant chaque ligne
    /// d'un collage) continuent la même sortie, sans l'effacer.
    c_vu: bool,
    /// L'octet du texte qui suit la dernière clôture de ligne vue : retour à
    /// la ligne, ou marqueur OSC 133 reconnu (avec `osc133`).
    clotures: Option<usize>,
    /// Octets passés à l'écran, et espaces de comblement déjà posés : le
    /// comblement reste sous `recus + COMBLEMENT_MIN` (voir
    /// [`COMBLEMENT_MIN`]), et le rendu proportionnel à l'entrée.
    recus: usize,
    comble: usize,
}

impl Drop for Ecran {
    fn drop(&mut self) {
        self.lignes.zeroize();
        self.ligne.zeroize();
    }
}

/// Un style par caractère, effacé comme le texte : sa longueur dit celle de
/// la ligne.
fn vider_styles(styles: &mut Vec<Style>) {
    styles.fill(Style::default());
    styles.clear();
}

impl Ecran {
    /// Passe `texte` à l'écran. Avec `premiere_ligne`, s'arrête à la première
    /// ligne close non vide et rend l'octet qui suit son retour à la ligne.
    fn avaler(&mut self, texte: &str, premiere_ligne: bool) -> Option<usize> {
        self.recus = self.recus.saturating_add(texte.len());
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
                        if self.osc(&contenu) {
                            self.clotures = Some(it.pos);
                        }
                        repris = interrompue;
                    }
                    Some('P' | '_' | '^' | 'X') => {
                        it.prendre();
                        repris = chaine(&mut it).1;
                    }
                    Some(_) => {
                        // ESC, intermédiaires (`ESC ( B`), puis la finale.
                        let mut intermediaire = false;
                        while it.prendre_si(|n| ('\x20'..='\x2f').contains(&n)).is_some() {
                            intermediaire = true;
                        }
                        match it.prendre_si(|n| ('\x30'..='\x7e').contains(&n)) {
                            Some('=') if !intermediaire => self.clavier_appli = true,
                            Some('>') if !intermediaire => self.clavier_appli = false,
                            _ => {}
                        }
                    }
                    None => {}
                },
                '\u{9b}' => self.csi(&mut it),
                '\u{9d}' => {
                    let (contenu, interrompue) = chaine(&mut it);
                    if self.osc(&contenu) {
                        self.clotures = Some(it.pos);
                    }
                    repris = interrompue;
                }
                '\u{90}' | '\u{98}' | '\u{9e}' | '\u{9f}' => repris = chaine(&mut it).1,
                // Ce qu'une application plein écran dessine n'est pas rendu ;
                // les clôtures de ligne comptent toujours (zone d'écho).
                '\n' if self.en_plein_ecran() => self.clotures = Some(it.pos),
                _ if self.en_plein_ecran() => {}
                '\r' => self.col = 0,
                '\n' => {
                    self.saut();
                    self.clotures = Some(it.pos);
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

    fn en_plein_ecran(&self) -> bool {
        self.resumer_applis && (self.alterne || self.dessin)
    }

    fn ecrire(&mut self, c: char) {
        if self.col < self.ligne.len() {
            self.ligne[self.col] = c;
            self.styles[self.col] = self.style;
        } else {
            let manque = self.col - self.ligne.len();
            if self.comble.saturating_add(manque) > self.recus.saturating_add(COMBLEMENT_MIN) {
                self.col = self.ligne.len();
            } else {
                self.comble += manque;
            }
            self.ligne.resize(self.col, ' ');
            self.styles.resize(self.col, Style::default());
            self.ligne.push(c);
            self.styles.push(self.style);
        }
        self.col += 1;
    }

    fn saut(&mut self) {
        let mut s: String = self.ligne.iter().collect();
        let net = s.trim_end().len();
        s.truncate(net);
        let mut styles = std::mem::take(&mut self.styles);
        styles.truncate(s.chars().count());
        // Une ligne sans style n'en garde aucun : la plupart des sorties
        // n'ont pas de couleur, et un style par caractère doublerait le rendu.
        if !a_du_style(&styles) {
            styles = Vec::new();
        }
        self.lignes.push(s);
        self.lignes_styles.push(styles);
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
        // Tous les paramètres, pour SGR (au plus `PARAMETRES_SGR`) ; une
        // forme à deux-points ou un intermédiaire la fait ignorer.
        let mut params = [0u16; PARAMETRES_SGR];
        let mut nb = 0usize;
        let mut sgr_lisible = true;
        let finale = loop {
            let Some(c) = it.voir() else {
                return;
            };
            if c.is_ascii_digit() {
                if nb == 0 {
                    nb = 1;
                }
                if let Some(p) = params.get_mut(nb - 1) {
                    *p = p.saturating_mul(10).saturating_add(c as u16 - '0' as u16);
                }
            }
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
                '0'..='9' => {
                    it.prendre();
                }
                ':' | '\x20'..='\x2f' => {
                    it.prendre();
                    sgr_lisible = false;
                }
                ';' => {
                    it.prendre();
                    autre_parametre = true;
                    // `;` sans chiffre avant lui : un paramètre vide, 0.
                    nb = (nb.max(1) + 1).min(PARAMETRES_SGR + 1);
                    if nb > PARAMETRES_SGR {
                        sgr_lisible = false;
                    }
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
            self.mode_prive(finale, n);
            return;
        }
        match finale {
            'm' if sgr_lisible => self.style.sgr(&params[..nb.min(PARAMETRES_SGR)]),
            'H' | 'f'
                if self.curseur_cache
                    && self.clavier_appli
                    && self.resumer_applis
                    && n.unwrap_or(1) <= 1 =>
            {
                self.dessin = true;
                self.appli_vue = true;
            }
            // Le curseur en tête d'une ligne : ConPTY (serveur Windows) passe
            // ainsi à la ligne au lieu d'écrire CR LF, et la dernière ligne
            // d'une sortie, suivie de l'invite placée par `CSI l;1 H`, serait
            // écartée comme invite. La ligne en cours est close.
            // Au rendu d'une étape seulement : la recherche d'un écho garde
            // ses clôtures d'avant (fermé par défaut).
            'H' | 'f' if self.resumer_applis && (nb < 2 || params[1] <= 1) => {
                if self.ligne.iter().any(|c| !c.is_whitespace()) {
                    self.saut();
                }
                self.col = 0;
            }
            'K' => match n.unwrap_or(0) {
                0 => {
                    self.ligne.truncate(self.col);
                    self.styles.truncate(self.col);
                }
                1 => {
                    let jusqu_a = (self.col + 1).min(self.ligne.len());
                    self.ligne[..jusqu_a].fill(' ');
                    self.styles[..jusqu_a].fill(Style::default());
                }
                2 => {
                    self.ligne.zeroize();
                    vider_styles(&mut self.styles);
                }
                _ => {}
            },
            'C' => self.col = (self.col + n.unwrap_or(1).max(1)).min(COLONNE_MAX),
            'D' => self.col = self.col.saturating_sub(n.unwrap_or(1).max(1)),
            'G' => self.col = n.unwrap_or(1).max(1) - 1,
            _ => {}
        }
    }

    /// Un mode privé posé (`CSI ? n h`) ou retiré (`l`) : écran alterné,
    /// curseur caché, clavier en mode application.
    fn mode_prive(&mut self, finale: char, n: Option<usize>) {
        if !matches!(finale, 'h' | 'l') {
            return;
        }
        let pose = finale == 'h';
        match n {
            Some(47 | 1047 | 1049) => {
                self.alterne = pose;
                self.appli_vue |= pose && self.resumer_applis;
            }
            Some(25) => self.curseur_cache = !pose,
            Some(1) => self.clavier_appli = pose,
            _ => {}
        }
    }

    /// Une chaîne OSC : seules celles de l'intégration du shell (133)
    /// changent quelque chose, et seulement au rendu d'une étape. `C` : la
    /// commande part, la sortie commence ici (ce qui précède est le redessin
    /// de la ligne par le shell). `D`, `A` ou `B` : elle est finie. Rend
    /// vrai pour un marqueur 133 pris en compte.
    fn osc(&mut self, contenu: &str) -> bool {
        if !self.osc133 {
            return false;
        }
        let Some(genre) = contenu.strip_prefix("133;").and_then(|r| r.chars().next()) else {
            return false;
        };
        match genre {
            'C' if !self.c_vu => {
                self.lignes.zeroize();
                self.ligne.zeroize();
                self.lignes_styles.clear();
                vider_styles(&mut self.styles);
                self.col = 0;
                self.c_vu = true;
                self.attend_c = false;
            }
            'A' | 'B' | 'D' if !self.attend_c => self.arrete = true,
            _ => {}
        }
        true
    }

    /// Les lignes rendues. Sans marqueur de fin, la dernière ligne
    /// inachevée est l'invite suivante (et l'écho de la commande suivante) :
    /// écartée. Avec, elle est la fin de la sortie (`printf` sans retour à
    /// la ligne). Lignes vides de début et de fin retirées.
    fn finir(mut self) -> (Vec<String>, Vec<Vec<Style>>) {
        if self.arrete && self.ligne.iter().any(|c| !c.is_whitespace()) {
            self.saut();
        }
        let mut lignes = std::mem::take(&mut self.lignes);
        let mut styles = std::mem::take(&mut self.lignes_styles);
        while lignes.last().is_some_and(String::is_empty) {
            lignes.pop();
            styles.pop();
        }
        let vides = lignes.iter().take_while(|l| l.is_empty()).count();
        lignes.drain(..vides);
        styles.drain(..vides.min(styles.len()));
        (lignes, styles)
    }
}
