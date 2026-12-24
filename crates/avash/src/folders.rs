//! Registre des dossiers de rangement des hôtes (arbre unifié SSH + RDP).
//!
//! L'appartenance d'un hôte à un dossier est stockée avec l'hôte lui-même
//! (`#Folder:` dans `~/.ssh/config`, champ `folder` dans `rdp.yaml`). Ce
//! registre ne sert qu'à retenir la LISTE des dossiers, en particulier les
//! dossiers vides, qui n'apparaîtraient sinon nulle part. L'arbre affiché est
//! l'union de ce registre et des dossiers référencés par les hôtes.

use std::path::{Path, PathBuf};

use crate::reglages_dossier;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize)]
struct FoldersFile {
    #[serde(default)]
    folders: Vec<String>,
}

#[must_use]
pub fn folders_path() -> PathBuf {
    crate::repertoire_configuration()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("avash")
        .join("folders.yaml")
}

/// Normalise un chemin de dossier : segments non vides, sans espaces de bord,
/// joints par `/`. `""` = racine.
///
/// Un segment portant un caractère de contrôle (ESC, BEL, DEL, C1, tabulation
/// comprise) est retiré, pas nettoyé : le nom finit en commentaire `# Folder`
/// dans `~/.ssh/config`, donc sous les yeux de qui relit ce fichier ou lance
/// `avash list`.
#[must_use]
pub fn normalize(path: &str) -> String {
    path.split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "." && *s != ".." && !s.contains(char::is_control))
        .collect::<Vec<_>>()
        .join("/")
}

/// Tous les ancêtres d'un chemin, lui inclus (« a/b/c » → a, a/b, a/b/c).
fn with_ancestors(path: &str) -> Vec<String> {
    let mut acc = String::new();
    let mut out = Vec::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if acc.is_empty() {
            acc = seg.to_string();
        } else {
            acc = format!("{acc}/{seg}");
        }
        out.push(acc.clone());
    }
    out
}

fn load_from(path: &Path) -> Result<Vec<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let f: FoldersFile = serde_saphyr::from_str(&text).context("folders.yaml illisible")?;
            let mut v: Vec<String> = f
                .folders
                .iter()
                .map(|p| normalize(p))
                .filter(|p| !p.is_empty())
                .collect();
            v.sort();
            v.dedup();
            Ok(v)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(anyhow::anyhow!("Lecture de {} : {e}", path.display())),
    }
}

fn save_to(path: &Path, folders: &[String]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("Création de {}", dir.display()))?;
    }
    let mut sorted: Vec<String> = folders
        .iter()
        .map(|p| normalize(p))
        .filter(|p| !p.is_empty())
        .collect();
    sorted.sort();
    sorted.dedup();
    let f = FoldersFile { folders: sorted };
    let yaml = serde_saphyr::to_string(&f).context("sérialisation folders.yaml")?;
    crate::ecrire_atomiquement(path, yaml.as_bytes())
}

/// Liste des dossiers connus (triée). Voir aussi les dossiers dérivés des hôtes.
///
/// # Errors
/// Si le fichier existe mais est illisible.
pub fn list() -> Result<Vec<String>> {
    load_from(&folders_path())
}

/// Enregistre un dossier (et ses ancêtres). Idempotent.
///
/// # Errors
/// Si le fichier est illisible/inscriptible.
pub fn create(path: &str) -> Result<Vec<String>> {
    use crate::Verrou as _;
    let _une_seule = crate::annulation::OPERATION.verrou();
    create_in(&folders_path(), path)
}

/// [`create`] sur un chemin explicite, sous le verrou de l'appelant.
///
/// # Errors
/// Si le fichier est illisible/inscriptible.
pub fn create_in(file: &Path, path: &str) -> Result<Vec<String>> {
    let norm = normalize(path);
    if norm.is_empty() {
        anyhow::bail!("Nom de dossier vide.");
    }
    let mut all = load_from(file)?;
    for p in with_ancestors(&norm) {
        if !all.contains(&p) {
            all.push(p);
        }
    }
    save_to(file, &all)?;
    all.sort();
    Ok(all)
}

/// Retire un dossier et tous ses descendants du registre (le déplacement des
/// hôtes est géré par l'appelant). Renvoie la liste restante.
///
/// # Errors
/// Si le fichier est illisible/inscriptible.
pub fn remove_in(file: &Path, path: &str) -> Result<Vec<String>> {
    let norm = normalize(path);
    let prefix = format!("{norm}/");
    let mut all = load_from(file)?;
    all.retain(|p| p != &norm && !p.starts_with(&prefix));
    save_to(file, &all)?;
    Ok(all)
}

