//! Réglages SSH d'un dossier : utilisateur, clé et rebond communs à ses hôtes.
//!
//! Chaque dossier réglé tient dans un bloc de `~/.ssh/config`, que `ssh`,
//! `scp` et `git` appliquent comme Avash :
//!
//! ```text
//! # Avash-Folder-Settings: Production
//! Host web-1 pg-1
//!     User deploy
//!     ProxyJump bastion
//! ```
//!
//! OpenSSH garde la première valeur lue. Le bloc suit donc les hôtes, dont les
//! valeurs propres l'emportent, et précède les blocs à motif (`Host *`). Un
//! sous-dossier passe avant son parent.
//!
//! Le bloc est dérivé des `#Folder:` : toute réécriture du fichier commence par
//! [`extraire`] ces blocs et finit par les [`poser`], à jour, dans la même
//! écriture atomique. Sans dossier réglé, le fichier n'est pas touché.

use crate::folders::{is_under, normalize};
use crate::{decouper_directive, SshHost};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Ce qui annonce le bloc d'un dossier, sur la ligne qui le précède.
const MARQUEUR: &str = "Avash-Folder-Settings:";

/// Ce que porte un dossier sans hôte : un motif qui ne vise personne.
const PERSONNE: &str = "!*";

/// Les réglages d'un dossier.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reglages {
    pub dossier: String,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    /// Les autres lignes du bloc (`ForwardAgent yes`), ajoutées à la main.
    autres: Vec<String>,
    /// Les commentaires qui terminent une ligne de réglage (`User x # note`),
    /// par mot-clé en minuscules.
    notes: Vec<(String, String)>,
    /// La ligne de chaque réglage, telle qu'écrite, par mot-clé en minuscules :
    /// elle se repose à l'octet près tant que la valeur ne change pas.
    lignes: Vec<(String, String)>,
}

impl Reglages {
    fn est_vide(&self) -> bool {
        self.user.is_none()
            && self.identity_file.is_none()
            && self.proxy_jump.is_none()
            && self.autres.is_empty()
    }

    /// Retient une ligne du bloc ; la première valeur l'emporte, comme chez
    /// OpenSSH. Une valeur qu'Avash n'écrirait pas ainsi (guillemet orphelin,
    /// citation entre apostrophes) garde sa ligne telle quelle, et un
    /// `ProxyJump` reste derrière le `ProxyCommand` qui le rend sans effet.
    fn noter(&mut self, ligne: &str) {
        let (cle, brute) = decouper_directive(ligne);
        let valeur = if cle.eq_ignore_ascii_case("proxyjump") {
            crate::valeur_de_rebond(brute)
        } else {
            crate::dequote(brute)
        };
        let valeur = &*valeur;
        if brute.trim_start().starts_with('\'') || (brute == valeur && valeur.contains('\'')) {
            return self.garder(ligne);
        }
        let cle = cle.to_ascii_lowercase();
        let mut essai = Self::default();
        let (champ, voulu) = match cle.as_str() {
            "user" => (&mut self.user, &mut essai.user),
            "proxyjump" if !self.a_une_commande() => (&mut self.proxy_jump, &mut essai.proxy_jump),
            // `IdentityFile` s'accumule : une seconde clé ne se perd pas.
            "identityfile" if self.identity_file.as_deref().is_none_or(|v| v == valeur) => {
                (&mut self.identity_file, &mut essai.identity_file)
            }
            _ => return self.garder(ligne),
        };
        if valeur.is_empty() {
            return;
        }
        *voulu = Some(valeur.to_owned());
        if essai.valider().is_err() {
            return self.garder(ligne);
        }
        if champ.is_none() {
            *champ = Some(valeur.to_owned());
            if let Some(note) = crate::commentaire_final(ligne) {
                self.notes.push((cle.clone(), note.to_owned()));
            }
            if crate::lue_par_ssh(&cle, brute) {
                self.lignes.push((cle, ligne.to_owned()));
            }
        }
    }

    fn a_une_commande(&self) -> bool {
        self.proxy_jump.is_none()
            && self
                .autres
                .iter()
                .any(|l| decouper_directive(l).0.eq_ignore_ascii_case("proxycommand"))
    }

    fn garder(&mut self, ligne: &str) {
        if !self.autres.iter().any(|l| l == ligne) {
            self.autres.push(ligne.to_owned());
        }
    }

