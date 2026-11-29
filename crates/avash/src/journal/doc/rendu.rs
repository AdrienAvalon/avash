//! Le rendu Markdown des trois documents d'une intervention : procédure,
//! documentation client et audit (conception 6.8, 6.14 et 6.15 ; phase 2,
//! tâche 6).
//!
//! # Ce qui sort, et ce qui ne sort jamais
//!
//! - **Procédure et doc client** : les étapes passent d'abord par
//!   [`nettoyer`] (qui ne reprend jamais une étape `retiree_secret`), puis
//!   chaque commande, titre de repère et répertoire par
//!   [`masquer_secrets`], et chaque sortie par [`masquer_sortie`]. Les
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
//! Les noms d'hôtes, les alias, les adresses IP (v4 et v6, celles des
//! sessions et toute adresse écrite dans une commande ou une sortie) et les
//! noms d'utilisateurs sont remplacés par `<SERVER_n>`, `<IP_n>`,
//! `<USER_n>`, numérotés dans l'ordre de leur première apparition dans le
//! document, **après** le masquage, avec une table de correspondance en
//! tête. Un nom n'est remplacé qu'en mot entier (`ada` n'est pas touché dans
//! `adapter`) ; le point n'est pas une frontière de mot pour cette règle,
//! pour que `srv-web.local` devienne `<SERVER_1>.local`. L'audit n'est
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
//! « Fichiers modifiés » et « Transferts » viendront avec la phase 5 : rien
//! ne les alimente encore, et le document ne les annonce pas vides. La
//! pagination, « PAS DE TEXTE » et la référence répétée sur chaque page sont
//! l'affaire du PDF (phase 4) : le Markdown ne les simule pas.
//!
//! # Sûreté du Markdown
//!
//! Commandes et sorties vont dans des blocs de code délimités par une
//! clôture plus longue que toute suite d'accents graves qu'elles
//! contiennent ; une sortie qui affiche trois accents graves ne ferme donc pas son bloc.
//! Le reste du texte venu de l'utilisateur ou du serveur (titres, repères,
//! alias, motifs, champs de classification) est échappé : toute ponctuation
//! ASCII est précédée d'une barre oblique inverse, ce qui neutralise le HTML
//! brut, les liens, les images et les titres injectés.

use super::masquage::masquer_sortie;
use super::mentions::{libelle, timbre_couverture_svg, timbre_svg, valider, Mentions, Protection};
use super::modele::{Etape, SessionEtapes};
use super::nettoyage::{nettoyer, Profil};
use super::textes::{texte, texte_avec};
use crate::enregistrement::horodatage;
use crate::journal::{Etat, OrigineSecret};
use crate::journal_commandes::masquer_secrets;
use anyhow::{bail, Result};
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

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
}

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
    valider(&o.mentions)?;
    if sessions.is_empty() {
        bail!("aucune session à mettre dans le document");
    }
    let mut r = Rendu {
        o,
        anon: Anonymiseur::nouveau(sessions, o.reutilisable && o.profil != Profil::Audit),
        clair: o.profil == Profil::Audit,
    };
    Ok(r.document(sessions))
}

/// Une étape prête à écrire : déjà masquée (procédure, client), pas encore
/// anonymisée (l'anonymisation suit l'ordre du document).
struct Vue {
    session: usize,
    /// Millisecondes depuis l'époque.
    instant: u64,
    machine: String,
    commande: Option<Zeroizing<String>>,
    cwd: Option<Zeroizing<String>>,
    code: Option<i32>,
    sortie: Vec<Zeroizing<String>>,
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

impl Rendu<'_> {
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

    /// Texte libre anonymisé (procédure réutilisable) puis échappé.
    fn libre(&mut self, s: &str) -> Zeroizing<String> {
        let a = self.anon.appliquer(s);
        Zeroizing::new(echapper(&a))
    }