/// Renomme un dossier (et remappe ses descendants) dans le registre. Le remap
/// des hôtes est géré par l'appelant. Renvoie la liste résultante.
///
/// # Errors
/// Si le fichier est illisible/inscriptible, ou la cible vide.
pub fn rename_in(file: &Path, from: &str, to: &str) -> Result<Vec<String>> {
    let from = normalize(from);
    let to = normalize(to);
    if to.is_empty() {
        anyhow::bail!("Nom de dossier vide.");
    }
    let prefix = format!("{from}/");
    let mut all = load_from(file)?;
    for p in &mut all {
        if p == &from {
            p.clone_from(&to);
        } else if let Some(rest) = p.strip_prefix(&prefix) {
            *p = format!("{to}/{rest}");
        }
    }
    for p in with_ancestors(&to) {
        if !all.contains(&p) {
            all.push(p);
        }
    }
    save_to(file, &all)?;
    all.sort();
    all.dedup();
    Ok(all)
}

/// Nouveau dossier d'un hôte lors d'un renommage `from`→`to`. `None` = inchangé.
#[must_use]
pub fn remap(current: &str, from: &str, to: &str) -> Option<String> {
    if current == from {
        Some(to.to_string())
    } else {
        current
            .strip_prefix(&format!("{from}/"))
            .map(|rest| format!("{to}/{rest}"))
    }
}

/// Vrai si `current` est le dossier `path` ou un de ses sous-dossiers.
#[must_use]
pub fn is_under(current: &str, path: &str) -> bool {
    current == path || current.starts_with(&format!("{path}/"))
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(c) => Ok(Some(c)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("Lecture de {} : {e}", path.display())),
    }
}

/// Applique un remap aux dossiers d'une liste d'hôtes RDP déjà chargée, et
/// réécrit `rdp.yaml` si quelque chose a bougé.
///
/// La liste est passée par l'appelant, qui l'a chargée AVANT toute écriture SSH
/// (voir `rename_core`/`delete_core`) : un `rdp.yaml` illisible doit faire
/// échouer l'opération avant qu'on ne touche `~/.ssh/config`, pas après.
fn remap_rdp(
    rdp: &Path,
    mut hosts: Vec<crate::rdphost::RdpHost>,
    f: impl Fn(&str) -> Option<String>,
) -> Result<()> {
    let mut changed = false;
    for h in &mut hosts {
        // Comparé sous sa forme normalisée : un dossier saisi `prod / web`
        // (import, édition à la main) est le dossier `prod/web`.
        if let Some(nf) = f(&normalize(&h.folder)) {
            h.folder = nf;
            changed = true;
        }
    }
    if changed {
        crate::rdphost::save_hosts_to(rdp, &hosts)?;
    }
    Ok(())
}

/// Renomme un dossier et remappe les hôtes SSH + RDP (chemins explicites, testable).
///
/// Les blocs `Host` à alias multiples (non modifiables) sont ignorés sans faire
/// échouer l'opération. Renvoie la liste des dossiers restante.
///
/// # Errors
/// Si un fichier existant est illisible/inscriptible, ou la cible est vide.
pub fn rename_core(
    ssh: &Path,
    rdp: &Path,
    reg: &Path,
    from: &str,
    to: &str,
) -> Result<Vec<String>> {
    let from = normalize(from);
    let to = normalize(to);
    if from.is_empty() || to.is_empty() {
        anyhow::bail!("Dossier invalide.");
    }
    // `rdp.yaml` est sondé ICI, avant toute écriture SSH : un fichier illisible
    // (YAML corrompu, champ requis manquant, droits) doit faire échouer
    // l'opération sans renommage partiel, sinon les bureaux réapparaissent
    // dans l'ancien dossier une fois le fichier réparé.
    let hosts_rdp = crate::rdphost::load_hosts_brut_from(rdp)
        .with_context(|| format!("bureaux RDP de {} non remappés", rdp.display()))?;
    // Sonde des hôtes venus d'un `Include` (voir `hotes_inclus_affectes`) : on
    // refuse avant toute écriture, sinon l'ancien dossier réapparaît dans l'arbre.
    signaler_les_hotes_inclus(&hotes_inclus_affectes(ssh, |f| {
        remap(f, &from, &to).is_some()
    }))?;
    if let Some(content) = read_optional(ssh)? {
        // Tous les hôtes du dossier en UNE réécriture atomique : un échec ne
        // laisse pas le dossier à moitié remappé.
        let changements: Vec<(String, String)> = crate::parse_config_str(&content)
            .into_iter()
            .filter_map(|h| remap(&h.folder, &from, &to).map(|nf| (h.alias, nf)))
            .collect();
        recaler(ssh, &content, &changements, "déplacés", |r, h| {
            reglages_dossier::renommer(r, &from, &to, h);
        })?;
    }
    remap_rdp(rdp, hosts_rdp, |f| remap(f, &from, &to))?;
    rename_in(reg, &from, &to)
}