    /// Les mêmes règles que pour un hôte : rien n'injecte de directive.
    fn valider(&self) -> Result<()> {
        crate::validate_host(&SshHost {
            alias: "dossier".to_owned(),
            user: self.user.clone(),
            identity_file: self.identity_file.clone(),
            proxy_jump: self.proxy_jump.clone(),
            folder: self.dossier.clone(),
            ..SshHost::default()
        })
    }
}

/// Le dossier qu'annonce cette ligne, si c'est un marqueur.
pub(crate) fn dossier_annonce(ligne: &str) -> Option<String> {
    let reste = ligne.trim().strip_prefix('#')?.trim_start();
    Some(normalize(reste.strip_prefix(MARQUEUR)?)).filter(|d| !d.is_empty())
}

fn ouvre_un_bloc(ligne: &str) -> bool {
    let cle = decouper_directive(ligne.trim_start()).0;
    cle.eq_ignore_ascii_case("host") || cle.eq_ignore_ascii_case("match")
}

fn est_un_host(ligne: &str) -> bool {
    decouper_directive(ligne.trim_start())
        .0
        .eq_ignore_ascii_case("host")
}

fn vide(ligne: &str) -> bool {
    ligne.trim().is_empty()
}

fn commentaire(ligne: &str) -> bool {
    ligne.trim_start().starts_with('#')
}

/// La ligne tient-elle au bloc qu'elle termine ? Un commentaire en retrait, ou
/// une convention d'Avash (`#Folder:`), oui ; collé à la marge, il annonce la
/// suite.
pub(crate) fn utile(ligne: &str) -> bool {
    !vide(ligne)
        && (!commentaire(ligne)
            || ligne.starts_with([' ', '\t'])
            || crate::is_folder_comment(ligne)
            || crate::is_tags_comment(ligne))
}

/// La fin du bloc de dossier dont `lignes[debut]` est le `Host`, ou `None` si
/// ce n'en est pas un. Avash n'y écrit jamais de `HostName` : un bloc qui en
/// porte un est un hôte de l'utilisateur, derrière un marqueur resté seul.
fn fin_du_bloc(lignes: &[&str], debut: usize) -> Option<usize> {
    if !est_un_host(lignes.get(debut)?) {
        return None;
    }
    // Le bloc va jusqu'à sa dernière ligne utile : au-delà, lignes vides et
    // commentaires annoncent ce qui suit.
    let mut fin = debut + 1;
    for (n, l) in lignes.iter().enumerate().skip(debut + 1) {
        let cle = decouper_directive(l.trim_start()).0;
        if ouvre_un_bloc(l) || cle.eq_ignore_ascii_case(crate::RETOUR_DE_CONTEXTE) {
            break;
        }
        if cle.eq_ignore_ascii_case("hostname") {
            return None;
        }
        // Un marqueur annonce le bloc suivant, même en retrait.
        if utile(l) && dossier_annonce(l).is_none() {
            fin = n + 1;
        }
    }
    Some(fin)
}

/// `content` sans les blocs de dossier, et leurs réglages. Le reste est rendu à
/// l'octet près, sauf un marqueur que ne suit pas son bloc : il part, sinon il
/// s'approprierait un jour l'hôte qui le suit.
pub(crate) fn extraire(content: &str) -> (String, Vec<Reglages>) {
    if !content.contains(MARQUEUR) {
        return (content.to_owned(), Vec::new());
    }
    let lignes: Vec<&str> = content.split_inclusive('\n').collect();
    let mut gardees: Vec<&str> = Vec::with_capacity(lignes.len());
    let mut trouves: Vec<Reglages> = Vec::new();
    let mut i = 0;
    while i < lignes.len() {
        let Some(dossier) = dossier_annonce(lignes[i]) else {
            gardees.push(lignes[i]);
            i += 1;
            continue;
        };
        let debut = i + 1;
        let Some(mut fin) = fin_du_bloc(&lignes, debut) else {
            i += 1;
            continue;
        };
        let rang = trouves.iter().position(|r| r.dossier == dossier);
        let rang = rang.unwrap_or_else(|| {
            trouves.push(Reglages {
                dossier,
                ..Reglages::default()
            });
            trouves.len() - 1
        });
        for l in lignes[debut + 1..fin]
            .iter()
            .filter(|l| !vide(l) && dossier_annonce(l).is_none())
        {
            trouves[rang].noter(l.trim());
        }
        // La ligne vide posée avec le bloc part avec lui.
        if gardees.last().is_some_and(|l| vide(l)) {
            gardees.pop();
        } else if gardees.is_empty() && lignes.get(fin).is_some_and(|l| vide(l)) {
            fin += 1;
        }
        i = fin;
    }
    (gardees.concat(), trouves)
}

