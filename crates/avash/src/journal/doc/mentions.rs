//! Mentions de protection et de classification des documents générés
//! (conception 6.14 : IGI 1300 du 9 août 2021, § 7.1.2 et annexe 37, et II 901).
//!
//! Module pur, sans entrée-sortie : il valide les choix de l'utilisateur et
//! produit les timbres en SVG. Le rendu dans le `.md` (et plus tard le PDF) est
//! l'affaire des appelants.
//!
//! Deux niveaux de classification seulement depuis 2021 (Secret, Très Secret).
//! Diffusion Restreinte est une protection, pas une classification : un
//! document classifié porte son timbre de classification, pas DR, d'où le
//! refus de les combiner dans [`valider`]. Le texte libre de protection finit
//! dans un SVG : il est échappé en XML, et borné pour qu'un timbre reste un
//! timbre.

use anyhow::{bail, Result};

/// Rouge des timbres de protection et de classification (annexe 37).
pub const ROUGE: &str = "#E30613";
/// Bleu du timbre Spécial France (annexe 37).
pub const BLEU: &str = "#1F3FBF";

/// Longueur maximale du texte libre de protection, en caractères.
pub const TEXTE_LIBRE_MAX: usize = 60;
/// La plus grande longueur d'un champ de première page, du titre et de
/// l'auteur, en caractères : la page envoie ce qu'elle veut, le natif borne
/// (revue finale de la phase 2).
pub const CHAMP_MAX: usize = 200;

/// Un caractère qu'aucun champ ne porte : les contrôles, les contrôles
/// bidirectionnels (U+061C, U+200E, U+200F, U+202A à U+202E, U+2066 à
/// U+2069), qui retournent à l'affichage le texte qui les suit (« Trojan
/// Source »), et les non-caractères U+FFFE et U+FFFF (revue de la tâche 5,
/// revue finale de la phase 2).
#[must_use]
pub fn interdit(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FFFE}'
                | '\u{FFFF}'
        )
}

/// Vérifie la longueur d'un champ libre (titre, auteur) : ses caractères
/// interdits sont neutralisés à l'échappement.
///
/// # Errors
/// Le champ dépasse [`CHAMP_MAX`] caractères.
pub fn borner_longueur(nom: &str, valeur: &str) -> Result<()> {
    if valeur.chars().count() > CHAMP_MAX {
        bail!("le champ « {nom} » dépasse {CHAMP_MAX} caractères");
    }
    Ok(())
}

/// Vérifie un champ de première page : longueur bornée, aucun caractère
/// [`interdit`] (le timbre et la page de garde les reprennent tels quels).
///
/// # Errors
/// Le champ dépasse [`CHAMP_MAX`] caractères, ou porte un caractère interdit.
pub fn borner(nom: &str, valeur: &str) -> Result<()> {
    borner_longueur(nom, valeur)?;
    if valeur.chars().any(interdit) {
        bail!("le champ « {nom} » contient un caractère de contrôle");
    }
    Ok(())
}

/// Taille de police de référence de l'annexe 37 (Arial gras 18).
const TAILLE_TIMBRE: f64 = 18.0;
/// Taille de la phrase légale de couverture (taille 6).
const TAILLE_PHRASE: f64 = 6.0;
/// Cadre des timbres de page, en points (annexe 37).
const CADRE_PAGE: f64 = 2.5;
/// Cadre du timbre de couverture, en points (annexe 37).
const CADRE_COUVERTURE: f64 = 3.0;
/// Largeur moyenne d'une capitale Arial gras, en part de la taille.
const LARGEUR_CAPITALE: f64 = 0.74;
/// Largeur moyenne d'un caractère de la phrase légale (bas de casse), en part de la taille.
const LARGEUR_BAS_DE_CASSE: f64 = 0.52;

/// Phrase légale imprimée sous le niveau, sur la couverture (annexe 37).
pub const PHRASE_LEGALE: &str = "Toute personne qui détient ce document sans avoir qualité pour le connaître tombe sous le coup des dispositions du code pénal réprimant les atteintes au secret de la défense nationale";

/// Mention de protection (jamais une classification).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Protection {
    Aucune,
    DiffusionRestreinte,
    /// Texte libre (« Confidentiel client », TLP…), rendu en timbre rouge.
    Libre(String),
}

