//! Génération et déploiement de clés SSH : l'équivalent de `ssh-keygen` et
//! `ssh-copy-id`, sans quitter Avash.

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

/// Une clé privée présente dans `~/.ssh`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct KeyEntry {
    pub name: String,
    pub path: String,
    /// Ligne publique complète, telle qu'elle doit atterrir dans
    /// `authorized_keys` côté serveur.
    pub public_line: Option<String>,
    /// Permissions du fichier privé, en octal (ex. "600"), ou `None` là où le
    /// système n'a pas de bits de permission (Windows, cibles exotiques) : les
    /// droits y passent par une ACL. `None` (sérialisé `null`) laisse le front
    /// distinguer « inconnu » de « incorrect ».
    pub mode: Option<String>,
}

/// Répertoire `~/.ssh`, créé au besoin avec les droits qu'OpenSSH exige.
pub fn ssh_dir() -> Result<PathBuf> {
    let home =
        crate::repertoire_personnel().ok_or_else(|| anyhow!("Répertoire personnel introuvable"))?;
    let dir = home.join(".ssh");
    if !dir.exists() {
        std::fs::create_dir_all(&dir).with_context(|| format!("Création de {}", dir.display()))?;
        set_mode(&dir, 0o700)?;
    }
    Ok(dir)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .with_context(|| format!("Droits {mode:o} sur {}", path.display()))
}

/// Arguments d'`icacls` restreignant un chemin à son seul propriétaire.
///
/// Windows n'a pas de bits de permission : l'équivalent est une liste de
/// contrôle d'accès. `/inheritance:r` coupe l'héritage du dossier parent (sans
/// quoi la clé reste lisible par tout ce à quoi ce dossier donne accès), puis
/// `/grant:r` rétablit un droit unique et complet pour l'utilisateur.
///
/// **`/grant:r` et le couple compte/permission sont DEUX arguments distincts** :
/// collés (`/grant:rutilisateur:F`), `icacls` répond « Invalid parameter ».
///
/// Pour un **répertoire**, `(OI)(CI)` fait porter le droit sur ce qu'il
/// contiendra : l'héritage venant d'être coupé, un fichier créé ensuite dans
/// `~/.ssh` n'hériterait sinon d'aucune autorisation.
#[must_use]
pub fn icacls_args(path: &str, user: &str, repertoire: bool) -> Vec<String> {
    let droits = if repertoire { "(OI)(CI)F" } else { "(F)" };
    vec![
        path.to_owned(),
        "/inheritance:r".to_owned(),
        "/grant:r".to_owned(),
        format!("{user}:{droits}"),
    ]
}

