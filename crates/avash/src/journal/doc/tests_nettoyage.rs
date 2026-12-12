// Nettoyage des étapes par profil.

use super::modele::Etape;
use super::nettoyage::{nettoyer, Profil};

fn cmd(t: u64, c: &str, code: i32) -> Etape {
    Etape {
        t,
        machine: "srv".into(),
        commande: Some(c.into()),
        cwd: None,
        code: Some(code),
        sortie: Vec::new(),
        couleurs: Vec::new(),
        plein_ecran: false,
        repere: None,
        collage: false,
        retiree_secret: false,
    }
}

fn avec_sortie(mut e: Etape, n: usize) -> Etape {
    e.sortie = (1..=n).map(|i| format!("ligne {i}")).collect();
    e
}

fn commandes(v: &[Etape]) -> Vec<&str> {
    v.iter().filter_map(|e| e.commande.as_deref()).collect()
}

#[test]
fn faute_de_frappe_corrigee() {
    let e = [
        cmd(1, "sytemctl status nginx", 127),
        cmd(2, "systemctl status nginx", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(commandes(&n.etapes), ["systemctl status nginx"]);
    assert_eq!(n.problemes.len(), 0);
    assert_eq!(n.omises, 1);
}

#[test]
fn code_127_puis_meme_programme() {
    let e = [
        cmd(1, "sudo docker ps", 127),
        cmd(2, "apt install docker.io", 0),
        cmd(3, "env LANG=C docker images --all", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(
        commandes(&n.etapes),
        ["apt install docker.io", "env LANG=C docker images --all"]
    );
    assert_eq!(n.problemes.len(), 0);
}

#[test]
fn reprise_hors_des_trois_commandes_ne_compte_pas() {
    let e = [
        cmd(1, "sytemctl status nginx", 1),
        cmd(2, "uname -a", 0),
        cmd(3, "df -h /var/log", 0),
        cmd(4, "free -m total", 0),
        cmd(5, "systemctl status nginx", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(n.problemes.len(), 1);
    assert_eq!(n.etapes.len(), 4);
}

#[test]
fn doublons_consecutifs_au_meme_code() {
    let e = [
        cmd(1, "make", 0),
        cmd(2, "make", 0),
        cmd(3, "make", 2),
        cmd(4, "make", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(n.etapes.iter().map(|x| x.t).collect::<Vec<_>>(), [1, 4]);
    assert_eq!(n.omises, 2);
}

#[test]
fn echec_sans_reprise_va_dans_les_problemes_avec_cinq_lignes() {
    let e = [
        avec_sortie(cmd(1, "rsync -a /x /y", 23), 9),
        cmd(2, "uptime", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(commandes(&n.etapes), ["uptime"]);
    assert_eq!(n.problemes.len(), 1);
    assert_eq!(n.problemes[0].sortie.len(), 6);
    assert_eq!(n.problemes[0].sortie[0], "\u{1}… 4 lignes omises");
    assert_eq!(n.problemes[0].sortie[1], "ligne 5");
    assert_eq!(n.problemes[0].sortie[5], "ligne 9");
    assert_eq!(n.omises, 0);
}

#[test]
fn troncature_procedure_vingt_lignes() {
    let n = nettoyer(&[avec_sortie(cmd(1, "dmesg", 0), 25)], Profil::Procedure);
    let s = &n.etapes[0].sortie;
    assert_eq!(s.len(), 21);
    assert_eq!(s[19], "ligne 20");
    assert_eq!(s[20], "\u{1}… 5 lignes omises");
}

#[test]
fn troncature_compte_rendu_cinq_lignes() {
    let n = nettoyer(&[avec_sortie(cmd(1, "dmesg", 0), 8)], Profil::CompteRendu);
    let s = &n.etapes[0].sortie;
    assert_eq!(s.len(), 6);
    assert_eq!(s[5], "\u{1}… 3 lignes omises");
    let court = nettoyer(&[avec_sortie(cmd(1, "dmesg", 0), 5)], Profil::CompteRendu);
    assert_eq!(court.etapes[0].sortie.len(), 5);
}

#[test]
fn filtre_compte_rendu_retire_la_consultation_pure() {
    let e = [
        cmd(1, "ls -la", 0),
        cmd(2, "cd /etc", 0),
        cmd(3, "cat /etc/hosts", 0),
        cmd(4, "cat > a.conf", 0),
        cmd(5, "sudo less /var/log/syslog", 0),
        cmd(6, "htop", 0),
        cmd(7, "pwd", 0),
        cmd(8, "systemctl restart nginx", 0),
    ];
    let compte_rendu = nettoyer(&e, Profil::CompteRendu);
    assert_eq!(
        commandes(&compte_rendu.etapes),
        ["cat > a.conf", "systemctl restart nginx"]
    );
    let procedure = nettoyer(&e, Profil::Procedure);
    assert_eq!(procedure.etapes.len(), 8);
}

#[test]
fn l_audit_ne_retire_rien() {
    let mut secret = cmd(3, "mysql -pHUNTER2", 0);
    secret.retiree_secret = true;
    let e = [
        cmd(1, "sytemctl x", 127),
        cmd(2, "systemctl x", 0),
        secret,
        cmd(4, "ls", 0),
        cmd(5, "ls", 0),
        avec_sortie(cmd(6, "dmesg", 1), 30),
    ];
    let n = nettoyer(&e, Profil::Audit);
    assert_eq!(n.etapes, e);
    assert_eq!(n.problemes.len(), 0);
    assert_eq!(n.omises, 0);
    assert_eq!(n.etapes[5].sortie.len(), 30);
}

#[test]
fn une_etape_secrete_n_est_jamais_reprise() {
    let mut secret = cmd(1, "mysql -pHUNTER2", 1);
    secret.retiree_secret = true;
    let mut ok = cmd(2, "ls", 0);
    ok.retiree_secret = true;
    for p in [Profil::Procedure, Profil::CompteRendu] {
        let n = nettoyer(&[secret.clone(), ok.clone(), cmd(3, "uptime", 0)], p);
        assert_eq!(commandes(&n.etapes), ["uptime"]);
        assert_eq!(n.problemes.len(), 0);
    }
}

#[test]
fn les_reperes_sont_toujours_gardes() {
    let mut repere = cmd(2, "", 0);
    repere.commande = None;
    repere.code = None;
    repere.repere = Some("Installation".into());
    let n = nettoyer(
        &[cmd(1, "make", 0), repere, cmd(3, "make", 0)],
        Profil::CompteRendu,
    );
    assert_eq!(n.etapes.len(), 3);
    assert_eq!(n.etapes[1].repere.as_deref(), Some("Installation"));
}

#[test]
fn les_commandes_composees_ne_sont_pas_de_la_consultation() {
    let e = [
        cmd(1, "cd /x && make", 0),
        cmd(2, "ls > f", 0),
        cmd(3, "ls; rm -rf build", 0),
        cmd(4, "cat f | sh", 0),
        cmd(5, "ls $(pwd)", 0),
        cmd(6, "ls", 0),
    ];
    let n = nettoyer(&e, Profil::CompteRendu);
    assert_eq!(n.etapes.len(), 5);
    assert_eq!(n.omises, 1);
}

#[test]
fn une_commande_en_arriere_plan_ou_sur_deux_lignes_n_est_pas_de_la_consultation() {
    // `&` seul et le saut de ligne enchaînent une autre commande, que le compte
    // rendu aurait retirée avec la consultation qui la précède.
    let e = [
        cmd(1, "cat f & rm -rf build", 0),
        cmd(2, "ls\nrm -rf build", 0),
        cmd(3, "ls\r\nsystemctl restart nginx", 0),
        cmd(4, "ls", 0),
    ];
    let n = nettoyer(&e, Profil::CompteRendu);
    assert_eq!(
        commandes(&n.etapes),
        [
            "cat f & rm -rf build",
            "ls\nrm -rf build",
            "ls\r\nsystemctl restart nginx"
        ]
    );
    assert_eq!(n.omises, 1);
}

#[test]
fn deux_machines_ne_fusionnent_pas_et_ne_se_reprennent_pas() {
    let mut b = cmd(2, "make", 0);
    b.machine = "autre".into();
    let n = nettoyer(&[cmd(1, "make", 0), b.clone()], Profil::Procedure);
    assert_eq!(n.etapes.len(), 2);
    let mut b2 = cmd(2, "systemctl status x", 0);
    b2.machine = "autre".into();
    let n = nettoyer(&[cmd(1, "systemctl status x", 1), b2], Profil::Procedure);
    assert_eq!(n.problemes.len(), 1);
    assert_eq!(n.etapes.len(), 1);
}

#[test]
fn sans_127_le_meme_programme_ne_suffit_pas() {
    let e = [
        cmd(1, "rsync -a /source/un /dest/un", 23),
        cmd(2, "rsync --delete --dry-run /autre/chemin /ailleurs", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(n.problemes.len(), 1);
    let e = [
        cmd(1, "rsync -a /source/un /dest/un", 127),
        cmd(2, "rsync --delete --dry-run /autre/chemin /ailleurs", 0),
    ];
    let n = nettoyer(&e, Profil::Procedure);
    assert_eq!(n.problemes.len(), 0);
}

#[test]
fn une_etape_secrete_coupe_les_doublons() {
    let mut secret = cmd(2, "mysql -pHUNTER2", 0);
    secret.retiree_secret = true;
    let n = nettoyer(
        &[cmd(1, "make", 0), secret, cmd(3, "make", 0)],
        Profil::Procedure,
    );
    assert_eq!(n.etapes.len(), 2);
}

/// Un échec suivi d'une commande voisine qui vise autre chose (un chiffre
/// change : `app1` puis `app2`, une autre adresse) ou qui échoue aussi n'est
/// pas repris : il reste dans les problèmes.
#[test]
fn un_echec_sur_une_autre_cible_reste_un_probleme() {
    for (echec, suivante, code) in [
        ("systemctl restart app1", "systemctl restart app2", 0),
        ("ping -c1 10.0.0.1", "ping -c1 10.0.0.2", 0),
        ("sytemctl status nginx", "systemctl status nginx", 1),
    ] {
        let e = [cmd(1, echec, 1), cmd(2, suivante, code)];
        let n = nettoyer(&e, Profil::Procedure);
        assert!(
            commandes(&n.problemes).contains(&echec),
            "{echec} puis {suivante} : {:?}",
            commandes(&n.problemes)
        );
    }
}