/// Niveau de classification en vigueur depuis 2021.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classification {
    Secret,
    TresSecret,
}

/// Champs obligatoires de première page d'un document classifié.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChampsClassification {
    pub echeance: String,
    pub autorite: String,
    pub auteur: String,
    pub date_emission: String,
    pub enregistrement: String,
    /// Très Secret : (numéro d'exemplaire, nombre d'exemplaires).
    pub exemplaire: Option<(u32, u32)>,
    /// Très Secret : référence du document, répétée sur chaque page.
    pub reference: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mentions {
    pub protection: Protection,
    pub classification: Option<(Classification, ChampsClassification)>,
    pub special_france: bool,
}

/// Couleur d'un timbre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Couleur {
    Rouge,
    Bleue,
}

impl Couleur {
    #[must_use]
    pub fn hex(self) -> &'static str {
        match self {
            Couleur::Rouge => ROUGE,
            Couleur::Bleue => BLEU,
        }
    }
}

fn champ_vide(valeur: &str) -> bool {
    valeur.trim().is_empty()
}

fn exiger(nom: &str, valeur: &str) -> Result<()> {
    if champ_vide(valeur) {
        bail!("le champ « {nom} » est obligatoire pour un document classifié");
    }
    borner(nom, valeur)
}

/// Vérifie les mentions avant génération.
///
/// # Errors
/// Texte libre vide, trop long ou à caractère interdit ; « Spécial France »
/// seul ; classification combinée à une protection ; champ obligatoire
/// manquant, trop long ou à caractère interdit ; exemplaire ou référence
/// absents ou incohérents en Très Secret.
pub fn valider(m: &Mentions) -> Result<()> {
    if let Protection::Libre(t) = &m.protection {
        if champ_vide(t) {
            bail!("le texte de protection est vide");
        }
        if t.chars().count() > TEXTE_LIBRE_MAX {
            bail!("le texte de protection dépasse {TEXTE_LIBRE_MAX} caractères");
        }
        if t.chars().any(interdit) {
            bail!("le texte de protection contient un caractère de contrôle");
        }
    }
    // IGI 1300 : « Spécial France » complète un niveau de classification ou
    // la mention Diffusion Restreinte ; seul, il ne veut rien dire
    // (décision du contrôleur, revue finale de la phase 2).
    if m.special_france
        && m.classification.is_none()
        && m.protection != Protection::DiffusionRestreinte
    {
        bail!("« Spécial France » accompagne une classification ou la Diffusion Restreinte");
    }
    let Some((niveau, c)) = &m.classification else {
        return Ok(());
    };
    // Un document classifié porte son timbre de classification, pas DR.
    if m.protection != Protection::Aucune {
        bail!("un document classifié ne porte pas de mention de protection en plus");
    }
    exiger("échéance", &c.echeance)?;
    exiger("autorité émettrice", &c.autorite)?;
    exiger("auteur", &c.auteur)?;
    exiger("date d'émission", &c.date_emission)?;
    exiger("numéro d'enregistrement", &c.enregistrement)?;
    if *niveau == Classification::TresSecret {
        match c.exemplaire {
            Some((n, total)) if n >= 1 && n <= total => {}
            Some(_) => bail!("numéro d'exemplaire incohérent avec le nombre d'exemplaires"),
            None => bail!("le numéro d'exemplaire est obligatoire en Très Secret"),
        }
        match &c.reference {
            Some(r) => exiger("référence", r)?,
            None => bail!("la référence du document est obligatoire en Très Secret"),
        }
    }
    Ok(())
}

/// Échappe pour XML et remplace les caractères interdits par une espace, de
/// sorte que le SVG reste bien formé quoi qu'on lui passe.
fn echapper(texte: &str) -> String {
    let mut s = String::with_capacity(texte.len());
    for c in texte.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            '\'' => s.push_str("&apos;"),
            '\t' | '\n' | '\r' => s.push(' '),
            c if interdit(c) => s.push(' '),
            c => s.push(c),
        }
    }
    s
}