/// Range des hôtes SSH (par alias) et des bureaux (par identifiant) dans
/// `dossier`, enregistré au besoin ; vide, ils sortent des dossiers.
///
/// # Errors
/// Si un fichier est illisible ou inscriptible, ou si un hôte ne se range pas
/// (introuvable, déclaré par un `Include`, bloc à plusieurs noms). L'appelant
/// passe par [`crate::annulation::avec_copie`] : rien ne reste alors à moitié.
pub fn ranger(
    ssh: &Path,
    rdp: &Path,
    reg: &Path,
    alias: &[String],
    bureaux: &[String],
    dossier: &str,
) -> Result<()> {
    let dossier = normalize(dossier);
    if !bureaux.is_empty() {
        let mut hotes = crate::rdphost::load_hosts_brut_from(rdp)?;
        for h in hotes.iter_mut().filter(|h| bureaux.contains(&h.id)) {
            h.folder.clone_from(&dossier);
        }
        crate::rdphost::save_hosts_to(rdp, &hotes)?;
    }
    if !alias.is_empty() {
        let changements: Vec<(String, String)> =
            alias.iter().map(|a| (a.clone(), dossier.clone())).collect();
        let manquants = crate::ranger_hotes_at(ssh, &changements, |_, _| {})?;
        if !manquants.is_empty() {
            anyhow::bail!(
                "À ranger à la main (déclaré ailleurs, ou plusieurs noms sur un bloc) : {}.",
                manquants.join(", ")
            );
        }
    }
    if !dossier.is_empty() {
        create_in(reg, &dossier)?;
    }
    Ok(())
}

/// Applique `changements` à `~/.ssh/config` en une écriture, puis signale les
/// hôtes introuvables, hors blocs à alias multiples (ignorés exprès).
fn recaler(
    ssh: &Path,
    content: &str,
    changements: &[(String, String)],
    quoi: &str,
    regler: impl FnOnce(&mut Vec<reglages_dossier::Reglages>, &[crate::SshHost]),
) -> Result<()> {
    let (nu, reglages) = reglages_dossier::extraire(content);
    if changements.is_empty() && reglages.is_empty() {
        return Ok(());
    }
    // Les blocs de réglages nomment plusieurs hôtes sans être des blocs à
    // alias multiples : on cherche ceux-ci dans le texte qui ne les a plus.
    let multiples = alias_a_alias_multiples(&nu);
    let manquants = crate::ranger_hotes_at(ssh, changements, regler).map_err(|e| {
        let alias: Vec<&str> = changements.iter().map(|(a, _)| a.as_str()).collect();
        anyhow::anyhow!(
            "{} hôte(s) n'ont pas pu être {quoi} : {}. Vérifiez que ~/.ssh/config est \
             accessible en écriture ({e:#}).",
            alias.len(),
            alias.join(", ")
        )
    })?;
    let recales: Vec<String> = manquants
        .into_iter()
        .filter(|a| !multiples.contains(a))
        .collect();
    signaler_les_recales(&recales, quoi)
}

/// Alias déclarés dans un bloc `Host a b c` (plusieurs noms sur une ligne).
///
/// `set_host_folder_at` refuse volontairement d'y toucher : il ne saurait pas
/// où poser le marqueur de dossier sans changer le sens du bloc pour les autres
/// alias. Ces échecs-là sont attendus et ne doivent pas être signalés.
fn alias_a_alias_multiples(content: &str) -> std::collections::HashSet<String> {
    let mut multiples = std::collections::HashSet::new();
    for ligne in content.lines() {
        let l = ligne.trim();
        // Découpage commun aux parseurs : OpenSSH accepte la tabulation et `=`
        // comme séparateurs et le mot-clé est insensible à la casse. Un bloc
        // `Host\tx y` non reconnu ici ferait échouer tout le renommage dans
        // `set_host_folder_at` en accusant à tort les droits de `~/.ssh/config`.
        let (mot, reste) = crate::decouper_directive(l);
        if !mot.eq_ignore_ascii_case("host") {
            continue;
        }
        let alias = crate::motifs_de(reste);
        if alias.len() > 1 {
            multiples.extend(alias);
        }
    }
    multiples
}

/// Signale les hôtes qu'on n'a pas su déplacer.
///
/// Un échec justifié pour un bloc à alias multiples est écarté en amont ;
/// les autres (`~/.ssh/config` en lecture seule, disque plein) doivent
/// remonter, sinon l'ancien dossier, dérivé des hôtes, réapparaît dans l'arbre
/// alors que l'opération annonce le succès.
fn signaler_les_recales(recales: &[String], quoi: &str) -> Result<()> {
    if recales.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "{} hôte(s) n'ont pas pu être {quoi} : {}. Vérifiez que ~/.ssh/config est accessible en écriture.",
        recales.len(),
        recales.join(", ")
    )
}