/// Une suite de blocs de même nature : hôtes nommés, ou motifs et `Match`.
#[derive(Default)]
struct Region {
    debut: usize,
    /// Après sa dernière ligne utile : c'est là que se posent les blocs.
    fin: usize,
    motifs: bool,
}

/// Découpe le fichier en régions. Poser un bloc à la fin de la région de ses
/// hôtes le met après eux et avant les motifs qui les suivent.
fn regions(lignes: &[&str]) -> Vec<Region> {
    let mut toutes = vec![Region::default()];
    for (i, l) in lignes.iter().enumerate() {
        if ouvre_un_bloc(l) {
            let motifs = !est_un_host(l)
                || decouper_directive(l.trim_start())
                    .1
                    .contains(['*', '?', '!']);
            if toutes.last().is_some_and(|r| r.motifs != motifs) {
                toutes.push(Region {
                    debut: i,
                    fin: i,
                    motifs,
                });
            }
        }
        if let (true, Some(r)) = (utile(l), toutes.last_mut()) {
            r.fin = i + 1;
        }
    }
    toutes
}

/// Où commencent les motifs et `Match` qui terminent `content`, s'il finit
/// ainsi : après la dernière ligne utile de ce qui les précède.
pub(crate) fn debut_des_motifs_de_fin(content: &str) -> Option<usize> {
    let lignes: Vec<&str> = content.split_inclusive('\n').collect();
    let regions = regions(&lignes);
    let [.., avant, derniere] = regions.as_slice() else {
        return None;
    };
    derniere
        .motifs
        .then(|| lignes[..avant.fin].iter().map(|l| l.len()).sum())
}

/// Où commencent les premiers motifs ou `Match` de `content` : un hôte placé là
/// est lu avant tous.
pub(crate) fn debut_des_premiers_motifs(content: &str) -> Option<usize> {
    let lignes: Vec<&str> = content.split_inclusive('\n').collect();
    let regions = regions(&lignes);
    let rang = regions.iter().position(|r| r.motifs)?;
    let avant = regions.get(rang.checked_sub(1)?)?;
    Some(lignes[..avant.fin].iter().map(|l| l.len()).sum())
}

/// L'hôte est-il ce maillon ? Par son nom, ou par son adresse et son port :
/// deux machines derrière la même adresse n'en font pas une.
fn est_ce_maillon(h: &SshHost, m: &crate::HopSpec) -> bool {
    m.host == h.alias
        || (h.hostname.as_deref() == Some(m.host.as_str())
            && h.port.unwrap_or(22) == m.port.unwrap_or(22))
}

/// Les hôtes qui mènent au rebond de `r` : le rebond lui-même, ceux par
/// lesquels il passe, et ainsi de suite. Dans le bloc, ils passeraient par
/// eux-mêmes, et `ssh` se relancerait sans fin.
///
/// `hotes` porte la valeur propre de chacun, ou celle d'un motif ; à défaut,
/// tout dossier réglé qui le contient peut lui donner un rebond.
fn rebonds_de(r: &Reglages, reglages: &[Reglages], hotes: &[SshHost]) -> HashSet<String> {
    let mut vus = HashSet::new();
    let mut a_suivre: Vec<String> = r.proxy_jump.iter().cloned().collect();
    while let Some(chaine) = a_suivre.pop() {
        for maillon in crate::split_proxy_jump(&chaine) {
            for h in hotes.iter().filter(|h| est_ce_maillon(h, &maillon)) {
                if !vus.insert(h.alias.clone()) {
                    continue;
                }
                let dossiers = reglages.iter().filter(|d| is_under(&h.folder, &d.dossier));
                match &h.proxy_jump {
                    Some(propre) => a_suivre.push(propre.clone()),
                    None => a_suivre.extend(dossiers.filter_map(|d| d.proxy_jump.clone())),
                }
            }
        }
    }
    vus
}

/// Chaque hôte une fois, son rebond résolu sans les réglages de dossier.
/// `content` : `Include` résolus, blocs de dossier retirés.
fn hotes_uniques(content: &str) -> Vec<SshHost> {
    let mut vus = HashSet::new();
    crate::hotes_resolus(content)
        .into_iter()
        .filter(|h| vus.insert(h.alias.clone()))
        .collect()
}