/// Sous Windows, on pose une ACL au lieu de bits de permission.
///
/// Sans elle, une clé privée hérite des droits de son dossier : sur une machine
/// partagée elle peut être lisible par d'autres, et OpenSSH pour Windows refuse
/// purement et simplement une clé dont les droits sont trop larges.
/// Le `mode` Unix sert d'intention : tout ce qui est plus restrictif que
/// « lisible par le groupe » devient « propriétaire seul ».
#[cfg(windows)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    // 0o077 = bits accordés au groupe et aux autres. S'ils sont nuls, le fichier
    // est privé et mérite une ACL restreinte.
    if mode & 0o077 != 0 {
        return Ok(()); // fichier public (clé .pub) : rien à restreindre
    }
    // Le droit va au SID du compte, sans ambiguïté de domaine ; le nom ne sert
    // que de repli si `whoami` ne répond pas. `icacls` part de System32, sans
    // console (voir `systeme_windows`).
    let user = crate::systeme_windows::sid_courant()
        .map_or_else(crate::ssh::current_username, |sid| format!("*{sid}"));
    let chemin = path.to_string_lossy().to_string();
    let sortie = crate::systeme_windows::commande("icacls")
        .args(icacls_args(&chemin, &user, path.is_dir()))
        .stdin(std::process::Stdio::null())
        .output()
        .with_context(|| format!("Restriction des droits sur {}", path.display()))?;
    if !sortie.status.success() {
        return Err(anyhow!(
            "Droits non restreints sur {} : {}",
            path.display(),
            String::from_utf8_lossy(&sortie.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn set_mode(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

// Sous Unix, `mode_of` renvoie toujours `Some` ; le `Some` reste nécessaire
// pour que la signature colle à la variante non-Unix (qui rend `None`) et au
// champ `KeyEntry.mode`.
#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)]
fn mode_of(path: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    Some(std::fs::metadata(path).map_or_else(
        |_| "?".into(),
        |m| format!("{:o}", m.permissions().mode() & 0o777),
    ))
}

/// Hors Unix, il n'y a pas de bits de permission à rendre : `None` plutôt
/// qu'une sentinelle « - » que le front prendrait pour des droits incorrects.
#[cfg(not(unix))]
fn mode_of(_path: &Path) -> Option<String> {
    None
}

/// Liste les clés privées de `~/.ssh` (celles qui ont un `.pub` associé).
pub fn list_keys() -> Result<Vec<KeyEntry>> {
    let dir = ssh_dir()?;
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("Lecture de {}", dir.display()))? {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        // On part des .pub : une clé privée sans publique n'est pas déployable.
        if path.extension().and_then(|e| e.to_str()) != Some("pub") {
            continue;
        }
        let private = path.with_extension("");
        if !private.is_file() {
            continue;
        }
        let name = private
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned());
        // Une `.pub` illisible (droits, octets non UTF-8) reste dans la liste,
        // sans bouton « copier » ni déploiement, et le journal dit pourquoi.
        let public_line = match std::fs::read_to_string(&path) {
            Ok(s) => Some(s.trim().to_string()),
            Err(e) => {
                tracing::warn!(
                    "Clé publique {} illisible : {e}. La clé est listée sans \
                     ligne publique, donc sans copie ni déploiement.",
                    path.display()
                );
                None
            }
        };
        out.push(KeyEntry {
            public_line,
            mode: mode_of(&private),
            path: private.to_string_lossy().into_owned(),
            name,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Noms de fichiers qu'OpenSSH lit dans `~/.ssh` : une clé ne les prend pas.
const NOMS_RESERVES: [&str; 7] = [
    "config",
    "known_hosts",
    "known_hosts.old",
    "authorized_keys",
    "authorized_keys2",
    "environment",
    "rc",
];

/// Génère une paire ed25519 dans `~/.ssh/<name>` + `<name>.pub`.
///
/// Refuse d'écraser une clé existante : perdre une clé privée, c'est perdre
/// l'accès à tous les serveurs qui la connaissent.
pub fn generate(name: &str, comment: &str) -> Result<KeyEntry> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("Le nom de la clé est vide."));
    }
    // Le nom finit dans un chemin : pas de traversée ni de séparateur, et sous
    // Windows aucun piège NTFS (« a:b » ouvre un flux de données alternatif,
    // CON, NUL, COM1… ou un point/espace final désignent un autre fichier).
    // Prédicat partagé avec `sftp`, déjà durci pour Windows.
    if !crate::sftp::nom_d_entree_sur(name) {
        return Err(anyhow!("Nom de clé invalide : {name}"));
    }
    // Sur un profil neuf, une clé nommée comme un fichier qu'OpenSSH lit dans
    // `~/.ssh` prendrait sa place : `config` deviendrait une clé privée que
    // `ssh` refuse de lire, `known_hosts` recevrait les clés d'hôte apprises.
    // Un nom en `.pub` se confondrait avec la moitié publique d'une autre clé.
    if NOMS_RESERVES.iter().any(|r| name.eq_ignore_ascii_case(r))
        || name.to_ascii_lowercase().ends_with(".pub")
    {
        return Err(anyhow!(
            "« {name} » est le nom d'un fichier qu'OpenSSH lit dans ~/.ssh : choisissez \
             un autre nom de clé."
        ));
    }
    let dir = ssh_dir()?;
    let private = dir.join(name);
    let public = dir.join(format!("{name}.pub"));
    // `symlink_metadata` plutôt qu'`exists` : un lien pendant posé sous l'un
    // des deux noms suivrait sa cible absente et passerait la garde.
    let present = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    if present(&private) || present(&public) {
        return Err(anyhow!(
            "Une clé nommée « {name} » existe déjà dans {}. \
             Choisissez un autre nom : écraser une clé privée coupe l'accès à \
             tous les serveurs qui la connaissent.",
            dir.display()
        ));
    }

    // Format OpenSSH natif (et non PKCS#8) : c'est celui qu'attendent
    // ssh-agent, OpenSSH et les autres outils de l'écosystème.
    let pair = russh::keys::PrivateKey::random(
        // rand 0.10 : même version que celle utilisée par ssh-key, sans quoi
        // les traits rand_core ne concordent pas.
        &mut rand::rng(),
        russh::keys::Algorithm::Ed25519,
    )
    .map_err(|e| anyhow!("Génération de la clé ed25519 impossible : {e}"))?;

    let pem = pair
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .context("Encodage de la clé privée")?;
    let mut pubkey = pair.public_key().clone();
    // Le commentaire identifie la machine d'origine dans authorized_keys.
    let comment = comment.trim();
    if !comment.is_empty() {
        pubkey.set_comment(comment);
    }
    let line = pubkey.to_openssh().context("Encodage de la clé publique")?;
    let line = format!("{}\n", line.trim_end());
    ecrire_paire(&private, pem.as_bytes(), &public, line.as_bytes())?;

    Ok(KeyEntry {
        name: name.to_string(),
        path: private.to_string_lossy().into_owned(),
        public_line: Some(line.trim().to_string()),
        mode: mode_of(&private),
    })
}

/// Écrit la clé privée puis la clé publique, chacune dans un fichier neuf, et
/// ne laisse rien derrière soi en cas d'échec.
///
/// La clé privée naît en 0600, jamais avec l'umask. `create_new` double la
/// garde d'existence de [`generate`] : même une course avec un autre
/// processus n'écrasera pas une clé.
///
/// Le `.pub` naît de même (`create_new`, qui ne suit pas de lien, 0644). Si
/// son écriture échoue, la clé privée est retirée avant de rendre l'erreur :
/// invisible de [`list_keys`] (qui exige le `.pub`), elle occuperait le nom.
/// Un `.pub` trouvé déjà là n'est jamais retiré : il n'est pas à nous.
fn ecrire_paire(prive: &Path, pem: &[u8], publique: &Path, ligne: &[u8]) -> Result<()> {
    ecrire_prive(prive, pem)?;
    // Sous Windows, les droits sont une liste de contrôle d'accès posée après
    // coup ; sous Unix, `ecrire_prive` a déjà fait le nécessaire.
    let resultat = set_mode(prive, 0o600).and_then(|()| {
        creer_exclusif(publique, ligne, 0o644)?;
        set_mode(publique, 0o644).inspect_err(|_| {
            let _ = std::fs::remove_file(publique);
        })
    });
    if resultat.is_err() {
        let _ = std::fs::remove_file(prive);
    }
    resultat
}

/// Écrit un fichier qui n'existe pas encore, lisible par son seul propriétaire
/// dès sa création.
fn ecrire_prive(path: &Path, contenu: &[u8]) -> Result<()> {
    creer_exclusif(path, contenu, 0o600)
}

/// Crée `path`, qui ne doit pas exister, avec les droits `mode` (Unix) dès sa
/// création. Jamais à travers un lien symbolique : `create_new` pose
/// `O_CREAT | O_EXCL`, qui refuse un lien posé sous ce nom, pendant ou non
/// (POSIX, et `CREATE_NEW` sous Windows). En cas d'échec d'écriture, le
/// fichier créé est retiré.
fn creer_exclusif(path: &Path, contenu: &[u8], mode: u32) -> Result<()> {
    use std::io::Write as _;
    creer_exclusif_avec(path, mode, |f| {
        f.write_all(contenu)?;
        f.sync_all()
    })
}

/// Comme [`creer_exclusif`], le contenu étant écrit par `ecrire` : un test y
/// fait échouer l'écriture comme le ferait un disque plein.
fn creer_exclusif_avec(
    path: &Path,
    mode: u32,
    ecrire: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut f = options
        .open(path)
        .with_context(|| format!("Création de {}", path.display()))?;
    // Un échec APRÈS la création (disque plein) laisserait une clé tronquée.
    // `create_new` garantit que ce fichier est le nôtre : on le retire avant
    // de rendre l'erreur.
    ecrire(&mut f).map_err(|e| {
        drop(f);
        let _ = std::fs::remove_file(path);
        anyhow::Error::new(e).context(format!("Écriture de {}", path.display()))
    })
}

/// Commande shell qui installe une clé publique dans `authorized_keys`.
///
/// Reprend ce que fait `ssh-copy-id` : crée `~/.ssh` avec les bons droits,
/// n'ajoute la ligne que si elle est absente (relancer le déploiement ne
/// duplique donc rien), et corrige les permissions qu'OpenSSH exige.
pub fn deploy_command(public_line: &str) -> Result<String> {
    let line = public_line.trim();
    if line.is_empty() {
        return Err(anyhow!("Clé publique vide."));
    }
    // La ligne part dans un shell distant, entre apostrophes. Un saut de ligne
    // ou un octet nul ne peut pas être cité sans casser la commande (le shell
    // tronquerait au nul et poserait une autre ligne que l'affichée) : refusés.
    if line.contains('\n') || line.contains('\r') || line.contains('\0') {
        return Err(anyhow!("Clé publique malformée : caractère interdit."));
    }
    if !line.starts_with("ssh-") && !line.starts_with("ecdsa-") {
        return Err(anyhow!(
            "Ceci ne ressemble pas à une clé publique OpenSSH : {}",
            // Aperçu en caractères, pas en octets : un découpage à l'octet 24
            // paniquerait au milieu d'un caractère accentué.
            line.chars().take(24).collect::<String>()
        ));
    }
    // L'apostrophe est légitime dans un commentaire (« clé d'Alice », compte
    // Windows « O'Brien ») : on l'échappe (« ' » → « '\'' »), comme `citer()`
    // (sftp) et `shellQuote` (web). `grep -qxF '…'` et `printf '%s\n' '…'`
    // reçoivent la même chaîne réassemblée, donc l'idempotence tient.
    let citee = line.replace('\'', "'\\''");
    // Comme `ssh-copy-id`, la dernière ligne est complétée d'un saut de ligne
    // s'il lui manque : sinon la clé se colle au commentaire de la précédente
    // et sshd ne la voit pas. `AVASH_AJOUTEE` ne part qu'après un second
    // `grep` qui retrouve la ligne entière.
    Ok(format!(
        "set -e; \
         mkdir -p ~/.ssh && chmod 700 ~/.ssh; \
         touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys; \
         grep -qxF '{citee}' ~/.ssh/authorized_keys \
           && echo AVASH_DEJA_PRESENTE \
           || {{ if [ -n \"$(tail -c 1 ~/.ssh/authorized_keys)\" ]; then echo >> ~/.ssh/authorized_keys; fi; \
                 printf '%s\\n' '{citee}' >> ~/.ssh/authorized_keys \
                 && grep -qxF '{citee}' ~/.ssh/authorized_keys && echo AVASH_AJOUTEE; }}"
    ))
}

/// Interprète la sortie de `deploy_command`.
pub fn interpret_deploy(output: &str) -> Result<&'static str> {
    if output.contains("AVASH_AJOUTEE") {
        Ok("Clé installée sur le serveur.")
    } else if output.contains("AVASH_DEJA_PRESENTE") {
        Ok("La clé était déjà autorisée sur ce serveur.")
    } else {
        Err(anyhow!(
            "Le serveur n'a pas confirmé l'installation. Sortie : {}",
            output.trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `icacls` rejette `/grant:r` collé au compte : ce sont deux arguments.
    /// Le test vérifie la ligne de commande sans exécuter `icacls`, donc sur
    /// n'importe quel système.
    #[test]
    fn icacls_recoit_grant_et_compte_en_arguments_separes() {
        let a = icacls_args("C:\\Users\\x\\.ssh\\id_ed25519", "x", false);
        assert_eq!(
            a[0], "C:\\Users\\x\\.ssh\\id_ed25519",
            "le chemin vient en premier"
        );
        assert_eq!(
            a[1], "/inheritance:r",
            "l'héritage du dossier parent doit être coupé"
        );
        assert_eq!(a[2], "/grant:r", "« /grant:r » est un argument à lui seul");
        assert_eq!(
            a[3], "x:(F)",
            "compte et permission forment l'argument suivant"
        );
        assert!(
            !a.iter()
                .any(|arg| arg.starts_with("/grant:r") && arg.len() > "/grant:r".len()),
            "compte collé à /grant:r, icacls répond « Invalid parameter » : {a:?}"
        );
    }

    /// Un répertoire doit transmettre le droit à ce qu'il contiendra : après
    /// `/inheritance:r`, un fichier créé dans ~/.ssh n'hériterait de rien.
    #[test]
    fn un_repertoire_recoit_les_marqueurs_d_heritage() {
        let dossier = icacls_args("C:\\Users\\x\\.ssh", "x", true);
        assert_eq!(dossier[3], "x:(OI)(CI)F");
        let fichier = icacls_args("C:\\Users\\x\\.ssh\\cle", "x", false);
        assert_eq!(fichier[3], "x:(F)", "un fichier n'a rien à transmettre");
    }

    /// Le droit s'accorde par le SID du compte (`*S-…`, forme qu'`icacls`
    /// reconnaît), pas par un nom sans domaine qu'un compte local homonyme ou
    /// Entra ID résoudrait mal.
    #[test]
    fn icacls_accorde_le_droit_par_sid() {
        let a = icacls_args("C:\\Users\\x\\.ssh\\cle", "*S-1-5-21-1-2-3-1001", false);
        assert_eq!(a[3], "*S-1-5-21-1-2-3-1001:(F)");
    }

    #[test]
    fn deploy_command_est_idempotente() {
        let cmd = deploy_command("ssh-ed25519 AAAAC3Nz alice@pc").unwrap();
        // grep -qxF garantit qu'un second déploiement n'ajoute pas de doublon.
        assert!(cmd.contains("grep -qxF"), "{cmd}");
        assert!(cmd.contains("AVASH_DEJA_PRESENTE"));
        assert!(cmd.contains("AVASH_AJOUTEE"));
    }

    #[test]
    fn deploy_command_pose_les_droits_exiges_par_openssh() {
        let cmd = deploy_command("ssh-ed25519 AAAAC3Nz").unwrap();
        assert!(
            cmd.contains("chmod 700 ~/.ssh"),
            "OpenSSH refuse un ~/.ssh trop ouvert"
        );
        assert!(cmd.contains("chmod 600 ~/.ssh/authorized_keys"));
    }

    #[test]
    fn deploy_command_neutralise_une_injection_shell() {
        // Un saut de ligne ou un octet nul ne peut pas être cité sans casser la
        // commande : on les refuse.
        for mechant in [
            "ssh-ed25519 AAA\nrm -rf ~",
            "ssh-ed25519 AAA\r\nwhoami",
            "ssh-ed25519 AAA\0cache",
        ] {
            assert!(
                deploy_command(mechant).is_err(),
                "devrait etre refuse : {mechant:?}"
            );
        }
        // L'apostrophe, légitime dans un commentaire, est échappée
        // (« ' » → « '\'' ») : une tentative de sortie du quoting reste
        // inoffensive, aucune apostrophe brute ne clôt le littéral.
        let cmd = deploy_command("ssh-ed25519 AAA' ; rm -rf ~ ; echo '").unwrap();
        assert!(
            cmd.contains("'\\''"),
            "l'apostrophe doit être échappée : {cmd}"
        );
        assert!(
            !cmd.contains("AAA' ; rm"),
            "aucune apostrophe brute ne doit rester dans la commande : {cmd}"
        );
    }

    /// L'octet nul serait tronqué par le shell distant, qui poserait dans
    /// `authorized_keys` une ligne différente de celle affichée.
    #[test]
    fn deploy_command_refuse_l_octet_nul() {
        assert!(deploy_command("ssh-ed25519 AAAAC3Nz cle\0cachee").is_err());
    }

    /// Boucle complète : une clé générée avec un commentaire contenant une
    /// apostrophe (« clé d'Alice », ou un compte Windows « O'Brien » dans le
    /// commentaire par défaut) doit rester déployable par Avash.
    #[test]
    fn une_cle_generee_avec_apostrophe_reste_deployable() {
        let _h = temp_home();
        let k = generate("id_apostrophe", "clé d'Alice").unwrap();
        let ligne = k.public_line.expect("ligne publique attendue");
        assert!(
            ligne.contains("clé d'Alice"),
            "le commentaire doit être posé tel quel : {ligne}"
        );
        let cmd = deploy_command(&ligne).expect("la clé générée doit être déployable");
        assert!(cmd.contains("authorized_keys"), "{cmd}");
        assert!(
            cmd.contains("'\\''"),
            "l'apostrophe doit être échappée : {cmd}"
        );
    }

    /// Un `.pub` au contenu accentué ne fait pas paniquer l'aperçu de l'erreur
    /// (découpage au caractère, pas à l'octet). Le test garde aussi les droits
    /// 0700 de `~/.ssh`.
    #[cfg(unix)]
    #[test]
    fn le_repertoire_ssh_nait_en_0700() {
        use std::os::unix::fs::PermissionsExt as _;
        let garde = crate::testutil::temp_home();
        let ssh = garde.dir().join(".ssh");
        assert!(!ssh.exists(), "le décor : un profil sans ~/.ssh");
        generate("k", "c").unwrap();
        assert_eq!(
            std::fs::metadata(&ssh).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    /// Une clé publique illisible n'est pas avalée en silence : le journal la
    /// nomme.
    #[test]
    fn une_cle_publique_illisible_est_signalee_au_journal() {
        let _garde = crate::testutil::temp_home();
        let dir = ssh_dir().unwrap();
        std::fs::write(dir.join("abimee"), b"prive").unwrap();
        std::fs::write(dir.join("abimee.pub"), [0xff, 0xfe, 0xfd]).unwrap();
        let (cles, journal) = crate::testutil::avertissements_pendant(|| list_keys().unwrap());
        let cle = cles.iter().find(|k| k.name == "abimee").expect("listée");
        assert!(cle.public_line.is_none());
        assert!(
            journal.iter().any(|l| l.contains("abimee.pub")),
            "le journal nomme la clé : {journal:?}"
        );
    }

    #[test]
    fn deploy_command_refuse_sans_paniquer_un_texte_accentue() {
        let e = deploy_command("aééééééééééééé").unwrap_err().to_string();
        assert!(e.contains("ne ressemble pas"), "{e}");
    }

    #[test]
    fn deploy_command_refuse_ce_qui_n_est_pas_une_cle() {
        assert!(deploy_command("").is_err());
        assert!(deploy_command("   ").is_err());
        assert!(deploy_command("bonjour").is_err());
    }

    #[test]
    fn deploy_command_accepte_les_formats_openssh_courants() {
        for bon in [
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5 a@b",
            "ssh-rsa AAAAB3NzaC1yc2E",
            "ecdsa-sha2-nistp256 AAAAE2VjZHNh",
        ] {
            assert!(deploy_command(bon).is_ok(), "devrait passer : {bon}");
        }
    }

    #[test]
    fn interpret_deploy_distingue_ajout_et_doublon() {
        assert!(interpret_deploy("AVASH_AJOUTEE\n")
            .unwrap()
            .contains("installée"));
        assert!(interpret_deploy("AVASH_DEJA_PRESENTE\n")
            .unwrap()
            .contains("déjà"));
    }

    #[test]
    fn interpret_deploy_signale_une_sortie_inattendue() {
        // Un serveur qui répond autre chose (sudo, shell restreint, quota) ne
        // doit pas passer pour un succès.
        let e = interpret_deploy("Permission denied")
            .unwrap_err()
            .to_string();
        assert!(e.contains("Permission denied"), "{e}");
    }

    #[test]
    fn generate_refuse_un_nom_dangereux() {
        for mauvais in ["../evasion", "a/b", "", "  ", ".", ".."] {
            assert!(
                generate(mauvais, "test").is_err(),
                "devrait etre refuse : {mauvais:?}"
            );
        }
    }

    /// La règle des noms réservés Windows se calcule sans dépendre du système
    /// hôte : on la vérifie donc partout. « nul » ou « com1 » désignent un
    /// périphérique et non un fichier sous Windows.
    #[test]
    fn les_noms_de_peripheriques_windows_sont_reperes() {
        use crate::sftp::nom_reserve_windows;
        for reserve in [
            "con",
            "CON",
            "Nul",
            "aux",
            "prn",
            "com1",
            "LPT9",
            "com1.txt",
            // Windows réserve aussi COM0, LPT0 et les chiffres en exposant
            // ¹ ² ³ (documentation « Naming Files, Paths, and Namespaces »).
            "com0",
            "LPT0",
            "COM\u{b9}",
            "lpt\u{b2}",
            "com\u{b3}.log",
        ] {
            assert!(nom_reserve_windows(reserve), "réservé : {reserve:?}");
        }
        // Un vrai nom de fichier qui commence pareil n'est pas réservé.
        for bon in [
            "console",
            "com10",
            "com\u{b4}",
            "lpt",
            "aux2",
            "travail",
            "id_ed25519",
        ] {
            assert!(!nom_reserve_windows(bon), "pas réservé : {bon:?}");
        }
    }

    /// Sous Windows, `dir.join("travail:pro")` désigne le flux de données
    /// alternatif « pro » du fichier « travail » : la clé privée finirait dans
    /// un flux caché, absent de `list_keys`. On refuse « : », les noms réservés
    /// et les points/espaces finaux AVANT toute écriture. Test propre à
    /// Windows : ailleurs « : » est un caractère de nom valide.
    #[cfg(windows)]
    #[test]
    fn generate_refuse_les_pieges_ntfs_windows() {
        let _h = temp_home();
        // `generate` rogne déjà le nom : l'espace final n'y arrive pas, mais le
        // point final survit au `trim` et doit être refusé.
        for mauvais in ["travail:pro", "nul", "COM1", "com1.txt", "travail."] {
            assert!(
                generate(mauvais, "test").is_err(),
                "devrait etre refuse sous Windows : {mauvais:?}"
            );
            // Rien ne doit rester derrière : ni le fichier visé ni un porteur de
            // flux (« travail » pour « travail:pro »).
            let base = mauvais.split(':').next().unwrap_or(mauvais);
            assert!(
                !ssh_dir().unwrap().join(base).exists(),
                "un fichier « {base} » a été créé alors que le nom était refusé"
            );
        }
    }
    use crate::testutil::temp_home;

    /// Le front (web/cles.ts) décide de l'avertissement « OpenSSH exige 600 »
    /// sur la valeur JSON de `mode` : `"600"` = correct, toute autre chaîne =
    /// avertissement, et `null` = pas d'avertissement (droits gérés hors bits
    /// Unix). Ce test verrouille ce contrat de sérialisation, sur n'importe
    /// quel système.
    #[test]
    fn le_mode_absent_se_serialise_en_null_pas_en_sentinelle() {
        let entree = |mode: Option<&str>| KeyEntry {
            name: "id".into(),
            path: "/x/id".into(),
            public_line: None,
            mode: mode.map(str::to_owned),
        };
        let sans = serde_json::to_value(entree(None)).unwrap();
        assert!(
            sans["mode"].is_null(),
            "mode absent doit être null (et non « - »), sinon le front affiche « ⚠ » : {sans}"
        );
        let avec = serde_json::to_value(entree(Some("600"))).unwrap();
        assert_eq!(avec["mode"], "600", "un mode Unix reste sa chaîne octale");
    }

    #[test]
    fn generate_produit_une_paire_utilisable() {
        let _h = temp_home();
        let k = generate("id_test", "alice@avash").unwrap();

        let private = PathBuf::from(&k.path);
        let public = private.with_extension("pub");
        assert!(private.is_file(), "cle privee absente");
        assert!(public.is_file(), "cle publique absente");

        // La clé privée ne doit être lisible que par son propriétaire :
        // OpenSSH refuse de s'en servir autrement. Ce qu'on peut en vérifier
        // dépend du système.
        #[cfg(unix)]
        assert_eq!(k.mode.as_deref(), Some("600"), "droits de la clé privée");
        #[cfg(windows)]
        {
            // Windows n'a pas de bits de permission : `mode` vaut `None`. L'ACL
            // ne se relit pas à bon compte ; ce qui suffit : `generate` a
            // réussi, or il propage l'échec d'`icacls`.
            assert!(k.mode.is_none(), "aucun mode Unix hors Unix : {:?}", k.mode);
        }

        let line = std::fs::read_to_string(&public).unwrap();
        assert!(
            line.starts_with("ssh-ed25519 "),
            "format OpenSSH attendu : {line}"
        );
        assert!(
            line.trim_end().ends_with("alice@avash"),
            "commentaire absent : {line}"
        );

        // Et elle doit se relire : une clé qu'on ne peut pas recharger ne
        // sert à rien.
        russh::keys::load_secret_key(&private, None).expect("cle privee illisible");
    }

    /// La clé privée doit être privée dès sa création, pas après coup : on la
    /// crée en 0600 plutôt que de la resserrer une fois écrite. Ce que le test
    /// peut vérifier, c'est le résultat et le refus d'écraser un fichier posé
    /// entre la vérification d'existence et l'écriture.
    #[cfg(unix)]
    #[test]
    fn ecrire_prive_cree_en_0600_et_refuse_d_ecraser() {
        use std::os::unix::fs::PermissionsExt;
        let _h = temp_home();
        let cible = crate::repertoire_personnel().unwrap().join("secret");
        ecrire_prive(&cible, b"contenu").unwrap();
        let mode = std::fs::metadata(&cible).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "droits à la création : {mode:o}");
        assert_eq!(std::fs::read(&cible).unwrap(), b"contenu");
        // Déjà là : on refuse, on ne tronque pas.
        assert!(ecrire_prive(&cible, b"autre").is_err());
        assert_eq!(
            std::fs::read(&cible).unwrap(),
            b"contenu",
            "l'original est intact"
        );
    }

    /// Un lien PENDANT posé à la place du `.pub` passerait une garde `exists()`
    /// (qui suit le lien vers une cible absente) : `generate` ne doit pas
    /// écrire la clé publique là où pointe le lien.
    #[cfg(unix)]
    #[test]
    fn generate_ne_suit_pas_un_lien_pose_a_la_place_du_pub() {
        let _h = temp_home();
        let dir = ssh_dir().unwrap();
        let victime = crate::repertoire_personnel().unwrap().join("victime");
        std::os::unix::fs::symlink(&victime, dir.join("piege.pub")).unwrap();
        assert!(
            generate("piege", "x").is_err(),
            "le lien doit faire échouer"
        );
        assert!(
            std::fs::symlink_metadata(&victime).is_err(),
            "la cible du lien a été écrite"
        );
    }

    /// Si l'écriture du `.pub` échoue, la clé privée déjà créée est retirée :
    /// invisible de `list_keys` (qui exige le `.pub`), elle occuperait le nom et
    /// le `generate` suivant répondrait « une clé nommée X existe déjà ».
    #[cfg(unix)]
    #[test]
    fn un_pub_en_echec_ne_laisse_pas_de_cle_privee_orpheline() {
        use std::os::unix::fs::PermissionsExt;
        let _h = temp_home();
        let dir = ssh_dir().unwrap();
        let lien = dir.join("fantome.pub");
        std::os::unix::fs::symlink(dir.join("nulle-part"), &lien).unwrap();
        assert!(generate("fantome", "x").is_err());
        assert!(
            std::fs::symlink_metadata(dir.join("fantome")).is_err(),
            "clé privée orpheline laissée sur le disque"
        );
        // Échec tardif, une fois la garde d'existence passée (course avec un
        // autre processus, dossier devenu inscriptible…) : la privée part, un
        // `.pub` qui n'est pas le nôtre reste.
        let prive = dir.join("tardive");
        let deja_la = dir.join("tardive.pub");
        std::fs::write(&deja_la, b"pas a nous").unwrap();
        assert!(ecrire_paire(&prive, b"pem", &deja_la, b"ligne").is_err());
        assert!(
            std::fs::symlink_metadata(&prive).is_err(),
            "clé privée orpheline après un échec du .pub"
        );
        assert_eq!(std::fs::read(&deja_la).unwrap(), b"pas a nous");
        let absent = dir.join("sans-dossier").join("x.pub");
        assert!(ecrire_paire(&prive, b"pem", &absent, b"ligne").is_err());
        assert!(std::fs::symlink_metadata(&prive).is_err());
        // Le nom est libre : une fois l'obstacle retiré, la génération passe,
        // et la clé publique naît en 0644.
        std::fs::remove_file(&lien).unwrap();
        let k = generate("fantome", "x").unwrap();
        let publique = std::path::PathBuf::from(&k.path).with_extension("pub");
        let mode = std::fs::metadata(&publique).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "droits de la clé publique : {mode:o}");
    }

    /// Sur disque plein, `write_all` ou `sync_all` échoue APRÈS la création du
    /// fichier : la clé tronquée est retirée (`create_new` garantit que le
    /// fichier est le nôtre).
    #[test]
    fn une_ecriture_qui_echoue_ne_laisse_pas_de_fichier_tronque() {
        use std::io::Write as _;
        let _h = temp_home();
        let cible = ssh_dir().unwrap().join("tronquee");
        let e = creer_exclusif_avec(&cible, 0o600, |f| {
            f.write_all(b"-----BEGIN OPENSSH PRIVATE KEY-----\n")?;
            Err(std::io::Error::other("disque plein (simulé)"))
        })
        .expect_err("l'échec d'écriture doit remonter");
        assert!(format!("{e:#}").contains("disque plein"), "{e:#}");
        assert!(
            std::fs::symlink_metadata(&cible).is_err(),
            "fichier tronqué laissé sur le disque"
        );
    }

    #[test]
    fn generate_refuse_d_ecraser_une_cle_existante() {
        let _h = temp_home();
        generate("id_unique", "x").unwrap();
        let e = generate("id_unique", "x").unwrap_err().to_string();
        assert!(e.contains("existe déjà"), "{e}");
        // Le message doit expliquer POURQUOI on refuse.
        assert!(e.contains("coupe l'accès"), "{e}");
    }

    /// Une seule moitié déjà présente suffit au refus expliqué : une clé
    /// privée sans `.pub` (invisible de la liste) ou un `.pub` resté seul ne
    /// doivent pas mener à une erreur d'écriture brute, qui ne dit ni que le
    /// nom est pris ni pourquoi on n'écrase pas.
    #[test]
    fn generate_refuse_un_nom_dont_une_seule_moitie_existe() {
        let _h = temp_home();
        let dir = ssh_dir().unwrap();
        std::fs::write(dir.join("privee_seule"), b"prive").unwrap();
        std::fs::write(dir.join("publique_seule.pub"), b"publique").unwrap();
        for nom in ["privee_seule", "publique_seule"] {
            let e = generate(nom, "x").unwrap_err().to_string();
            assert!(e.contains("existe déjà"), "{nom} : {e}");
            assert!(e.contains("coupe l'accès"), "{nom} : {e}");
        }
        // Rien n'a été écrit ni retiré à côté de la moitié trouvée.
        assert_eq!(std::fs::read(dir.join("privee_seule")).unwrap(), b"prive");
        assert!(std::fs::symlink_metadata(dir.join("privee_seule.pub")).is_err());
        assert!(std::fs::symlink_metadata(dir.join("publique_seule")).is_err());
        assert_eq!(
            std::fs::read(dir.join("publique_seule.pub")).unwrap(),
            b"publique"
        );
    }

    #[test]
    fn list_keys_ne_retient_que_les_paires_completes() {
        let _h = temp_home();
        generate("complete", "x").unwrap();
        // Une privée orpheline, sans .pub : non déployable, donc ignorée.
        std::fs::write(ssh_dir().unwrap().join("orpheline"), b"x").unwrap();

        let noms: Vec<_> = list_keys().unwrap().into_iter().map(|k| k.name).collect();
        assert!(noms.contains(&"complete".to_string()), "{noms:?}");
        assert!(!noms.contains(&"orpheline".to_string()), "{noms:?}");
    }

    #[test]
    fn la_cle_generee_est_deployable_telle_quelle() {
        // Boucle complète : ce que generate() produit doit passer la
        // validation de deploy_command sans retouche.
        let _h = temp_home();
        let k = generate("id_boucle", "alice@pc").unwrap();
        let cmd = deploy_command(k.public_line.as_ref().unwrap()).unwrap();
        assert!(cmd.contains("authorized_keys"));
    }
    #[cfg(unix)]
    #[test]
    fn deploy_command_installe_reellement_via_un_shell() {
        // Les autres tests vérifient la commande générée ; celui-ci l'exécute
        // pour de vrai dans un HOME temporaire. Couvre l'idempotence et les
        // droits posés.
        use std::os::unix::fs::PermissionsExt;
        let pub_line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITEST avash@test";
        let cmd = deploy_command(pub_line).unwrap();
        let home = std::env::temp_dir().join(format!(
            "avash-deploy-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();

        let run = || {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .env("HOME", &home)
                .output()
                .unwrap()
        };

        let un = run();
        assert!(interpret_deploy(&String::from_utf8_lossy(&un.stdout))
            .unwrap()
            .contains("installée"));
        // Relance : idempotent, pas de doublon.
        let deux = run();
        assert!(interpret_deploy(&String::from_utf8_lossy(&deux.stdout))
            .unwrap()
            .contains("déjà"));

        let ak = std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap();
        assert_eq!(ak.lines().filter(|l| l.contains("TEST")).count(), 1);
        let m = std::fs::metadata(home.join(".ssh/authorized_keys"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(m, 0o600, "authorized_keys doit etre en 600");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Exécution d'une ligne dont le commentaire porte une apostrophe :
    /// l'échappement doit poser la ligne verbatim (apostrophe comprise) dans
    /// `authorized_keys`, et `grep -qxF` doit la retrouver à la relance sans
    /// doublon.
    #[cfg(unix)]
    #[test]
    fn deploy_command_avec_apostrophe_s_installe_reellement() {
        let pub_line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAPOS clé d'Alice";
        let cmd = deploy_command(pub_line).unwrap();
        let home = std::env::temp_dir().join(format!(
            "avash-deploy-apos-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();

        let run = || {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .env("HOME", &home)
                .output()
                .unwrap()
        };

        let un = run();
        assert!(interpret_deploy(&String::from_utf8_lossy(&un.stdout))
            .unwrap()
            .contains("installée"));
        // Relance : `grep -qxF` retrouve la ligne réassemblée, donc pas de doublon.
        let deux = run();
        assert!(interpret_deploy(&String::from_utf8_lossy(&deux.stdout))
            .unwrap()
            .contains("déjà"));

        let ak = std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap();
        assert_eq!(
            ak.lines().filter(|l| l == &pub_line).count(),
            1,
            "la ligne doit être posée verbatim, apostrophe comprise : {ak:?}"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Un `authorized_keys` distant sans saut de ligne final (édité à la main,
    /// `echo -n`) : la clé ajoutée ne doit pas se coller au commentaire de la
    /// dernière, et « installée » n'est dit que si la ligne est bien là.
    #[cfg(unix)]
    #[test]
    fn deploy_command_complete_un_authorized_keys_sans_saut_de_ligne_final() {
        let pub_line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAINOEOL avash@test";
        let cmd = deploy_command(pub_line).unwrap();
        let home = std::env::temp_dir().join(format!(
            "avash-deploy-eol-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/authorized_keys"), "ssh-rsa AAAA ancien").unwrap();
        let sortie = std::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(interpret_deploy(&String::from_utf8_lossy(&sortie.stdout))
            .unwrap()
            .contains("installée"));
        let ak = std::fs::read_to_string(home.join(".ssh/authorized_keys")).unwrap();
        let lignes: Vec<&str> = ak.lines().collect();
        assert_eq!(lignes, ["ssh-rsa AAAA ancien", pub_line], "{ak:?}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Sur un profil neuf, une clé nommée comme un fichier qu'OpenSSH lit
    /// (`config`, `known_hosts`, `authorized_keys`…) prendrait sa place.
    #[test]
    fn generate_refuse_les_noms_de_fichiers_d_openssh() {
        let _h = temp_home();
        for nom in [
            "config",
            "Config",
            "known_hosts",
            "known_hosts.old",
            "authorized_keys",
            "authorized_keys2",
            "environment",
            "rc",
            "id_ed25519.pub",
        ] {
            assert!(
                generate(nom, "test").is_err(),
                "devrait être refusé : {nom}"
            );
        }
        assert!(!ssh_dir().unwrap().join("config").exists());
    }
}
