//! Qui cite un hôte par son nom : les `ProxyJump` des autres hôtes et des
//! dossiers, les négations `Host * !nom`, les tunnels. Un hôte renommé les
//! emmène ; un hôte supprimé les annonce.

use crate::{contexte_retabli, decouper_directive, decouper_directive_brute, motifs_de, Contexte};
use anyhow::Result;
use serde::Serialize;
use std::ops::Range;

/// Ce qui s'appuie sur des hôtes : leur suppression le laisserait sans route.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Citations {
    /// Les hôtes (ou motifs) qui passent par eux.
    pub hotes: Vec<String>,
    /// Les dossiers dont les réglages passent par eux.
    pub dossiers: Vec<String>,
    /// Les tunnels ouverts par eux.
    pub tunnels: Vec<String>,
}

/// Où se trouve le nom de l'hôte dans un maillon `[ssh://][user@]hôte[:port]`.
fn nom_du_maillon(maillon: &str) -> Range<usize> {
    let mut debut = maillon.len() - maillon.trim_start_matches(['"', '\'']).len();
    let mut reste = &maillon[debut..];
    if let Some(suite) = reste.strip_prefix(crate::PREFIXE_URI) {
        debut += crate::PREFIXE_URI.len();
        reste = suite;
    }
    if let Some((compte, suite)) = reste.rsplit_once('@') {
        debut += compte.len() + 1;
        reste = suite;
    }
    let fin = reste.find([':', '/', '"', '\'']).unwrap_or(reste.len());
    debut..debut + fin
}

/// Les endroits d'une ligne qui nomment `nom` : maillons d'un `ProxyJump`,
/// négations d'un `Host`.
fn endroits(ligne: &str, nom: &str) -> Vec<Range<usize>> {
    let (cle, brut) = decouper_directive_brute(ligne.trim_start());
    // `brut` est la fin de la ligne.
    let base = ligne.len() - brut.len();
    let mut trouves = Vec::new();
    if cle.eq_ignore_ascii_case("proxyjump") {
        // `none` n'est jamais un hôte ici, même si l'un d'eux porte ce nom.
        if crate::valeur_de_rebond(brut).eq_ignore_ascii_case("none") {
            return trouves;
        }
        let mut debut = base;
        for morceau in brut.split('#').next().unwrap_or_default().split(',') {
            let maillon = morceau.trim();
            let ou = debut + (morceau.len() - morceau.trim_start().len());
            let dedans = nom_du_maillon(maillon);
            if maillon[dedans.clone()] == *nom {
                trouves.push(ou + dedans.start..ou + dedans.end);
            }
            debut += morceau.len() + 1;
        }
    } else if cle.eq_ignore_ascii_case("host") {
        let bord = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || matches!(c, '"' | '\''));
        let cherche = format!("!{nom}");
        for (i, m) in crate::sans_commentaire_final(brut).match_indices(&cherche) {
            if bord(brut[..i].chars().next_back()) && bord(brut[i + m.len()..].chars().next()) {
                trouves.push(base + i + 1..base + i + m.len());
            }
        }
    }
    trouves
}

/// `ligne` où `ancien` est devenu `nouveau`, ou `None` si elle ne le cite pas.
fn renommer_dans_la_ligne(ligne: &str, ancien: &str, nouveau: &str) -> Option<String> {
    let ou = endroits(ligne, ancien);
    let mut out = ligne.to_owned();
    for r in ou.iter().rev() {
        out.replace_range(r.clone(), nouveau);
    }
    (!ou.is_empty()).then_some(out)
}

/// `content` où tout ce qui cite `ancien` cite `nouveau`, le reste à l'octet
/// près.
///
/// # Errors
/// Si un `ProxyJump` le cite et que `nouveau` ne peut pas s'y écrire.
pub(crate) fn suivre(content: &str, ancien: &str, nouveau: &str) -> Result<String> {
    let mut out = String::with_capacity(content.len());
    for morceau in content.split_inclusive('\n') {
        match renommer_dans_la_ligne(morceau, ancien, nouveau) {
            Some(l) => {
                refuser_un_nom_illisible(morceau, nouveau)?;
                out.push_str(&l);
            }
            None => out.push_str(morceau),
        }
    }
    Ok(out)
}

/// La valeur d'un `ProxyJump` où `ancien` est devenu `nouveau`.
pub(crate) fn suivre_rebond(valeur: &str, ancien: &str, nouveau: &str) -> String {
    const CLE: &str = "ProxyJump ";
    renommer_dans_la_ligne(&format!("{CLE}{valeur}"), ancien, nouveau)
        .and_then(|l| l.strip_prefix(CLE).map(str::to_owned))
        .unwrap_or_else(|| valeur.to_owned())
}