/// Un alias qu'Avash n'écrirait pas (guillemet orphelin) ferait rejeter tout le
/// fichier par `ssh` ; une barre oblique inverse mangerait l'espace qui suit.
fn nommable(alias: &str) -> bool {
    crate::validate_alias(alias).is_ok() && !alias.contains('\\')
}

fn rendre(r: &Reglages, hotes: &str, fin: &str) -> String {
    let bloc = crate::rendre_bloc(
        hotes,
        &SshHost {
            user: r.user.clone(),
            identity_file: r.identity_file.clone(),
            proxy_jump: r.proxy_jump.clone(),
            ..SshHost::default()
        },
    );
    let mut out = format!("# {MARQUEUR} {}{fin}", r.dossier);
    for l in bloc.lines() {
        let (cle, valeur) = decouper_directive(l.trim_start());
        let meme =
            |ligne: &str| crate::dequote(decouper_directive(ligne).1) == crate::dequote(valeur);
        if let Some((_, ligne)) = r
            .lignes
            .iter()
            .find(|(c, l)| cle.eq_ignore_ascii_case(c) && meme(l))
        {
            out.push_str("    ");
            out.push_str(ligne);
            out.push_str(fin);
            continue;
        }
        out.push_str(l);
        if let Some((_, note)) = r.notes.iter().find(|(c, _)| cle.eq_ignore_ascii_case(c)) {
            out.push(' ');
            out.push_str(note);
        }
        out.push_str(fin);
    }
    for l in &r.autres {
        out.push_str("    ");
        out.push_str(l);
        out.push_str(fin);
    }
    out
}

/// Pose dans `content` (d'où [`extraire`] a retiré les blocs) celui de chaque
/// dossier réglé, avec ses hôtes du moment. `base` : d'où partent les `Include`,
/// dont les hôtes rangés dans un dossier en suivent aussi les réglages.
pub(crate) fn poser(content: &str, reglages: &[Reglages], base: Option<&Path>) -> String {
    let mut ordre: Vec<&Reglages> = reglages.iter().filter(|r| !r.est_vide()).collect();
    if ordre.is_empty() {
        return content.to_owned();
    }
    // Le plus profond d'abord : sa valeur est lue avant celle du parent.
    ordre.sort_by_key(|r| {
        (
            std::cmp::Reverse(r.dossier.matches('/').count()),
            r.dossier.as_str(),
        )
    });
    let saut = crate::fin_de_ligne(content);
    let lignes: Vec<&str> = content.split_inclusive('\n').collect();
    let resoudre =
        |texte: &str| base.map_or_else(|| texte.to_owned(), |b| crate::resolve_includes(texte, b));
    let hotes = hotes_uniques(&resoudre(content));
    let regions = regions(&lignes);
    // La dernière région qui déclare chaque hôte : le bloc suit toutes ses
    // valeurs propres.
    let mut derniere: HashMap<String, usize> = HashMap::new();
    for (i, region) in regions.iter().enumerate() {
        let texte = resoudre(&lignes[region.debut..region.fin].concat());
        for h in crate::parse_config_str(&texte) {
            derniere.insert(h.alias, i);
        }
    }
    // Ce qui se pose, et après quelle ligne.
    let mut poses: Vec<(usize, String)> = Vec::new();
    let mut places = HashSet::new();
    let exclus: Vec<HashSet<String>> = ordre
        .iter()
        .map(|r| rebonds_de(r, reglages, &hotes))
        .collect();
    for (i, region) in regions.iter().enumerate() {
        for (r, exclus) in ordre.iter().zip(&exclus) {
            let noms: Vec<&str> = hotes
                .iter()
                .filter(|h| derniere.get(&h.alias) == Some(&i))
                .filter(|h| is_under(&h.folder, &r.dossier) && !exclus.contains(&h.alias))
                .map(|h| h.alias.as_str())
                .filter(|a| nommable(a))
                .collect();
            if !noms.is_empty() {
                places.insert(r.dossier.as_str());
                poses.push((region.fin, rendre(r, &noms.join(" "), saut)));
            }
        }
    }
    for r in ordre
        .iter()
        .filter(|r| !places.contains(r.dossier.as_str()))
    {
        poses.push((lignes.len(), rendre(r, PERSONNE, saut)));
    }

    let mut out = String::with_capacity(content.len() + 128 * poses.len());
    let mut a_poser = poses.into_iter().peekable();
    for i in 0..=lignes.len() {
        while let Some((_, bloc)) = a_poser.next_if(|(apres, _)| *apres == i) {
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push_str(saut);
                }
                out.push_str(saut);
            }
            out.push_str(&bloc);
        }
        if let Some(l) = lignes.get(i) {
            out.push_str(l);
        }
    }
    out
}