    fn document(&mut self, sessions: &[SessionEtapes]) -> DocumentRendu {
        let sessions: Vec<Session<'_>> = sessions
            .iter()
            .map(|s| Session {
                machine: machine_de(s),
                ouverture: millis(s.resume.ouverture),
                decalage: s.resume.decalage_min,
                s,
            })
            .collect();
        let (mut vues, mut problemes) = self.vues(&sessions);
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
        let entete = self.entete(&sessions, &vues, &passages, &machines);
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
            md.push_str(self.tx("audit.avertissement"));
            md.push_str("**\n\n");
        }
        self.table(&mut md);
        md.push_str(&entete);
        md.push_str(&corps);
        self.niveau_en_fin(&mut md);
        DocumentRendu { md, images }
    }

    /// Les étapes et les problèmes de toutes les sessions, masqués selon le
    /// profil.
    fn vues(&self, sessions: &[Session<'_>]) -> (Vec<Vue>, Vec<Vue>) {
        let mut vues = Vec::new();
        let mut problemes = Vec::new();
        for (i, s) in sessions.iter().enumerate() {
            if self.clair {
                let n = nettoyer(&s.s.etapes, Profil::Audit);
                for e in &n.etapes {
                    vues.push(self.vue(e, i, s, false));
                    if e.commande.is_some() && e.code.is_some_and(|c| c != 0) {
                        problemes.push(self.vue(e, i, s, false));
                    }
                }
                continue;
            }
            // Premier masquage, sur les sorties entières (voir le module).
            let premasquees: Vec<Etape> =
                s.s.etapes
                    .iter()
                    .map(|e| {
                        let mut c = e.clone();
                        c.sortie = masquer_sortie(&e.sortie);
                        c
                    })
                    .collect();
            let n = nettoyer(&premasquees, self.o.profil);
            // Par précaution : le nettoyage ne rend jamais une commande
            // marquée, mais rien de marqué ne passe ce point quoi qu'il en
            // soit (un repère marqué reste, titre masqué).
            for e in n
                .etapes
                .iter()
                .filter(|e| e.repere.is_some() || !e.retiree_secret)
            {
                vues.push(self.vue(e, i, s, false));
            }
            for e in n.problemes.iter().filter(|e| !e.retiree_secret) {
                problemes.push(self.vue(e, i, s, true));
            }
        }
        (vues, problemes)
    }

    fn vue(&self, e: &Etape, rang: usize, s: &Session<'_>, probleme: bool) -> Vue {
        let mut sortie: Vec<String> = e.sortie.clone();
        let mut omises = None;
        if !self.clair {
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
            }
            sortie = masquer_sortie(&sortie);
        }
        let masquer = |t: &str| -> Zeroizing<String> {
            if self.clair {
                Zeroizing::new(t.to_owned())
            } else {
                Zeroizing::new(masquer_secrets(t))
            }
        };
        let repere = e.repere.as_deref().map(|t| {
            if !self.clair && e.retiree_secret {
                Repere::Masque
            } else {
                Repere::Titre(masquer(t))
            }
        });
        Vue {
            session: rang,
            instant: s.ouverture.saturating_add(e.t),
            machine: e.machine.clone(),
            commande: e.commande.as_deref().map(masquer),
            cwd: e.cwd.as_deref().map(masquer),
            code: e.code,
            sortie: sortie.into_iter().map(Zeroizing::new).collect(),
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
        for (cle, valeur) in lignes {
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
                Etat::Tronquee => self.tx_avec("session.tronquee", &[("heure", &heure)]),
                Etat::Alteree(motif) => {
                    let motif = self.libre(motif);
                    self.tx_avec("session.alteree", &[("motif", &motif), ("heure", &heure)])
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
            for v in &vues[p.debut..p.fin] {
                self.etape(md, v, sessions[v.session].decalage);
            }
        }
    }

    fn etape(&mut self, md: &mut String, v: &Vue, decalage: Option<i32>) {
        let heure = heure(v.instant, decalage);
        if let Some(r) = &v.repere {
            let titre = match r {
                Repere::Titre(t) => self.libre(t),
                Repere::Masque => Zeroizing::new(format!("*{}*", self.tx("repere.masque"))),
            };
            md.push_str("#### ");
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
            tete.push_str(self.tx("etape.secret"));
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
            bloc(md, "text", lignes.iter().map(|l| l.as_str()));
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
        if !self.anon.actif {
            return;
        }
        md.push_str("## ");
        md.push_str(self.tx("reutilisable.titre"));
        md.push_str("\n\n");
        md.push_str(self.tx("reutilisable.intro"));
        md.push_str("\n\n");
        if self.anon.ordre.is_empty() {
            return;
        }
        let _ = writeln!(
            md,
            "| {} | {} |\n|---|---|",
            self.tx("reutilisable.marque"),
            self.tx("reutilisable.valeur")
        );
        for &i in &self.anon.ordre {
            let e = &self.anon.entites[i];
            let _ = writeln!(
                md,
                "| {} | {} |",
                echapper(e.marque.as_deref().unwrap_or("")),
                echapper(&e.valeur)
            );
        }
        md.push('\n');
    }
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

/// La ponctuation ASCII qui n'ouvre aucune construction Markdown, laissée
/// telle quelle pour la lisibilité (`d'intervention`).
const PONCTUATION_INERTE: &[char] = &['\'', '"', ',', ';', '?', '%'];

/// Échappe un texte libre pour le Markdown, sur une seule ligne : la
/// ponctuation ASCII prend une barre oblique inverse (ce que `CommonMark`
/// garantit littéral : ni HTML, ni lien, ni emphase, ni titre ; `:`, `.` et
/// `@` compris, contre les liens automatiques de GFM, `https://…`, `www.…`
/// et les adresses de courriel), sauf [`PONCTUATION_INERTE`] ; toute touche
/// de contrôle devient une espace.
pub(super) fn echapper(s: &str) -> String {
    let mut r = String::with_capacity(2 * s.len());
    for c in s.chars() {
        if c.is_ascii_punctuation() && !PONCTUATION_INERTE.contains(&c) {
            r.push('\\');
            r.push(c);
        } else if c.is_control() {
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
            if c.is_control() && c != '\t' {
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

// ---------------------------------------------------------------------------
// Procédure réutilisable

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Genre {
    Serveur,
    Ip,
    Utilisateur,
}

impl Genre {
    fn prefixe(self) -> &'static str {
        match self {
            Genre::Serveur => "SERVER",
            Genre::Ip => "IP",
            Genre::Utilisateur => "USER",
        }
    }

    fn rang(self) -> usize {
        match self {
            Genre::Serveur => 0,
            Genre::Ip => 1,
            Genre::Utilisateur => 2,
        }
    }
}

struct Entite {
    genre: Genre,
    valeur: String,
    marque: Option<String>,
}

/// Remplace hôtes, adresses et utilisateurs par des marques numérotées à leur
/// première apparition (voir le module).
struct Anonymiseur {
    actif: bool,
    entites: Vec<Entite>,
    /// Textes cherchés et leur entité, du plus long au plus court.
    cherches: Vec<(String, usize)>,
    compteurs: [usize; 3],
    /// Les entités dans l'ordre où leur marque a été donnée.
    ordre: Vec<usize>,
}

impl Anonymiseur {
    fn nouveau(sessions: &[SessionEtapes], actif: bool) -> Self {
        let mut a = Anonymiseur {
            actif,
            entites: Vec::new(),
            cherches: Vec::new(),
            compteurs: [0; 3],
            ordre: Vec::new(),
        };
        if !actif {
            return a;
        }
        for s in sessions {
            a.connaitre_hote(&s.resume.hote);
            a.connaitre_hote(&s.resume.alias);
            let u = s.resume.utilisateur.trim();
            if !u.is_empty() {
                let e = a.entite(Genre::Utilisateur, u);
                a.chercher(u, e);
                // `DOMAINE\compte` (RDP) et `compte@domaine` : le compte seul
                // paraît aussi (invite, chemins).
                for partie in [u.rsplit('\\').next(), u.split('@').next()]
                    .into_iter()
                    .flatten()
                {
                    if partie != u && !partie.is_empty() {
                        a.chercher(partie, e);
                    }
                }
            }
        }
        a.cherches
            .sort_by(|x, y| y.0.len().cmp(&x.0.len()).then_with(|| x.1.cmp(&y.1)));
        a
    }

    fn connaitre_hote(&mut self, hote: &str) {
        let h = hote.trim();
        if h.is_empty() {
            return;
        }
        if let Some(ip) = ip_seule(h) {
            self.entite(Genre::Ip, &ip.to_string());
            return;
        }
        let e = self.entite(Genre::Serveur, h);
        self.chercher(h, e);
        // `web01.client.fr` : l'invite montre `web01`.
        if let Some((court, _)) = h.split_once('.') {
            if court.chars().count() >= 2 && !court.chars().all(|c| c.is_ascii_digit()) {
                self.chercher(court, e);
            }
        }
    }

    fn entite(&mut self, genre: Genre, valeur: &str) -> usize {
        if let Some(i) = self
            .entites
            .iter()
            .position(|e| e.genre == genre && e.valeur.eq_ignore_ascii_case(valeur))
        {
            return i;
        }
        self.entites.push(Entite {
            genre,
            valeur: valeur.to_owned(),
            marque: None,
        });
        self.entites.len() - 1
    }

    fn chercher(&mut self, texte: &str, entite: usize) {
        if !self
            .cherches
            .iter()
            .any(|(t, _)| t.eq_ignore_ascii_case(texte))
        {
            self.cherches.push((texte.to_owned(), entite));
        }
    }

    fn marque(&mut self, i: usize) -> String {
        if let Some(m) = &self.entites[i].marque {
            return m.clone();
        }
        let genre = self.entites[i].genre;
        self.compteurs[genre.rang()] += 1;
        let m = format!("<{}_{}>", genre.prefixe(), self.compteurs[genre.rang()]);
        self.entites[i].marque = Some(m.clone());
        self.ordre.push(i);
        m
    }

    fn appliquer(&mut self, texte: &str) -> Zeroizing<String> {
        if !self.actif {
            return Zeroizing::new(texte.to_owned());
        }
        let mut r = Zeroizing::new(String::with_capacity(texte.len()));
        let mut i = 0;
        let mut precedent: Option<char> = None;
        while i < texte.len() {
            let reste = &texte[i..];
            if !precedent.is_some_and(est_mot) {
                if let Some((n, e)) = self.connu(reste) {
                    let m = self.marque(e);
                    r.push_str(&m);
                    precedent = reste[..n].chars().next_back();
                    i += n;
                    continue;
                }
                if !precedent.is_some_and(|c| c == '.' || c == ':') {
                    if let Some((n, ip)) = ip_en_tete(reste) {
                        let e = self.entite(Genre::Ip, &ip.to_string());
                        let m = self.marque(e);
                        r.push_str(&m);
                        precedent = reste[..n].chars().next_back();
                        i += n;
                        continue;
                    }
                }
            }
            let Some(c) = reste.chars().next() else {
                break;
            };
            r.push(c);
            precedent = Some(c);
            i += c.len_utf8();
        }
        r
    }

    /// Le plus long nom connu en tête de `reste`, en mot entier.
    fn connu(&self, reste: &str) -> Option<(usize, usize)> {
        self.cherches.iter().find_map(|(t, e)| {
            let n = t.len();
            let tete = reste.as_bytes().get(..n)?;
            if !tete.eq_ignore_ascii_case(t.as_bytes()) {
                return None;
            }
            // Les octets égaux (à la casse ASCII près) à une chaîne UTF-8
            // valide finissent sur une frontière de caractère.
            let apres = reste.get(n..)?.chars().next();
            (!apres.is_some_and(est_mot)).then_some((n, *e))
        })
    }
}

/// Un caractère qui prolonge un nom (pour la frontière de mot).
fn est_mot(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// `texte` est une adresse IP, entre crochets ou non.
fn ip_seule(texte: &str) -> Option<IpAddr> {
    let t = texte
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .unwrap_or(texte);
    t.parse().ok()
}

/// Une adresse IP en tête de `reste`, en mot entier : sa longueur en octets.
fn ip_en_tete(reste: &str) -> Option<(usize, IpAddr)> {
    let fin_de_mot = |n: usize| {
        !reste[n..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    };
    // IPv6 : la plus longue suite de chiffres hexadécimaux, `:` et `.`
    // (forme `::ffff:10.0.0.1`), raccourcie des `:` et `.` qui la finissent.
    let n6 = reste
        .bytes()
        .take_while(|b| b.is_ascii_hexdigit() || *b == b':' || *b == b'.')
        .count();
    let entier = &reste[..n6];
    let raccourci = entier.trim_end_matches([':', '.']);
    for c in [entier, raccourci] {
        if c.matches(':').count() >= 2 && c.bytes().any(|b| b.is_ascii_hexdigit()) {
            if let Ok(ip) = c.parse::<Ipv6Addr>() {
                if fin_de_mot(c.len()) {
                    return Some((c.len(), IpAddr::V6(ip)));
                }
            }
        }
    }
    // IPv4 : chiffres et points, sans le point final d'une phrase.
    let n4 = reste
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    let c = reste[..n4].trim_end_matches('.');
    if let Ok(ip) = c.parse::<Ipv4Addr>() {
        let suite = &reste[c.len()..];
        // `10.0.0.1.5` n'est pas une adresse suivie de `.5`.
        let prolonge = suite.starts_with('.')
            && suite[1..]
                .chars()
                .next()
                .is_some_and(|x| x.is_ascii_digit());
        if fin_de_mot(c.len()) && !prolonge {
            return Some((c.len(), IpAddr::V4(ip)));
        }
    }
    None
}
