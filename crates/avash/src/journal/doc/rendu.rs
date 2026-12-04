//! Le rendu Markdown des trois documents d'une intervention : procédure,
//! documentation client et audit (conception 6.8, 6.14 et 6.15 ; phase 2,
//! tâche 6).
//!
//! # Ce qui sort, et ce qui ne sort jamais
//!
//! - **Procédure et doc client** : les étapes passent d'abord par
//!   [`nettoyer`] (qui ne reprend jamais une étape `retiree_secret`), puis
//!   chaque commande par [`masquer_secrets`], chaque sortie par
//!   [`masquer_sortie`], et chaque titre de repère et répertoire par les
//!   deux. Les
//!   sorties sont même masquées **deux fois** : en entier avant le
//!   nettoyage, puis une fois tronquées. Le nettoyage garde la **fin** de la
//!   sortie d'un problème ; sans le premier passage, les lignes de base64
//!   d'une clé dont l'en-tête `-----BEGIN` a été coupé ne seraient plus
//!   reconnues comme un bloc PEM (fermé par défaut). Les saisies secrètes du
//!   modèle (`saisies_secretes`) ne sont jamais lues pour ces deux profils.
//! - **Audit** : tout, en clair et dans l'ordre, y compris les étapes qui
//!   touchent un secret et le texte des secrets tapés, sous un avertissement
//!   en tête. Le document ne quitte Avash que dans l'archive chiffrée
//!   (tâche 7) ; ici, tout reste en mémoire, dans des chaînes effacées à la
//!   libération.
//!
//! # Procédure réutilisable
//!
//! Voir [`super::anonymisation`] : hôtes, alias, adresses IP et
//! utilisateurs deviennent `<SERVER_n>`, `<IP_n>`, `<USER_n>`, **après** le
//! masquage, numérotés dans l'ordre du document, avec une table de
//! correspondance en tête. Dans le texte libre, une marque est écrite en
//! code (`` `<SERVER_1>` ``) ; dans les blocs, telle quelle. L'audit n'est
//! jamais anonymisé : c'est le relevé exact.
//!
//! # Plan du document
//!
//! Timbres (images SVG dans `images/`), titre, avertissement de l'audit,
//! table de correspondance, en-tête (document, date, durée, machines,
//! auteur, chronologie), une section par machine dans l'ordre de sa première
//! activité, « Problèmes rencontrés », « Secrets saisis » (audit), et le
//! timbre du niveau rappelé en fin de document. Quand l'activité passe d'une
//! machine à l'autre puis revient, la suite est une sous-section
//! « (reprise, HH:MM) » de la section de sa machine ; les étapes sont
//! numérotées dans l'ordre chronologique de toute l'intervention, et la
//! chronologie de l'en-tête liste les passages, pour que l'ordre global
//! reste lisible. Les heures sont celles du poste à l'ouverture de la
//! session (`tz_offset_min`), sinon en UTC, dit comme tel.
//!
//! # Relecture et exclusions (doc client)
//!
//! Avant la doc client, l'utilisateur relit ce qui va sortir ([`apercu`]) :
//! chaque étape, repère et problème retenu, **déjà masqué**, avec son
//! indice. Il en retire d'un clic ce qu'il ne veut pas voir sortir, et
//! [`rendre_sans`] reçoit ces indices. Les deux passent par le même chemin
//! (`Rendu::vues`), qui numérote dans un ordre stable (session par session,
//! étapes puis problèmes) : un indice désigne la même étape dans l'aperçu et
//! dans le document. L'empreinte de l'aperçu ([`Apercu::empreinte`]) le
//! garantit : si les sessions ont changé entre les deux (une session encore
//! ouverte qui a écrit depuis), elle change, et la génération refuse
//! d'appliquer des exclusions qui viseraient d'autres étapes. L'aperçu de
//! l'audit n'existe pas : rien d'en clair ne doit en sortir.
//!
//! « Fichiers modifiés » et « Transferts » viendront avec la phase 5 : rien
//! ne les alimente encore, et le document ne les annonce pas vides. La
//! pagination, « PAS DE TEXTE » et la référence répétée sur chaque page sont
//! l'affaire du PDF (phase 4) : le Markdown ne les simule pas.
//!
//! # Sûreté du Markdown
//!
//! Commandes et sorties vont dans des blocs de code délimités par une
//! clôture plus longue que toute suite d'accents graves qu'elles
//! contiennent ; une sortie qui affiche trois accents graves ne ferme donc
//! pas son bloc. Le reste du texte venu de l'utilisateur ou du serveur (titres, repères,
//! alias, motifs, répertoires, champs de classification) est échappé (voir
//! [`A_ECHAPPER`]) : ni HTML brut, ni lien, ni image, ni emphase, ni titre
//! injectés. Un repère est un titre de niveau 3 sous sa section, de niveau 4
//! sous une reprise, et un repère dont le titre montre un secret garde sa
//! place, titre remplacé par « titre masqué » (décision du contrôleur,
//! relecture de la tâche 6) : la structure reste, le secret non.

use super::anonymisation::{Anonymiseur, Morceau};
use super::couleurs::{a_du_style, bloc_pre, realigner, Style};
use super::masquage::masquer_sortie;
use super::mentions::{libelle, timbre_couverture_svg, timbre_svg, valider, Mentions, Protection};
use super::modele::{Etape, SessionEtapes};
use super::nettoyage::{nettoyer, nettoyer_avec, Profil, Reglage};
use super::textes::{texte, texte_avec};
use crate::enregistrement::horodatage;
use crate::journal::index::motif_d_alteration;
use crate::journal::{Etat, OrigineSecret};
use crate::journal_commandes::masquer_secrets;
use anyhow::{bail, Result};
use sha2::Digest as _;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize as _, Zeroizing};

/// La langue du document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Langue {
    Fr,
    En,
}

/// Les choix de l'utilisateur pour un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub profil: Profil,
    pub langue: Langue,
    /// Procédure réutilisable (sans effet sur l'audit).
    pub reutilisable: bool,
    pub mentions: Mentions,
    /// Le titre ; vide, celui du profil.
    pub titre: String,
    pub auteur: String,
    /// Nettoyage, sorties entières, mots de passe en clair (procédure
    /// seulement) : voir [`Reglage`]. Sans effet sur l'audit.
    pub reglage: Reglage,
}