/// Réécrit `content` par `editer`, qui ne voit pas les blocs de dossier, puis
/// les repose à jour. `path` est le fichier d'où vient `content`.
pub(crate) fn autour<T>(
    content: &str,
    path: &Path,
    editer: impl FnOnce(&str, &mut Vec<Reglages>) -> Result<(String, T)>,
) -> Result<(String, T)> {
    let (marque, content) = crate::separer_marque_d_ordre(content);
    let (nu, mut reglages) = extraire(content);
    let (edite, rendu) = editer(&nu, &mut reglages)?;
    let sortie = poser(&edite, &reglages, path.parent());
    Ok((marque.to_owned() + &sortie, rendu))
}

/// `content`, blocs de dossier remis à jour. Invariant des tests par mutation et
/// de la cible de fuzz : recomposer deux fois ne change plus rien, et les hôtes
/// restent les mêmes.
#[must_use]
pub fn recomposer(content: &str) -> String {
    let (nu, reglages) = extraire(content);
    poser(&nu, &reglages, None)
}

/// Un hôte est-il encore dans `dossier` ? Un bloc à plusieurs alias ne se range
/// pas : il y reste quand le dossier est renommé ou supprimé.
fn habite(dossier: &str, hotes: &[SshHost]) -> bool {
    hotes.iter().any(|h| is_under(&h.folder, dossier))
}

/// Les réglages suivent un dossier renommé ou déplacé. Si la destination a déjà
/// les siens, ils restent : ses hôtes n'ont rien demandé. `hotes` : ceux du
/// fichier, une fois rangés.
pub(crate) fn renommer(reglages: &mut Vec<Reglages>, de: &str, vers: &str, hotes: &[SshHost]) {
    let (partent, mut restent): (Vec<_>, Vec<_>) = std::mem::take(reglages)
        .into_iter()
        .partition(|r| is_under(&r.dossier, de));
    for r in partent {
        if let Some(dossier) = crate::folders::remap(&r.dossier, de, vers) {
            if !restent.iter().any(|autre| autre.dossier == dossier) {
                restent.push(Reglages {
                    dossier,
                    ..r.clone()
                });
            }
        }
        if habite(&r.dossier, hotes) && !restent.iter().any(|a| a.dossier == r.dossier) {
            restent.push(r);
        }
    }
    *reglages = restent;
}

/// Refuse de supprimer un dossier dont le bloc de réglages porte un `Include`
/// ajouté à la main (voir `include_emporte`).
pub(crate) fn refuser_un_include(content: &str, dossier: &str) -> Result<()> {
    for r in extraire(content).1 {
        let include = r
            .autres
            .iter()
            .find(|l| decouper_directive(l).0.eq_ignore_ascii_case("include"));
        if let (true, Some(l)) = (is_under(&r.dossier, dossier), include) {
            let bloc = format!("# {MARQUEUR} {}", r.dossier);
            return Err(crate::include_emporte(&bloc, l));
        }
    }
    Ok(())
}

/// Un dossier supprimé emporte ses réglages et ceux de ses sous-dossiers, sauf
/// là où un hôte demeure.
pub(crate) fn oublier(reglages: &mut Vec<Reglages>, dossier: &str, hotes: &[SshHost]) {
    reglages.retain(|r| !is_under(&r.dossier, dossier) || habite(&r.dossier, hotes));
}

fn lire(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(c) => Ok(c),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow::anyhow!("Lecture de {} : {e}", path.display())),
    }
}

fn modifier_at(path: &Path, modifier: impl FnOnce(&mut Vec<Reglages>, &[SshHost])) -> Result<()> {
    let content = lire(path)?;
    let (sortie, ()) = autour(&content, path, |nu, reglages| {
        modifier(reglages, &crate::parse_config_str(nu));
        Ok((nu.to_owned(), ()))
    })?;
    if sortie != content {
        crate::preparer_dossier_ssh(path)?;
        crate::ecrire_atomiquement(path, sortie.as_bytes())?;
        crate::reserver_au_proprietaire(path);
    }
    Ok(())
}

