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
