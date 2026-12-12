// Masquage des sorties. Les faux jetons sont construits
// par concaténation : les détecteurs de fuites lisent les sources, pas
// les exécutions.

use super::masquage::masquer_sortie;
use crate::journal_commandes::MASQUE;

fn un(l: &str) -> String {
    masquer_sortie(&[l.to_owned()]).remove(0)
}

// Les en-têtes de clé sont assemblés : écrits d'un bloc, ils font lever
// la règle private-key de gitleaks sur les sources.
fn pem(sens: &str, genre: &str) -> String {
    format!("{}{sens} {genre}{}", "-".repeat(5), "-".repeat(5))
}

fn lignes(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn affectation_garde_le_nom() {
    let jeton = format!("ghp_{}", "x".repeat(36));
    assert_eq!(
        un(&format!("GITHUB_TOKEN={jeton}")),
        format!("GITHUB_TOKEN={MASQUE}")
    );
    assert_eq!(un("DB_PASSWORD=hunter2"), format!("DB_PASSWORD={MASQUE}"));
    assert_eq!(
        un("export aws_secret_key=\"a b c\""),
        format!("export aws_secret_key=\"{MASQUE}\"")
    );
    // Un mot de passe peut contenir des espaces : avec des espaces autour du
    // `=`, tout le reste de la ligne part.
    assert_eq!(un("db_pwd = abc def"), format!("db_pwd = {MASQUE}"));
    assert_eq!(
        un("API_URL=https://example.org"),
        format!("API_URL={MASQUE}")
    );
}

#[test]
fn pwd_est_le_repertoire() {
    assert_eq!(un("PWD=/home/alice"), "PWD=/home/alice");
    assert_eq!(un("OLDPWD=/tmp"), "OLDPWD=/tmp");
    // Casse mêlée ou valeur qui n'est pas un chemin : un secret.
    assert_eq!(
        un("Data Source=h;Pwd=hunter2;"),
        format!("Data Source=h;Pwd={MASQUE}")
    );
    assert_eq!(un("PWD=hunter2"), format!("PWD={MASQUE}"));
}

#[test]
fn deux_points_yaml_et_json() {
    assert_eq!(un("password: hunter2"), format!("password: {MASQUE}"));
    assert_eq!(
        un("  \"api_token\": \"abc\","),
        format!("  \"api_token\": \"{MASQUE}\",")
    );
    // Faux positif assumé : fermé par défaut.
    assert_eq!(un("Key: v2"), format!("Key: {MASQUE}"));
    assert_eq!(un("  apiKey: abc"), format!("  apiKey: {MASQUE}"));
    assert_eq!(
        un("  private_key: abc def"),
        format!("  private_key: {MASQUE}")
    );
    assert_eq!(
        un("{\"auth\":\"dXNlcjpwYXNz\"}"),
        format!("{{\"auth\":\"{MASQUE}\"}}")
    );
    assert_eq!(
        un("{\"password\":abc def,\"user\":\"bob\"}"),
        format!("{{\"password\":{MASQUE},\"user\":\"bob\"}}")
    );
    assert_eq!(
        un("  password: hunter two words"),
        format!("  password: {MASQUE}")
    );
    // Guillemet échappée dans la valeur.
    assert_eq!(
        un("{\"password\": \"hun\\\"ter2\"}"),
        format!("{{\"password\": \"{MASQUE}\"}}")
    );
}

#[test]
fn jetons_connus() {
    let cas = [
        format!("ghp_{}", "a".repeat(36)),
        format!("gho_{}", "b".repeat(36)),
        format!("github_pat_{}", "c".repeat(40)),
        format!("glpat-{}", "d".repeat(20)),
        format!("AKIA{}", "E".repeat(16)),
        format!("ASIA{}", "F".repeat(16)),
        format!("xoxb-{}", "1".repeat(20)),
        format!("xoxp-{}", "2".repeat(20)),
        format!("xoxa-{}", "3".repeat(20)),
        format!("xoxr-{}", "4".repeat(20)),
        format!("hvs.{}", "m".repeat(24)),
        format!("sk_live_{}", "n".repeat(24)),
        format!("rk_live_{}", "o".repeat(24)),
        format!("AIza{}", "p".repeat(35)),
        format!("sk-{}", "g".repeat(32)),
        format!("sk-proj-{}", "h".repeat(32)),
        format!(
            "eyJ{}.eyJ{}.{}",
            "i".repeat(12),
            "j".repeat(12),
            "k".repeat(20)
        ),
    ];
    for j in cas {
        assert_eq!(
            un(&format!("valeur {j} fin")),
            format!("valeur {MASQUE} fin"),
            "{j}"
        );
    }
}

#[test]
fn jeton_court_ou_banal_intact() {
    assert_eq!(un("ghp_court suite"), "ghp_court suite");
    // Au bout d'une ligne, c'est peut-être un début de jeton coupé : masqué.
    assert_eq!(un("ghp_court"), MASQUE);
    assert_eq!(
        un("task-manager-service-running-fine"),
        "task-manager-service-running-fine"
    );
    assert_eq!(un("sk-court encore"), "sk-court encore");
}

#[test]
fn bloc_pem_entier() {
    let entree = lignes(&[
        "avant",
        &pem("BEGIN", "OPENSSH PRIVATE KEY"),
        "b3BlbnNzaC1rZXktdjEAAAAA",
        "AAAB",
        &pem("END", "OPENSSH PRIVATE KEY"),
        "apres",
    ]);
    let sortie = masquer_sortie(&entree);
    assert_eq!(sortie.len(), entree.len());
    assert_eq!(sortie[0], "avant");
    assert!(sortie[1..5].iter().all(|l| l == MASQUE), "{sortie:?}");
    assert_eq!(sortie[5], "apres");
}

#[test]
fn pem_sans_fin_jusqu_a_la_fin() {
    let sortie = masquer_sortie(&lignes(&[
        "x",
        &pem("BEGIN", "RSA PRIVATE KEY"),
        "AAAA",
        "BBBB",
    ]));
    assert_eq!(sortie, ["x", MASQUE, MASQUE, MASQUE]);
}

#[test]
fn pem_deux_blocs_et_certificat_public() {
    let sortie = masquer_sortie(&lignes(&[
        &pem("BEGIN", "PRIVATE KEY"),
        "AA",
        &pem("END", "PRIVATE KEY"),
        &pem("BEGIN", "CERTIFICATE"),
        &pem("BEGIN", "PRIVATE KEY"),
        &pem("END", "PRIVATE KEY"),
    ]));
    assert_eq!(sortie[0..3], [MASQUE, MASQUE, MASQUE]);
    assert_eq!(sortie[3], pem("BEGIN", "CERTIFICATE"));
    assert_eq!(sortie[4..], [MASQUE, MASQUE]);
}

#[test]
fn entetes_authorization() {
    assert_eq!(
        un("Authorization: Bearer abc.def"),
        format!("Authorization: Bearer {MASQUE}")
    );
    assert_eq!(
        un("> authorization: Basic dXNlcjpwdw=="),
        format!("> authorization: Basic {MASQUE}")
    );
    assert_eq!(un("Authorization: abc"), format!("Authorization: {MASQUE}"));
    assert_eq!(
        un("Set-Cookie: sid=1; Path=/"),
        format!("Set-Cookie: {MASQUE}")
    );
    assert_eq!(un("X-Api-Key: zzz"), format!("X-Api-Key: {MASQUE}"));
}

#[test]
fn identifiants_dans_une_url() {
    let mdp = format!("s3{}", "cr3t");
    assert_eq!(
        un(&format!(
            "remote https://alice:{mdp}@git.example.org/a/b.git"
        )),
        format!("remote https://{MASQUE}@git.example.org/a/b.git")
    );
    let jeton = format!("ghp_{}", "x".repeat(36));
    assert_eq!(
        un(&format!("https://{jeton}@github.com/o/r")),
        format!("https://{MASQUE}@github.com/o/r")
    );
    assert_eq!(un("ssh://git@github.com/o/r"), "ssh://git@github.com/o/r");
    // Un `/` dans le mot de passe ne sauve pas le secret.
    assert_eq!(
        un("https://u:pa/ss@h.test/x"),
        format!("https://{MASQUE}@h.test/x")
    );
    // Ambigu : fermé par défaut.
    assert_eq!(
        un("https://u:123/abc@h.test/x"),
        format!("https://{MASQUE}@h.test/x")
    );
    assert_eq!(un("http://h.test:8080/p@x"), format!("http://{MASQUE}@x"));
    assert_eq!(un("https://example.org/a@b"), "https://example.org/a@b");
}

#[test]
fn commande_rejouee_par_history() {
    assert_eq!(
        un("  412  mysql -u root -phunter2 base"),
        format!("  412  mysql -u root -p{MASQUE} base")
    );
    assert_eq!(
        un("  7  curl -H 'Authorization: Bearer abc' https://x.test"),
        // En-tête : tout le reste de la ligne part, la guillemet fermante
        // comprise (fermé par défaut, on ne sait pas où la valeur finit).
        format!("  7  curl -H 'Authorization: Bearer {MASQUE}")
    );
}

#[test]
fn lignes_anodines_intactes() {
    for l in [
        "drwxr-xr-x 2 root root 4096 Mar 14 12:00 .ssh",
        "total 48",
        "Last login: Thu Mar 14 10:30:15 2030 from 10.0.0.2",
        "caractères accentués : été, 日本語, ••",
        "",
        "PATH=/usr/bin:/bin",
        "HOME=/root",
        "https://example.org/page?x=1",
    ] {
        assert_eq!(un(l), l);
    }
}

#[test]
fn nombre_de_lignes_conserve_et_idempotent() {
    let entree = lignes(&["a", "TOKEN=abc", "", &pem("BEGIN", "PRIVATE KEY"), "zz"]);
    let une = masquer_sortie(&entree);
    assert_eq!(une.len(), entree.len());
    assert_eq!(masquer_sortie(&une), une);
}

#[test]
fn multioctet_sans_panique() {
    for l in [
        "token=é",
        "é=token=",
        "password: \"é",
        "https://é:é@é",
        "eyJ.é.é",
        "sk-éééééééééééééééééééééééé",
    ] {
        let _ = un(l);
    }
}

#[test]
fn secrets_kubernetes_et_docker() {
    let b64 = format!("LS0tLS1CRUdJTiBSU0Eg{}", "Q0FFRQ0K".repeat(4));
    assert_eq!(
        un(&format!("  tls.key: {b64}")),
        format!("  tls.key: {MASQUE}")
    );
    // Sans nom parlant : c'est le préfixe base64 qui le trahit.
    assert_eq!(
        un(&format!("  fichier: {b64}/+==")),
        format!("  fichier: {MASQUE}")
    );
    let json = format!("eyJhdXRocyI6{}", "e30K".repeat(4));
    assert_eq!(
        un(&format!("  .dockerconfigjson: {json}=")),
        format!("  .dockerconfigjson: {MASQUE}")
    );
}

#[test]
fn bloc_ppk() {
    let sortie = masquer_sortie(&lignes(&[
        "PuTTY-User-Key-File-3: ssh-ed25519",
        "Encryption: none",
        "Private-Lines: 1",
        "AAAA",
        "Private-MAC: 0123",
        "apres",
    ]));
    assert_eq!(sortie[..5], [MASQUE; 5]);
    assert_eq!(sortie[5], "apres");
    let sans_mac = masquer_sortie(&lignes(&["Private-Lines: 1", "AAAA", "z"]));
    assert_eq!(sans_mac, [MASQUE; 3]);
}

#[test]
fn jeton_coupe_par_le_terminal() {
    let jeton = format!("ghp_{}", "x".repeat(36));
    let (tete, queue) = jeton.split_at(30);
    let sortie = masquer_sortie(&lignes(&[
        &format!("token {tete}"),
        queue,
        "ok pas la suite",
    ]));
    assert_eq!(sortie[0], format!("token {MASQUE}"));
    assert_eq!(sortie[1], MASQUE);
    assert_eq!(sortie[2], "ok pas la suite");
    // Une ligne suivante qui commence par une espace n'est pas la suite.
    let sortie = masquer_sortie(&lignes(&[&format!("token {jeton}"), " suite"]));
    assert_eq!(sortie[1], " suite");
}

#[test]
fn netrc_et_pgpass() {
    assert_eq!(
        un("machine h.test login bob password hunter2"),
        format!("machine h.test login bob password {MASQUE}")
    );
    assert_eq!(
        un("h.test:5432:base:bob:hun:ter2"),
        format!("h.test:5432:base:bob:{MASQUE}")
    );
    assert_eq!(un("*:*:*:bob:hunter2"), format!("*:*:*:bob:{MASQUE}"));
    // Pas un .pgpass : horodatage, adresse.
    assert_eq!(un("12:30:45:10:ok"), "12:30:45:10:ok");
    assert_eq!(un("a:b:c"), "a:b:c");
}

#[test]
fn scalaire_de_bloc_yaml() {
    let sortie = masquer_sortie(&lignes(&[
        "  password: |",
        "    ligne un",
        "",
        "    ligne deux",
        "  user: bob",
    ]));
    assert_eq!(sortie, ["  password: |", MASQUE, "", MASQUE, "  user: bob"]);
}

/// Ce qu'un terminal de 40 colonnes fait d'un secret : des lignes pleines.
fn coupe(texte: &str, largeur: usize) -> Vec<String> {
    texte
        .as_bytes()
        .chunks(largeur)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect()
}

fn aucun_reste(sortie: &[String], secret: &str) {
    let tout = sortie.join("\n");
    for morceau in secret.as_bytes().chunks(8) {
        let m = String::from_utf8_lossy(morceau);
        assert!(!tout.contains(m.as_ref()), "reste {m:?} dans {sortie:?}");
    }
}

#[test]
fn secrets_coupes_par_le_terminal() {
    let jwt = format!(
        "eyJ{}.eyJ{}.{}",
        "a1".repeat(30),
        "b2".repeat(30),
        "c3".repeat(30)
    );
    let pat = format!("github_pat_{}", "Zq9".repeat(20));
    let ghp = format!("ghp_{}", "Zq9".repeat(12));
    let cas = [
        (format!("GITHUB_TOKEN={pat}"), pat.clone()),
        (format!("Authorization: Bearer {jwt}"), jwt.clone()),
        (format!("{{\"access_token\":\"{jwt}\"}}"), jwt.clone()),
        (format!("Votre jeton : {jwt}"), jwt.clone()),
        (format!("token {ghp}"), ghp.clone()),
    ];
    for (texte, secret) in cas {
        for largeur in [40, 47, 60] {
            let sortie = masquer_sortie(&coupe(&texte, largeur));
            aucun_reste(&sortie, &secret);
        }
    }
    // Début de jeton court au bout de la ligne, reste sur la suivante.
    let sortie = masquer_sortie(&lignes(&["token ghp_Zq9Zq9", &ghp[10..]]));
    assert_eq!(sortie[0], format!("token {MASQUE}"));
    assert_eq!(sortie[1], MASQUE);
    let sortie = masquer_sortie(&lignes(&[
        &format!("{:<30}GITHUB_TOKEN=ghp_", ""),
        &ghp[4..],
    ]));
    assert_eq!(sortie[1], MASQUE);
}

#[test]
fn mot_de_passe_d_url_coupe() {
    let ligne = format!("{:<20}git clone https://alice:S3cretPa", "");
    let sortie = masquer_sortie(&lignes(&[&ligne, "ssw0rd@git.example.org/o/r.git"]));
    assert!(
        sortie[0].ends_with(&format!("https://{MASQUE}")),
        "{sortie:?}"
    );
    assert_eq!(sortie[1], format!("{MASQUE}@git.example.org/o/r.git"));
}

#[test]
fn la_suite_ne_mange_pas_la_prose() {
    let jeton = format!("ghp_{}", "x".repeat(36));
    let longue = format!("jeton affiché ici : {jeton}");
    // La suite d'une ligne
    // pleine masquée perd tout son premier mot, même de la prose non ASCII ;
    // le reste de la ligne et les lignes d'après restent intacts.
    let sortie = masquer_sortie(&lignes(&[
        &longue,
        "Terminé. Rien à faire.",
        "  indenté",
        "suite",
    ]));
    assert_eq!(sortie[1], format!("{MASQUE} Rien à faire."));
    assert_eq!(sortie[2], "  indenté");
    assert_eq!(sortie[3], "suite");
    // Une ligne qui n'est pas pleine ne se prolonge pas.
    let sortie = masquer_sortie(&lignes(&["export TOKEN=abc", "ls"]));
    assert_eq!(sortie[1], "ls");
    // Une ligne qui commence par une espace n'est pas la suite d'un jeton.
    let sortie = masquer_sortie(&lignes(&[&longue, " suite"]));
    assert_eq!(sortie[1], " suite");
}

#[test]
fn netrc_sur_plusieurs_lignes() {
    for sep in ["  ", "\t"] {
        let sortie = masquer_sortie(&lignes(&[
            "machine h.test",
            &format!("{sep}login bob"),
            &format!("{sep}password 0123hunter"),
            "",
            "total 8",
        ]));
        assert_eq!(sortie[1], format!("{sep}login bob"));
        assert_eq!(sortie[2], format!("{sep}password {MASQUE}"), "{sortie:?}");
        assert_eq!(sortie[4], "total 8");
    }
    // Un `password` en tête de ligne, sans `machine` avant.
    assert_eq!(un("   passwd\tabc123"), format!("   passwd\t{MASQUE}"));
    // Après une ligne étrangère, le fichier est refermé.
    let sortie = masquer_sortie(&lignes(&["machine h", "echo", "login x"]));
    assert_eq!(sortie[2], "login x");
}

#[test]
fn pgpass_avec_blancs_dans_le_mot_de_passe() {
    assert_eq!(
        un("h.test:5432:db:bob:mot de passe"),
        format!("h.test:5432:db:bob:{MASQUE}")
    );
    assert_eq!(
        un("h.test:*:db:bob:a\\:b c"),
        format!("h.test:*:db:bob:{MASQUE}")
    );
    assert_eq!(un("Note: 5432: voir db:bob:x"), "Note: 5432: voir db:bob:x");
}

#[test]
fn scalaire_yaml_valeur_ordinaire_masquee() {
    assert_eq!(un("password: | x"), format!("password: {MASQUE}"));
    assert_eq!(un("password: >-"), "password: >-");
}

#[test]
fn noms_jamais_masques() {
    assert_eq!(un("apiVersion: v1"), "apiVersion: v1");
    assert_eq!(
        un("Author: Alice <a@example.org>"),
        "Author: Alice <a@example.org>"
    );
    assert_eq!(
        un("AuthenticationMethods: publickey"),
        "AuthenticationMethods: publickey"
    );
    assert_eq!(
        un("Public key: ssh-ed25519 AAAA"),
        "Public key: ssh-ed25519 AAAA"
    );
    assert_eq!(un("apiKey: abc"), format!("apiKey: {MASQUE}"));
}

#[test]
fn json_compact_coupe() {
    let signature = "Zq9".repeat(20);
    let l2 = format!(
        "{signature}\",\"expires_in\":300,\"refresh_token\":\"eyJ{}",
        "a1".repeat(30)
    );
    let sortie = masquer_sortie(&lignes(&[
        &format!(
            "{{\"access_token\":\"eyJ{}.eyJ{}.",
            "a1".repeat(8),
            "b2".repeat(8)
        ),
        &l2,
    ]));
    aucun_reste(&sortie, &signature);
    aucun_reste(&sortie, &"a1".repeat(30));
    // Coût assumé, fermé par défaut : la suite
    // d'un secret coupé masque tout son premier mot, et un JSON compact n'a
    // pas de blanc. La ligne entière part.
    assert_eq!(sortie[1], MASQUE, "{sortie:?}");
    // GitHub : les six derniers caractères sont un CRC, on les cache aussi.
    let fin = "Zq9".repeat(12);
    let sortie = masquer_sortie(&lignes(&[
        "{\"token\":\"ghs_Zq9Zq9",
        &format!("{fin}\",\"expires_at\":\"2030-03-15T10:00:00Z\"}}"),
    ]));
    aucun_reste(&sortie, &fin);
    assert_eq!(sortie[1], MASQUE, "{sortie:?}");
    // La prose reste intacte.
    let sortie = masquer_sortie(&lignes(&[
        "{\"token\":\"ghs_Zq9Zq9",
        "Token saved to disk",
        "Terminé.",
    ]));
    // Faux positif assumé (fermé par défaut) : la
    // valeur entre guillemets n'est pas fermée, la ligne suivante est dans la
    // chaîne jusqu'au guillemet qui la ferme, ici jamais : elle part entière,
    // et la suivante aussi.
    assert_eq!(sortie[1], MASQUE);
    assert_eq!(sortie[2], MASQUE);
    // Fermée, la chaîne rend la main après le guillemet (et après tout le
    // premier mot, que la suite du jeton coupé prend aussi).
    let sortie = masquer_sortie(&lignes(&["{\"token\":\"ghs_Zq9Zq9", "Zq9\"} saved"]));
    assert_eq!(sortie[1], format!("{MASQUE} saved"));
}

#[test]
fn suite_d_url_garde_l_etat() {
    // La ligne de suite finit elle-même par un jeton coupé.
    let ligne = format!("{:<20}git clone https://alice:S3cretPa", "");
    let ghp = format!("ghp_{}", "Zq9".repeat(12));
    let suite = format!("ssw0rd@git.example.org/o/r.git {}", &ghp[..30]);
    let sortie = masquer_sortie(&lignes(&[&ligne, &suite, &ghp[30..]]));
    assert!(sortie[0].ends_with(&format!("https://{MASQUE}")));
    assert_eq!(sortie[2], MASQUE, "{sortie:?}");
    // La ligne de suite ouvre un bloc netrc.
    let suite = format!("ssw0rd@git.example.org/o/r.git machine {:<30}", "h");
    let sortie = masquer_sortie(&lignes(&[&ligne, &suite, "  password hunter2"]));
    assert_eq!(sortie[2], format!("  password {MASQUE}"), "{sortie:?}");
}

#[test]
fn url_coupee_sur_plusieurs_lignes_et_dans_l_utilisateur() {
    let ligne = format!("{:<20}git clone https://alice:S3cr/etPa", "");
    let milieu = "ssw0rdLongLongLongLongLongLongLongLongLong0123";
    let sortie = masquer_sortie(&lignes(&[
        &ligne,
        milieu,
        milieu,
        "xyz@git.example.org/o/r.git",
    ]));
    assert!(
        sortie[0].ends_with(&format!("https://{MASQUE}")),
        "{sortie:?}"
    );
    assert_eq!(sortie[1], MASQUE);
    assert_eq!(sortie[2], MASQUE);
    assert_eq!(sortie[3], format!("{MASQUE}@git.example.org/o/r.git"));
    // Coupée dans le nom d'utilisateur.
    let ligne = format!("{:<30}git clone https://oau", "");
    let sortie = masquer_sortie(&lignes(&[&ligne, "th2:S3cretPa@forge.example.org/o/r.git"]));
    assert!(
        sortie[0].ends_with(&format!("https://{MASQUE}")),
        "{sortie:?}"
    );
    assert_eq!(sortie[1], format!("{MASQUE}@forge.example.org/o/r.git"));
    // Une adresse de courriel qui suit n'est pas un secret d'URL.
    let sortie = masquer_sortie(&lignes(&[&ligne, "bob@example.org"]));
    assert_eq!(sortie[1], "bob@example.org");
    // Une ligne ordinaire referme l'attente.
    let sortie = masquer_sortie(&lignes(&[&ligne, "ok merci", "a:b@c"]));
    assert_eq!(sortie[0], ligne);
    assert_eq!(sortie[2], "a:b@c");
}

#[test]
fn scalaire_yaml_avec_commentaire() {
    let sortie = masquer_sortie(&lignes(&[
        "  password: |  # note: x",
        "    secret",
        "  autre: 1",
    ]));
    assert_eq!(sortie, ["  password: |  # note: x", MASQUE, "  autre: 1"]);
}

#[test]
fn passed_n_est_pas_un_secret() {
    assert_eq!(un("Passed: 12"), "Passed: 12");
}

/// Aucun morceau de `k` caractères du secret ne reste : `aucun_reste` coupe
/// le secret en tranches alignées et laisse passer une queue courte
/// (`9Zq9Z`).
fn aucune_fenetre(sortie: &[String], secret: &str, k: usize) {
    let tout = sortie.join("\n");
    for f in secret.as_bytes().windows(k) {
        let m = String::from_utf8_lossy(f);
        assert!(!tout.contains(m.as_ref()), "reste {m:?} dans {sortie:?}");
    }
}

#[test]
fn suite_suivie_d_un_blanc_masquee() {
    let cle = "Zq9".repeat(14)[..40].to_owned();
    let mdp = format!("S3cretPassw0rd{}", &"Zq9".repeat(4)[..10]);
    // logfmt d'un `docker logs`, `history` (curl -u, sshpass -p), `set -x`
    // (mysql -p), `gitlab-runner register` : la suite du secret est suivie
    // d'un blanc puis d'autre chose.
    let cas = [
        (
            format!("ts=2030-03-15T10:00:00Z lvl=debug caller=auth.go:42 api_key={cle} path=/v1"),
            cle.clone(),
            vec![60, 80],
        ),
        (
            // Option assemblée : la règle de gitleaks sur l'utilisateur d'une
            // commande de transfert lit les sources, sur plusieurs lignes.
            format!("  812  curl {} alice:{mdp} https://api.example.org/v1/users", "-u"),
            mdp.clone(),
            vec![40],
        ),
        (
            format!("  813  sshpass -p {mdp} ssh root@srv"),
            mdp.clone(),
            vec![40],
        ),
        (
            format!("+ mysql -uroot -\u{70}{mdp} -h db.example.org -e 'select 1'"),
            mdp.clone(),
            vec![40],
        ),
        (
            format!(
                "gitlab-runner register --non-interactive --token glrt-{} --url https://forge.example.org",
                "Zq9".repeat(7)
            ),
            format!("glrt-{}", "Zq9".repeat(7)),
            vec![40, 60],
        ),
    ];
    for (texte, secret, largeurs) in cas {
        for largeur in largeurs {
            let sortie = masquer_sortie(&coupe(&texte, largeur));
            aucune_fenetre(&sortie, &secret, 4);
        }
    }
    // Ce qui suit le blanc repasse par le chemin ordinaire.
    let sortie = masquer_sortie(&coupe(
        &format!("ts=2030-03-15T10:00:00Z lvl=debug caller=auth.go:42 api_key={cle} path=/v1"),
        80,
    ));
    assert_eq!(sortie[1], format!("{MASQUE} path=/v1"));
    // Faux positif assumé : la prose qui suit une ligne pleine masquée perd
    // son premier mot.
    let sortie = masquer_sortie(&lignes(&["{\"token\":\"ghs_Zq9Zq9", "Token saved to disk"]));
    // La chaîne ouverte (`"ghs_…`) prend toute la ligne suivante.
    assert_eq!(sortie[1], MASQUE);
    let sortie = masquer_sortie(&lignes(&[
        "export TOKEN=ghs_Zq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9",
        "Token saved to disk",
    ]));
    assert_eq!(sortie[1], format!("{MASQUE} saved to disk"));
}

#[test]
fn valeur_vide_au_bout_d_une_ligne_pleine() {
    // `api_key=` touche la fin de la ligne : la valeur est toute sur la
    // suivante.
    let cle = "Zq9".repeat(14)[..40].to_owned();
    let sortie = masquer_sortie(&lignes(&[
        "ts=2030-03-15T10:00:00Z lvl=debug api_key=",
        &format!("{cle} path=/v1"),
    ]));
    assert_eq!(sortie[1], format!("{MASQUE} path=/v1"), "{sortie:?}");
    // Coupée dans l'utilisateur de `curl -u` : la suite porte un `:`.
    let sortie = masquer_sortie(&lignes(&[
        &format!("{:<30}curl -u ali", "  812"),
        "ce:S3cretPassw0rd https://api.example.org",
    ]));
    aucune_fenetre(&sortie, "S3cretPassw0rd", 4);
    assert_eq!(sortie[1], format!("{MASQUE} https://api.example.org"));
}

#[test]
fn url_coupee_juste_apres_les_deux_points() {
    let ligne = format!("{:<30}git clone https://oauth2:", "");
    let sortie = masquer_sortie(&lignes(&[
        &ligne,
        "S3cretPassw0rdLong@forge.example.org/o/r.git",
    ]));
    assert!(
        sortie[0].ends_with(&format!("https://{MASQUE}")),
        "{sortie:?}"
    );
    assert_eq!(sortie[1], format!("{MASQUE}@forge.example.org/o/r.git"));
    // Un `hôte:` sans `@` ensuite reste lisible.
    let ligne = format!("{:<30}curl http://localhost:", "");
    let sortie = masquer_sortie(&lignes(&[&ligne, "8080/sante ok"]));
    assert_eq!(sortie[0], ligne);
}

#[test]
fn blocs_et_attente_d_url() {
    // Un bloc PEM juste après un fragment d'URL : ses lignes ne sont pas la
    // suite, et le `@` d'après ne remonte pas sur une ligne du bloc.
    let ligne = format!("{:<20}git clone https://alice:S3cretPa", "");
    let sortie = masquer_sortie(&lignes(&[
        &ligne,
        &pem("BEGIN", "RSA PRIVATE KEY"),
        "MIIEowIBAAKCAQEAvZq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9",
        &pem("END", "RSA PRIVATE KEY"),
        "ssw0rd@git.example.org",
    ]));
    assert!(sortie[1..4].iter().all(|l| l == MASQUE), "{sortie:?}");
    assert_eq!(sortie[4], "ssw0rd@git.example.org");
    // Une ligne vide dans un scalaire YAML referme l'attente comme toute
    // ligne qui n'est pas pleine : le `@` d'après ne vise pas la ligne vide.
    let ligne = format!("{:<10}password: |  # voir https://alice:S3cretPa", "");
    let sortie = masquer_sortie(&lignes(&[&ligne, "", "ssw0rd@git.example.org"]));
    assert_eq!(sortie[1], "");
    assert_eq!(sortie[2], "ssw0rd@git.example.org", "{sortie:?}");
    // Une ligne pleine d'un scalaire YAML secret que le terminal coupe : la
    // suite revient en colonne 0.
    let sortie = masquer_sortie(&lignes(&[
        "  password: |",
        &format!("    {}", "Zq9".repeat(14)),
        "Zq9Zq9Z",
        "  user: bob",
    ]));
    assert_eq!(sortie[2], MASQUE, "{sortie:?}");
    assert_eq!(sortie[3], "  user: bob");
}

#[test]
fn nom_de_secret_coupe() {
    // Le terminal coupe le nom (`api_ke` puis `y=…`) ou entre l'option et sa
    // valeur (`--token` puis ` glrt-…`) : la ligne se lit recollée à la fin
    // de la précédente.
    let cle = "Zq9".repeat(14)[..40].to_owned();
    let jeton = format!("glrt-{}", "Zq9".repeat(7));
    let logfmt = format!("ts=2030-03-15T10:00:00Z lvl=debug api_key={cle} path=/v1");
    let runner = format!(
        "gitlab-runner register --non-interactive --token {jeton} --url https://forge.example.org"
    );
    for (texte, secret, largeurs) in [(&logfmt, &cle, 40..=42), (&runner, &jeton, 42..=48)] {
        for largeur in largeurs {
            let sortie = masquer_sortie(&coupe(texte, largeur));
            aucune_fenetre(&sortie, secret, 4);
        }
    }
    let sortie = masquer_sortie(&coupe(&logfmt, 40));
    assert_eq!(sortie[0], "ts=2030-03-15T10:00:00Z lvl=debug api_ke");
    assert_eq!(sortie[1], format!("y={MASQUE}"));
    assert_eq!(sortie[2], format!("{MASQUE} path=/v1"));
}

#[test]
fn git_log_apres_une_ligne_pleine() {
    // `commit <empreinte>` fait 47 caractères : une ligne pleine, mais
    // `Author:` qui suit ouvre un champ, ce n'est pas la fin d'un nom coupé.
    let sortie = masquer_sortie(&lignes(&[
        &format!("commit {}", "7c3e64".repeat(7)[..40].to_owned()),
        "Author: Alice <a@example.org>",
    ]));
    assert_eq!(sortie[1], "Author: Alice <a@example.org>");
}

#[test]
fn bloc_de_cle_apres_une_ligne_pleine_masquee() {
    // Recollée à `DB_PASSWORD=`, la ligne d'ouverture du bloc deviendrait
    // `••••` : le bloc se lit sur la ligne brute, sans quoi toute la clé
    // passerait en clair.
    let avant = format!("{:<30}export DB_PASSWORD=", "");
    let sortie = masquer_sortie(&lignes(&[
        &avant,
        &pem("BEGIN", "OPENSSH PRIVATE KEY"),
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtz",
        "c2gtZWQyNTUxOQAAACCQ0mK1bZ9w2yYxkq",
        &pem("END", "OPENSSH PRIVATE KEY"),
        "apres",
    ]));
    assert!(sortie[1..5].iter().all(|l| l == MASQUE), "{sortie:?}");
    assert_eq!(sortie[5], "apres");
    let sortie = masquer_sortie(&lignes(&[
        &avant,
        "PuTTY-User-Key-File-3: ssh-ed25519",
        "Encryption: none",
        "Private-Lines: 1",
        "AAAAIBq9Zq9Zq9Zq9Zq9Zq9Zq9Zq9",
        "Private-MAC: 0123",
        "apres",
    ]));
    assert!(sortie[1..6].iter().all(|l| l == MASQUE), "{sortie:?}");
    assert_eq!(sortie[6], "apres");
}

#[test]
fn suite_qui_commence_par_un_symbole() {
    // La coupure tombe juste avant un symbole d'un mot de passe (`!`, `#`,
    // `$`, `%`, `&`, `*`, `@`, `^`) : le reste ne doit pas passer en clair.
    let reste = "!x#Y$z%W&v*U@t^S";
    for avant in [
        format!("{:<30}lvl=info api_key=S3cr", ""),
        format!("{:<30}  pa\u{73}sword: \"S3cr", ""),
        format!("{:<30}sshpass -p S3cr", ""),
        format!("{:<30}DB_PA\u{53}SWORD=S3cr", ""),
        format!("{:<30}mysql -uroot -p'S3cr", ""),
    ] {
        for debut in 0..reste.len() {
            let suite = format!("{} path=/v1", &reste[debut..]);
            let sortie = masquer_sortie(&lignes(&[&avant, &suite]));
            // Après une chaîne ouverte (`"S3cr`, `'S3cr`), toute la ligne
            // est dans la chaîne.
            let attendu = if avant.ends_with("\"S3cr") || avant.ends_with("p'S3cr") {
                MASQUE.to_owned()
            } else {
                format!("{MASQUE} path=/v1")
            };
            assert_eq!(sortie[1], attendu, "{avant:?} {sortie:?}");
        }
    }
}

#[test]
fn recollage_a_toute_la_ligne_d_avant() {
    // `mysqldump` est au début de la ligne d'avant : trois mots ne le voient
    // pas, et `-pS3cret` coupé après `-` ne se lit qu'avec lui.
    let avant = format!(
        "mysqldump --single-transaction --routines --databases base {:<5}-",
        ""
    );
    let sortie = masquer_sortie(&lignes(&[&avant, "pS3cretPassw0rd > base.sql"]));
    aucune_fenetre(&sortie, "S3cretPassw0rd", 4);
    assert!(sortie[1].ends_with(" > base.sql"), "{sortie:?}");
}

#[test]
fn le_recollage_ne_demasque_rien() {
    // Recollée à `--password`, la ligne `  password: hunter2` perdrait son
    // `password:` (pris pour la valeur de l'option) et `hunter2` resterait en
    // clair, alors que seule elle est masquée.
    let ligne = "  password: hunter2";
    let seule = masquer_sortie(&lignes(&[ligne]));
    for avant in [
        format!("{:<30}--password", "run"),
        format!("{:<30}--token", "run"),
        format!("{:<30}--password ", "run"),
    ] {
        let sortie = masquer_sortie(&lignes(&[&avant, ligne]));
        assert!(!sortie[1].contains("hunter2"), "{avant:?} {sortie:?}");
        assert!(seule[0].contains(MASQUE));
    }
}

/// Un générateur déterministe (xorshift) : le banc rejoue les mêmes mots de
/// passe à chaque passage, un échec se reproduit.
struct Alea(u64);

impl Alea {
    fn suivant(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Un mot de passe de 12 à 31 caractères ASCII imprimables, sans blanc.
    fn mot_de_passe(&mut self) -> String {
        let n = 12 + usize::try_from(self.suivant() % 20).unwrap_or(0);
        (0..n)
            .map(|_| char::from(b'!' + u8::try_from(self.suivant() % 94).unwrap_or(0)))
            .collect()
    }
}

/// Les fuites d'un mot de passe coupé : chaque morceau de 3 caractères ou
/// plus, de part et d'autre de la coupure, qui reste dans la ligne où il
/// est, sans figurer dans le gabarit lui-même.
fn fuites_a_la_coupure(gabarit: &str, mdp: &str) -> Vec<String> {
    let texte = gabarit.replace("{P}", mdp);
    let debut = gabarit.find("{P}").unwrap_or(0);
    let sans = gabarit.replace("{P}", "");
    let mut fuites = Vec::new();
    for coupe in 1..mdp.len() {
        // La ligne d'avant est pleine (40 colonnes au moins) : le terminal
        // l'a coupée là.
        let avant = format!("{:<40}{}", "", &texte[..debut + coupe]);
        let apres = &texte[debut + coupe..];
        let sortie = masquer_sortie(&lignes(&[&avant, apres]));
        let (debut_mdp, fin_mdp) = (&mdp[..coupe], &mdp[coupe..]);
        if debut_mdp.len() >= 3 && sortie[0].contains(debut_mdp) && !sans.contains(debut_mdp) {
            fuites.push(format!("{gabarit} | {mdp} | {coupe} : {:?}", sortie[0]));
        }
        if fin_mdp.len() >= 3 && sortie[1].contains(fin_mdp) && !sans.contains(fin_mdp) {
            fuites.push(format!("{gabarit} | {mdp} | {coupe} : {:?}", sortie[1]));
        }
    }
    fuites
}

#[test]
fn banc_des_coupures_aucun_mot_de_passe_ascii_ne_fuit() {
    // Un mot de passe ASCII complet, coupé par le terminal : la suite du
    // secret masque tout le premier mot, sans s'arrêter au premier fermant
    // (`"`, `)`, `;`…) qu'il contient.
    let gabarits = [
        "ts=2030-03-15T10:00:00Z lvl=debug caller=auth.go:42 api_key={P} path=/v1",
        "  password: {P}",
        "  db_password: {P}  # prod",
        "  813  sshpass -p {P} ssh root@srv",
        "DB_PASSWORD={P}",
        "export API_TOKEN={P} && make",
        "+ mysql -uroot -\u{70}{P} -h db.example.org -e 'select 1'",
    ];
    // Entre guillemets, le guillemet lui-même (et la barre oblique inverse
    // en YAML) s'échappe : ces gabarits tirent des mots de passe sans eux.
    let entre_guillemets = [
        ("  password: \"{P}\"", "\"\\"),
        ("DB_PASSWORD='{P}'", "'"),
        ("{\"token\":\"{P}\",\"expires_in\":300}", "\"\\"),
    ];
    let mut alea = Alea(0x9e37_79b9_7f4a_7c15);
    let mut fuites = Vec::new();
    let mut essais = 0;
    let tours = std::env::var("AVASH_BANC_COUPURES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(60);
    for _ in 0..tours {
        let mdp = alea.mot_de_passe();
        for gabarit in gabarits {
            essais += mdp.len() - 1;
            fuites.extend(fuites_a_la_coupure(gabarit, &mdp));
        }
        for (gabarit, interdits) in entre_guillemets {
            let mdp: String = mdp.chars().filter(|c| !interdits.contains(*c)).collect();
            essais += mdp.len() - 1;
            fuites.extend(fuites_a_la_coupure(gabarit, &mdp));
        }
    }
    assert!(
        fuites.is_empty(),
        "{} fuites sur {essais} coupures, dont : {:#?}",
        fuites.len(),
        &fuites[..fuites.len().min(8)]
    );
}

#[test]
fn en_tete_de_cle_coupe_entre_deux_lignes() {
    // `-----BEGIN OPENSSH PRIV` puis `ATE KEY-----` ouvre un bloc : sinon
    // toute la clé passerait en clair.
    let entete = pem("BEGIN", "OPENSSH PRIVATE KEY");
    let corps = format!("b3Blbn{}", "Nzc2gta2V5LXYx".repeat(4));
    for coupe in 1..entete.len() {
        let sortie = masquer_sortie(&lignes(&[
            "$ cat ~/.ssh/id_ed25519",
            &entete[..coupe],
            &entete[coupe..],
            &corps,
            &pem("END", "OPENSSH PRIVATE KEY"),
            "apres",
        ]));
        assert!(
            sortie[1..5].iter().all(|l| l == MASQUE),
            "{coupe} {sortie:?}"
        );
        assert_eq!(sortie[5], "apres", "{coupe} {sortie:?}");
    }
    let entete = "PuTTY-User-Key-File-3: ssh-ed25519";
    for coupe in 1..entete.len() {
        let sortie = masquer_sortie(&lignes(&[
            &entete[..coupe],
            &entete[coupe..],
            "Encryption: none",
            "Comment: poste",
            "Public-Lines: 2",
        ]));
        assert!(sortie.iter().all(|l| l == MASQUE), "{coupe} {sortie:?}");
    }
}

/// Une chaîne ouverte (guillemet jamais fermé)
/// sur une ligne de sortie se poursuit sur la ligne suivante, jusqu'au
/// guillemet qui la ferme : ligne d'historique coupée par le terminal après
/// un lanceur, mot de passe entre guillemets à espaces.
#[test]
fn une_chaine_ouverte_se_masque_jusqu_au_guillemet_fermant() {
    let f = "Qz7factice";
    let cas: [(&str, String, &str); 3] = [
        ("  42  ssh h 'mysql", format!(" -p{f}' && ls"), " && ls"),
        (
            "+ bash -c 'cd /srv && mysql -u root",
            format!(" -p{f} base'"),
            "",
        ),
        (
            "  pa\u{73}sword: \"correct ho",
            format!("rse {f} staple\" # prod"),
            " # prod",
        ),
    ];
    for (l1, l2, fin) in cas {
        let s = masquer_sortie(&lignes(&[l1, &l2, "apres"]));
        assert!(!s.join("\n").contains(f), "{s:?}");
        assert_eq!(s[1], format!("{MASQUE}{fin}"), "{s:?}");
        assert_eq!(s[2], "apres", "{s:?}");
    }
    // Sur plusieurs lignes, jusqu'au guillemet.
    let s = masquer_sortie(&lignes(&["  password: \"a b", "c d", "e\"", "apres"]));
    assert_eq!(s[1], MASQUE);
    // Le guillemet fermant compte dans le masque.
    assert_eq!(s[2], MASQUE);
    assert_eq!(s[3], "apres");
    // Une apostrophe de prose n'ouvre rien.
    let s = masquer_sortie(&lignes(&["it's fine", "next line"]));
    assert_eq!(s[1], "next line");
}

/// `--token -6…` coupé juste après `-6` : `-6` a l'allure d'une option, mais
/// la suite ne doit pas passer en clair.
#[test]
fn une_valeur_qui_commence_par_tiret_chiffre_n_est_pas_une_option() {
    let suite = format!("{}cret path=/v1", "Zq9".repeat(6));
    let s = masquer_sortie(&lignes(&[&format!("{:<30}--token -6", "run"), &suite]));
    assert!(!s.join("\n").contains("Zq9Zq9"), "{s:?}");
}

impl Alea {
    /// Un mot de passe de 12 à 31 caractères ASCII imprimables, **espace
    /// comprise** (une phrase de passe).
    fn phrase(&mut self) -> String {
        let n = 12 + usize::try_from(self.suivant() % 20).unwrap_or(0);
        (0..n)
            .map(|_| char::from(b' ' + u8::try_from(self.suivant() % 95).unwrap_or(0)))
            .collect()
    }
}

/// Les fuites d'une phrase de passe : chaque morceau de 3 caractères ou plus
/// entre deux espaces, de part et d'autre de la coupure ou sans coupure, qui
/// reste dans la sortie sans figurer dans le gabarit.
fn fuites_d_une_phrase(gabarit: &str, mdp: &str) -> usize {
    let texte = gabarit.replace("{P}", mdp);
    let debut = gabarit.find("{P}").unwrap_or(0);
    let sans = gabarit.replace("{P}", "");
    let fuit = |fragment: &str, ligne: &str| {
        fragment
            .split(' ')
            .any(|w| w.len() >= 3 && ligne.contains(w) && !sans.contains(w))
    };
    let mut n = 0;
    for coupe in 1..mdp.len() {
        let avant = format!("{:<40}{}", "", &texte[..debut + coupe]);
        let sortie = masquer_sortie(&lignes(&[&avant, &texte[debut + coupe..]]));
        n += usize::from(fuit(&mdp[..coupe], &sortie[0]));
        n += usize::from(fuit(&mdp[coupe..], &sortie[1]));
    }
    n + usize::from(fuit(mdp, &masquer_sortie(&lignes(&[&texte]))[0]))
}

#[test]
fn banc_des_phrases_de_passe_entre_guillemets_coupees() {
    // Une phrase de passe à espaces, entre guillemets, coupée par le
    // terminal (`password: "correct ho` puis `rse battery staple"`) : toute
    // la suite est masquée, pas seulement son premier mot.
    // Le guillemet lui-même (et la barre oblique inverse) sont exclus des
    // tirages : dans une valeur entre guillemets, ils s'échappent.
    let gabarits = [
        ("  password: \"{P}\"", "\"\\"),
        ("  db_password: \"{P}\"  # prod", "\"\\"),
        ("DB_PASSWORD='{P}'", "'"),
        ("export DB_PASS=\"{P}\" && make", "\"\\$`"),
        ("{\"password\":\"{P}\",\"user\":\"ada\"}", "\"\\"),
        ("+ mysql -uroot -\u{70}'{P}' -h db", "'"),
    ];
    let mut alea = Alea(0x1234_5678_9abc_def1);
    let tours = std::env::var("AVASH_BANC_PHRASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(40);
    let (mut fuites, mut essais) = (0, 0);
    for _ in 0..tours {
        let phrase = alea.phrase();
        for (gabarit, interdits) in gabarits {
            let mdp: String = phrase.chars().filter(|c| !interdits.contains(*c)).collect();
            let mdp = mdp.trim().to_owned();
            if mdp.len() < 4 {
                continue;
            }
            essais += mdp.len();
            fuites += fuites_d_une_phrase(gabarit, &mdp);
        }
    }
    eprintln!("banc des phrases : {fuites} fuites sur {essais} coupures");
    assert_eq!(fuites, 0, "{fuites} fuites sur {essais} coupures");
}

/// Le guillemet qui ferme une chaîne venue de la ligne d'avant n'est pas relu
/// comme une nouvelle ouverture, et une apostrophe de prose (`can't`, `it's`)
/// ne poursuit pas une chaîne sur la ligne suivante : sinon la commande qui
/// suit passerait en clair.
#[test]
fn une_apostrophe_de_prose_ne_poursuit_aucune_chaine() {
    let f = "Qz7factice";
    let premiere = "can't login, password: hunter2";
    for suite in [
        format!("Then it's time; mysql -p{f}"),
        format!("can't connect;mysql -p{f}"),
        format!("it's>mysql -p{f}"),
        format!("can't: PASS=a'b {f}'"),
    ] {
        let s = masquer_sortie(&lignes(&[premiere, &suite, "note: x", "y"]));
        assert!(!s.join("\n").contains(f), "{s:?}");
        assert!(!s[0].contains("hunter2"), "{s:?}");
        // La prose qui suit reste lisible (pas de masque reporté sur
        // 32 lignes).
        assert_eq!(s[2], "note: x", "{s:?}");
        assert_eq!(s[3], "y", "{s:?}");
    }
    // Après une chaîne fermée sur la ligne suivante, la lecture reprend
    // après le guillemet fermant.
    let s = masquer_sortie(&lignes(&[
        "  42  ssh h 'mysql",
        &format!(" -p{f}' ; mysql -p{f}"),
        "fin",
    ]));
    assert!(!s.join("\n").contains(f), "{s:?}");
    assert_eq!(s[2], "fin");
}

/// Une ligne qui commence par un guillemet orphelin, en sortie.
#[test]
fn un_guillemet_orphelin_en_sortie_ne_cache_pas_la_commande() {
    let f = "Qz7factice";
    for l in [
        format!("' && sshpass -p {f} ssh x"),
        format!("\" ; mysql -p{f}"),
        format!("…\"' && sshpass -p {f}"),
    ] {
        let s = masquer_sortie(&lignes(&[&l]));
        assert!(!s[0].contains(f), "{s:?}");
    }
}

/// Le veto de la prose ne vaut pas après un lanceur (`can't stop: ssh h
/// 'mysql -pAbcd` : l'apostrophe de `can't` est de la prose, celle de
/// `'mysql` ouvre bien une chaîne), et la poursuite tient quand le masque a
/// remplacé une valeur entre guillemets jamais fermée, sur une ligne courte.
#[test]
fn une_chaine_ouverte_apres_un_lanceur_ou_une_valeur_secrete_se_poursuit() {
    for (l1, l2, temoin) in [
        ("can't stop: ssh h 'mysql -pAbcd", "efgh' ", "efgh"),
        ("it's ok; bash -c 'mysql -pQz", "Yqwv' && ls", "Yqwv"),
        ("export PGPASSWORD=\"a b", "c d\"", "c d"),
        ("password: 'x y", "z9w8'", "z9w8"),
    ] {
        let s = masquer_sortie(&lignes(&[l1, l2, "fin"]));
        assert!(!s[1].contains(temoin), "{s:?}");
        assert!(s[1].starts_with(MASQUE), "{s:?}");
        assert_eq!(s[2], "fin", "{s:?}");
    }
}

/// Dans une chaîne d'un lanceur poursuivie sur la ligne suivante, `'\''`
/// reprend la chaîne au lieu de la fermer au premier `'`, sans quoi la
/// commande qui suit passerait en clair. Ligne courte comme ligne pleine.
#[test]
fn la_reprise_d_une_chaine_par_apostrophe_echappee_reste_dans_la_chaine() {
    let f = "Qz7factice";
    for l1 in [
        "  42  ssh h 'cd /x &&".to_owned(),
        format!("{:<40}ssh h 'cd /x &&", ""),
    ] {
        let l2 = format!("echo '\\''a'\\'' ; mysql -p{f}'");
        let s = masquer_sortie(&lignes(&[&l1, &l2, "fin"]));
        assert!(!s.join("\n").contains(f), "{s:?}");
        assert_eq!(s[2], "fin", "{s:?}");
    }
}

/// La poursuite se décide par la place du guillemet, pas en cherchant le
/// texte qui le suit dans la sortie : un premier morceau court (`"pass`,
/// `"a`) peut s'y retrouver ailleurs, et la suite d'une phrase de passe
/// passerait en clair.
#[test]
fn la_poursuite_se_decide_par_la_position_du_guillemet() {
    for l1 in [
        "pa\u{73}sword: \"pass",
        "  pa\u{73}sword: \"a",
        "api_token: \"a b",
    ] {
        let s = masquer_sortie(&lignes(&[l1, "  horse Qz7battery staple\"", "fin"]));
        assert!(!s[1].contains("Qz7battery"), "{l1:?} {s:?}");
        assert_eq!(s[2], "fin", "{s:?}");
    }
}

/// Le coût du masquage d'une ligne énorme reste linéaire (une ligne de 48 Kio
/// de `x b ` en coût quadratique prend plusieurs secondes). Banc ignoré, en
/// release :
/// `cargo test --release -p avash --lib banc_ligne_enorme -- --ignored --nocapture`.
#[test]
#[ignore = "banc : à lancer en release"]
fn banc_ligne_enorme() {
    for motif in [
        "x b ",
        "ab=c ",
        "mysql -p ",
        "'a' \"b\" ",
        "can't ",
        "\"k\":1,",
    ] {
        let ligne = motif.repeat(48 * 1024 / motif.len());
        let t = std::time::Instant::now();
        let s = masquer_sortie(&lignes(&[&ligne]));
        let duree = t.elapsed();
        eprintln!(
            "banc ligne énorme « {motif} » ({} octets) : {duree:?}",
            ligne.len()
        );
        assert_eq!(s.len(), 1);
        assert!(
            duree < std::time::Duration::from_millis(200),
            "{motif:?} {duree:?}"
        );
    }
    // Des mots tous différents : le segment grossit sans se répéter.
    let mut ligne = String::new();
    let mut i = 0u32;
    while ligne.len() < 48 * 1024 {
        let _ = std::fmt::Write::write_fmt(&mut ligne, format_args!("w{i} "));
        i += 1;
    }
    let t = std::time::Instant::now();
    let _ = masquer_sortie(&lignes(&[&ligne]));
    let duree = t.elapsed();
    eprintln!(
        "banc ligne énorme, mots distincts ({} octets) : {duree:?}",
        ligne.len()
    );
    assert!(duree < std::time::Duration::from_millis(200), "{duree:?}");
}

/// Dans une valeur entre apostrophes, une apostrophe échappée (`''` de YAML,
/// `'\''` et `'"'"'` du shell) n'est pas la fin de la valeur, qu'un lanceur
/// l'ouvre ou non (`password: 'don''t panic now'`).
#[test]
fn une_apostrophe_echappee_ne_ferme_pas_une_valeur_entre_apostrophes() {
    for l in [
        "password: 'don''t panic now'",
        "password: 'it''s a hidden phrase'",
        "export PASS='it'\\''s a hidden phrase'",
        "export PASS='it'\"'\"'s a hidden phrase'",
    ] {
        let s = un(l);
        for mot in ["panic", "hidden", "phrase"] {
            assert!(!s.contains(mot), "{l:?} → {s:?}");
        }
    }
    for (l1, l2) in [
        ("password: 'my pass", "phrase it''s hidden word'"),
        ("export PASS='my pass", "phrase it'\\''s hidden word'"),
    ] {
        let s = masquer_sortie(&lignes(&[l1, l2, "fin"]));
        assert!(!s[1].contains("hidden") && !s[1].contains("word"), "{s:?}");
        assert_eq!(s[2], "fin", "{s:?}");
    }
    // Ce qui reste lisible le reste.
    assert_eq!(un("password: 'ok'"), format!("password: '{MASQUE}'"));
    let s = un("password: 'a' 'b'");
    assert!(s.starts_with(&format!("password: '{MASQUE}'")), "{s:?}");
    assert_eq!(un("x: 'a' 'b'"), "x: 'a' 'b'");
}

/// Une ligne de JSON compact (un `:` tous les six octets) que le serveur
/// distant choisit : le masquage reste linéaire. Quatre fois plus long, au
/// plus quatre fois plus lent, à la marge près (quadratique, ce serait seize).
#[test]
fn une_ligne_de_json_compact_se_masque_en_temps_lineaire() {
    let duree = |octets: usize| {
        let ligne = "\"k\":1,".repeat(octets / 6);
        (0..3)
            .map(|_| {
                let t = std::time::Instant::now();
                let s = masquer_sortie(&lignes(&[&ligne]));
                assert_eq!(s.len(), 1);
                t.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    let court = duree(32 * 1024);
    let long = duree(128 * 1024);
    assert!(
        long < court * 10 + std::time::Duration::from_millis(50),
        "32 Kio : {court:?}, 128 Kio : {long:?}"
    );
}