/// Retire de `path` les réglages d'un dossier supprimé.
///
/// # Errors
/// Si le fichier est illisible ou inscriptible.
pub fn oublier_at(path: &Path, dossier: &str) -> Result<()> {
    let dossier = normalize(dossier);
    refuser_un_include(&lire(path)?, &dossier)?;
    modifier_at(path, |r, hotes| oublier(r, &dossier, hotes))
}

/// Règle un dossier. Une valeur vide n'est pas définie ; toutes vides, le bloc
/// disparaît, sauf s'il porte des lignes ajoutées à la main. Rend la clé écrite
/// plus bas qui prend la place d'une clé vidée.
///
/// # Errors
/// Si le dossier ou une valeur est invalide, ou le fichier illisible ou
/// inscriptible.
pub fn regler_at(
    path: &Path,
    dossier: &str,
    user: &str,
    identity_file: &str,
    proxy_jump: &str,
) -> Result<Option<crate::avis::Avis>> {
    let dossier = normalize(dossier);
    if dossier.is_empty() {
        anyhow::bail!("Dossier invalide.");
    }
    let valeur = |v: &str| Some(v.trim().to_owned()).filter(|v| !v.is_empty());
    let mut voulus = Reglages {
        dossier,
        user: valeur(user),
        identity_file: valeur(identity_file),
        proxy_jump: valeur(proxy_jump),
        ..Reglages::default()
    };
    voulus.valider()?;
    let mut suivante = None;
    modifier_at(path, |reglages, _| {
        if let Some(i) = reglages.iter().position(|r| r.dossier == voulus.dossier) {
            let ancien = reglages.remove(i);
            voulus.autres = ancien.autres;
            voulus.notes = ancien.notes;
            voulus.lignes = ancien.lignes;
            if ancien.identity_file.is_some() && voulus.identity_file.is_none() {
                suivante = voulus.autres.iter().find_map(|l| {
                    let (cle, valeur) = decouper_directive(l);
                    cle.eq_ignore_ascii_case("identityfile")
                        .then(|| crate::dequote(valeur).into_owned())
                });
            }
        }
        reglages.push(voulus);
    })?;
    Ok(suivante.map(|cle| crate::avis::Avis::CleSuivante { cle }))
}

/// Ce que montre la fenêtre de réglages d'un dossier.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Etat {
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    /// Ce que le dossier tient de ses parents, là où il ne dit rien.
    pub herite: Herite,
    /// Combien d'hôtes SSH suivent ces réglages, sous-dossiers compris.
    pub hotes: usize,
    /// Les hôtes du dossier laissés de côté : ils servent de rebond.
    pub rebonds: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Herite {
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

/// L'état des réglages de `dossier` dans la configuration `path`.
///
/// # Errors
/// Si le fichier est illisible.
pub fn etat_at(path: &Path, dossier: &str) -> Result<Etat> {
    let dossier = normalize(dossier);
    let (nu, reglages) = extraire(&lire(path)?);
    let propre = reglages.iter().find(|r| r.dossier == dossier).cloned();
    let propre = propre.unwrap_or_else(|| Reglages {
        dossier: dossier.clone(),
        ..Reglages::default()
    });
    let mut parents: Vec<&Reglages> = reglages
        .iter()
        .filter(|r| r.dossier != dossier && is_under(&dossier, &r.dossier))
        .collect();
    parents.sort_by_key(|r| std::cmp::Reverse(r.dossier.len()));
    let du_parent =
        |champ: fn(&Reglages) -> &Option<String>| parents.iter().find_map(|r| champ(r).clone());
    let base = path.parent().unwrap_or(Path::new("."));
    let hotes = hotes_uniques(&crate::resolve_includes(&nu, base));
    let exclus = rebonds_de(&propre, &reglages, &hotes);
    let (rebonds, suivent): (Vec<_>, Vec<_>) = hotes
        .into_iter()
        .filter(|h| is_under(&h.folder, &dossier))
        .map(|h| h.alias)
        .partition(|a| exclus.contains(a));
    Ok(Etat {
        herite: Herite {
            user: du_parent(|r| &r.user),
            identity_file: du_parent(|r| &r.identity_file),
            proxy_jump: du_parent(|r| &r.proxy_jump),
        },
        hotes: suivent.len(),
        rebonds,
        user: propre.user,
        identity_file: propre.identity_file,
        proxy_jump: propre.proxy_jump,
    })
}

#[cfg(test)]
#[path = "tests_lib/tests_reglages_dossier.rs"]
mod tests;