/// Refus : des mots de passe en clair demandés pour la doc client (ou
/// l'audit, qui les a déjà, chiffré). La doc client est remise à un tiers :
/// ses secrets restent toujours masqués ou retirés (décision du 30 novembre
/// 2026).
pub const MOTS_DE_PASSE_PROCEDURE_SEULEMENT: &str =
    "les mots de passe en clair ne vont que dans la procédure";

/// Refus : l'aperçu d'une procédure aux mots de passe en clair. L'aperçu
/// passe par la page, qui ne voit jamais un secret en clair.
pub const APERCU_SANS_MOTS_DE_PASSE: &str =
    "une procédure aux mots de passe en clair ne se relit pas dans la fenêtre";

/// Un document rendu, en mémoire.
///
/// `images` porte les fichiers que le Markdown référence, chacun sous son
/// chemin relatif au dossier du document (`images/timbre-1.svg`).
pub struct DocumentRendu {
    pub md: Zeroizing<String>,
    pub images: Vec<(String, Vec<u8>)>,
}

/// Le préfixe que le nettoyage donne à la mention des lignes omises
/// (`nettoyage::tronquee`), relu ici pour la traduire et la sortir du bloc de
/// code.
const OMISES_AVANT: &str = "… ";
const OMISES_APRES: &str = " lignes omises";

/// Place réservée en tête du document (timbres, avertissement, table) en
/// plus du corps et de l'en-tête.
const MARGE_TETE: usize = 64 * 1024;

/// Une capacité qui suffit au corps du document : chaque texte des étapes,
/// échappé ou clôturé, ne fait guère plus du double, plus un en-tête par
/// étape.
fn capacite(sessions: &[Session<'_>]) -> usize {
    let mut n = MARGE_TETE;
    for x in sessions {
        for e in &x.s.etapes {
            let textes = e.commande.as_ref().map_or(0, String::len)
                + e.cwd.as_ref().map_or(0, String::len)
                + e.repere.as_ref().map_or(0, String::len)
                + e.sortie.iter().map(|l| l.len() + 1).sum::<usize>();
            n = n
                .saturating_add(textes.saturating_mul(3))
                .saturating_add(256);
        }
        for s in &x.s.saisies_secretes {
            n = n
                .saturating_add(s.texte.len().saturating_mul(6))
                .saturating_add(256);
        }
    }
    n
}

/// Rend le document `o.profil` des sessions `sessions`.
///
/// # Errors
/// Mentions invalides ([`valider`]) ou sélection vide.
pub fn rendre(sessions: &[SessionEtapes], o: &Options) -> Result<DocumentRendu> {
    rendre_sans(sessions, o, &[])
}

/// Rend le document `o.profil` sans les éléments `exclusions` (indices de
/// l'[`apercu`] des mêmes sessions et du même profil).
///
/// # Errors
/// Mentions invalides ([`valider`]), sélection vide, ou exclusions demandées
/// pour l'audit (il garde tout, c'est le relevé exact).
pub fn rendre_sans(
    sessions: &[SessionEtapes],
    o: &Options,
    exclusions: &[u32],
) -> Result<DocumentRendu> {
    let mut r = Rendu::preparer(sessions, o, exclusions)?;
    Ok(r.document(sessions))
}

/// Ce qu'est un élément de l'aperçu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Genre {
    Etape,
    Repere,
    Probleme,
}

/// Un élément de la relecture : une étape, un repère ou un problème, tel
/// qu'il sortira (masqué, tronqué, mais pas encore anonymisé).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ElementApercu {
    /// L'indice stable que [`rendre_sans`] reçoit pour le retirer.
    pub index: u32,
    pub genre: Genre,
    pub machine: String,
    /// `HH:MM`, à l'heure du poste de la session (sinon suivie de « UTC »).
    pub heure: String,
    pub commande: Option<String>,
    /// Le répertoire annoncé par le serveur (OSC 7), tel que le document
    /// l'écrira : texte du serveur, non fiable, masqué comme le reste
    /// (relecture de la tâche 8 : il sortait dans la doc client sans être
    /// relu).
    pub cwd: Option<String>,
    pub code: Option<i32>,
    pub sortie: Vec<String>,
    /// Lignes de sortie omises par le nettoyage.
    pub omises: Option<usize>,
    /// Le titre d'un repère ; « titre masqué » s'il montrait un secret.
    pub repere: Option<String>,
}

/// La relecture d'un document : ses éléments, dans l'ordre chronologique
/// (les problèmes à la fin, comme dans le document), et l'empreinte qui les
/// lie à la génération.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Apercu {
    pub elements: Vec<ElementApercu>,
    /// SHA-256 (hexadécimal) du profil et de tous les éléments : la
    /// génération recalcule l'aperçu et refuse si elle diffère.
    pub empreinte: String,
}

/// L'aperçu de relecture du document `o.profil` (procédure ou doc client).
///
/// # Errors
/// Profil audit (son contenu est en clair et ne quitte Avash que chiffré),
/// mentions invalides ou sélection vide.
pub fn apercu(sessions: &[SessionEtapes], o: &Options) -> Result<Apercu> {
    if o.profil == Profil::Audit {
        bail!("l'audit n'a pas d'aperçu : il ne sort que dans son archive chiffrée");
    }
    if o.reglage.garder_secrets {
        bail!(APERCU_SANS_MOTS_DE_PASSE);
    }
    let rendu = Rendu::preparer(sessions, o, &[])?;
    let sessions: Vec<Session<'_>> = sessions.iter().map(Session::de).collect();
    let (mut vues, mut problemes, _) = rendu.vues(&sessions);
    vues.sort_by_key(|v| v.instant);
    problemes.sort_by_key(|v| v.instant);
    let mut empreinte = Empreinte::default();
    empreinte.octets(&[profil_octet(o.profil)]);
    // Le réglage aussi : un aperçu tronqué ou nettoyé ne valide pas une
    // génération entière ou brute, dont les indices et le contenu diffèrent.
    empreinte.octets(&[
        u8::from(o.reglage.nettoyer),
        u8::from(o.reglage.sorties_completes),
        u8::from(o.reglage.garder_secrets),
        u8::from(o.reglage.couleurs),
    ]);
    let mut elements = Vec::with_capacity(vues.len() + problemes.len());
    let suite = vues
        .iter()
        .map(|v| (v, false))
        .chain(problemes.iter().map(|v| (v, true)));
    for (vue, probleme) in suite {
        let genre = match (probleme, &vue.repere) {
            (true, _) => Genre::Probleme,
            (false, Some(_)) => Genre::Repere,
            (false, None) => Genre::Etape,
        };
        let repere = vue.repere.as_ref().map(|titre| match titre {
            Repere::Titre(t) => t.to_string(),
            Repere::Masque => texte(o.langue, "repere.masque").to_owned(),
        });
        let element = ElementApercu {
            index: vue.index,
            genre,
            machine: vue.machine.clone(),
            heure: heure(vue.instant, sessions[vue.session].decalage),
            commande: vue.commande.as_ref().map(|c| c.to_string()),
            cwd: vue.cwd.as_ref().map(|c| c.to_string()),
            code: vue.code,
            sortie: vue.sortie.iter().map(|l| l.to_string()).collect(),
            omises: vue.omises,
            repere,
        };
        empreinte.element(&element, vue.instant);
        elements.push(element);
    }
    Ok(Apercu {
        elements,
        empreinte: empreinte.hex(),
    })
}