/// Alias affectés par l'opération mais déclarés dans un fichier `Include`.
///
/// L'arbre affiché résout les `Include` (`parse_ssh_config`), mais
/// `set_host_folder_at` ne sait réécrire QUE le fichier principal : un hôte
/// inclus portant `#Folder:` ne peut pas être remappé en toute sûreté. On le
/// signale, avec un message distinct de `signaler_les_recales` pour ne pas
/// accuser à tort les droits de `~/.ssh/config`. La sonde précède toute
/// écriture, comme celle de `rdp.yaml`, pour ne rien laisser à moitié appliqué.
///
/// Un hôte peut être déclaré aux deux endroits : c'est le dossier qui lui
/// resterait, une fois le fichier principal réécrit, qui décide, pas son nom.
fn hotes_inclus_affectes(ssh: &Path, affecte: impl Fn(&str) -> bool) -> Vec<String> {
    let Ok(Some(content)) = read_optional(ssh) else {
        return Vec::new();
    };
    let (nu, _) = reglages_dossier::extraire(&content);
    // Ceux d'un bloc à plusieurs noms restent exprès dans leur dossier.
    let multiples = alias_a_alias_multiples(&nu);
    let bougent: Vec<(String, String)> = crate::parse_config_str(&nu)
        .into_iter()
        .filter(|h| affecte(&h.folder))
        .map(|h| (h.alias, String::new()))
        .collect();
    let changements: Vec<(&str, &str)> = bougent
        .iter()
        .map(|(a, f)| (a.as_str(), f.as_str()))
        .collect();
    let range = crate::ranger_dans(&nu, &changements).0;
    let base = ssh.parent().unwrap_or(Path::new("."));
    crate::hotes_resolus(&crate::resolve_includes(&range, base))
        .into_iter()
        .filter(|h| affecte(&h.folder) && !multiples.contains(&h.alias))
        .map(|h| h.alias)
        .collect()
}

/// Signale les hôtes affectés mais déclarés dans un fichier inclus.
fn signaler_les_hotes_inclus(inclus: &[String]) -> Result<()> {
    if inclus.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "{} hôte(s) déclaré(s) dans un fichier inclus, à déplacer à la main : {}.",
        inclus.len(),
        inclus.join(", ")
    )
}