fn texte_svg(x: f64, y: f64, taille: f64, couleur: &str, poids: &str, contenu: &str) -> String {
    format!(
        "<text x=\"{x:.1}\" y=\"{y:.1}\" text-anchor=\"middle\" font-family=\"Arial, Helvetica, sans-serif\" font-weight=\"{poids}\" font-size=\"{taille}\" fill=\"{couleur}\">{}</text>",
        echapper(contenu)
    )
}

#[allow(clippy::cast_precision_loss)]
fn largeur_texte(texte: &str, taille: f64, facteur: f64) -> f64 {
    texte.chars().count() as f64 * taille * facteur
}

/// Timbre de page : cadre de 2,5 points, texte centré en Arial gras 18.
#[must_use]
pub fn timbre_svg(texte: &str, couleur: Couleur) -> String {
    let hex = couleur.hex();
    let marge = TAILLE_TIMBRE;
    let largeur = (largeur_texte(texte, TAILLE_TIMBRE, LARGEUR_CAPITALE) + 2.0 * marge).ceil();
    let hauteur = (TAILLE_TIMBRE * 2.0).ceil();
    let demi = CADRE_PAGE / 2.0;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{largeur}\" height=\"{hauteur}\" viewBox=\"0 0 {largeur} {hauteur}\">\
<rect x=\"{demi}\" y=\"{demi}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{hex}\" stroke-width=\"{CADRE_PAGE}\"/>\
{}</svg>\n",
        largeur - CADRE_PAGE,
        hauteur - CADRE_PAGE,
        texte_svg(
            largeur / 2.0,
            hauteur / 2.0 + TAILLE_TIMBRE * 0.35,
            TAILLE_TIMBRE,
            hex,
            "bold",
            texte
        )
    )
}

/// Timbre de couverture : cadre de 3 points, niveau en Arial gras 18 et, dessous,
/// la phrase légale en taille 6.
#[must_use]
pub fn timbre_couverture_svg(c: Classification) -> String {
    let niveau = libelle_classification(c);
    let largeur = (largeur_texte(PHRASE_LEGALE, TAILLE_PHRASE, LARGEUR_BAS_DE_CASSE)
        + 2.0 * TAILLE_PHRASE * 2.0)
        .ceil();
    let hauteur = (TAILLE_TIMBRE * 2.0 + TAILLE_PHRASE * 2.5).ceil();
    let demi = CADRE_COUVERTURE / 2.0;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{largeur}\" height=\"{hauteur}\" viewBox=\"0 0 {largeur} {hauteur}\">\
<rect x=\"{demi}\" y=\"{demi}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{ROUGE}\" stroke-width=\"{CADRE_COUVERTURE}\"/>\
{}{}</svg>\n",
        largeur - CADRE_COUVERTURE,
        hauteur - CADRE_COUVERTURE,
        texte_svg(
            largeur / 2.0,
            TAILLE_TIMBRE * 1.4,
            TAILLE_TIMBRE,
            ROUGE,
            "bold",
            niveau
        ),
        texte_svg(
            largeur / 2.0,
            TAILLE_TIMBRE * 1.4 + TAILLE_PHRASE * 2.0,
            TAILLE_PHRASE,
            ROUGE,
            "normal",
            PHRASE_LEGALE
        )
    )
}

fn libelle_classification(c: Classification) -> &'static str {
    match c {
        Classification::Secret => "SECRET",
        Classification::TresSecret => "TRÈS SECRET",
    }
}

/// Libellés à timbrer, dans l'ordre : classification ou protection, puis
/// Spécial France (en bleu).
#[must_use]
pub fn libelle(m: &Mentions) -> Vec<(String, Couleur)> {
    let mut v = Vec::new();
    if let Some((niveau, _)) = &m.classification {
        v.push((libelle_classification(*niveau).to_string(), Couleur::Rouge));
    } else {
        match &m.protection {
            Protection::Aucune => {}
            Protection::DiffusionRestreinte => {
                v.push(("DIFFUSION RESTREINTE".to_string(), Couleur::Rouge));
            }
            Protection::Libre(t) => v.push((t.clone(), Couleur::Rouge)),
        }
    }
    if m.special_france {
        v.push(("SPÉCIAL FRANCE".to_string(), Couleur::Bleue));
    }
    v
}