fn profil_octet(p: Profil) -> u8 {
    match p {
        Profil::Procedure => 1,
        Profil::Audit => 2,
        Profil::Client => 3,
    }
}

/// L'empreinte d'un aperçu : chaque champ préfixé de sa longueur, et chaque
/// champ facultatif de sa présence, pour que deux aperçus différents ne
/// puissent pas sérialiser pareil.
#[derive(Default)]
struct Empreinte(sha2::Sha256);

impl Empreinte {
    fn octets(&mut self, b: &[u8]) {
        self.0.update((b.len() as u64).to_le_bytes());
        self.0.update(b);
    }

    fn texte(&mut self, t: Option<&str>) {
        match t {
            Some(t) => {
                self.0.update([1]);
                self.octets(t.as_bytes());
            }
            None => self.0.update([0]),
        }
    }

    fn element(&mut self, e: &ElementApercu, instant: u64) {
        self.octets(&e.index.to_le_bytes());
        self.octets(&[match e.genre {
            Genre::Etape => 1,
            Genre::Repere => 2,
            Genre::Probleme => 3,
        }]);
        self.octets(e.machine.as_bytes());
        self.octets(&instant.to_le_bytes());
        self.texte(e.commande.as_deref());
        self.texte(e.cwd.as_deref());
        match e.code {
            Some(c) => self.octets(&c.to_le_bytes()),
            None => self.octets(&[]),
        }
        self.octets(&(e.sortie.len() as u64).to_le_bytes());
        for l in &e.sortie {
            self.octets(l.as_bytes());
        }
        match e.omises {
            Some(n) => self.octets(&(n as u64).to_le_bytes()),
            None => self.octets(&[]),
        }
        self.texte(e.repere.as_deref());
    }

    fn hex(self) -> String {
        self.0
            .finalize()
            .iter()
            .fold(String::with_capacity(64), |mut s, octet| {
                let _ = write!(s, "{octet:02x}");
                s
            })
    }
}

/// Les étapes retirées du document, toutes sessions comprises, et la part
/// qui touche un secret.
#[derive(Debug, Clone, Copy, Default)]
struct Omises {
    total: usize,
    secret: usize,
}

/// Une étape prête à écrire : déjà masquée (procédure, client), pas encore
/// anonymisée (l'anonymisation suit l'ordre du document).
struct Vue {
    /// L'indice stable de l'élément (voir [`apercu`]).
    index: u32,
    session: usize,
    /// Millisecondes depuis l'époque.
    instant: u64,
    machine: String,
    commande: Option<Zeroizing<String>>,
    cwd: Option<Zeroizing<String>>,
    code: Option<i32>,
    sortie: Vec<Zeroizing<String>>,
    /// Le style de chaque caractère de `sortie`, réaligné après masquage ;
    /// vide sans couleur (ou option coupée).
    couleurs: Vec<Vec<Style>>,
    /// Une application plein écran a tourné (sortie résumée).
    plein_ecran: bool,
    omises: Option<usize>,
    repere: Option<Repere>,
    collage: bool,
    /// Audit : l'étape touche un secret.
    secret: bool,
    /// Rang chronologique parmi les commandes (les repères n'en ont pas).
    numero: usize,
}

enum Repere {
    Titre(Zeroizing<String>),
    /// Le titre montre un secret : on garde le repère, pas son texte.
    Masque,
}

/// Une session, pour le plan du document.
struct Session<'a> {
    s: &'a SessionEtapes,
    machine: String,
    ouverture: u64,
    decalage: Option<i32>,
}

struct Rendu<'a> {
    o: &'a Options,
    anon: Anonymiseur,
    /// L'audit : rien de masqué.
    clair: bool,
    /// Les indices des éléments que l'utilisateur a retirés à la relecture.
    exclusions: &'a [u32],
}

impl<'a> Session<'a> {
    fn de(s: &'a SessionEtapes) -> Self {
        Session {
            machine: machine_de(s),
            ouverture: millis(s.resume.ouverture),
            decalage: s.resume.decalage_min,
            s,
        }
    }
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// La machine d'une session, comme le modèle la nomme (alias, sinon
/// `utilisateur@hôte`) : une session sans étape a quand même sa section.
fn machine_de(s: &SessionEtapes) -> String {
    s.etapes.first().map_or_else(
        || {
            if s.resume.alias.is_empty() {
                format!("{}@{}", s.resume.utilisateur, s.resume.hote)
            } else {
                s.resume.alias.clone()
            }
        },
        |e| e.machine.clone(),
    )
}

impl<'a> Rendu<'a> {
    fn preparer(sessions: &[SessionEtapes], o: &'a Options, exclusions: &'a [u32]) -> Result<Self> {
        valider(&o.mentions)?;
        super::mentions::borner_longueur("titre", &o.titre)?;
        super::mentions::borner_longueur("auteur", &o.auteur)?;
        if sessions.is_empty() {
            bail!("aucune session à mettre dans le document");
        }
        if o.profil == Profil::Audit && !exclusions.is_empty() {
            bail!("l'audit garde tout : aucune étape ne s'en retire");
        }
        if o.reglage.garder_secrets && o.profil != Profil::Procedure {
            bail!(MOTS_DE_PASSE_PROCEDURE_SEULEMENT);
        }
        Ok(Rendu {
            o,
            anon: Anonymiseur::nouveau(sessions, o.reutilisable && o.profil != Profil::Audit),
            // L'audit, et la procédure aux mots de passe en clair (choix du
            // mainteneur, 30 novembre 2026) : rien de masqué.
            clair: o.profil == Profil::Audit || o.reglage.garder_secrets,
            exclusions,
        })
    }