/// `web:1` ou `a@b` sont des noms d'hôte, mais un `ProxyJump` y lirait un port ou
/// un compte.
fn refuser_un_nom_illisible(ligne: &str, nouveau: &str) -> Result<()> {
    let lisible = matches!(
        crate::split_proxy_jump(nouveau).as_slice(),
        [m] if m.host == nouveau && m.user.is_none() && m.port.is_none()
    ) && crate::normaliser_proxy_jump(nouveau).is_ok();
    if est_un(ligne, "proxyjump") && !lisible {
        anyhow::bail!(
            "D'autres hôtes passent par celui-ci (« {} ») : le nom « {nouveau} » ne peut \
             pas s'écrire dans un ProxyJump.",
            ligne.trim()
        );
    }
    Ok(())
}

fn est_un(ligne: &str, cle: &str) -> bool {
    decouper_directive(ligne.trim_start())
        .0
        .eq_ignore_ascii_case(cle)
}

/// Les lignes de `content` (`Include` résolus) qui citent encore `nom` : celles
/// des fichiers inclus, et les commandes ou conditions qu'Avash ne réécrit pas.
pub(crate) fn lignes_restantes(content: &str, nom: &str) -> Vec<String> {
    let mut lignes = Vec::new();
    for ligne in content.lines().map(str::trim) {
        let cite = !endroits(ligne, nom).is_empty()
            || ((est_un(ligne, "proxycommand") || est_un(ligne, "match"))
                && decouper_directive_brute(ligne)
                    .1
                    .split([' ', '\t', ',', '@', '!', '"', '\''])
                    .any(|mot| mot == nom));
        if cite && !lignes.iter().any(|l| l == ligne) {
            lignes.push(ligne.to_owned());
        }
    }
    lignes
}

/// Les hôtes et les dossiers de `content` (`Include` résolus) dont un `ProxyJump`
/// nomme un des hôtes `noms`, ceux-ci exceptés.
pub(crate) fn qui_passe_par(content: &str, noms: &[String]) -> Citations {
    let mut trouves = Citations::default();
    let mut dossier: Option<String> = None;
    // Avant le premier `Host`, une directive vaut pour tous.
    let tous = || vec!["*".to_owned()];
    let mut bloc: (Vec<String>, Option<String>) = (tous(), None);
    for ligne in content.lines().map(str::trim) {
        if ligne.starts_with('#') {
            dossier = crate::reglages_dossier::dossier_annonce(ligne);
            continue;
        }
        let annonce = dossier.take();
        if est_un(ligne, "host") {
            bloc = (motifs_de(decouper_directive(ligne).1), annonce);
        } else if est_un(ligne, "match") {
            bloc = (vec![ligne.to_owned()], None);
        } else if est_un(ligne, crate::RETOUR_DE_CONTEXTE) {
            let motifs = match contexte_retabli(decouper_directive(ligne).1) {
                Contexte::Global => tous(),
                Contexte::Host(motifs) => motifs_de(motifs),
                Contexte::Match => vec!["Match".to_owned()],
            };
            bloc = (motifs, None);
        } else if noms.iter().any(|n| !endroits(ligne, n).is_empty()) {
            let (motifs, du_dossier) = &bloc;
            let (ou, qui) = match du_dossier {
                Some(d) => (&mut trouves.dossiers, d.clone()),
                None if motifs.iter().all(|m| noms.contains(m)) => continue,
                None => (&mut trouves.hotes, motifs.join(" ")),
            };
            if !ou.contains(&qui) {
                ou.push(qui);
            }
        }
    }
    trouves
}

/// Ce qui s'appuie sur les hôtes `noms`, dans la configuration et les tunnels.
///
/// # Errors
/// Si `~/.ssh/config` est illisible. Des tunnels illisibles se taisent : leur
/// fenêtre dit déjà l'erreur.
pub fn citations(noms: &[String]) -> Result<Citations> {
    let mut trouves = qui_passe_par(&crate::configuration_resolue()?, noms);
    trouves.tunnels = crate::tunnel::load_defs()
        .unwrap_or_default()
        .iter()
        .filter(|t| noms.contains(&t.alias))
        .map(|t| {
            if t.name.trim().is_empty() {
                t.describe()
            } else {
                t.name.clone()
            }
        })
        .collect();
    Ok(trouves)
}

#[cfg(test)]
#[path = "tests_lib/tests_citations.rs"]
mod tests;
