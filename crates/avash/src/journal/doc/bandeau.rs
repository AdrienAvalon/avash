//! Bandeau des documents générés : un texte libre facultatif placé en tête
//! du document (« Brouillon », « Version 2 », « Projet exemple »…). Le
//! module borne aussi les autres champs libres (titre, auteur).
//!
//! Module pur, sans entrée-sortie : il valide le choix de l'utilisateur et
//! produit le bandeau en SVG. Le rendu dans le `.md` est l'affaire des
//! appelants.
//!
//! Le texte libre finit dans un SVG : il est échappé en XML, et borné pour
//! qu'un bandeau tienne sur une ligne.

use anyhow::{bail, Result};

/// Fond du bandeau : un gris clair, lisible sur un thème clair comme sombre.
pub const FOND: &str = "#F2F2F2";
/// Bordure du bandeau.
pub const BORDURE: &str = "#8C8C8C";
/// Texte du bandeau.
pub const ENCRE: &str = "#333333";

/// Longueur maximale du texte du bandeau, en caractères.
pub const TEXTE_LIBRE_MAX: usize = 60;
/// La plus grande longueur du titre et de l'auteur, en caractères : la page
/// envoie ce qu'elle veut, le natif borne.
pub const CHAMP_MAX: usize = 200;

/// Un caractère qu'aucun champ ne porte : les contrôles, les contrôles
/// bidirectionnels (U+061C, U+200E, U+200F, U+202A à U+202E, U+2066 à
/// U+2069), qui retournent à l'affichage le texte qui les suit (« Trojan
/// Source »), et les non-caractères U+FFFE et U+FFFF.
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

/// Vérifie un champ repris tel quel dans le document : longueur bornée,
/// aucun caractère [`interdit`].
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

/// Taille de police du bandeau.
const TAILLE_TEXTE: f64 = 16.0;
/// Épaisseur de la bordure, en points.
const BORDURE_EPAISSEUR: f64 = 1.0;
/// Largeur moyenne d'un caractère, en part de la taille : une estimation
/// large, pour que le texte tienne sans mesurer la police.
const LARGEUR_CARACTERE: f64 = 0.62;

/// Le bandeau d'un document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Bandeau {
    /// Pas de bandeau (champ vide).
    #[default]
    Aucun,
    /// Texte libre (« Brouillon », « Version 2 »…), rendu en tête du document.
    Texte(String),
}

/// Vérifie le bandeau avant génération.
///
/// # Errors
/// Texte vide, trop long ou à caractère interdit.
pub fn valider(b: &Bandeau) -> Result<()> {
    if let Bandeau::Texte(t) = b {
        if t.trim().is_empty() {
            bail!("le texte du bandeau est vide");
        }
        if t.chars().count() > TEXTE_LIBRE_MAX {
            bail!("le texte du bandeau dépasse {TEXTE_LIBRE_MAX} caractères");
        }
        if t.chars().any(interdit) {
            bail!("le texte du bandeau contient un caractère de contrôle");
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

#[allow(clippy::cast_precision_loss)]
fn largeur_texte(texte: &str) -> f64 {
    texte.chars().count() as f64 * TAILLE_TEXTE * LARGEUR_CARACTERE
}

/// Le bandeau : une bande gris clair bordée, texte centré.
#[must_use]
pub fn bandeau_svg(texte: &str) -> String {
    let marge = TAILLE_TEXTE;
    let largeur = (largeur_texte(texte) + 2.0 * marge).ceil();
    let hauteur = (TAILLE_TEXTE * 2.0).ceil();
    let demi = BORDURE_EPAISSEUR / 2.0;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{largeur}\" height=\"{hauteur}\" viewBox=\"0 0 {largeur} {hauteur}\">\
<rect x=\"{demi}\" y=\"{demi}\" width=\"{}\" height=\"{}\" fill=\"{FOND}\" stroke=\"{BORDURE}\" stroke-width=\"{BORDURE_EPAISSEUR}\"/>\
<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"{TAILLE_TEXTE}\" fill=\"{ENCRE}\">{}</text></svg>\n",
        largeur - BORDURE_EPAISSEUR,
        hauteur - BORDURE_EPAISSEUR,
        largeur / 2.0,
        hauteur / 2.0 + TAILLE_TEXTE * 0.35,
        echapper(texte)
    )
}

/// Le texte du bandeau, s'il y en a un.
#[must_use]
pub fn libelle(b: &Bandeau) -> Option<&str> {
    match b {
        Bandeau::Aucun => None,
        Bandeau::Texte(t) => Some(t),
    }
}