    fn tx(&self, cle: &'static str) -> &'static str {
        texte(self.o.langue, cle)
    }

    fn tx_avec(&self, cle: &'static str, valeurs: &[(&str, &str)]) -> String {
        texte_avec(self.o.langue, cle, valeurs)
    }

    /// « : » précédé d'une espace en français, pas en anglais.
    fn deux_points(&self) -> &'static str {
        match self.o.langue {
            Langue::Fr => " : ",
            Langue::En => ": ",
        }
    }

    /// Texte libre anonymisé (procédure réutilisable) puis échappé ; les
    /// marques sont écrites en code (`` `<SERVER_1>` ``), lisibles telles
    /// quelles dans le `.md` brut.
    fn libre(&mut self, s: &str) -> Zeroizing<String> {
        let mut r = Zeroizing::new(String::with_capacity(2 * s.len() + 16));
        let mut apres_marque = false;
        for m in self.anon.morceaux(s) {
            match m {
                Morceau::Texte(t) => {
                    r.push_str(&echapper(&t));
                    apres_marque = false;
                }
                Morceau::Marque(m) => {
                    // Deux marques collées (`web (prod)ada`) partagent un
                    // seul code : deux codes accolés, `` `a``b` ``, se
                    // liraient comme un seul code qui contient `` `` ``.
                    if apres_marque {
                        r.pop();
                    } else {
                        r.push('`');
                    }
                    r.push_str(&m);
                    r.push('`');
                    apres_marque = true;
                }
            }
        }
        r
    }

    fn document(&mut self, sessions: &[SessionEtapes]) -> DocumentRendu {
        let sessions: Vec<Session<'_>> = sessions.iter().map(Session::de).collect();
        let (mut vues, mut problemes, omises) = self.vues(&sessions);
        // Les éléments retirés à la relecture ne comptent nulle part : ni
        // dans la numérotation, ni dans les passages, ni dans l'en-tête.
        vues.retain(|v| !self.exclusions.contains(&v.index));
        problemes.retain(|v| !self.exclusions.contains(&v.index));
        vues.sort_by_key(|v| v.instant);
        problemes.sort_by_key(|v| v.instant);
        let mut numero = 0;
        for v in &mut vues {
            if v.repere.is_none() {
                numero += 1;
                v.numero = numero;
            }
        }
        let passages = passages(&vues);
        let machines = ordre_des_machines(&sessions, &vues);

        // L'anonymisation numérote dans l'ordre du document : on écrit donc
        // dans cet ordre (titre, en-tête, sections, problèmes), et l'on ne
        // pose la table qu'à la fin, en tête.
        let titre = if self.o.titre.trim().is_empty() {
            self.tx(match self.o.profil {
                Profil::Procedure => "titre.procedure",
                Profil::Client => "titre.client",
                Profil::Audit => "titre.audit",
            })
            .to_owned()
        } else {
            self.o.titre.clone()
        };
        let titre = self.libre(&titre);
        let entete = self.entete(&sessions, &vues, &passages, &machines, omises);
        // Une chaîne qui grandit laisse son ancien tampon au tas sans
        // l'effacer : on réserve d'emblée large (l'audit y met des secrets).
        let mut corps = Zeroizing::new(String::with_capacity(capacite(&sessions)));
        for m in &machines {
            self.section(&mut corps, m, &sessions, &vues, &passages);
        }
        self.problemes(&mut corps, &sessions, &problemes);
        if self.clair {
            self.secrets(&mut corps, &sessions);
        }

        let mut md = Zeroizing::new(String::with_capacity(
            corps.len() + entete.len() + titre.len() + MARGE_TETE,
        ));
        let images = self.timbres(&mut md);
        md.push_str("# ");
        md.push_str(&titre);
        md.push_str("\n\n");
        if self.clair {
            md.push_str("> **");
            md.push_str(self.tx(match self.o.profil {
                Profil::Audit => "audit.avertissement",
                _ => "procedure.avertissement_mdp",
            }));
            md.push_str("**\n\n");
        }
        self.table(&mut md);
        md.push_str(&entete);
        md.push_str(&corps);
        self.niveau_en_fin(&mut md);
        DocumentRendu { md, images }
    }

