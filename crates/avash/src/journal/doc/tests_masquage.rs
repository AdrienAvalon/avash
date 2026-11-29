// Masquage des sorties (phase 2, tâche 4). Les faux jetons sont construits
// par concaténation : GitGuardian lit les sources, pas les exécutions.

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
    assert_eq!(un("db_pwd = abc def"), format!("db_pwd = {MASQUE} def"));
    assert_eq!(
        un("API_URL=https://exemple.fr"),
        format!("API_URL={MASQUE}")
    );
}

#[test]
fn pwd_est_le_repertoire() {
    assert_eq!(un("PWD=/home/avalon"), "PWD=/home/avalon");
    assert_eq!(un("OLDPWD=/tmp"), "OLDPWD=/tmp");
}

#[test]
fn deux_points_yaml_et_json() {
    assert_eq!(un("password: hunter2"), format!("password: {MASQUE}"));
    assert_eq!(
        un("  \"api_token\": \"abc\","),
        format!("  \"api_token\": \"{MASQUE}\",")
    );
    assert_eq!(un("Key: v2"), "Key: v2");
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
    assert_eq!(un("ghp_court"), "ghp_court");
    assert_eq!(
        un("task-manager-service-running-fine"),
        "task-manager-service-running-fine"
    );
    assert_eq!(un("sk-court"), "sk-court");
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
    assert_eq!(
        un("remote https://alice\u{3a}s3cr3t@git.exemple.fr/a/b.git"),
        format!("remote https://{MASQUE}@git.exemple.fr/a/b.git")
    );
    let jeton = format!("ghp_{}", "x".repeat(36));
    assert_eq!(
        un(&format!("https://{jeton}@github.com/o/r")),
        format!("https://{MASQUE}@github.com/o/r")
    );
    assert_eq!(un("ssh://git@github.com/o/r"), "ssh://git@github.com/o/r");
    assert_eq!(un("https://exemple.fr/a@b"), "https://exemple.fr/a@b");
}

#[test]
fn commande_rejouee_par_history() {
    assert_eq!(
        un("  412  mysql -u root -phunter2 base"),
        format!("  412  mysql -u root -p{MASQUE} base")
    );
    assert_eq!(
        un("  7  curl -H 'Authorization: Bearer abc' https://x.fr"),
        // En-tête : tout le reste de la ligne part, la guillemet fermante
        // comprise (fermé par défaut, on ne sait pas où la valeur finit).
        format!("  7  curl -H 'Authorization: Bearer {MASQUE}")
    );
}

#[test]
fn lignes_anodines_intactes() {
    for l in [
        "drwxr-xr-x 2 root root 4096 Nov 28 12:00 .ssh",
        "total 48",
        "Last login: Sat Nov 28 10:30:15 2026 from 10.0.0.2",
        "caractères accentués : été, 日本語, ••",
        "",
        "PATH=/usr/bin:/bin",
        "HOME=/root",
        "https://exemple.fr/page?x=1",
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