/// Supprime un dossier : ses hôtes (et ceux des sous-dossiers) reviennent à la
/// racine, puis le dossier et ses descendants quittent le registre.
///
/// # Errors
/// idem [`rename_core`].
pub fn delete_core(ssh: &Path, rdp: &Path, reg: &Path, path: &str) -> Result<Vec<String>> {
    let norm = normalize(path);
    if norm.is_empty() {
        anyhow::bail!("Dossier invalide.");
    }
    // Comme `rename_core` : `rdp.yaml` est sondé avant toute écriture SSH pour
    // qu'un fichier illisible fasse échouer la suppression sans laisser les
    // bureaux dans un dossier disparu.
    let hosts_rdp = crate::rdphost::load_hosts_brut_from(rdp)
        .with_context(|| format!("bureaux RDP de {} non remappés", rdp.display()))?;
    // Même sonde que `rename_core` : un hôte inclus dans le dossier supprimé
    // resterait sinon dans `prod` alors que l'opération annonce le succès.
    signaler_les_hotes_inclus(&hotes_inclus_affectes(ssh, |f| is_under(f, &norm)))?;
    if let Some(content) = read_optional(ssh)? {
        reglages_dossier::refuser_un_include(&content, &norm)?;
        let changements: Vec<(String, String)> = crate::parse_config_str(&content)
            .into_iter()
            .filter(|h| is_under(&h.folder, &norm))
            .map(|h| (h.alias, String::new()))
            .collect();
        recaler(
            ssh,
            &content,
            &changements,
            "ramenés à la racine",
            |r, h| {
                reglages_dossier::oublier(r, &norm, h);
            },
        )?;
    }
    remap_rdp(rdp, hosts_rdp, |f| is_under(f, &norm).then(String::new))?;
    remove_in(reg, &norm)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        std::env::temp_dir().join(format!("avash-folders-{}.yaml", rand::random::<u64>()))
    }

    /// Le registre décrit l'organisation des hôtes : il ne doit pas être
    /// lisible par les autres comptes de la machine (pas d'héritage de l'umask).
    #[cfg(unix)]
    #[test]
    fn le_registre_n_est_lisible_que_par_son_proprietaire() {
        use std::os::unix::fs::PermissionsExt;
        let _h = crate::testutil::temp_home();
        create("prod/web").unwrap();
        let droits = std::fs::metadata(folders_path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(droits, 0o600, "droits du registre : {droits:o}");
    }

    #[test]
    fn create_ajoute_les_ancetres() {
        let f = tmp();
        let all = create_in(&f, "prod/web/front").unwrap();
        assert!(all.contains(&"prod".to_string()));
        assert!(all.contains(&"prod/web".to_string()));
        assert!(all.contains(&"prod/web/front".to_string()));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn remove_emporte_les_descendants() {
        let f = tmp();
        create_in(&f, "prod/web").unwrap();
        create_in(&f, "perso").unwrap();
        let all = remove_in(&f, "prod").unwrap();
        assert_eq!(all, vec!["perso".to_string()]);
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn rename_remappe_les_descendants() {
        let f = tmp();
        create_in(&f, "prod/web").unwrap();
        let all = rename_in(&f, "prod", "production").unwrap();
        assert!(all.contains(&"production".to_string()));
        assert!(all.contains(&"production/web".to_string()));
        assert!(!all.iter().any(|p| p.starts_with("prod/")));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn normalize_nettoie() {
        assert_eq!(normalize(" /a// b /c/ "), "a/b/c");
        assert_eq!(normalize("///"), "");
    }

    #[test]
    fn normalize_retire_un_segment_a_caractere_de_controle() {
        // Un nom de dossier finit en `# Folder` dans `~/.ssh/config`, donc dans
        // le terminal de qui relit ce fichier ou lance `avash list` : ESC, BEL,
        // DEL et les C1 tombent avec le reste.
        for c in ['\u{1b}', '\u{7}', '\u{7f}', '\u{9b}', '\t'] {
            assert_eq!(normalize(&format!("prod{c}x")), "", "U+{:04X}", c as u32);
            assert_eq!(normalize(&format!("ok/bad{c}x/end")), "ok/end");
        }
        // Rien de légitime ne tombe au passage : accents et espace interne.
        assert_eq!(
            normalize("Prod été/Bases de données"),
            "Prod été/Bases de données"
        );
    }

    #[test]
    fn normalize_rejette_dot_dot_absolu_et_sauts_de_ligne() {
        assert_eq!(normalize("../a"), "a");
        assert_eq!(normalize("a/../b"), "a/b");
        assert_eq!(normalize("/etc/passwd"), "etc/passwd");
        assert_eq!(normalize("a/./b"), "a/b");
        // Un segment contenant un saut de ligne (tentative d'injection) est retiré.
        assert_eq!(normalize("prod\nProxyCommand x"), "");
        assert_eq!(normalize("ok/bad\nx/end"), "ok/end");
    }

    fn scratch() -> PathBuf {
        let d = std::env::temp_dir().join(format!("avash-core-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Un `~/.ssh/config` en lecture seule doit faire échouer le déplacement
    /// d'hôte, sans mise à jour du registre ni `Ok` renvoyé.
    #[test]
    #[cfg(unix)]
    fn rename_core_signale_un_config_non_inscriptible() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("avash-ro-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let ssh = dir.join("config");
        let rdp = dir.join("rdp.yaml");
        let reg = dir.join("folders.yaml");
        std::fs::write(
            &ssh,
            "Host web-1\n    HostName 192.0.2.1\n    #Folder: prod\n",
        )
        .unwrap();
        // Lecture seule : parse_config_str lit encore, l'écriture échoue.
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o400)).unwrap();

        let issue = rename_core(&ssh, &rdp, &reg, "prod", "production");

        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o600)).unwrap();
        let e = issue
            .expect_err("un config non inscriptible doit être signalé")
            .to_string();
        assert!(e.contains("web-1"), "l'hôte concerné doit être nommé : {e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_core_remappe_ssh_et_rdp_et_ignore_multi_alias() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Host a\n    HostName 1\n    #Folder: prod\n\nHost b\n    HostName 2\n    #Folder: prod/web\n\nHost c\n    HostName 3\n\nHost x y\n    HostName 4\n    #Folder: prod\n",
        )
        .unwrap();
        let mut r = crate::rdphost::RdpHost::new("AD", "10.0.0.1", 3389, "u", 0, 0);
        r.folder = "prod".into();
        crate::rdphost::save_hosts_to(&rdp, &[r]).unwrap();
        create_in(&reg, "prod/web").unwrap();

        let regs = rename_core(&ssh, &rdp, &reg, "prod", "production").unwrap();

        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        let f = |al: &str| {
            hosts
                .iter()
                .find(|h| h.alias == al)
                .map(|h| h.folder.clone())
        };
        assert_eq!(f("a").as_deref(), Some("production"));
        assert_eq!(f("b").as_deref(), Some("production/web"));
        assert_eq!(f("c").as_deref(), Some("")); // hors sous-arbre : inchangé
        assert_eq!(
            crate::rdphost::load_hosts_from(&rdp).unwrap()[0].folder,
            "production"
        );
        assert!(
            regs.contains(&"production".to_string())
                && regs.contains(&"production/web".to_string())
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Déclaré aussi dans un fichier inclus qui le range, un hôte garderait
    /// l'ancien dossier et en perdrait les réglages : renommer et supprimer le
    /// refusent, sans rien écrire. Rangé par le fichier principal, il suit.
    #[test]
    fn un_hote_range_par_un_inclus_et_declare_ici_n_est_pas_oublie() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(d.join("equipe"), "Host web\n  #Folder: Prod\n").unwrap();
        let conf = "Include equipe\nHost web\n  ForwardAgent yes\n\n# Avash-Folder-Settings: Prod\nHost web\n    User deploy\n";
        std::fs::write(&ssh, conf).unwrap();
        let echecs = [
            rename_core(&ssh, &rdp, &reg, "Prod", "Production").unwrap_err(),
            delete_core(&ssh, &rdp, &reg, "Prod").unwrap_err(),
        ];
        for e in echecs {
            assert!(e.to_string().contains("web"), "{e}");
        }
        assert_eq!(std::fs::read_to_string(&ssh).unwrap(), conf);

        std::fs::write(d.join("equipe"), "Host web\n  Port 23\n").unwrap();
        std::fs::write(&ssh, "Include equipe\nHost web\n  #Folder: Prod\n").unwrap();
        rename_core(&ssh, &rdp, &reg, "Prod", "Production").unwrap();
        assert!(std::fs::read_to_string(&ssh)
            .unwrap()
            .contains("#Folder: Production"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `remap_rdp` part de la liste BRUTE des bureaux : renommer un dossier ne
    /// doit pas effacer un bureau invalide (adresse à espace ici), qui traverse
    /// la réécriture avec son dossier remappé.
    #[test]
    fn une_entree_invalide_survit_a_un_renommage_de_dossier() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        let mut a = crate::rdphost::RdpHost::new("A", "10.0.0.1", 3389, "u", 0, 0);
        a.folder = "prod".into();
        let mut b = crate::rdphost::RdpHost::new("B", "x", 3389, "u", 0, 0);
        b.host = "srv 01".into(); // adresse à espace : invalide, non affichable
        b.folder = "prod".into();
        assert!(b.validate().is_err(), "B doit bien être invalide");
        crate::rdphost::save_hosts_to(&rdp, &[a, b.clone()]).unwrap();
        create_in(&reg, "prod").unwrap();

        rename_core(&ssh, &rdp, &reg, "prod", "production").unwrap();

        let brut = crate::rdphost::load_hosts_brut_from(&rdp).unwrap();
        let bb = brut
            .iter()
            .find(|h| h.id == b.id)
            .expect("B effacée par le renommage de dossier");
        assert_eq!(bb.name, "B");
        assert_eq!(bb.folder, "production", "dossier de B non remappé");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// OpenSSH accepte la tabulation comme séparateur (`Host\tx y`) : le bloc
    /// doit être reconnu comme multi-alias et ignoré en silence, comme sa
    /// variante à espace, et le renommage aboutir.
    #[test]
    fn un_bloc_multi_alias_tabule_est_ignore_sans_faire_echouer() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Host a\n    HostName 1\n    #Folder: prod\n\nHost\tx y\n    HostName 4\n    #Folder: prod\n",
        )
        .unwrap();
        create_in(&reg, "prod").unwrap();

        let regs = rename_core(&ssh, &rdp, &reg, "prod", "production")
            .expect("un bloc multi-alias tabulé ne doit pas faire échouer le renommage");

        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        let f = |al: &str| {
            hosts
                .iter()
                .find(|h| h.alias == al)
                .map(|h| h.folder.clone())
        };
        assert_eq!(f("a").as_deref(), Some("production"));
        assert!(regs.contains(&"production".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le mot-clé `Host` est insensible à la casse : `HoSt x y` est reconnu
    /// comme multi-alias lui aussi.
    #[test]
    fn un_bloc_multi_alias_en_casse_melangee_est_ignore() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Host a\n    HostName 1\n    #Folder: prod\n\nHoSt x y\n    HostName 4\n    #Folder: prod\n",
        )
        .unwrap();
        create_in(&reg, "prod").unwrap();

        let regs = rename_core(&ssh, &rdp, &reg, "prod", "production")
            .expect("un bloc multi-alias en casse mélangée ne doit pas faire échouer le renommage");

        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        let f = |al: &str| {
            hosts
                .iter()
                .find(|h| h.alias == al)
                .map(|h| h.folder.clone())
        };
        assert_eq!(f("a").as_deref(), Some("production"));
        assert!(regs.contains(&"production".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Symétrique du précédent pour `delete_core`, qui partage le helper : le
    /// bloc `Host\tx y` ne doit pas faire échouer la suppression du dossier.
    #[test]
    fn delete_core_ignore_un_bloc_multi_alias_tabule() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Host a\n    HostName 1\n    #Folder: prod\n\nHost\tx y\n    HostName 4\n    #Folder: prod\n",
        )
        .unwrap();
        create_in(&reg, "prod").unwrap();

        let regs = delete_core(&ssh, &rdp, &reg, "prod")
            .expect("un bloc multi-alias tabulé ne doit pas faire échouer la suppression");

        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        let f = |al: &str| {
            hosts
                .iter()
                .find(|h| h.alias == al)
                .map(|h| h.folder.clone())
        };
        assert_eq!(f("a").as_deref(), Some("")); // ramené à la racine
        assert!(!regs.iter().any(|p| p.starts_with("prod")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn delete_core_ramene_a_la_racine() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Host a\n    HostName 1\n    #Folder: prod\n\nHost b\n    HostName 2\n    #Folder: prod/web\n\nHost c\n    HostName 3\n    #Folder: autre\n",
        )
        .unwrap();
        let mut r = crate::rdphost::RdpHost::new("AD", "10.0.0.1", 3389, "u", 0, 0);
        r.folder = "prod/web".into();
        crate::rdphost::save_hosts_to(&rdp, &[r]).unwrap();
        create_in(&reg, "prod/web").unwrap();
        create_in(&reg, "autre").unwrap();

        let regs = delete_core(&ssh, &rdp, &reg, "prod").unwrap();

        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        let f = |al: &str| hosts.iter().find(|h| h.alias == al).unwrap().folder.clone();
        assert_eq!(f("a"), "");
        assert_eq!(f("b"), "");
        assert_eq!(f("c"), "autre"); // hors du dossier supprimé : intact
        assert_eq!(crate::rdphost::load_hosts_from(&rdp).unwrap()[0].folder, "");
        assert!(!regs.iter().any(|p| p.starts_with("prod")));
        assert!(regs.contains(&"autre".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un hôte d'un fichier inclus portant `#Folder: prod` ne peut pas être
    /// remappé (seul le fichier principal se réécrit) : l'opération est refusée
    /// en nommant l'hôte, sans toucher au fichier principal (sonde avant
    /// écriture). Sinon l'ancien dossier réapparaîtrait dans l'arbre.
    #[test]
    fn rename_core_signale_un_hote_inclus() {
        let d = scratch();
        let confd = d.join("conf.d");
        std::fs::create_dir_all(&confd).unwrap();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Include conf.d/*\n\nHost local\n    HostName 1\n    #Folder: prod\n",
        )
        .unwrap();
        std::fs::write(
            confd.join("clients"),
            "Host acme\n    HostName 2\n    #Folder: prod\n",
        )
        .unwrap();
        create_in(&reg, "prod").unwrap();

        let e = rename_core(&ssh, &rdp, &reg, "prod", "production")
            .expect_err("un hôte d'un fichier inclus doit être signalé")
            .to_string();
        assert!(e.contains("acme"), "l'hôte inclus doit être nommé : {e}");
        // Sonde avant écriture : le fichier principal ne doit pas avoir bougé.
        let contenu = std::fs::read_to_string(&ssh).unwrap();
        assert!(
            contenu.contains("#Folder: prod"),
            "le fichier principal ne doit pas être remappé : {contenu}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Symétrique du test de renommage pour `delete_core` : un hôte inclus dans
    /// le dossier supprimé fait refuser l'opération.
    #[test]
    fn delete_core_signale_un_hote_inclus() {
        let d = scratch();
        let confd = d.join("conf.d");
        std::fs::create_dir_all(&confd).unwrap();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Include conf.d/*\n\nHost local\n    HostName 1\n    #Folder: prod\n",
        )
        .unwrap();
        std::fs::write(
            confd.join("clients"),
            "Host acme\n    HostName 2\n    #Folder: prod\n",
        )
        .unwrap();
        create_in(&reg, "prod").unwrap();

        let e = delete_core(&ssh, &rdp, &reg, "prod")
            .expect_err("un hôte d'un fichier inclus doit être signalé")
            .to_string();
        assert!(e.contains("acme"), "l'hôte inclus doit être nommé : {e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cores_survivent_a_l_absence_de_fichiers() {
        let d = scratch();
        // Ni ssh ni rdp n'existent : l'opération ne doit pas échouer.
        let (ssh, rdp, reg) = (d.join("nope"), d.join("nope.yaml"), d.join("folders.yaml"));
        create_in(&reg, "prod").unwrap();
        assert!(delete_core(&ssh, &rdp, &reg, "prod").is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un `rdp.yaml` illisible (YAML cassé, champ requis retiré à la main) doit
    /// être signalé ET `~/.ssh/config` rester intact (sonde avant écriture) :
    /// c'est ce qui distingue un échec propre d'un renommage à moitié appliqué.
    #[test]
    fn rename_core_signale_un_rdp_yaml_corrompu() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        let ssh_avant = "Host web-1\n    HostName 192.0.2.1\n    #Folder: prod\n";
        std::fs::write(&ssh, ssh_avant).unwrap();
        std::fs::write(&rdp, "- id: [\n").unwrap();
        create_in(&reg, "prod").unwrap();

        let e = rename_core(&ssh, &rdp, &reg, "prod", "production")
            .expect_err("un rdp.yaml illisible doit être signalé")
            .to_string();
        assert!(
            e.contains("rdp.yaml"),
            "le message doit nommer rdp.yaml : {e}"
        );
        assert_eq!(
            std::fs::read_to_string(&ssh).unwrap(),
            ssh_avant,
            "~/.ssh/config ne doit pas avoir bougé : la sonde est faite avant écriture"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Côté suppression : un `rdp.yaml` illisible fait échouer l'opération,
    /// sinon les bureaux resteraient dans un dossier supprimé sans le dire.
    #[test]
    fn delete_core_signale_un_rdp_yaml_corrompu() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        let ssh_avant = "Host web-1\n    HostName 192.0.2.1\n    #Folder: prod\n";
        std::fs::write(&ssh, ssh_avant).unwrap();
        std::fs::write(&rdp, "- id: [\n").unwrap();
        create_in(&reg, "prod").unwrap();

        let e = delete_core(&ssh, &rdp, &reg, "prod")
            .expect_err("un rdp.yaml illisible doit être signalé")
            .to_string();
        assert!(
            e.contains("rdp.yaml"),
            "le message doit nommer rdp.yaml : {e}"
        );
        assert_eq!(
            std::fs::read_to_string(&ssh).unwrap(),
            ssh_avant,
            "~/.ssh/config ne doit pas avoir bougé : la sonde est faite avant écriture"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un dossier écrit à la main (`#Folder: prod / web`) ou importé avec des
    /// espaces se renomme et se supprime comme les autres : la comparaison
    /// porte sur la forme normalisée.
    #[test]
    fn delete_core_ramene_a_la_racine_un_hote_au_dossier_non_normalise() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        std::fs::write(
            &ssh,
            "Host a\n    HostName 1\n    #Folder: prod / web\n\nHost b\n    HostName 2\n    #Folder: /prod/web/\n",
        )
        .unwrap();
        let mut r = crate::rdphost::RdpHost::new("AD", "10.0.0.1", 3389, "u", 0, 0);
        r.folder = "prod / web".into();
        crate::rdphost::save_hosts_to(&rdp, &[r]).unwrap();
        delete_core(&ssh, &rdp, &reg, "prod / web").unwrap();
        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        assert!(hosts.iter().all(|h| h.folder.is_empty()), "{hosts:?}");
        assert_eq!(crate::rdphost::load_hosts_from(&rdp).unwrap()[0].folder, "");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Renommer un dossier de plusieurs hôtes réécrit `~/.ssh/config` une
    /// seule fois : tous les hôtes passent, ou aucun.
    #[test]
    fn rename_core_remappe_tous_les_hotes_en_une_ecriture() {
        let d = scratch();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        let mut conf = String::new();
        for i in 0..50 {
            use std::fmt::Write as _;
            let _ = write!(
                conf,
                "Host h{i}\n    HostName 10.0.0.{i}\n    #Folder: prod\n\n"
            );
        }
        std::fs::write(&ssh, &conf).unwrap();
        rename_core(&ssh, &rdp, &reg, "prod", "production").unwrap();
        let hosts = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        assert_eq!(hosts.len(), 50);
        assert!(hosts.iter().all(|h| h.folder == "production"), "{hosts:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Ranger plusieurs hôtes et bureaux d'un coup, dossier neuf compris ; un
    /// hôte impossible à ranger annule tout le lot.
    #[test]
    fn ranger_un_lot_passe_entier_ou_pas_du_tout() {
        let d = std::env::temp_dir().join(format!("avash-ranger-{:016x}", rand::random::<u64>()));
        std::fs::create_dir_all(&d).unwrap();
        let (ssh, rdp, reg) = (d.join("config"), d.join("rdp.yaml"), d.join("folders.yaml"));
        let depart = "Host a\n    HostName 10.0.0.1\n\nHost b\n    HostName 10.0.0.2\n\nHost c d\n    User x\n";
        std::fs::write(&ssh, depart).unwrap();
        let mut bureau = crate::rdphost::RdpHost::new("w", "10.0.0.3", 3389, "u", 800, 600);
        bureau.id = "r1".into();
        crate::rdphost::save_hosts_to(&rdp, &[bureau]).unwrap();
        let tous = [ssh.clone(), rdp.clone(), reg.clone()];
        let noms = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();

        let ((), copie) = crate::annulation::avec_copie(&tous, || {
            ranger(
                &ssh,
                &rdp,
                &reg,
                &noms(&["a", "b"]),
                &noms(&["r1"]),
                " prod / web ",
            )
        })
        .unwrap();
        let hotes = crate::parse_config_str(&std::fs::read_to_string(&ssh).unwrap());
        assert_eq!(hotes[0].folder, "prod/web");
        assert_eq!(hotes[1].folder, "prod/web");
        assert_eq!(
            crate::rdphost::load_hosts_brut_from(&rdp).unwrap()[0].folder,
            "prod/web"
        );
        assert_eq!(load_from(&reg).unwrap(), ["prod", "prod/web"]);
        copie.defaire().unwrap();
        assert_eq!(std::fs::read_to_string(&ssh).unwrap(), depart);
        assert!(!reg.exists());

        // `c` partage son bloc avec `d` : rien ne bouge, bureau compris.
        let avant = std::fs::read(&rdp).unwrap();
        let r = crate::annulation::avec_copie(&tous, || {
            ranger(&ssh, &rdp, &reg, &noms(&["a", "c"]), &noms(&["r1"]), "prod")
        });
        assert!(r.is_err_and(|e| format!("{e:#}").contains(": c.")));
        assert_eq!(std::fs::read_to_string(&ssh).unwrap(), depart);
        assert_eq!(std::fs::read(&rdp).unwrap(), avant);
        assert!(!reg.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