    /// Les étapes et les problèmes de toutes les sessions, masqués selon le
    /// profil. Chaque élément reçoit son indice stable dans l'ordre où il
    /// naît ici (session par session, étapes puis problèmes) : l'aperçu et le
    /// document appellent tous deux cette fonction sur les mêmes sessions.
    fn vues(&self, sessions: &[Session<'_>]) -> (Vec<Vue>, Vec<Vue>, Omises) {
        let mut omises = Omises::default();
        let mut vues = Vec::new();
        let mut problemes = Vec::new();
        let mut index: u32 = 0;
        let mut suivant = |mut v: Vue| {
            v.index = index;
            index = index.saturating_add(1);
            v
        };
        for (i, s) in sessions.iter().enumerate() {
            if self.o.profil == Profil::Audit {
                let n = nettoyer(&s.s.etapes, Profil::Audit);
                for e in &n.etapes {
                    vues.push(suivant(self.vue(e, i, s, false)));
                    if e.commande.is_some() && e.code.is_some_and(|c| c != 0) {
                        problemes.push(suivant(self.vue(e, i, s, false)));
                    }
                }
                continue;
            }
            // Premier masquage, sur les sorties entières (voir le module) ;
            // aucun pour la procédure aux mots de passe en clair.
            let premasquees: Vec<Etape> = s
                .s
                .etapes
                .iter()
                .map(|e| {
                    let mut c = e.clone();
                    if !self.o.reglage.couleurs {
                        c.couleurs.clear();
                    }
                    if !self.clair {
                        let mut brute = std::mem::replace(&mut c.sortie, masquer_sortie(&e.sortie));
                        c.couleurs = realigner_lignes(&brute, &c.couleurs, &c.sortie);
                        brute.zeroize();
                    }
                    c
                })
                .collect();
            let n = nettoyer_avec(&premasquees, self.o.profil, self.o.reglage);
            omises.total += n.omises;
            omises.secret += n.omises_secret;
            // Par précaution : le nettoyage ne rend jamais une commande
            // marquée, mais rien de marqué ne passe ce point quoi qu'il en
            // soit (un repère marqué reste, titre masqué).
            let garder = |e: &&Etape| e.repere.is_some() || !e.retiree_secret || self.clair;
            for e in n.etapes.iter().filter(garder) {
                vues.push(suivant(self.vue(e, i, s, false)));
            }
            for e in n
                .problemes
                .iter()
                .filter(|e| !e.retiree_secret || self.clair)
            {
                problemes.push(suivant(self.vue(e, i, s, true)));
            }
        }
        (vues, problemes, omises)
    }

    fn vue(&self, e: &Etape, rang: usize, s: &Session<'_>, probleme: bool) -> Vue {
        let mut sortie: Vec<String> = e.sortie.clone();
        // Les couleurs : jamais pour l'audit, ni option coupée.
        let mut couleurs: Vec<Vec<Style>> = if self.o.profil == Profil::Audit
            || !self.o.reglage.couleurs
            || e.couleurs.len() != e.sortie.len()
        {
            Vec::new()
        } else {
            e.couleurs.clone()
        };
        let mut omises = None;
        if self.o.profil != Profil::Audit {
            // La mention du nettoyage : en fin pour une étape, en tête pour un
            // problème (il garde la fin de la sortie).
            let rang_mention = if probleme {
                0
            } else {
                sortie.len().saturating_sub(1)
            };
            if let Some(n) = sortie.get(rang_mention).and_then(|l| lignes_omises(l)) {
                omises = Some(n);
                sortie.remove(rang_mention);
                if couleurs.len() > rang_mention {
                    couleurs.remove(rang_mention);
                }
            }
            if !self.clair {
                let masquee = masquer_sortie(&sortie);
                let mut brute = std::mem::replace(&mut sortie, masquee);
                couleurs = realigner_lignes(&brute, &couleurs, &sortie);
                brute.zeroize();
            }
        }
        let masquer = |t: &str| -> Zeroizing<String> {
            if self.clair {
                Zeroizing::new(t.to_owned())
            } else {
                Zeroizing::new(masquer_secrets(t))
            }
        };
        // Titre de repère et répertoire : ni commande ni sortie, les deux
        // heuristiques passent (fermé par défaut : `NOM=valeur`, jetons).
        let masquer_libre = |t: &str| -> Zeroizing<String> {
            if self.clair {
                Zeroizing::new(t.to_owned())
            } else {
                let c = Zeroizing::new(masquer_secrets(t));
                let mut v = masquer_sortie(std::slice::from_ref(&*c));
                Zeroizing::new(v.pop().unwrap_or_default())
            }
        };
        let repere = e.repere.as_deref().map(|t| {
            if !self.clair && e.retiree_secret {
                Repere::Masque
            } else {
                Repere::Titre(masquer_libre(t))
            }
        });
        Vue {
            index: 0,
            session: rang,
            instant: s.ouverture.saturating_add(e.t),
            machine: e.machine.clone(),
            commande: e.commande.as_deref().map(masquer),
            cwd: e.cwd.as_deref().map(masquer_libre),
            code: e.code,
            sortie: sortie.into_iter().map(Zeroizing::new).collect(),
            couleurs,
            plein_ecran: e.plein_ecran,
            omises,
            repere,
            collage: e.collage,
            secret: e.retiree_secret,
            numero: 0,
        }
    }

    fn entete(
        &mut self,
        sessions: &[Session<'_>],
        vues: &[Vue],
        passages: &[Passage],
        machines: &[String],
        omises: Omises,
    ) -> Zeroizing<String> {
        let dp = self.deux_points();
        let mut s = Zeroizing::new(String::new());
        let debut = sessions.iter().map(|x| x.ouverture).min().unwrap_or(0);
        let premiere = sessions.iter().min_by_key(|x| x.ouverture);
        let decalage = premiere.and_then(|x| x.decalage);
        let fin = sessions
            .iter()
            .map(|x| {
                let fin_session = x.s.resume.fin.map_or(0, millis);
                let derniere =
                    x.s.etapes
                        .last()
                        .map_or(0, |e| x.ouverture.saturating_add(e.t));
                fin_session.max(derniere).max(x.ouverture)
            })
            .chain(vues.iter().map(|v| v.instant))
            .max()
            .unwrap_or(debut);
        let profil = self.tx(match self.o.profil {
            Profil::Procedure => "profil.procedure",
            Profil::Client => "profil.client",
            Profil::Audit => "profil.audit",
        });
        let (date, heure_debut) = civil(debut, decalage);
        let noms: Vec<String> = machines.iter().map(|m| self.libre(m).to_string()).collect();
        let lignes = [
            (self.tx("entete.document"), profil.to_owned()),
            (self.tx("entete.date"), format!("{date}, {heure_debut}")),
            (self.tx("entete.duree"), duree(fin.saturating_sub(debut))),
            (self.tx("entete.machines"), noms.join(", ")),
            (self.tx("entete.auteur"), echapper(&self.o.auteur)),
        ];
        // Les étapes que le nettoyage a retirées, et celles qui touchent un
        // secret : dites, jamais montrées (signalé sur la 0.18.0).
        let omises = (omises.total > 0).then(|| {
            let n = omises.total.to_string();
            let valeur = if omises.secret > 0 {
                self.tx_avec(
                    "entete.omises_secret",
                    &[("n", &n), ("s", &omises.secret.to_string())],
                )
            } else {
                n
            };
            (self.tx("entete.omises"), valeur)
        });
        // Les commandes que le shell dit avoir lancées et que le relevé n'a
        // pas : dites dans tous les profils, audit compris (ticket #221 :
        // une commande tapée en avance manquait sans que rien ne le dise).
        let sans_releve: usize = sessions.iter().map(|x| x.s.sans_releve).sum();
        let sans_releve =
            (sans_releve > 0).then(|| (self.tx("entete.sans_releve"), sans_releve.to_string()));
        for (cle, valeur) in lignes.into_iter().chain(omises).chain(sans_releve) {
            s.push_str("- ");
            s.push_str(cle);
            s.push_str(dp);
            s.push_str(&valeur);
            s.push('\n');
        }
        if !passages.is_empty() {
            s.push_str("\n**");
            s.push_str(self.tx("entete.chronologie"));
            s.push_str("**\n\n");
            for p in passages {
                let decalage = sessions[vues[p.debut].session].decalage;
                let h = heure(vues[p.debut].instant, decalage);
                let m = self.libre(&p.machine);
                let _ = writeln!(s, "- {h}, {}", m.as_str());
            }
        }
        s.push('\n');
        s
    }

    fn section(
        &mut self,
        md: &mut String,
        machine: &str,
        sessions: &[Session<'_>],
        vues: &[Vue],
        passages: &[Passage],
    ) {
        let nom = self.libre(machine);
        md.push_str("## ");
        md.push_str(&nom);
        md.push_str("\n\n");
        // L'état d'intégrité de chaque session de la machine, en tête.
        for x in sessions.iter().filter(|x| x.machine == machine) {
            let heure = heure(x.ouverture, x.decalage);
            let ligne = match &x.s.resume.etat {
                Etat::Intacte => continue,
                // Ouverte dans un onglet pendant la génération : sans `end`,
                // elle se relit tronquée, mais elle n'est pas abîmée.
                Etat::Tronquee if x.s.resume.en_cours => {
                    self.tx_avec("session.en_cours", &[("heure", &heure)])
                }
                Etat::Tronquee => self.tx_avec("session.tronquee", &[("heure", &heure)]),
                // Un motif fixe et traduit, jamais la raison brute, qui peut
                // porter un chemin local ou une erreur du système.
                Etat::Alteree(raison) => {
                    let motif = self.tx(cle_d_alteration(raison));
                    self.tx_avec("session.alteree", &[("motif", motif), ("heure", &heure)])
                }
            };
            md.push_str("> **");
            md.push_str(&ligne);
            md.push_str("**\n\n");
        }
        let siens: Vec<&Passage> = passages.iter().filter(|p| p.machine == machine).collect();
        if siens.is_empty() {
            md.push_str(self.tx("section.vide"));
            md.push_str("\n\n");
        }
        for (k, p) in siens.iter().enumerate() {
            if k > 0 {
                let v = &vues[p.debut];
                let heure = heure(v.instant, sessions[v.session].decalage);
                let titre =
                    self.tx_avec("section.reprise", &[("machine", &nom), ("heure", &heure)]);
                md.push_str("### ");
                md.push_str(&titre);
                md.push_str("\n\n");
            }
            // Un repère est un titre de niveau 3 sous la section, de niveau 4
            // sous une reprise : aucun niveau sauté.
            let niveau = if k == 0 { "### " } else { "#### " };
            for v in &vues[p.debut..p.fin] {
                self.etape(md, v, sessions[v.session].decalage, niveau);
            }
        }
    }

    fn etape(&mut self, md: &mut String, v: &Vue, decalage: Option<i32>, niveau: &str) {
        let heure = heure(v.instant, decalage);
        if let Some(r) = &v.repere {
            let titre = match r {
                Repere::Titre(t) => self.libre(t),
                Repere::Masque => Zeroizing::new(format!("*{}*", self.tx("repere.masque"))),
            };
            md.push_str(niveau);
            md.push_str(self.tx("repere"));
            md.push_str(self.deux_points());
            md.push_str(&titre);
            let _ = write!(md, " ({heure})\n\n");
            return;
        }
        let mut tete = format!(
            "**{}** · {heure}",
            self.tx_avec("etape", &[("n", &v.numero.to_string())])
        );
        if let Some(c) = v.code.filter(|&c| c != 0) {
            tete.push_str(" · ");
            tete.push_str(&self.tx_avec("etape.code", &[("code", &c.to_string())]));
        }
        if v.collage {
            tete.push_str(" · ");
            tete.push_str(self.tx("etape.collage"));
        }
        if self.clair && v.secret {
            tete.push_str(" · *");
            tete.push_str(self.tx(match self.o.profil {
                Profil::Audit => "etape.secret",
                _ => "etape.secret_garde",
            }));
            tete.push('*');
        }
        md.push_str(&tete);
        md.push_str("\n\n");
        self.cwd(md, v);
        self.blocs(md, v);
    }

    fn cwd(&mut self, md: &mut String, v: &Vue) {
        if let Some(cwd) = &v.cwd {
            let c = self.libre(cwd);
            md.push('*');
            md.push_str(self.tx("etape.cwd"));
            md.push('*');
            md.push_str(self.deux_points());
            md.push_str(&c);
            md.push_str("\n\n");
        }
    }

    /// La commande et la sortie, chacune dans son bloc de code.
    fn blocs(&mut self, md: &mut String, v: &Vue) {
        if let Some(c) = &v.commande {
            let c = self.anon.appliquer(c);
            bloc(md, "sh", c.lines());
        }
        if !v.sortie.is_empty() {
            let lignes: Vec<Zeroizing<String>> =
                v.sortie.iter().map(|l| self.anon.appliquer(l)).collect();
            if v.couleurs.len() == v.sortie.len() && v.couleurs.iter().any(|s| a_du_style(s)) {
                // L'anonymisation a pu remplacer du texte : les styles sont
                // réalignés une dernière fois, sur ce qui sort.
                let styles: Vec<Vec<Style>> = v
                    .sortie
                    .iter()
                    .zip(&v.couleurs)
                    .zip(&lignes)
                    .map(|((avant, st), apres)| realigner(avant, st, apres))
                    .collect();
                bloc_pre(
                    md,
                    lignes
                        .iter()
                        .zip(&styles)
                        .map(|(l, s)| (l.as_str(), s.as_slice())),
                );
            } else {
                bloc(md, "text", lignes.iter().map(|l| l.as_str()));
            }
        }
        if v.plein_ecran {
            md.push('*');
            md.push_str(self.tx("etape.plein_ecran"));
            md.push_str("*\n\n");
        }
        if let Some(n) = v.omises {
            md.push('*');
            md.push_str(&self.tx_avec("etape.omises", &[("n", &n.to_string())]));
            md.push_str("*\n\n");
        }
    }

    fn problemes(&mut self, md: &mut String, sessions: &[Session<'_>], problemes: &[Vue]) {
        md.push_str("## ");
        md.push_str(self.tx("problemes.titre"));
        md.push_str("\n\n");
        if problemes.is_empty() {
            md.push_str(self.tx("problemes.aucun"));
            md.push_str("\n\n");
            return;
        }
        for v in problemes {
            let heure = heure(v.instant, sessions[v.session].decalage);
            let m = self.libre(&v.machine);
            let _ = write!(md, "### {}, {heure}\n\n", m.as_str());
            if let Some(c) = v.code {
                md.push_str(&self.tx_avec("etape.code", &[("code", &c.to_string())]));
                md.push_str("\n\n");
            }
            self.cwd(md, v);
            self.blocs(md, v);
        }
    }

    /// Audit : les secrets tapés, tels qu'enregistrés.
    fn secrets(&self, md: &mut String, sessions: &[Session<'_>]) {
        md.push_str("## ");
        md.push_str(self.tx("secrets.titre"));
        md.push_str("\n\n");
        let mut aucun = true;
        for x in sessions {
            for saisie in &x.s.saisies_secretes {
                aucun = false;
                let heure = heure(x.ouverture.saturating_add(saisie.t), x.decalage);
                let origine = self.tx(match saisie.origine {
                    OrigineSecret::NoEcho => "origine.no_echo",
                    OrigineSecret::Prompt => "origine.prompt",
                    OrigineSecret::Injected => "origine.injected",
                });
                let _ = write!(md, "- {}, {heure}, {origine}\n\n", echapper(&x.machine));
                let visible = Zeroizing::new(controles_visibles(&saisie.texte));
                bloc(md, "text", std::iter::once(visible.as_str()));
            }
        }
        if aucun {
            md.push_str(self.tx("secrets.aucun"));
            md.push_str("\n\n");
        }
    }

    /// Les timbres en tête (conception 6.14) ; rend les images.
    fn timbres(&self, md: &mut String) -> Vec<(String, Vec<u8>)> {
        let libelles = libelle(&self.o.mentions);
        let mut images: Vec<(String, Vec<u8>)> = libelles
            .iter()
            .enumerate()
            .map(|(i, (t, c))| {
                (
                    format!("images/timbre-{}.svg", i + 1),
                    timbre_svg(t, *c).into_bytes(),
                )
            })
            .collect();
        let image = |md: &mut String, alt: &str, chemin: &str| {
            let _ = write!(md, "![{}]({chemin})\n\n", echapper(alt));
        };
        if let Some((niveau, champs)) = &self.o.mentions.classification {
            // Couverture : le niveau avec sa phrase légale, puis Spécial
            // France, puis les champs de première page.
            let chemin = "images/timbre-couverture.svg".to_owned();
            images.push((chemin.clone(), timbre_couverture_svg(*niveau).into_bytes()));
            image(md, &libelles[0].0, &chemin);
            for (i, (t, _)) in libelles.iter().enumerate().skip(1) {
                image(md, t, &images[i].0);
            }
            let dp = self.deux_points();
            let mut champ = |cle: &'static str, valeur: &str| {
                let _ = writeln!(md, "- {}{dp}{}", self.tx(cle), echapper(valeur));
            };
            champ("classif.echeance", &champs.echeance);
            champ("classif.autorite", &champs.autorite);
            champ("classif.auteur", &champs.auteur);
            champ("classif.date", &champs.date_emission);
            champ("classif.enregistrement", &champs.enregistrement);
            if let Some(r) = &champs.reference {
                champ("classif.reference", r);
            }
            if let Some((n, total)) = champs.exemplaire {
                let _ = writeln!(
                    md,
                    "- {}",
                    self.tx_avec(
                        "classif.exemplaire",
                        &[("n", &n.to_string()), ("total", &total.to_string())]
                    )
                );
            }
            md.push('\n');
        } else {
            for (i, (t, _)) in libelles.iter().enumerate() {
                image(md, t, &images[i].0);
            }
        }
        images
    }

    /// Le niveau (classification ou protection) rappelé en fin de document ;
    /// Spécial France n'y est pas (haut de page seulement).
    fn niveau_en_fin(&self, md: &mut String) {
        let m = &self.o.mentions;
        if m.classification.is_none() && m.protection == Protection::Aucune {
            return;
        }
        let libelles = libelle(m);
        md.push_str("---\n\n");
        let _ = writeln!(md, "![{}](images/timbre-1.svg)", echapper(&libelles[0].0));
    }

    /// La table de correspondance de la procédure réutilisable.
    fn table(&self, md: &mut String) {
        if !self.anon.actif() {
            return;
        }
        md.push_str("## ");
        md.push_str(self.tx("reutilisable.titre"));
        md.push_str("\n\n");
        md.push_str(self.tx("reutilisable.intro"));
        md.push_str("\n\n");
        if self.anon.table().next().is_none() {
            return;
        }
        let _ = writeln!(
            md,
            "| {} | {} |\n|---|---|",
            self.tx("reutilisable.marque"),
            self.tx("reutilisable.valeur")
        );
        // La marque en code (`<` et `>` y sont littéraux), la valeur
        // échappée, `|` compris.
        for (marque, valeur) in self.anon.table() {
            let _ = writeln!(md, "| `{marque}` | {} |", echapper(valeur));
        }
        md.push('\n');
    }
}

/// Les styles de chaque ligne de `avant` réalignés sur la ligne de même rang
/// de `apres` (le masquage garde le nombre de lignes) ; vide si `styles`
/// l'est ou ne suit pas `avant`.
fn realigner_lignes(avant: &[String], styles: &[Vec<Style>], apres: &[String]) -> Vec<Vec<Style>> {
    if styles.len() != avant.len() || avant.len() != apres.len() {
        return Vec::new();
    }
    avant
        .iter()
        .zip(styles)
        .zip(apres)
        .map(|((a, s), b)| realigner(a, s, b))
        .collect()
}

/// Un passage sur une machine : des étapes consécutives (dans l'ordre
/// chronologique) de la même machine, `vues[debut..fin]`.
struct Passage {
    machine: String,
    debut: usize,
    fin: usize,
}

fn passages(vues: &[Vue]) -> Vec<Passage> {
    let mut v: Vec<Passage> = Vec::new();
    for (i, vue) in vues.iter().enumerate() {
        match v.last_mut() {
            Some(p) if p.machine == vue.machine => p.fin = i + 1,
            _ => v.push(Passage {
                machine: vue.machine.clone(),
                debut: i,
                fin: i + 1,
            }),
        }
    }
    v
}

/// Les machines dans l'ordre de leur première activité : la première étape,
/// ou l'ouverture d'une session qui n'en a pas.
fn ordre_des_machines(sessions: &[Session<'_>], vues: &[Vue]) -> Vec<String> {
    let mut premieres: Vec<(u64, String)> = Vec::new();
    let mut noter = |instant: u64, machine: &str| {
        if let Some(p) = premieres.iter_mut().find(|(_, m)| m == machine) {
            p.0 = p.0.min(instant);
        } else {
            premieres.push((instant, machine.to_owned()));
        }
    };
    for v in vues {
        noter(v.instant, &v.machine);
    }
    for (i, x) in sessions.iter().enumerate() {
        if !vues.iter().any(|v| v.session == i) {
            noter(x.ouverture, &x.machine);
        }
    }
    // Tri stable : à égalité, l'ordre des sessions.
    premieres.sort_by_key(|(t, _)| *t);
    premieres.into_iter().map(|(_, m)| m).collect()
}

fn lignes_omises(ligne: &str) -> Option<usize> {
    ligne
        .strip_prefix(OMISES_AVANT)?
        .strip_suffix(OMISES_APRES)?
        .parse()
        .ok()
}

/// Date (`AAAA-MM-JJ`) et heure (`HH:MM`, suivie de « UTC » sans décalage
/// connu) d'un instant en millisecondes.
fn civil(instant: u64, decalage: Option<i32>) -> (String, String) {
    let secondes = i64::try_from(instant / 1000).unwrap_or(i64::MAX);
    let local = secondes
        .saturating_add(i64::from(decalage.unwrap_or(0)) * 60)
        .max(0);
    let h = horodatage(u64::try_from(local).unwrap_or(0));
    let part = |r: std::ops::Range<usize>| h.get(r).unwrap_or("??").to_owned();
    let date = format!("{}-{}-{}", part(0..4), part(4..6), part(6..8));
    let mut heure = format!("{}:{}", part(9..11), part(11..13));
    if decalage.is_none() {
        heure.push_str(" UTC");
    }
    (date, heure)
}

fn heure(instant: u64, decalage: Option<i32>) -> String {
    civil(instant, decalage).1
}

fn duree(ms: u64) -> String {
    let minutes = ms / 60_000;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    }
}

/// La ponctuation qui ouvre une construction Markdown en milieu de ligne
/// (emphase, code, lien, image, HTML, entité, tableau, barré, maths de
/// GitLab, notes, attributs) : elle prend une barre oblique inverse.
/// `- . : @ / ( ) + =` restent lisibles : aucun texte libre n'est posé en
/// début de ligne (toujours derrière `# `, `- `, `> **`, `| `…, donc ni
/// liste ni titre), et `(` n'ouvre une cible de lien qu'après un `]`, qui
/// est échappé (relecture de la tâche 6 : `srv-web.client.fr` et
/// `/var/www/html` doivent se lire tels quels dans le `.md`). Les liens
/// automatiques de GFM (`https://…`) restent possibles : leur texte est
/// l'adresse elle-même, rien n'y est caché. `@` n'est pas échappé non plus
/// (décision du contrôleur, tour 2) : le document est un fichier ou un PDF,
/// pas un message de forge ; collé tel quel dans un ticket ou un commentaire
/// GitHub ou GitLab, un `@nom` (`ada@srv-web`, `bob@db01`) y notifierait le
/// compte de ce nom, s'il existe.
const A_ECHAPPER: &[char] = &[
    '\\', '`', '*', '_', '[', ']', '<', '>', '!', '&', '|', '#', '~', '$', '^', '{', '}',
];

/// Échappe un texte libre pour le Markdown, sur une seule ligne :
/// [`A_ECHAPPER`] prend une barre oblique inverse (ce que `CommonMark`
/// garantit littéral), tout caractère [`super::mentions::interdit`] devient
/// une espace.
pub(super) fn echapper(s: &str) -> String {
    let mut r = String::with_capacity(2 * s.len());
    for c in s.chars() {
        if A_ECHAPPER.contains(&c) {
            r.push('\\');
            r.push(c);
        } else if super::mentions::interdit(c) {
            // Contrôles, contrôles bidirectionnels et non-caractères : une
            // espace (revue finale de la phase 2).
            r.push(' ');
        } else {
            r.push(c);
        }
    }
    r
}

/// Un bloc de code, clôturé par plus d'accents graves que la plus longue
/// suite qu'il contient (au moins trois). Les touches de contrôle restantes
/// (hors tabulation) deviennent `U+FFFD` : un retour chariot isolé ne doit
/// rien réécrire à l'affichage.
pub(super) fn bloc<'s>(md: &mut String, info: &str, lignes: impl Iterator<Item = &'s str> + Clone) {
    let mut plus_longue = 0;
    for l in lignes.clone() {
        let mut courante = 0;
        for c in l.chars() {
            if c == '`' {
                courante += 1;
                plus_longue = plus_longue.max(courante);
            } else {
                courante = 0;
            }
        }
    }
    let cloture = "`".repeat((plus_longue + 1).max(3));
    md.push_str(&cloture);
    md.push_str(info);
    md.push('\n');
    for l in lignes {
        for c in l.chars() {
            // Les contrôles bidirectionnels aussi : dans un bloc de code, ils
            // retourneraient à l'affichage une commande ou une sortie.
            if super::mentions::interdit(c) && c != '\t' {
                md.push('\u{FFFD}');
            } else {
                md.push(c);
            }
        }
        md.push('\n');
    }
    md.push_str(&cloture);
    md.push_str("\n\n");
}

/// Les touches de contrôle d'une saisie, rendues lisibles (`\r`, `\u{7f}`)
/// pour l'audit.
fn controles_visibles(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() {
            r.extend(c.escape_debug());
        } else {
            r.push(c);
        }
    }
    r
}

/// Le libellé du motif d'une altération (voir [`motif_d_alteration`]).
fn cle_d_alteration(raison: &str) -> &'static str {
    match motif_d_alteration(raison) {
        "manquante" => "alteration.manquante",
        "renommee" => "alteration.renommee",
        "hors_index" => "alteration.hors_index",
        "cle_absente" => "alteration.cle_absente",
        "sceau" => "alteration.sceau",
        "entete" => "alteration.entete",
        "nom" => "alteration.nom",
        _ => "alteration.illisible",
    }
}
