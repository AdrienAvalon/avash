// Journal des commandes : masquage des secrets, écriture 0600, relecture,
// codes de retour et purge. Le journal garde une trace locale des commandes
// passées en SSH.

use super::*;

/// Un répertoire temporaire propre à chaque test, effacé à la fin.
struct Bac(PathBuf);

impl Bac {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Bac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bac() -> Bac {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("avash-journal-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("répertoire temporaire");
    Bac(d)
}

// ---------- Masquage ----------

/// La valeur factice des secrets de ces tests, posée au moment du test à la
/// place de `{F}` : écrites en clair (mot de passe collé à `-p`, `--password=`), les
/// commandes feraient lever les détecteurs de secrets, qui ne savent pas
/// qu'elles sont factices.
const FAUX: &str = "factice";

fn avec(modele: &str) -> String {
    modele.replace("{F}", FAUX)
}

/// `utilisateur:motdepasse`, assemblé au moment du test : écrite en clair, la
/// paire ferait lever les détecteurs de secrets, qui
/// ne savent pas qu'elle est factice.
fn paire(utilisateur: &str, mot_de_passe: &str) -> String {
    format!("{utilisateur}:{mot_de_passe}")
}

/// Le capteur note entière une commande de
/// plusieurs lignes (here-doc, suite par `\`) ; le journal des commandes la
/// lit sur une ligne, ses lignes séparées par une espace, pas recollées.
#[test]
fn une_commande_de_plusieurs_lignes_se_lit_sur_une_ligne() {
    assert_eq!(
        preparer("cat <<FIN\nligne du document\nFIN").as_deref(),
        Some("cat <<FIN ligne du document FIN")
    );
    assert_eq!(
        preparer("echo debut \\\nsuite").as_deref(),
        Some("echo debut \\ suite")
    );
}

/// Un here-doc noté entier passe par le même masque : une ligne de
/// son corps qui affecte un secret est masquée, les autres restent.
#[test]
fn le_corps_d_un_here_doc_est_masque_ligne_par_ligne() {
    let valeur = ["ab", "c1", "23"].concat();
    let c = format!("cat <<FIN > .env\nDB_PASSWORD={valeur}\nPORT=5432\nFIN");
    let m = masquer_secrets(&c);
    assert!(!m.contains(&valeur), "{m}");
    assert!(m.starts_with("cat <<FIN > .env\nDB_PASSWORD="), "{m}");
    assert!(m.ends_with("\nPORT=5432\nFIN"), "{m}");
}

#[test]
fn une_commande_ordinaire_passe_telle_quelle() {
    for c in [
        "ls -la /etc",
        "mkdir -p /srv/www",
        "ssh -p 2222 admin@hote",
        "git commit --author=\"Ada <ada@example.org>\" -m 'fix'",
        "cd $PWD/..",
        "grep -r password_hash src/",
        "docker login --password-stdin -u ada registre.example.org",
        "systemctl restart nginx && journalctl -u nginx -n 50",
    ] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
}

#[test]
fn les_variables_de_secret_sont_masquees() {
    assert_eq!(
        masquer_secrets(&avec("export GITHUB_TOKEN={F}")),
        "export GITHUB_TOKEN=••••"
    );
    assert_eq!(
        masquer_secrets(&avec("PGPASSWORD='{F} {F}' psql -h db")),
        "PGPASSWORD='••••' psql -h db"
    );
    assert_eq!(
        masquer_secrets(&avec("env AWS_SECRET_ACCESS_KEY={F} aws s3 ls")),
        "env AWS_SECRET_ACCESS_KEY=•••• aws s3 ls"
    );
}

#[test]
fn les_options_de_secret_sont_masquees() {
    assert_eq!(
        masquer_secrets(&avec("restic --password={F} snapshots")),
        "restic --password=•••• snapshots"
    );
    assert_eq!(
        masquer_secrets(&avec("vault login --token {F}")),
        "vault login --token ••••"
    );
    assert_eq!(
        masquer_secrets(&avec("tool --api-key \"{F} {F}\" run")),
        "tool --api-key \"••••\" run"
    );
}

#[test]
fn le_mot_de_passe_colle_d_un_client_mysql_est_masque() {
    assert_eq!(
        masquer_secrets(&avec("mysql -u root -p{F} base")),
        "mysql -u root -p•••• base"
    );
    assert_eq!(
        masquer_secrets(&avec(
            "sudo -u postgres /usr/bin/mysqldump -p{F} --all-databases"
        )),
        "sudo -u postgres /usr/bin/mysqldump -p•••• --all-databases"
    );
    // `-p` seul demande le mot de passe à l'invite : rien à cacher.
    assert_eq!(masquer_secrets("mysql -u root -p"), "mysql -u root -p");
    // Hors MySQL, `-p` n'est pas un mot de passe.
    assert_eq!(masquer_secrets("mkdir -pv a/b"), "mkdir -pv a/b");
}

#[test]
fn sshpass_et_curl_perdent_leur_secret_pas_leur_utilisateur() {
    assert_eq!(
        masquer_secrets(&avec("sshpass -p {F} ssh hote")),
        "sshpass -p •••• ssh hote"
    );
    assert_eq!(
        masquer_secrets(&format!(
            "curl -u {} https://example.org",
            paire("ada", FAUX)
        )),
        format!("curl -u {} https://example.org", paire("ada", MASQUE))
    );
    assert_eq!(
        masquer_secrets(&format!(
            "curl --user={} https://example.org",
            paire("ada", FAUX)
        )),
        format!("curl --user={} https://example.org", paire("ada", MASQUE))
    );
}

#[test]
fn les_formes_collees_de_sshpass_et_curl_sont_masquees() {
    // Formes collées : `-pSECRET` et `-uutilisateur:motdepasse`.
    assert_eq!(
        masquer_secrets(&avec("sshpass -p{F} ssh hote")),
        format!("sshpass -p{MASQUE} ssh hote")
    );
    assert_eq!(
        masquer_secrets(&format!(
            "curl -u{} https://example.org",
            paire("ada", FAUX)
        )),
        format!("curl -u{} https://example.org", paire("ada", MASQUE))
    );
    // `-uada` seul demande le mot de passe : rien à cacher.
    assert_eq!(
        masquer_secrets("curl -uada https://example.org"),
        "curl -uada https://example.org"
    );
}

#[test]
fn docker_redis_et_htpasswd_perdent_leur_secret() {
    // `docker login -p`, `redis-cli -a` et le mot de passe de `htpasswd -b`,
    // dans la commande comme dans une sortie rejouée par `history`.
    assert_eq!(
        masquer_secrets(&avec("docker login -u bob -p {F} registre.example.org")),
        "docker login -u bob -p •••• registre.example.org"
    );
    assert_eq!(
        masquer_secrets(&avec("docker login -p{F} r.test")),
        format!("docker login -p{MASQUE} r.test")
    );
    assert_eq!(
        masquer_secrets(&avec("docker login --password {F} r.test")),
        "docker login --password •••• r.test"
    );
    assert_eq!(
        masquer_secrets(&avec("redis-cli -h h -a {F} ping")),
        "redis-cli -h h -a •••• ping"
    );
    assert_eq!(
        masquer_secrets(&avec("redis-cli -a{F} ping")),
        format!("redis-cli -a{MASQUE} ping")
    );
    assert_eq!(
        masquer_secrets(&avec("htpasswd -b /etc/nginx/.htpasswd bob {F}")),
        "htpasswd -b /etc/nginx/.htpasswd bob ••••"
    );
    assert_eq!(
        masquer_secrets(&avec("sudo htpasswd -nbB bob {F} && ls")),
        "sudo htpasswd -nbB bob •••• && ls"
    );
    // Ailleurs, `-p` et `-a` ne portent pas de secret ; `htpasswd` sans `-b`
    // demande le mot de passe à l'invite.
    assert_eq!(
        masquer_secrets("docker run -p 80:80 img"),
        "docker run -p 80:80 img"
    );
    assert_eq!(masquer_secrets("ls -a /tmp"), "ls -a /tmp");
    assert_eq!(
        masquer_secrets("htpasswd -c /etc/.htpasswd bob"),
        "htpasswd -c /etc/.htpasswd bob"
    );
}

#[test]
fn htpasswd_prend_le_mot_de_passe_par_rang_pas_le_dernier_mot() {
    // Le mot de passe de `htpasswd -b` se prend par rang, pas en dernier :
    // `htpasswd -b f bob MOT > /dev/null`, et `MOT;` ou `MOT&` collés.
    let cas = [
        (
            "htpasswd -b /etc/.htpasswd bob {F} > /dev/null",
            "htpasswd -b /etc/.htpasswd bob •••• > /dev/null",
        ),
        (
            "htpasswd -b /etc/.htpasswd bob {F}>/dev/null",
            "htpasswd -b /etc/.htpasswd bob ••••>/dev/null",
        ),
        (
            "htpasswd -b f bob {F} >> journal 2>&1",
            "htpasswd -b f bob •••• >> journal 2>&1",
        ),
        (
            "htpasswd -b f bob {F} 2> erreurs",
            "htpasswd -b f bob •••• 2> erreurs",
        ),
        (
            "htpasswd -b f bob {F} &> tout",
            "htpasswd -b f bob •••• &> tout",
        ),
        (
            "htpasswd -b f bob {F} < /dev/null",
            "htpasswd -b f bob •••• < /dev/null",
        ),
        (
            "htpasswd > sortie -b f bob {F}",
            "htpasswd > sortie -b f bob ••••",
        ),
        ("htpasswd -b f bob {F};ls", "htpasswd -b f bob ••••;ls"),
        ("htpasswd -b f bob {F}; ls", "htpasswd -b f bob ••••; ls"),
        ("htpasswd -b f bob {F}&", "htpasswd -b f bob ••••&"),
        (
            "htpasswd -b f bob {F}&&ls -l",
            "htpasswd -b f bob ••••&&ls -l",
        ),
        (
            "htpasswd -nb bob {F} > ligne",
            "htpasswd -nb bob •••• > ligne",
        ),
        (
            "htpasswd -n -b bob {F} | tee x",
            "htpasswd -n -b bob •••• | tee x",
        ),
        ("htpasswd -bC 12 f bob {F}", "htpasswd -bC 12 f bob ••••"),
        (
            "htpasswd -bB -C 12 f bob {F}",
            "htpasswd -bB -C 12 f bob ••••",
        ),
        // Un argument de trop est masqué lui aussi : fermé par défaut.
        ("htpasswd -b f bob {F} {F}", "htpasswd -b f bob •••• ••••"),
    ];
    for (commande, attendu) in cas {
        assert_eq!(masquer_secrets(&avec(commande)), attendu, "{commande}");
    }
    // Sans `-b`, l'invite demande le mot de passe : rien à cacher, et un `;`
    // entre guillemets n'est pas une fin de commande.
    assert_eq!(
        masquer_secrets("htpasswd -c f bob > /dev/null"),
        "htpasswd -c f bob > /dev/null"
    );
    assert_eq!(
        masquer_secrets(&avec("htpasswd -b f bob \";\" ; ls")),
        "htpasswd -b f bob \"••••\" ; ls"
    );
}

#[test]
fn une_chaine_executee_par_ssh_ou_un_shell_est_masquee_comme_une_commande() {
    // La chaîne passée à un lanceur est une commande : `ssh h 'mysql -pX'`.
    let cas = [
        (
            "ssh web-1 'mysql -p{F} base'",
            format!("ssh web-1 'mysql -p{MASQUE} base'"),
        ),
        (
            "ssh -p 2222 web-1 \"export GITHUB_TOKEN={F}; make\"",
            "ssh -p 2222 web-1 \"export GITHUB_TOKEN=••••; make\"".to_owned(),
        ),
        (
            // `\x3a` est le `:` : écrite en clair, la paire ferait lever
            // les détecteurs de secrets sur les sources.
            "sh -c 'curl -u ada\x3a{F} https://h'",
            "sh -c 'curl -u ada:•••• https://h'".to_owned(),
        ),
        (
            "bash -c \"sshpass -p {F} ssh h\"",
            "bash -c \"sshpass -p •••• ssh h\"".to_owned(),
        ),
        (
            "su -c 'htpasswd -b f bob {F}' root",
            "su -c 'htpasswd -b f bob ••••' root".to_owned(),
        ),
        (
            "sudo sh -c 'PGPASSWORD={F} psql -h db'",
            "sudo sh -c 'PGPASSWORD=•••• psql -h db'".to_owned(),
        ),
        // Une chaîne dans une chaîne.
        (
            "ssh bastion \"ssh web-1 'mysql -p{F}'\"",
            format!("ssh bastion \"ssh web-1 'mysql -p{MASQUE}'\""),
        ),
    ];
    for (commande, attendu) in cas {
        assert_eq!(masquer_secrets(&avec(commande)), attendu, "{commande}");
    }
    // Rien à cacher : la chaîne reste telle quelle.
    assert_eq!(
        masquer_secrets("ssh web-1 'uptime && df -h'"),
        "ssh web-1 'uptime && df -h'"
    );
    // Des guillemets échappés dans des guillemets doubles : la chaîne
    // entière est masquée, et à toute profondeur le secret disparaît.
    assert_eq!(
        masquer_secrets(&avec("bash -c \"ssh h \\\"mysql -p{F}\\\"\" && ls")),
        "bash -c \"••••\" && ls"
    );
    let mut profond = avec("mysql -p{F}");
    for _ in 0..8 {
        profond = format!(
            "sh -c \"{}\"",
            profond.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let masquee = masquer_secrets(&profond);
        assert!(!masquee.contains(FAUX), "{profond} → {masquee}");
    }
}

#[test]
fn une_apostrophe_entre_deux_lettres_n_ouvre_pas_de_chaine_dans_une_sortie() {
    // Dans une sortie, `can't` n'ouvre pas une chaîne qui avalerait la fin de
    // la ligne en un seul mot.
    let cas = [
        "error: can't connect, retry with --password={F}",
        "l'hôte refuse : export GITHUB_TOKEN={F}",
        "don't use mysql -p{F} here",
    ];
    for ligne in cas {
        let masquee = masquer_secrets_en_sortie(&avec(ligne));
        assert!(!masquee.contains(FAUX), "{ligne} → {masquee}");
        assert!(masquee.contains(MASQUE), "{ligne} → {masquee}");
    }
    // Une vraie chaîne collée à des lettres se lirait comme de la prose : les
    // deux lectures sont unies.
    for ligne in [
        "can't connect: mysql -uroot -p{F}",
        "+ mysql -p'{F}'",
        "PASS='{F}' cmd",
        "run --password='{F}' now",
        "export API_TOKEN=a'{F} b' && make",
        "sshpass -p ab'{F} x' ssh h",
    ] {
        let masquee = masquer_secrets_en_sortie(&avec(ligne));
        assert!(!masquee.contains(FAUX), "{ligne} → {masquee}");
    }
    assert_eq!(masquer_secrets_en_sortie("don't panic"), "don't panic");
    assert_eq!(
        masquer_secrets_en_sortie("l'hôte n'a pas répondu"),
        "l'hôte n'a pas répondu"
    );
    // Une vraie chaîne entre apostrophes reste une chaîne.
    assert_eq!(
        masquer_secrets_en_sortie(&avec("PGPASSWORD='{F} {F}' psql")),
        "PGPASSWORD='••••' psql"
    );
}

#[test]
fn les_options_groupees_et_le_mandataire_de_curl_sont_masques() {
    // Options groupées ou de mandataire : `-su u:p`, `-U`, `--proxy-user`, et
    // `-vpSECRET` d'un client MySQL.
    let avec_paire = |modele: &str, mdp: &str| modele.replace("{P}", &paire("ada", mdp));
    for modele in [
        "curl -su {P} https://h",
        "curl -sku{P} https://h",
        "curl -U {P} -x http://mandataire https://h",
        "curl --proxy-user {P} https://h",
        "curl --proxy-user={P} https://h",
    ] {
        assert_eq!(
            masquer_secrets(&avec_paire(modele, FAUX)),
            avec_paire(modele, MASQUE),
            "{modele}"
        );
    }
    assert_eq!(
        masquer_secrets(&avec("mysql -vp{F} base")),
        format!("mysql -vp{MASQUE} base")
    );
    assert_eq!(
        masquer_secrets(&avec("sshpass -vp{F} ssh h")),
        format!("sshpass -vp{MASQUE} ssh h")
    );
    // Ce qui suit une option à valeur est sa valeur, pas un mot de passe.
    assert_eq!(
        masquer_secrets("curl -ou.txt https://h"),
        "curl -ou.txt https://h"
    );
    assert_eq!(masquer_secrets("mysql -hpgsql base"), "mysql -hpgsql base");
}

#[test]
fn les_entetes_d_authentification_sont_masques() {
    assert_eq!(
        masquer_secrets(&avec("curl -H 'Authorization: Bearer {F}' https://api")),
        "curl -H 'Authorization: Bearer ••••' https://api"
    );
    assert_eq!(
        masquer_secrets(&avec("curl -H \"PRIVATE-TOKEN: {F}\" https://forge")),
        "curl -H \"PRIVATE-TOKEN: ••••\" https://forge"
    );
}

#[test]
fn les_identifiants_d_une_url_sont_masques() {
    assert_eq!(
        masquer_secrets(&format!(
            "git clone https://{}@github.com/a/b.git",
            paire("ada", "jeton")
        )),
        format!(
            "git clone https://{}@github.com/a/b.git",
            paire("ada", MASQUE)
        )
    );
    assert_eq!(
        masquer_secrets(&format!(
            "psql postgresql://{}@db:5432/app",
            paire("app", FAUX)
        )),
        format!("psql postgresql://{}@db:5432/app", paire("app", MASQUE))
    );
    // Sans mot de passe dans l'URL, rien ne change.
    assert_eq!(
        masquer_secrets("git clone ssh://git@hote/depot.git"),
        "git clone ssh://git@hote/depot.git"
    );
}

#[test]
fn le_masquage_vaut_dans_chaque_segment_d_un_enchainement() {
    assert_eq!(
        masquer_secrets(&avec(
            "cd /tmp && mysql -p{F} base | sshpass -p {F} ssh h; ls -p"
        )),
        "cd /tmp && mysql -p•••• base | sshpass -p •••• ssh h; ls -p"
    );
}

// ---------- Préparation ----------

#[test]
fn une_commande_qui_commence_par_une_espace_n_est_pas_notee() {
    // Comme HISTCONTROL=ignorespace : le moyen de passer une commande sans trace.
    assert_eq!(preparer(" ls"), None);
    assert_eq!(preparer("\tls"), None);
    assert_eq!(preparer(""), None);
    assert_eq!(preparer("   "), None);
}

#[test]
fn les_caracteres_de_controle_sont_retires() {
    assert_eq!(
        preparer("echo \u{1b}[31mrouge\u{7}\ttab   ").as_deref(),
        Some("echo [31mrouge tab")
    );
}

#[test]
fn une_commande_trop_longue_est_tronquee() {
    let longue = "x".repeat(COMMANDE_MAX + 50);
    let notee = preparer(&longue).unwrap();
    assert_eq!(notee.chars().count(), COMMANDE_MAX + 1);
    assert!(notee.ends_with('…'));
}

// ---------- Fichiers ----------

#[test]
fn le_fichier_du_jour_porte_la_date_universelle() {
    // 2030-03-10 23:59:59 UTC puis la seconde suivante.
    assert_eq!(nom_du_jour(1_899_417_599), "2030-03-10.jsonl");
    assert_eq!(nom_du_jour(1_899_417_600), "2030-03-11.jsonl");
    assert_eq!(
        jour_du_nom("2030-03-11.jsonl"),
        Some(1_899_417_600 / 86_400)
    );
    assert_eq!(jour_du_nom("1970-01-01.jsonl"), Some(0));
    assert_eq!(jour_du_nom("2024-02-29.jsonl"), Some(19_782));
    for faux in [
        "notes.txt",
        "2030-03-10.json",
        "2030-13-01.jsonl",
        "99-13-40.jsonl",
        "2030-1a-01.jsonl",
    ] {
        assert_eq!(jour_du_nom(faux), None, "{faux}");
    }
}

#[test]
fn une_commande_notee_se_relit_avec_sa_session_et_son_code() {
    let d = bac();
    let t = 1_899_352_800;
    assert!(noter_dans(d.path(), t, 7, "prod-web", "ada@10.0.0.5:22", "uptime").unwrap());
    assert!(noter_dans(d.path(), t + 1, 8, "prod-db", "ada@10.0.0.6:22", "df -h").unwrap());
    noter_code_dans(d.path(), t + 2, 7, 0).unwrap();
    assert!(noter_dans(d.path(), t + 3, 7, "prod-web", "ada@10.0.0.5:22", "false").unwrap());
    noter_code_dans(d.path(), t + 4, 7, 1).unwrap();
    let lues = lire_dans(d.path());
    assert_eq!(lues.len(), 3);
    // La plus récente d'abord.
    assert_eq!(lues[0].commande, "false");
    assert_eq!(lues[0].code, Some(1));
    assert_eq!(lues[1].commande, "df -h");
    assert_eq!(
        lues[1].code, None,
        "le code de la session 7 ne va pas à la 8"
    );
    assert_eq!(lues[2].commande, "uptime");
    assert_eq!(lues[2].code, Some(0));
    assert_eq!(lues[2].session, "prod-web");
    assert_eq!(lues[2].cible, "ada@10.0.0.5:22");
}

#[test]
fn le_journal_note_la_commande_masquee() {
    let d = bac();
    noter_dans(
        d.path(),
        1_899_352_800,
        1,
        "h",
        "a@h:22",
        &avec("mysql -p{F}"),
    )
    .unwrap();
    let texte = std::fs::read_to_string(d.path().join("2030-03-10.jsonl")).unwrap();
    assert!(!texte.contains(FAUX), "{texte}");
    assert_eq!(lire_dans(d.path())[0].commande, "mysql -p••••");
}

#[test]
fn rien_n_est_ecrit_pour_une_commande_sans_trace() {
    let d = bac();
    assert!(!noter_dans(d.path(), 1_899_352_800, 1, "h", "a@h:22", " secret").unwrap());
    assert_eq!(lire_dans(d.path()), Vec::<Entree>::new());
}

#[cfg(unix)]
#[test]
fn le_journal_ne_regarde_que_son_proprietaire() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = bac();
    let dir = d.path().join("journal");
    noter_dans(&dir, 1_899_352_800, 1, "h", "a@h:22", "ls").unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    let fichier = dir.join("2030-03-10.jsonl");
    assert_eq!(mode(&fichier), 0o600);
    // Un fichier du jour retrouvé plus ouvert est refermé à la prochaine ligne.
    std::fs::set_permissions(&fichier, std::fs::Permissions::from_mode(0o644)).unwrap();
    noter_dans(&dir, 1_899_352_801, 1, "h", "a@h:22", "pwd").unwrap();
    assert_eq!(mode(&fichier), 0o600);
}

#[test]
fn une_ligne_abimee_est_sautee_pas_fatale() {
    let d = bac();
    noter_dans(d.path(), 1_899_352_800, 1, "h", "a@h:22", "un").unwrap();
    let f = d.path().join("2030-03-10.jsonl");
    let mut texte = std::fs::read_to_string(&f).unwrap();
    texte.push_str("{\"t\":1899352801,\"s\":1,\"comm"); // coupure en pleine ligne
    texte.push('\n');
    std::fs::write(&f, texte).unwrap();
    noter_dans(d.path(), 1_899_352_802, 1, "h", "a@h:22", "deux").unwrap();
    let lues: Vec<String> = lire_dans(d.path())
        .into_iter()
        .map(|e| e.commande)
        .collect();
    assert_eq!(lues, ["deux", "un"]);
}

#[test]
fn la_purge_efface_les_jours_trop_vieux_et_rien_d_autre() {
    let d = bac();
    let jour = 86_400;
    let maintenant = 1_899_352_800; // 2030-03-10
    for age in [0, 1, 89, 90, 91, 400] {
        noter_dans(d.path(), maintenant - age * jour, 1, "h", "a@h:22", "ls").unwrap();
    }
    std::fs::write(d.path().join("notes.txt"), "à moi").unwrap();
    let effaces = purger_dans(d.path(), 90, maintenant).unwrap();
    assert_eq!(effaces, 3, "90, 91 et 400 jours");
    assert_eq!(lire_dans(d.path()).len(), 3);
    assert!(
        d.path().join("notes.txt").exists(),
        "un fichier posé à la main reste"
    );
}

/// La conservation se règle de 30 jours à 2 ans : une durée sous le plancher,
/// venue d'une page fautive (`journal_purger(0)`), est refusée et n'efface
/// rien, au lieu de tout effacer sauf le jour en cours.
#[test]
fn la_purge_refuse_une_duree_sous_le_plancher_documente() {
    let d = bac();
    let jour = 86_400;
    let maintenant = 1_899_352_800; // 2030-03-10
    for age in [0, 1, 29] {
        noter_dans(d.path(), maintenant - age * jour, 1, "h", "a@h:22", "ls").unwrap();
    }
    for jours in [0, 1, 29] {
        assert!(purger_dans(d.path(), jours, maintenant).is_err(), "{jours}");
    }
    assert_eq!(lire_dans(d.path()).len(), 3);
    assert_eq!(
        purger_dans(d.path(), RETENTION_MIN_JOURS, maintenant).unwrap(),
        0
    );
}

#[test]
fn l_export_donne_l_heure_locale_dans_l_ordre_chronologique() {
    let entrees = vec![
        Entree {
            t: 1_899_352_860,
            s: 1,
            session: "web".into(),
            cible: "a@w:22".into(),
            commande: "false".into(),
            code: Some(1),
            cwd: None,
        },
        Entree {
            t: 1_899_352_800,
            s: 1,
            session: "web".into(),
            cible: "a@w:22".into(),
            commande: "ls".into(),
            code: None,
            cwd: None,
        },
    ];
    // 1_899_352_800 = 2030-03-10 06:00:00 UTC.
    assert_eq!(
        en_texte(&entrees, 60),
        "2030-03-10 07:00:00+01:00  web (a@w:22)  ls\n\
         2030-03-10 07:01:00+01:00  web (a@w:22) [1]  false\n"
    );
    assert!(en_texte(&entrees, -300).starts_with("2030-03-10 01:00:00-05:00"));
}

// ---------- Chaînes exécutées et lectures croisées ----------

/// La récursion lit la valeur du mot pour le shell, pas son texte brut
/// (segments collés `'a'"b"c`, `'\''`, `$'…'`, guillemet ouvert en
/// milieu de mot, caractères après le guillemet fermant).
#[test]
fn la_valeur_shell_d_une_chaine_executee_est_masquee() {
    let cas = [
        "ssh h 'cd '\\''/srv/x'\\'' && mysql -p{F}'",
        "bash -c 'ssh h \"bash -c '\\''mysql -p{F}'\\''\"'",
        "ssh h 'mysql -p'\"{F}\"",
        "ssh h mysql' -p{F}'",
        "ssh h 'mysql -p{F}'x",
        "sudo -u w bash -c $'mysql -p{F}'",
    ];
    for c in cas {
        let m = masquer_secrets(&avec(c));
        assert!(!m.contains(FAUX), "{c} → {m}");
        assert!(m.contains(MASQUE), "{c} → {m}");
    }
}

/// Un guillemet jamais fermé après un lanceur (ligne d'historique ou
/// de `set -x` coupée par le terminal) : le reste est une commande.
#[test]
fn une_chaine_executee_jamais_fermee_est_masquee() {
    for c in [
        "ssh h 'mysql -p{F}",
        "bash -c \"cd /srv && mysql -p{F} base",
    ] {
        let m = masquer_secrets(&avec(c));
        assert!(!m.contains(FAUX), "{c} → {m}");
    }
}

/// Le journal de `sudo` écrit `COMMAND=/usr/bin/mysql -p…` : le
/// programme est derrière l'affectation d'un chemin, en tête de segment.
#[test]
fn le_programme_derriere_une_affectation_de_chemin_est_reconnu() {
    let cas = [
        "COMMAND=/usr/bin/bash -c 'mysql -p{F}'",
        "COMMAND=/usr/bin/mysql -p{F}",
        "Mar 15 10:00:00 h sudo:   ada : TTY=pts/0 ; PWD=/root ; USER=root ; COMMAND=/usr/bin/mysql -p{F}",
    ];
    for c in cas {
        for m in [
            masquer_secrets(&avec(c)),
            masquer_secrets_en_sortie(&avec(c)),
        ] {
            assert!(!m.contains(FAUX), "{c} → {m}");
        }
    }
}

/// Une apostrophe de prose suivie d'un opérateur collé : ni la lecture du
/// shell (chaîne ouverte jusqu'au bout) ni la prose (mot `down;mysql`) ne
/// voient le programme.
#[test]
fn une_apostrophe_suivie_d_un_operateur_colle_ne_cache_pas_le_programme() {
    let cas = [
        "it's down;mysql -p{F}",
        "can't connect;mysql -uroot -p{F}",
        "won't work|mysql -p{F}",
        "can't: PASS=a'b {F}'",
    ];
    for c in cas {
        let m = masquer_secrets_en_sortie(&avec(c));
        assert!(!m.contains(FAUX), "{c} → {m}");
    }
    assert_eq!(
        masquer_secrets_en_sortie("it's down; retry"),
        "it's down; retry"
    );
}

// ---------- Guillemets orphelins et arguments de `ssh` ----------

/// Une ligne qui commence par un guillemet orphelin (la fin d'une vraie
/// chaîne sur plusieurs lignes, ou un guillemet égaré du serveur) n'ouvre pas
/// une chaîne qui avalerait le reste de la ligne, programme compris.
#[test]
fn un_guillemet_orphelin_en_tete_de_ligne_ne_cache_pas_la_commande() {
    let curl = format!("'; curl -u {}", paire("bob", "{F}"));
    let cas = [
        "' && sshpass -p {F} ssh x",
        "\" ; mysql -p{F}",
        curl.as_str(),
        "fin\"' && sshpass -p {F} ssh x",
    ];
    for c in cas {
        for m in [
            masquer_secrets(&avec(c)),
            masquer_secrets_en_sortie(&avec(c)),
        ] {
            assert!(!m.contains(FAUX), "{c} → {m}");
        }
    }
}

/// `ssh` recolle ses arguments et le shell distant relit le tout :
/// `ssh h "my"'sql' -pX` exécute `mysql -pX`.
#[test]
fn les_mots_de_ssh_hors_guillemets_se_relisent_comme_le_shell_distant() {
    let cas = [
        "ssh h \"my\"'sql' -p{F}",
        "ssh -p 2222 -i ~/.ssh/k h 'echo a; mysql' -p{F}",
    ];
    for c in cas {
        let m = masquer_secrets(&avec(c));
        assert!(!m.contains(FAUX), "{c} → {m}");
    }
    // Rien à cacher : la commande reste lisible.
    assert_eq!(
        masquer_secrets("ssh h 'uptime; df -h' /srv"),
        "ssh h 'uptime; df -h' /srv"
    );
}

/// `NOM=valeur` imbriqué dans un mot (clé à points, `--opt=NOM=valeur`,
/// `-DNOM=valeur`, `$env:NOM=`, chaîne de connexion entre guillemets) : le
/// nom désigne un secret, la valeur part.
#[test]
fn une_affectation_secrete_imbriquee_est_masquee() {
    for commande in [
        "helm install db chart --set auth.postgresPassword={F}",
        "kubectl create secret generic db --from-literal=password={F}",
        "psql \"host=db user=app password={F}\"",
        "mvn -Ddb.password={F} package",
        "docker run --env=MYSQL_ROOT_PASSWORD={F} mysql",
        "$env:GITHUB_TOKEN=\"{F}\"",
    ] {
        let m = masquer_secrets(&avec(commande));
        assert!(!m.contains(FAUX), "{commande} : {m}");
        assert!(m.contains(MASQUE), "{commande} : {m}");
    }
    // Ce qui précède et ce qui suit reste lisible.
    assert_eq!(
        masquer_secrets(&avec("psql \"host=db user=app password={F} port=5432\"")),
        "psql \"host=db user=app password=•••• port=5432\""
    );
    assert_eq!(
        masquer_secrets(&avec(
            "kubectl create secret generic db --from-literal=password={F}"
        )),
        "kubectl create secret generic db --from-literal=password=••••"
    );
    // Un nom ordinaire ne masque rien.
    assert_eq!(
        masquer_secrets("helm install db chart --set image.tag=1.2"),
        "helm install db chart --set image.tag=1.2"
    );
}

/// Un jeton au format connu écrit dans une commande (nom d'utilisateur d'une
/// URL, argument nu, en-tête de Vault) ne reste pas en clair, comme dans une
/// sortie.
#[test]
fn un_jeton_nu_dans_une_commande_est_masque() {
    let github = format!("ghp_{}", "Zq9".repeat(12));
    let vault = format!("hvs.{}", "CAESIJ".repeat(5));
    for commande in [
        format!("git clone https://{github}@github.com/org/depot.git"),
        format!("vault login {vault}"),
        format!("curl -H \"X-Vault-Token: {vault}\" https://vault.invalid/v1/x"),
    ] {
        let m = masquer_secrets(&commande);
        assert!(!m.contains(&github) && !m.contains(&vault), "{m}");
        assert!(m.contains(MASQUE), "{m}");
    }
}

/// Les outils `mariadb-*` et les programmes nommés avec `.exe` (PowerShell,
/// cmd) ou par un chemin Windows sont reconnus.
#[test]
fn les_clients_mariadb_et_les_noms_en_exe_sont_reconnus() {
    for commande in [
        "mariadb-check -uroot -p{F} --all-databases",
        "mariadb-import -p{F} base f.sql",
        "mariadb-show -p{F}",
        "mysqlbinlog -p{F} binlog.000001",
        "mysqlpump -p{F} base",
        "mysql.exe -u root -p{F}",
        "C:\\mysql\\bin\\mysqldump.exe -p{F} base",
    ] {
        let m = masquer_secrets(&avec(commande));
        assert!(!m.contains(FAUX), "{commande} : {m}");
    }
    let m = masquer_secrets(&format!(
        "curl.exe -u {} https://example.org",
        paire("bob", FAUX)
    ));
    assert_eq!(
        m,
        format!("curl.exe -u {} https://example.org", paire("bob", MASQUE))
    );
}

// ---------- Emplacement, horloge et bornes ----------

/// Le journal en clair se cherche (et se purge) à un seul endroit : un
/// répertoire absent ou vide de nom ferait croire qu'il n'y a rien à effacer.
#[test]
fn le_repertoire_du_journal_est_journal_commandes_sous_avash() {
    let r = repertoire().expect("le poste de test a un répertoire de configuration");
    assert!(
        r.ends_with(Path::new("avash").join("journal-commandes")),
        "{}",
        r.display()
    );
}

/// L'heure notée est celle du système : une horloge figée rangerait toutes
/// les commandes au 1er janvier 1970, que la purge effacerait aussitôt.
#[test]
fn l_horloge_du_journal_est_celle_du_systeme() {
    let horloge = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let avant = horloge();
    let lue = maintenant();
    assert!((avant..=horloge()).contains(&lue), "{lue}");
}

/// Un fichier dont le nom ressemble à une date sans en être une (séparateur
/// faux, chiffre de trop) n'appartient pas au journal : la purge n'y touche
/// pas.
#[test]
fn un_nom_qui_ressemble_a_une_date_n_est_ni_lu_ni_purge() {
    let d = bac();
    let faux = ["2030-03-100.jsonl", "2030x03-10.jsonl", "2030-03x10.jsonl"];
    for nom in faux {
        assert_eq!(jour_du_nom(nom), None, "{nom}");
        std::fs::write(d.path().join(nom), "à moi\n").unwrap();
    }
    // 2040-01-01 : un vrai fichier de 2030 serait effacé depuis longtemps.
    let effaces = purger_dans(d.path(), RETENTION_MIN_JOURS, 2_208_988_800).unwrap();
    assert_eq!(effaces, 0);
    for nom in faux {
        assert!(d.path().join(nom).exists(), "{nom}");
    }
}

/// Une commande qui fait juste la longueur permise est notée entière, sans
/// points de suspension : ils diraient qu'il en manque un bout.
#[test]
fn une_commande_a_la_longueur_limite_n_est_pas_tronquee() {
    let juste = "x".repeat(COMMANDE_MAX);
    assert_eq!(preparer(&juste).as_deref(), Some(juste.as_str()));
}

/// La fenêtre propose d'effacer l'ancien journal en clair seulement s'il en
/// reste un fichier : ni un répertoire vide, ni un fichier posé à la main,
/// ni un répertoire absent ne comptent.
#[test]
fn le_journal_existe_des_qu_un_fichier_du_jour_est_la() {
    let d = bac();
    assert!(!existe_dans(d.path()));
    assert!(!existe_dans(&d.path().join("absent")));
    std::fs::write(d.path().join("notes.txt"), "à moi").unwrap();
    assert!(!existe_dans(d.path()));
    noter_dans(d.path(), 1_899_352_800, 1, "h", "a@h:22", "ls").unwrap();
    assert!(existe_dans(d.path()));
}

/// L'export porte le fuseau de l'utilisateur : UTC s'écrit `+00:00`, un
/// décalage de plus d'une heure n'est pas raboté, et seul un décalage
/// impossible (au-delà de quatorze heures) est ramené à la borne.
#[test]
fn l_export_garde_le_fuseau_jusqu_a_quatorze_heures() {
    // 1_899_352_800 = 2030-03-10 06:00:00 UTC.
    let entrees = [Entree {
        t: 1_899_352_800,
        s: 1,
        session: "web".into(),
        cible: "a@w:22".into(),
        commande: "ls".into(),
        code: None,
        cwd: None,
    }];
    let cas = [
        (0, "2030-03-10 06:00:00+00:00"),
        (120, "2030-03-10 08:00:00+02:00"),
        (840, "2030-03-10 20:00:00+14:00"),
        (900, "2030-03-10 20:00:00+14:00"),
        (-900, "2030-03-09 16:00:00-14:00"),
    ];
    for (decalage, debut) in cas {
        assert_eq!(
            en_texte(&entrees, decalage),
            format!("{debut}  web (a@w:22)  ls\n"),
            "{decalage}"
        );
    }
}

// ---------- Options, affectations et en-têtes : formes limites ----------

/// Une option au nom de secret qui ne prend pas le secret en argument
/// (`--password-stdin`, `--password-file`, `--ask-vault-pass`,
/// `--no-password`) ne fait pas masquer le mot qui la suit : l'hôte, le
/// fichier ou la base resteraient illisibles dans le journal.
#[test]
fn une_option_sans_valeur_secrete_ne_masque_pas_le_mot_suivant() {
    for c in [
        "docker login --password-stdin registre.example.org",
        "restic --password-file /etc/restic/cle snapshots",
        "ansible-playbook --ask-vault-pass site.yml",
        "psql --no-password base",
    ] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
}

/// `mysql --password -h db` demande le mot de passe à l'invite : l'option qui
/// suit n'est pas la valeur, elle reste lisible.
#[test]
fn une_option_qui_suit_une_option_de_secret_n_est_pas_sa_valeur() {
    for c in [
        "mysql --password -h db.example.org base",
        "mysql --password --host=db.example.org -uroot base",
    ] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
}

/// Une valeur vide n'est pas un secret : une affectation ou une option de mot
/// de passe suivies d'une espace restent telles quelles, sans masque qui
/// ferait croire à un mot de passe noté.
#[test]
fn une_affectation_vide_n_est_pas_masquee() {
    // Littéraux coupés : d'un seul tenant, les analyseurs de secrets du dépôt
    // prennent le mot qui suit le signe égal pour un mot de passe.
    for c in [
        concat!("PGPASSWORD", "= psql -h db"),
        concat!("mysql --password", "= base"),
    ] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
}

/// Une affectation secrète qui suit une chaîne fermée dans le même mot
/// (`--set 'a=b c',x.password='…'`) part entière, espaces compris : la
/// chaîne fermée ne doit pas faire lire la valeur comme l'intérieur d'une
/// chaîne, coupée au premier guillemet.
#[test]
fn une_affectation_secrete_apres_une_chaine_fermee_part_entiere() {
    assert_eq!(
        masquer_secrets(&avec(
            "helm upgrade app chart --set 'nom=mon app',auth.password='{F} {F}'"
        )),
        "helm upgrade app chart --set 'nom=mon app',auth.password='••••'"
    );
}

/// `PWD` est le répertoire courant, pas un mot de passe, même entre
/// guillemets : le nom se lit sans le guillemet qui le précède.
#[test]
fn le_repertoire_courant_entre_guillemets_reste_lisible() {
    let c = "docker run -e \"PWD=/srv/app\" image";
    assert_eq!(masquer_secrets(c), c);
}

/// Une option longue au nom de secret dont le nom porte un caractère hors
/// des noms de variable (`--api-key[prod]=…`) : la valeur part, et rien que
/// la valeur.
#[test]
fn une_option_longue_au_nom_inhabituel_perd_sa_valeur_et_rien_d_autre() {
    assert_eq!(
        masquer_secrets(&avec("outil --api-key[prod]={F} sync")),
        "outil --api-key[prod]=•••• sync"
    );
}

/// `--user` n'est un `utilisateur:motdepasse` que pour `curl` : ailleurs
/// (`docker run --user 1000:1000`, `systemctl --user restart`), ni la valeur
/// ni le mot suivant ne sont masqués.
#[test]
fn l_option_user_n_est_un_secret_que_pour_curl() {
    for c in [
        "docker run --user=1000:1000 image",
        "docker run --user 1000:1000 image",
        "systemctl --user restart pipewire",
    ] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
}

/// `curl --user="utilisateur:motdepasse"` : le mot de passe part, le
/// guillemet fermant reste à sa place.
#[test]
fn l_option_user_de_curl_garde_son_guillemet_fermant() {
    assert_eq!(
        masquer_secrets(&format!(
            "curl --user=\"{}\" https://example.org",
            paire("ada", FAUX)
        )),
        format!(
            "curl --user=\"{}\" https://example.org",
            paire("ada", MASQUE)
        )
    );
}

/// Une URL `utilisateur:@hôte` n'a pas de mot de passe : rien à masquer.
#[test]
fn une_url_au_mot_de_passe_vide_reste_telle_quelle() {
    let c = "git clone https://ada:@forge.example.org/depot.git";
    assert_eq!(masquer_secrets(c), c);
}

/// L'en-tête à la manière de `HTTPie` (`Authorization:"Bearer …"`, le nom en
/// tête de mot) part jusqu'au bout du mot, guillemet fermant compris.
#[test]
fn un_entete_en_tete_de_mot_est_masque_jusqu_au_bout() {
    assert_eq!(
        masquer_secrets(&avec(
            "http GET https://api.example.org/v1 Authorization:\"Bearer {F}\""
        )),
        "http GET https://api.example.org/v1 Authorization:••••"
    );
}

/// Seul un schéma connu (`Bearer`, `Basic`…) reste lisible devant la valeur
/// d'un en-tête : le premier témoin d'un `Cookie:` n'en est pas un, il part
/// avec le reste.
#[test]
fn le_premier_mot_d_un_entete_ne_reste_que_s_il_est_un_schema() {
    assert_eq!(
        masquer_secrets(&avec(
            "curl -H 'Cookie: session={F}; theme=sombre' https://example.org"
        )),
        "curl -H 'Cookie: ••••' https://example.org"
    );
}

/// `COMMAND=/usr/bin/mysql` n'annonce un programme qu'en tête de segment et
/// derrière un vrai nom de variable : `-e DATADIR=/var/lib/mysql` ou une clé à
/// points ne font pas de `-p3306` un mot de passe MySQL.
#[test]
fn un_chemin_affecte_ailleurs_qu_en_tete_n_est_pas_un_programme() {
    for c in [
        "docker run -e DATADIR=/var/lib/mysql -p3306:3306 image",
        "datadir.defaut=/var/lib/mysql -p3306",
    ] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
    // Le nom de variable peut porter un tiret bas.
    assert_eq!(
        masquer_secrets(&avec("SUDO_COMMAND=/usr/bin/mysql -p{F}")),
        "SUDO_COMMAND=/usr/bin/mysql -p••••"
    );
}

/// Le mot de passe de `htpasswd -b` peut commencer par un tiret : une fois le
/// fichier et l'utilisateur passés, un mot en `-…` est un argument, pas une
/// option.
#[test]
fn le_mot_de_passe_de_htpasswd_peut_commencer_par_un_tiret() {
    assert_eq!(
        masquer_secrets(&avec("htpasswd -b /etc/.htpasswd bob -{F}")),
        "htpasswd -b /etc/.htpasswd bob ••••"
    );
}

// ---------- Guillemets, barres obliques inverses et opérateurs ----------

/// Entre apostrophes, la barre oblique inverse n'échappe rien : `'C:\temp\'`
/// est une chaîne fermée, et la commande qui suit est lue.
#[test]
fn une_barre_oblique_inverse_ne_garde_pas_une_apostrophe_ouverte() {
    assert_eq!(
        masquer_secrets(&avec(r"echo 'C:\temp\' && mysql -p{F} base")),
        r"echo 'C:\temp\' && mysql -p•••• base"
    );
}

/// Entre guillemets doubles, `\"` ne ferme pas la chaîne : `"C:\temp\"` reste
/// ouverte, son guillemet est orphelin et la commande qui suit est lue quand
/// même.
#[test]
fn un_guillemet_echappe_ne_ferme_pas_la_chaine_orpheline() {
    assert_eq!(
        masquer_secrets(&avec(r#"echo "C:\temp\" && mysql -p{F}"#)),
        r#"echo "C:\temp\" && mysql -p••••"#
    );
}

/// Les opérateurs à trois caractères (`&>>`, `<<<`) et à deux (`<<`, `&>`)
/// sont un seul mot de redirection : coupés, leur cible deviendrait un
/// argument de `htpasswd` (masqué à tort) ou leur `&` une fin de commande (le
/// mot de passe resterait en clair).
#[test]
fn les_redirections_longues_ne_sont_pas_coupees() {
    let cas = [
        (
            "htpasswd -b f bob {F} &>> journal",
            "htpasswd -b f bob •••• &>> journal",
        ),
        (
            "htpasswd -b f bob {F} <<< oui",
            "htpasswd -b f bob •••• <<< oui",
        ),
        (
            "htpasswd -b f bob {F} << FIN",
            "htpasswd -b f bob •••• << FIN",
        ),
        (
            "htpasswd &> /dev/null -b f bob {F}",
            "htpasswd &> /dev/null -b f bob ••••",
        ),
    ];
    for (commande, attendu) in cas {
        assert_eq!(masquer_secrets(&avec(commande)), attendu, "{commande}");
    }
}

/// Une duplication de descripteur (`2>&1`, `>&2`) n'est pas une fin de
/// commande et ne déborde pas sur la suite : le programme vu avant elle vaut
/// toujours après, et la commande suivante est lue.
#[test]
fn une_duplication_de_descripteur_ne_coupe_pas_la_commande() {
    let cas = [
        ("mysql 2>&1 -p{F} base", "mysql 2>&1 -p•••• base"),
        (
            "echo erreur >&2; mysql -p{F} base",
            "echo erreur >&2; mysql -p•••• base",
        ),
        ("htpasswd 2>&1 -b f bob {F}", "htpasswd 2>&1 -b f bob ••••"),
    ];
    for (commande, attendu) in cas {
        assert_eq!(masquer_secrets(&avec(commande)), attendu, "{commande}");
    }
}

/// `>& fichier` attend sa cible au mot suivant : ce n'est pas un argument de
/// `htpasswd`, il reste lisible.
#[test]
fn la_cible_d_une_redirection_nue_n_est_pas_un_argument() {
    assert_eq!(
        masquer_secrets(&avec("htpasswd -b f bob {F} >& journal")),
        "htpasswd -b f bob •••• >& journal"
    );
}

fn mots_du_shell(commande: &str) -> Vec<&str> {
    mots(commande, Lecture::Shell)
        .into_iter()
        .map(|(d, f)| &commande[d..f])
        .collect()
}

/// Une duplication de descripteur est complète en un mot, son numéro ou son
/// `-` compris : le numéro n'est pas un mot de la commande.
#[test]
fn une_duplication_de_descripteur_tient_en_un_mot() {
    assert_eq!(
        mots_du_shell("make 2>&1 | tee journal"),
        ["make", "2>&1", "|", "tee", "journal"]
    );
    assert_eq!(
        mots_du_shell("exec 3>&- 2>>erreurs"),
        ["exec", "3>&-", "2>>", "erreurs"]
    );
}

// ---------- Chaînes exécutées : valeur pour le shell et profondeur ----------

/// Une chaîne entre apostrophes passée à un lanceur se masque en place même
/// si elle porte une barre oblique inverse : le reste de la commande distante
/// reste lisible.
#[test]
fn une_chaine_entre_apostrophes_se_masque_en_place_malgre_une_barre_inverse() {
    assert_eq!(
        masquer_secrets(&avec(
            r"ssh web-1 'grep -c \.php acces.log && mysql -p{F} base'"
        )),
        r"ssh web-1 'grep -c \.php acces.log && mysql -p•••• base'"
    );
}

/// La commande distante se lit comme le shell la recompose : barre oblique
/// inverse hors guillemets (`my\sql`), variable collée à une chaîne
/// (`$HOME"/bin/mysql …"`), chemin Windows entre guillemets doubles (ses `\`
/// restent), `$'…'` avec `\n` et suivi d'une autre chaîne. Lue autrement, le
/// programme n'est plus reconnu et son mot de passe passe en clair.
#[test]
fn la_commande_distante_est_lue_comme_le_shell_la_recompose() {
    let cas = [
        (r"ssh web-1 my\sql -p{F}", "ssh web-1 ••••"),
        (r#"ssh web-1 $HOME"/bin/mysql -p{F}""#, "ssh web-1 ••••"),
        (
            r#"ssh win-1 "C:\mysql\bin\mysql.exe -p{F} base""#,
            "ssh win-1 \"••••\"",
        ),
        (r"bash -c $'cd /srv\nmysql -p{F} base'", "bash -c ••••"),
        (r#"bash -c $'cd /srv\n'"mysql -p{F}""#, "bash -c ••••"),
    ];
    for (commande, attendu) in cas {
        assert_eq!(masquer_secrets(&avec(commande)), attendu, "{commande}");
    }
}

/// `commande` passée `niveaux` fois à `sh -c "…"`, guillemets échappés.
fn emboiter(commande: &str, niveaux: usize) -> String {
    let mut c = commande.to_owned();
    for _ in 0..niveaux {
        c = format!("sh -c \"{}\"", c.replace('\\', "\\\\").replace('"', "\\\""));
    }
    c
}

/// Au-delà de la profondeur admise, une chaîne imbriquée est masquée entière
/// même sans secret reconnu (fermé par défaut) ; en deçà, une commande sans
/// secret reste lisible. Chaque niveau compte, que la chaîne se lise en place
/// ou par sa valeur pour le shell.
#[test]
fn une_chaine_imbriquee_trop_profond_est_masquee_entiere() {
    let lisible = emboiter("uptime", PROFONDEUR_MAX);
    assert_eq!(masquer_secrets(&lisible), lisible);
    assert_eq!(
        masquer_secrets(&emboiter("uptime", PROFONDEUR_MAX + 1)),
        "sh -c \"••••\""
    );
    // Le dernier niveau est une chaîne simple, lue en place.
    let lisible = emboiter("ssh web-1 'uptime'", PROFONDEUR_MAX - 1);
    assert_eq!(masquer_secrets(&lisible), lisible);
    assert_eq!(
        masquer_secrets(&emboiter("ssh web-1 'uptime'", PROFONDEUR_MAX)),
        "sh -c \"••••\""
    );
}

/// La même borne vaut pour les rebonds de `ssh` sans guillemets, dont chaque
/// shell distant relit les barres obliques inverses : au cinquième rebond,
/// toute la commande distante part.
#[test]
fn des_rebonds_ssh_trop_profonds_sont_masques_entiers() {
    let rebonds = |n: usize| {
        let sauts: Vec<String> = (1..=n).map(|k| format!("ssh h{k}")).collect();
        format!("{} echo a{}b", sauts.join(" "), "\\".repeat(1 << (n - 1)))
    };
    let lisible = rebonds(PROFONDEUR_MAX);
    assert_eq!(masquer_secrets(&lisible), lisible);
    assert_eq!(masquer_secrets(&rebonds(PROFONDEUR_MAX + 1)), "ssh h1 ••••");
}

/// `ssh` en dernier mot, ou suivi de ses seules options, n'a pas de commande
/// distante : la ligne se lit sans faute.
#[test]
fn ssh_sans_hote_ni_commande_distante_se_lit_sans_faute() {
    for c in ["which ssh", "ssh -V", "ssh -p 2222"] {
        assert_eq!(masquer_secrets(c), c, "{c}");
    }
}

/// Un tiret seul n'est pas une option de `ssh` : il tient la place de l'hôte,
/// et ce qui suit est la commande distante, masquée si elle cache un secret.
#[test]
fn un_tiret_seul_n_est_pas_une_option_de_ssh() {
    assert_eq!(
        masquer_secrets(&avec("ssh - \"my\"'sql' -p{F}")),
        "ssh - ••••"
    );
}

/// Deux secrets sans rapport sur la même ligne gardent chacun leur masque :
/// le masque de la commande distante de `ssh` n'avale pas ce qui le précède.
#[test]
fn deux_masques_disjoints_ne_fusionnent_pas() {
    assert_eq!(
        masquer_secrets(&avec("mysql -p{F} base && ssh web-1 \"my\"'sql' -p{F}")),
        "mysql -p•••• base && ssh web-1 ••••"
    );
}

/// Deux plages qui se touchent sans se chevaucher restent deux masques : la
/// fusion ne vaut que pour un vrai chevauchement.
#[test]
fn deux_plages_qui_se_touchent_restent_distinctes() {
    let a: Plage = (0, 4, "a".to_owned());
    let b: Plage = (4, 8, "b".to_owned());
    assert_eq!(
        union_des_plages(vec![a.clone()], vec![b.clone()]),
        [a.clone(), b]
    );
    // Un chevauchement devient un seul masque qui couvre les deux.
    assert_eq!(
        union_des_plages(vec![a], vec![(3, 8, "b".to_owned())]),
        [(0, 8, MASQUE.to_owned())]
    );
}

// ---------- Chaîne laissée ouverte en fin de ligne ----------

/// Le guillemet qu'un mot laisse ouvert, lu comme le shell : guillemets
/// simples et doubles, `$'…'` (dont l'ouverture est le `$` et la fermeture
/// une apostrophe), échappements. Les documents s'en servent pour masquer la
/// suite d'une commande coupée par le terminal : un guillemet mal compté
/// laisse la ligne suivante en clair, ou la masque à tort.
#[test]
fn le_guillemet_qu_un_mot_laisse_ouvert_suit_les_regles_du_shell() {
    let cas: [(&str, Option<(char, usize)>); 9] = [
        ("\"mysql", Some(('"', 0))),
        ("mysql' -p", Some(('\'', 5))),
        (r"$'echo l\'hôte", Some(('\'', 0))),
        ("'ok'", None),
        (r#""il dit \"oui""#, None),
        (r"l\'hôte", None),
        (r"$'l\'hôte'", None),
        ("$'a b'", None),
        ("$HOME/bin", None),
    ];
    for (mot, attendu) in cas {
        assert_eq!(guillemet_laisse_ouvert(mot), attendu, "{mot}");
    }
}

/// La chaîne qu'une ligne laisse ouverte, avec sa place dans la ligne, le
/// lanceur qui la précède et la lecture qui la voit : c'est ce qui décide,
/// dans un document, si la ligne suivante est la suite d'un secret.
#[test]
fn la_chaine_laissee_ouverte_est_situee_dans_la_ligne() {
    let ouvert = |guillemet, position, lanceur, en_prose| {
        Some(GuillemetOuvert {
            guillemet,
            position,
            lanceur,
            en_prose,
        })
    };
    // Une chaîne passée à un lanceur, coupée par le terminal.
    let ligne = avec("can't stop: ssh web-1 'mysql -p{F}");
    assert_eq!(
        guillemet_ouvert(&ligne),
        ouvert('\'', ligne.rfind('\'').unwrap(), true, true)
    );
    // Le guillemet s'ouvre en milieu de mot.
    let ligne = avec("echo fin; ssh web-1 mysql' -p{F}");
    assert_eq!(
        guillemet_ouvert(&ligne),
        ouvert('\'', ligne.rfind('\'').unwrap(), true, true)
    );
    // Un guillemet échappé ne ferme pas la chaîne.
    assert_eq!(
        guillemet_ouvert(r#"echo "il dit \"oui"#),
        ouvert('"', 5, false, true)
    );
    // Une apostrophe entre deux lettres n'ouvre rien en prose : seul le
    // shell la voit ouverte.
    assert_eq!(
        guillemet_ouvert("can't stop"),
        ouvert('\'', 3, false, false)
    );
    // `$'…'` : l'apostrophe échappée ne le ferme pas, et c'est une
    // apostrophe qui le fermera.
    assert_eq!(
        guillemet_ouvert(r"bash -c $'echo l\'hôte"),
        ouvert('\'', 8, true, false)
    );
    // Rien d'ouvert.
    for ligne in ["l'hôte n'a pas répondu", "echo 'ok' \"fin\"", "ls -la"] {
        assert_eq!(guillemet_ouvert(ligne), None, "{ligne}");
    }
}

/// En prose, une apostrophe entre deux lettres n'ouvre pas de chaîne, sauf
/// dans une option ou une affectation ; le mot qui en décide est celui de
/// l'apostrophe, pas ceux d'avant.
#[test]
fn en_prose_le_mot_de_l_apostrophe_decide_seul() {
    assert_eq!(ouverte_en_prose("PORT=22 can't connect"), None);
    assert_eq!(ouverte_en_prose("erreur - can't connect"), None);
    assert_eq!(
        ouverte_en_prose("+ mysql -pmot'depasse base"),
        Some(('\'', 13))
    );
}

/// Le shell retire guillemets et barres obliques inverses avant de lancer un
/// programme : `my\sql`, `"my"sql` et `m'y'sql` sont `mysql`, et `-"pX"` est
/// `-pX`. Le mot de passe collé part dans toutes ces écritures.
#[test]
fn un_programme_ou_une_option_ecrits_avec_des_guillemets_sont_reconnus() {
    for (modele, attendu) in [
        ("my\\sql -p{F} base", "my\\sql -p•••• base"),
        ("\"my\"sql -p{F} base", "\"my\"sql -p•••• base"),
        ("/usr/bin/m'y'sql -p{F}", "/usr/bin/m'y'sql -p••••"),
        ("ssh\\pass -p {F} ssh h", "ssh\\pass -p •••• ssh h"),
    ] {
        assert_eq!(masquer_secrets(&avec(modele)), attendu);
    }
    for modele in [
        "mysql -\"p{F}\" base",
        "mysql \\-p{F} base",
        "ssh h \"my\\sql -p{F}\"",
        "ssh h 'my\\sql -p{F}'",
    ] {
        let m = masquer_secrets(&avec(modele));
        assert!(!m.contains(&avec("{F}")), "{modele} : {m}");
        assert!(m.contains(MASQUE), "{modele} : {m}");
    }
}

/// `"DB_PASSWORD"="x"` : les guillemets du nom ne le cachent pas, qu'ils
/// l'entourent ou en couvrent une partie.
#[test]
fn une_affectation_au_nom_entre_guillemets_est_masquee() {
    for (modele, attendu) in [
        (
            "export \"DB_PASSWORD\"=\"{F}\"",
            "export \"DB_PASSWORD\"=\"••••\"",
        ),
        ("export 'DB_PASSWORD'={F}", "export 'DB_PASSWORD'=••••"),
        ("export DB_\"PASS\"WORD={F}", "export DB_\"PASS\"WORD=••••"),
        ("export DB_PASS\\WORD={F}", "export DB_PASS\\WORD=••••"),
    ] {
        assert_eq!(masquer_secrets(&avec(modele)), attendu);
    }
    // Le répertoire courant reste lisible.
    assert_eq!(
        masquer_secrets("export \"PWD\"=/srv"),
        "export \"PWD\"=/srv"
    );
}

/// Une redirection juste après une option de secret (le client demande alors le
/// mot de passe à l'invite) : ni elle ni son fichier n'en sont la valeur. Le
/// mot qui suit la redirection, lui, l'est peut-être.
#[test]
fn une_redirection_apres_une_option_de_secret_reste_lisible() {
    // L'option est composée : écrite d'un bloc devant `>`, elle fait lever les
    // détecteurs de fuites sur les sources.
    let option = ["--pass", "word"].concat();
    for (suite, attendu) in [
        (" > sortie.txt", " > sortie.txt"),
        (" 2>&1", " 2>&1"),
        (" base >> /tmp/sortie.txt", " •••• >> /tmp/sortie.txt"),
    ] {
        assert_eq!(
            masquer_secrets(&format!("mysql {option}{suite}")),
            format!("mysql {option}{attendu}")
        );
    }
    assert_eq!(
        masquer_secrets(&avec("outil --token > sortie.txt {F}")),
        "outil --token > sortie.txt ••••"
    );
    // La cible se lit comme tout autre mot : ses propres secrets partent.
    assert_eq!(
        masquer_secrets(&avec(
            "outil --token > https://ada:{F}@h.test/x base; mysql --password < DB_PASSWORD={F}"
        )),
        "outil --token > https://ada:••••@h.test/x ••••; mysql --password < DB_PASSWORD=••••"
    );
    // Entre guillemets, le chevron fait partie du mot de passe.
    assert_eq!(
        masquer_secrets("outil --token '>x' fin"),
        "outil --token '••••' fin"
    );
}

/// Un mot qui porte deux secrets perd les deux : une URL à identifiants et à
/// jeton, un en-tête suivi d'une affectation, un mot de passe collé à `-p`.
#[test]
fn un_mot_a_deux_secrets_perd_les_deux() {
    for (modele, attendu) in [
        (
            "curl https://ada:{F}@h.test/x?token={F}",
            "curl https://ada:••••@h.test/x?token=••••",
        ),
        (
            "curl -H \"Authorization: {F}; token={F}\" h.test",
            "curl -H \"Authorization: ••••\" h.test",
        ),
        ("mysql -p{F}'K_TOKEN'={F} base", "mysql -p•••• base"),
    ] {
        assert_eq!(masquer_secrets(&avec(modele)), attendu);
    }
}

/// Un corps JSON passé en argument : la valeur d'un nom de secret est masquée,
/// le reste se lit encore.
#[test]
fn un_secret_nomme_dans_un_corps_json_est_masque() {
    for (modele, attendu) in [
        (
            r#"curl -d '{"user":"ada","password":"{F}"}' https://api.example/login"#,
            r#"curl -d '{"user":"ada","password":"••••"}' https://api.example/login"#,
        ),
        (
            r#"curl --json '{ "api_key" : "{F}", "n": 3 }' h.test"#,
            r#"curl --json '{ "api_key" : "••••", "n": 3 }' h.test"#,
        ),
        (
            r#"curl -d "{\"token\":\"{F}\",\"n\":1}" h.test"#,
            r#"curl -d "{\"token\":\"••••\",\"n\":1}" h.test"#,
        ),
        (
            r#"http post h.test '{"secret":{F},"n":1}'"#,
            r#"http post h.test '{"secret":••••,"n":1}'"#,
        ),
        // Un guillemet échappé fait partie de la valeur.
        (
            r#"curl -d '{"password":"a\"{F}","n":1}' h.test"#,
            r#"curl -d '{"password":"••••","n":1}' h.test"#,
        ),
        // Deux secrets, et une valeur jamais refermée.
        (
            r#"curl -d '{"token":"{F}","password":"{F}' h.test"#,
            r#"curl -d '{"token":"••••","password":"•••• h.test"#,
        ),
    ] {
        let lu = masquer_secrets(&avec(modele));
        assert!(!lu.contains(&avec("{F}")), "{lu}");
        if !attendu.ends_with("•••• h.test") {
            assert_eq!(lu, attendu);
        }
    }
    // Rien de secret : rien ne change.
    for c in [
        r#"curl -d '{"user":"ada","n":1}' h.test"#,
        r#"jq '{"nom": .n}' f.json"#,
        r#"curl -d '{"password_file":"/run/x"}' h.test"#,
    ] {
        assert_eq!(masquer_secrets(c), c);
    }
}

/// Une option longue à un seul tiret (`keytool`, `openssl`, PowerShell) prend
/// son secret dans le mot suivant, ou collé par `:` ou `=`.
#[test]
fn une_option_longue_a_un_tiret_perd_sa_valeur() {
    for (modele, attendu) in [
        (
            "keytool -list -storepass {F} -alias web",
            "keytool -list -storepass •••• -alias web",
        ),
        (
            "Connect-X -Password {F} -Port 22",
            "Connect-X -Password •••• -Port 22",
        ),
        (
            "Connect-X -Password:{F} -Port 22",
            "Connect-X -Password:•••• -Port 22",
        ),
        (
            "openssl rsa -passin pass:{F} -in k",
            "openssl rsa -passin •••• -in k",
        ),
    ] {
        assert_eq!(masquer_secrets(&avec(modele)), attendu);
    }
    for c in [
        "tar -xvf a.tar b",
        "Get-Item x -PassThru | Out-Null",
        "nginx -passive oui",
        "keytool -storepass -alias web",
        "outil -password-file /run/x fin",
        "mysql -h db base",
    ] {
        assert_eq!(masquer_secrets(c), c);
    }
}

/// Les formes où le secret suit son nom sans `=` collé.
#[test]
fn les_formes_courantes_d_un_secret_sont_masquees() {
    for modele in [
        "$env:DB_PASSWORD = \"{F}\"",
        "$password = '{F}'",
        "$cred.Password= \"{F}\"",
        "$p = ConvertTo-SecureString \"{F}\" -AsPlainText -Force",
        "New-ADUser x -AccountPassword (ConvertTo-SecureString -AsPlainText '{F}' -Force)",
        "'{F}' | ConvertTo-SecureString -AsPlainText -Force",
        "powershell -Command \"ConvertTo-SecureString '{F}' -AsPlainText\"",
        "set -gx DB_PASSWORD {F}",
        "setx DB_PASSWORD {F} /M",
        "aws configure set aws_secret_access_key {F}",
        "mysql -e \"CREATE USER app IDENTIFIED BY '{F}'\"",
        "mysql -e \"ALTER USER app IDENTIFIED WITH mysql_native_password BY '{F}'\"",
        "mysql -e \"SET PASSWORD FOR 'app'@'%' = '{F}'\"",
        "psql -c \"ALTER USER app PASSWORD '{F}'\"",
        "psql -c 'ALTER USER app PASSWORD \"{F}\"'",
        "export ENCRYPTION_KEY={F}",
        "RAILS_MASTER_KEY={F} rails s",
        "plink -ssh -pw {F} ada@srv",
        "ldapsearch -x -D cn=admin -w {F} -b dc=x",
        "ldapsearch -x -w{F}",
        "sqlcmd -S srv -U sa -P {F}",
        "smbclient //srv/part -U ada%{F}",
        "xfreerdp /u:ada /p:{F} /v:srv",
        "ssh srv 'plink -pw {F} x'",
        "db_password = {F}",
        "echo l'essai; ALTER USER app PASSWORD '{F}'",
        "$password += \"{F}\"",
        "psql -c \"ALTER USER app PASSWORD \\\"{F}\\\"\"",
    ] {
        let m = masquer_secrets(&avec(modele));
        assert!(!m.contains(FAUX), "{modele} → {m}");
        assert!(m.contains(MASQUE), "{modele} → {m}");
    }
}

/// Ce qui n'est pas un secret reste lisible.
#[test]
fn les_formes_voisines_restent_lisibles() {
    for c in [
        "set -euo pipefail",
        "set -gx EDITOR vim",
        "setx PATH C:\\bin",
        "$password = Read-Host -AsSecureString",
        "$cred = Get-Credential",
        "ldapsearch -x -W -b dc=x",
        "grep \"password\" 'fichier.txt'",
        "mysql -e \"SELECT password FROM comptes\"",
        "mysql --ssl-key=/etc/cle.pem",
        "export SSH_KEY=/home/ada/.ssh/id_ed25519",
        "plink -ssh ada@srv",
        "date +%Y",
        "grep \"password \" /etc/app.conf | sort -u && systemctl restart app",
        "x = 3",
    ] {
        assert_eq!(masquer_secrets(c), c);
    }
}

/// Dans une chaîne double, la valeur JSON se ferme au bon guillemet quel que
/// soit l'échappement qui la termine : la suite de la commande reste entière,
/// et le secret suivant masqué.
#[test]
fn une_valeur_json_se_ferme_apres_tout_echappement() {
    let morceaux = ["a", "é", r"\\n", r"\\t", r"\\u0041", r"\\\\", r#"\\\""#];
    let mut valeurs = vec![String::new()];
    for _ in 0..4 {
        let plus: Vec<String> = valeurs
            .iter()
            .flat_map(|v| morceaux.iter().map(move |m| format!("{v}{m}")))
            .collect();
        for v in &plus {
            let commande = avec(&format!(
                r#"curl -d "{{\"password\":\"{v}\",\"user\":\"ada\",\"token\":\"{{F}}\"}}" h.test"#
            ));
            assert_eq!(
                masquer_secrets(&commande),
                r#"curl -d "{\"password\":\"••••\",\"user\":\"ada\",\"token\":\"••••\"}" h.test"#,
                "{commande}"
            );
        }
        valeurs = plus;
    }
}

/// La chaîne du shell fermée au milieu de la valeur, puis reprise : le reste du
/// secret ne se montre pas.
#[test]
fn une_valeur_json_coupee_par_le_shell_reste_masquee() {
    let commande = avec(r#"curl -d "{\"password\":\"ab\\"\"{F}\"}" h.test"#);
    let masquee = masquer_secrets(&commande);
    assert!(!masquee.contains(FAUX), "{masquee}");
}

/// Les options qui portent un mot de passe chez un seul programme : `wmic
/// /password:`, `mongo -p`, `zip -P`, `ssh-keygen -N`…
#[test]
fn les_options_de_mot_de_passe_propres_a_un_programme_se_masquent() {
    for commande in [
        "wmic /node:h /user:a /password:§ os get name",
        "cmdkey /add:h /user:a /pass:§",
        "tailscale up --authkey §",
        "tailscale up --auth-key=§ --ssh",
        "curl -b 'session=§' https://h",
        "curl -sb session=§ https://h",
        "curl --cookie=a=§ https://h",
        "mongo -u a -p § h",
        "sudo -u ada mongosh -p§ h",
        "docker exec -it -e A=b db mongo -u a -p §",
        "kubectl exec -n prod pod-1 -- mongodump -u a -p §",
        "ssh h 'mongo -u a -p §'",
        "az login -u a -p §",
        "twine upload -u a -p § dist/a.whl",
        "psexec.exe \\\\h -u a -p § cmd",
        "zip -P § a.zip b",
        "zip -rP § a.zip b",
        "unzip -P§ a.zip",
        "7z x -p§ a.7z",
        "ssh-keygen -t ed25519 -N § -f k",
        "ssh-keygen -p -P '§' -N \"§\" -f k",
        "cd /tmp && ssh-keygen -N§ -f k",
        "ipmitool -I lanplus -H h -U a -P § sol activate",
        "mysqladmin -u root password §",
        "enable secret §",
        "enable secret 5 §",
        "A=1 env B=2 twine upload -p § d",
    ] {
        let commande = &commande.replace('§', "Zq9x");
        let masquee = masquer_secrets(commande);
        assert!(!masquee.contains("Zq9x"), "{commande} : {masquee}");
        assert!(masquee.contains(MASQUE), "{commande} : {masquee}");
    }
    assert_eq!(
        masquer_secrets("ssh-keygen -t ed25519 -N Zq9x -f k"),
        format!("ssh-keygen -t ed25519 -N {MASQUE} -f k")
    );
}

/// Les mêmes lettres ailleurs, et ces programmes sans secret, restent lisibles.
#[test]
fn les_memes_options_ailleurs_restent_lisibles() {
    for commande in [
        "ssh -p 2222 h",
        "ssh mongo -p 2222",
        "ssh -p 2222 zip",
        "mkdir -p /srv/a/b",
        "docker run -p 80:80 img",
        "docker run --name mongo -p 27017:27017 mongo",
        "docker run -d -p 27017:27017 mongo",
        "cp -p a b",
        "cp -rp mongo mongosh",
        "tar -p -xf a.tar",
        "scp -P 2222 zip h:",
        "patch -p1 < a.diff",
        "ps -p 1",
        "netstat -p",
        "nmap -p 22,80 h",
        "rsync -aP zip h:/x",
        "sudo -p invite: mongo h",
        "mongo -u a -p --host h",
        "zip -r a.zip b",
        "unzip -p a.zip b",
        "7z a -p a.7z b",
        "7z x a.7z -oout",
        "curl -b cookies.txt -c cookies.txt https://h",
        "curl --cookie-jar a=b.txt https://h",
        "ssh-keygen -N '' -f k",
        "ssh-keygen -p -f k",
        "az vm list -p x",
        "mysqladmin ping",
        "enable",
        "twine check dist/a.whl",
        "psexec \\\\h cmd",
        "wmic os get name",
        "docker run -v /password:/data img",
        "git log --author Ada",
    ] {
        assert_eq!(masquer_secrets(commande), commande);
    }
}
