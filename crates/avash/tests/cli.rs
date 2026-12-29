//! L'outil en ligne de commande `avash`, exercé comme un utilisateur le ferait.
//!
//! On lance le vrai binaire, dans un répertoire personnel isolé par
//! `AVASH_HOME`.

// L'aide `bac` déroule son décor par `unwrap`, que `allow-unwrap-in-tests` ne
// couvre pas hors d'une fonction `#[test]`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

fn bac(nom: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("avash-cli-{}-{nom}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join(".ssh")).unwrap();
    d
}

fn avash(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_avash"))
        .args(args)
        .env("AVASH_HOME", home)
        .env("HOME", home)
        .output()
        .expect("lancement du binaire")
}

#[test]
fn list_affiche_les_hotes_du_config() {
    let home = bac("liste");
    std::fs::write(
        home.join(".ssh/config"),
        "Host prod\n  HostName 10.0.0.1\n  User alice\n  Port 2222\n\nHost saut\n  HostName 10.0.0.2\n  ProxyJump prod\n",
    )
    .unwrap();
    let sortie = avash(&home, &["list"]);
    assert!(sortie.status.success());
    let texte = String::from_utf8_lossy(&sortie.stdout);
    assert!(texte.contains("2 hôtes"), "{texte}");
    assert!(texte.contains("alice@10.0.0.1:2222"), "{texte}");
    assert!(
        texte.contains("(via prod)"),
        "le rebond doit être visible : {texte}"
    );
    // Sans sous-commande, `list` est le défaut.
    let defaut = avash(&home, &[]);
    assert_eq!(defaut.stdout, sortie.stdout);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn sans_config_lisible_le_code_de_sortie_est_1_et_le_conseil_donne() {
    let home = bac("vide");
    let sortie = avash(&home, &["list"]);
    assert_eq!(sortie.status.code(), Some(1));
    let err = String::from_utf8_lossy(&sortie.stderr);
    assert!(err.contains("~/.ssh/config"), "{err}");
    let _ = std::fs::remove_dir_all(&home);
}

/// `parse_ssh_config` rend une liste vide pour un fichier absent. `avash list` garde
/// son conseil et son code 1 dans ce cas (test ci-dessus), et un fichier
/// présent mais illisible (ici un répertoire à sa place) sort aussi en 1, avec
/// le détail de l'erreur.
#[test]
fn un_config_illisible_sort_en_1_avec_le_detail() {
    let home = bac("illisible");
    std::fs::create_dir_all(home.join(".ssh/config")).unwrap();
    let sortie = avash(&home, &["list"]);
    assert_eq!(sortie.status.code(), Some(1));
    let err = String::from_utf8_lossy(&sortie.stderr);
    assert!(err.contains("Détail"), "{err}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn une_commande_inconnue_sort_en_2() {
    let home = bac("inconnue");
    let sortie = avash(&home, &["bidule"]);
    assert_eq!(sortie.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&sortie.stderr).contains("Commande inconnue"));
    // `connect` n'existe pas : c'est une commande inconnue comme une autre,
    // en accord avec l'usage documenté (`list|run`).
    let connect = avash(&home, &["connect", "prod"]);
    assert_eq!(connect.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&connect.stderr).contains("Commande inconnue"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn run_exige_un_alias_et_une_commande() {
    let home = bac("run");
    // HostName non résoluble (.invalid, RFC 6761) : si le refus de la commande
    // vide cédait, l'échec viendrait du réseau et non du message d'usage, ce
    // que le test voit.
    std::fs::write(
        home.join(".ssh/config"),
        "Host prod\n  HostName avash-inexistant.invalid\n",
    )
    .unwrap();
    let sans_alias = avash(&home, &["run"]);
    assert!(!sans_alias.status.success());
    assert!(String::from_utf8_lossy(&sans_alias.stderr).contains("Usage"));
    // `args.get(3..)` rend `Some(&[])` : sans garde-fou, `avash run prod`
    // exécuterait une commande vide. On exige le message « Usage », pas un
    // simple échec, qu'une tentative de connexion donnerait aussi.
    let sans_commande = avash(&home, &["run", "prod"]);
    assert!(!sans_commande.status.success());
    assert!(
        String::from_utf8_lossy(&sans_commande.stderr).contains("Usage"),
        "{}",
        String::from_utf8_lossy(&sans_commande.stderr)
    );
    // Une commande faite uniquement d'arguments vides ou d'espaces est traitée
    // comme absente : `avash run prod ""` ne doit pas non plus exécuter `""`.
    let commande_vide = avash(&home, &["run", "prod", "   "]);
    assert!(!commande_vide.status.success());
    assert!(
        String::from_utf8_lossy(&commande_vide.stderr).contains("Usage"),
        "{}",
        String::from_utf8_lossy(&commande_vide.stderr)
    );
    let alias_inconnu = avash(&home, &["run", "absent", "true"]);
    assert!(!alias_inconnu.status.success());
    assert!(String::from_utf8_lossy(&alias_inconnu.stderr).contains("introuvable"));
    let _ = std::fs::remove_dir_all(&home);
}

/// Un écouteur local qui tient le compte des connexions reçues, sans rien
/// dire : c'est l'adresse qu'une connexion directe viserait à tort.
fn ecouteur_temoin() -> (std::net::TcpListener, u16) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

/// Un essai qui réserve des ports les tient seul : le système peut redonner à
/// un écouteur le numéro qu'un autre essai vient de noter comme fermé.
static PORTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ports_a_soi() -> std::sync::MutexGuard<'static, ()> {
    PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Un port local sur lequel rien n'écoute : la connexion y est refusée.
fn port_ferme() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn avash_borne(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_avash"))
        .args(args)
        .env("AVASH_HOME", home)
        .env("HOME", home)
        .env("AVASH_SSH_DELAI", "3")
        .env("SSH_AUTH_SOCK", home.join("aucun-agent.sock"))
        .output()
        .expect("lancement du binaire")
}

/// `avash run` passe par le rebond déclaré (`ProxyJump`), comme `ssh` : si le
/// rebond est injoignable, l'échec le nomme, et rien n'arrive en direct à
/// l'adresse de la cible.
#[test]
fn run_passe_par_le_rebond_declare() {
    let _ports = ports_a_soi();
    let home = bac("rebond");
    let (temoin, port_cible) = ecouteur_temoin();
    std::fs::write(
        home.join(".ssh/config"),
        format!(
            "Host saut\n  HostName 127.0.0.1\n  Port {port_cible}\n  ProxyJump rebond\n\n\
             Host rebond\n  HostName 127.0.0.1\n  Port {}\n",
            port_ferme()
        ),
    )
    .unwrap();
    let sortie = avash_borne(&home, &["run", "saut", "true"]);
    assert!(!sortie.status.success());
    assert!(
        temoin.accept().is_err(),
        "avash run a joint la cible en direct, sans passer par le rebond"
    );
    let err = String::from_utf8_lossy(&sortie.stderr);
    assert!(err.contains("rebond") || err.contains("Rebond"), "{err}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Une cible sous `ProxyCommand` est refusée en le disant : Avash ne lance pas
/// de commande mandataire, et la joindre en direct serait une autre route.
#[test]
fn run_refuse_une_cible_sous_proxycommand() {
    let _ports = ports_a_soi();
    let home = bac("proxycommand");
    let (temoin, port_cible) = ecouteur_temoin();
    std::fs::write(
        home.join(".ssh/config"),
        format!(
            "Host interne\n  HostName 127.0.0.1\n  Port {port_cible}\n  \
             ProxyCommand ssh -W %h:%p bastion\n"
        ),
    )
    .unwrap();
    let sortie = avash_borne(&home, &["run", "interne", "true"]);
    assert!(!sortie.status.success());
    assert!(temoin.accept().is_err(), "connexion directe à la cible");
    let err = String::from_utf8_lossy(&sortie.stderr);
    assert!(err.contains("ProxyCommand"), "{err}");
    let _ = std::fs::remove_dir_all(&home);
}
