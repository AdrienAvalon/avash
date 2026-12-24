//! Tests d'intégration avash : serveur SSH+SFTP embarqué (russh server),
//! vrai client avash dessus. Valide connect/auth/exec/PTY/SFTP bout-en-bout.
//!
//! Le serveur vit dans `avash::testutil::serveur_ssh` (fonctionnalité
//! `outils-de-test`, posée par l'auto-dépendance de développement du crate),
//! partagé avec les tests d'`avash-ui`.

// Les aides de ce fichier (hors `#[test]`) déroulent leur décor par `unwrap`,
// ce que `allow-unwrap-in-tests` ne couvre pas : un décor qui échoue doit
// faire échouer le test sur place.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use avash::testutil::serveur_ssh::*;
use russh::keys::PrivateKey;
use std::sync::Arc;

/// Huit fils demandent la clé en même temps : un seul chemin, une clé
/// lisible, jamais un fichier en cours d'écriture.
#[test]
fn la_cle_de_test_est_generee_une_fois_meme_en_parallele() {
    // Lancer les huit fils AVANT d'en joindre aucun : un `.map(spawn).map(join)`
    // paresseux joindrait chaque fil avant de lancer le suivant.
    let fils: Vec<_> = (0..8).map(|_| std::thread::spawn(temp_key_path)).collect();
    let chemins: Vec<_> = fils.into_iter().map(|h| h.join().unwrap()).collect();
    assert!(
        chemins.iter().all(|c| c == &chemins[0]),
        "chemins : {chemins:?}"
    );
    let pem = std::fs::read_to_string(&chemins[0]).unwrap();
    assert!(
        russh::keys::decode_secret_key(&pem, None).is_ok(),
        "la clé de test doit se relire"
    );
}

/// `HOME` n'est posé qu'une fois, et toujours sur la même valeur.
///
/// `set_var` porte sur tout le processus : l'appeler depuis chaque test (ils
/// s'exécutent en parallèle) est une mutation concurrente, même quand la
/// valeur ne change pas. Le crate a un verrou pour cela (`testutil`), mais un
/// garde ne se tient pas à travers un `.await` ; poser la variable une seule
/// fois, avant tout test, règle la question sans verrou.
static HOME_POSE: std::sync::LazyLock<()> = std::sync::LazyLock::new(|| {
    let home = virtual_home();
    // Par l'unique écrivain de l'environnement des tests, sous son verrou.
    let verrou = avash::testutil::verrou_environnement();
    avash::testutil::poser_variable(&verrou, "HOME", Some(home.as_os_str()));
    avash::testutil::poser_variable(&verrou, "AVASH_HOME", Some(home.as_os_str()));
    // Aucun agent SSH joignable pendant les tests : `ouvrir_agent_local` rend
    // alors None, et la garde d'agent, quand le drapeau est levé, refuse en
    // `ConnectFailed`, verdict déterministe qui ne dépend d'aucun agent local.
    // Posé ici une seule fois, pour ne pas muter l'environnement depuis un
    // test parallèle (cf. `un_canal_d_agent_hors_commande...`).
    avash::testutil::poser_variable(
        &verrou,
        "SSH_AUTH_SOCK",
        Some(home.join("agent-inexistant.sock").as_os_str()),
    );
});

fn test_auth() -> avash::ssh::ClientAuth {
    std::sync::LazyLock::force(&HOME_POSE);
    avash::ssh::ClientAuth {
        user: "testuser".into(),
        key_path: Some(temp_key_path()),
        password: None,
        regles: avash::ssh::ReglesSsh::default(),
    }
}

/// Attend que les compteurs d'un tunnel atteignent l'état visé.
///
/// Un délai fixe ne suffit pas sous charge : on attend un état, avec une
/// échéance, et le message d'échec dit ce qu'on attendait.
async fn attendre_compteurs(
    tunnel: &avash::tunnel::Tunnel,
    vise: impl Fn(&avash::tunnel::TunnelSnapshot) -> bool,
    quoi: &str,
) -> avash::tunnel::TunnelSnapshot {
    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let snap = tunnel.snapshot();
        if vise(&snap) {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < echeance,
            "compteurs jamais arrivés à l'état attendu ({quoi}) : {snap:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

// ---------- Les tests ----------

#[tokio::test]
async fn connect_exec_roundtrip() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");
    let (stdout, code) = session.run("uname -a").await.unwrap();
    assert_eq!(code, 0);
    assert!(
        stdout.contains("CMD:uname -a"),
        "stdout inattendu : {stdout}"
    );
    assert!(stdout.contains("stderr-ok"), "stderr manquant : {stdout}");
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn exec_rapporte_le_code_de_sortie() {
    // exit-status arrive APRÈS l'EOF : `run()` ne doit pas s'arrêter sur Eof,
    // sans quoi le code serait toujours 0. Vérifié sur un code non nul.
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion echouee");
    let (_out, code) = session.run("sh -c exit 42").await.unwrap();
    assert_eq!(code, 42, "le code de sortie non nul doit remonter");

    let (_out, zero) = session.run("true").await.unwrap();
    assert_eq!(zero, 0);
    session.disconnect().await.unwrap();
}

/// Attend que le serveur signale `CHANNEL_CLOSE`, avec une échéance : sinon le
/// test rougirait par un `assert` clair plutôt que de pendre.
async fn attendre_close(etat: &EtatInondation, quoi: &str) {
    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
    while !etat.close_recu.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(
            tokio::time::Instant::now() < echeance,
            "le canal n'a pas été fermé ({quoi}) : CHANNEL_CLOSE jamais reçu par le serveur"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// Le flux doit s'être tari : on laisse d'abord la dernière itération en vol se
/// poser, puis on vérifie que le compteur d'octets servis ne bouge plus.
async fn affirmer_flux_tari(etat: &EtatInondation) {
    use std::sync::atomic::Ordering;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let avant = etat.octets.load(Ordering::SeqCst);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let apres = etat.octets.load(Ordering::SeqCst);
    assert_eq!(
        avant, apres,
        "le serveur inonde encore après la fermeture du canal ({avant} -> {apres} octets)"
    );
}

/// `russh::Channel` n'envoie pas de `CHANNEL_CLOSE` à sa chute et le client
/// réalimente la fenêtre : au plafond de 1 Mio, `run` doit fermer le canal, sans
/// quoi un `cat /dev/zero` inonderait la session jusqu'à sa fin. On vérifie la
/// fermeture, le tarissement du flux et que la session reste utilisable.
#[tokio::test]
async fn le_plafond_de_sortie_ferme_le_canal() {
    let (port, etat) = spawn_test_sshd_inondation().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");

    // Ce serveur inonde sans fin : la purge bornée n'obtient pas de code, qui
    // reste inconnu (`None`), et `run`, qui exige un code, rend une erreur
    // plutôt qu'un 0 jamais confirmé par le serveur.
    let detail = session.run_detaille("INONDE").await.unwrap();
    assert!(detail.tronquee);
    assert_eq!(detail.code, None, "jamais un code supposé");
    assert_eq!(detail.texte.len(), 1024 * 1024, "le premier Mio est gardé");
    attendre_close(&etat, "plafond").await;
    affirmer_flux_tari(&etat).await;

    // La même session reste utilisable après la fermeture du canal inondé.
    let (ok, code) = session.run("echo ok").await.unwrap();
    assert_eq!(code, 0);
    assert!(ok.contains("CMD:echo ok"), "session inutilisable : {ok}");
    session.disconnect().await.unwrap();
}

/// Une sortie de plus de 1 Mio n'est pas une erreur qui perd tout : le premier
/// Mio est gardé et marqué tronqué, et la suite est lue sans être gardée
/// jusqu'au vrai code de sortie, ici 7.
#[tokio::test]
async fn une_sortie_trop_longue_garde_son_debut_et_son_vrai_code() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    let detail = session.run_detaille("DEBORDE_PUIS_SORT").await.unwrap();
    assert!(detail.tronquee);
    assert_eq!(detail.code, Some(7), "le vrai code, lu après la purge");
    assert_eq!(detail.texte.len(), 1024 * 1024);
    let (texte, code) = session.run("DEBORDE_PUIS_SORT").await.unwrap();
    assert_eq!(code, 7);
    assert!(texte.ends_with("[sortie tronquée : seul le premier Mio est gardé]\n"));
    let (texte, code) = session
        .run_avec_agent("DEBORDE_PUIS_SORT", None)
        .await
        .unwrap();
    assert_eq!(code, 7, "run_avec_agent obtient aussi le vrai code");
    assert!(texte.contains("sortie tronquée"));
    session.disconnect().await.unwrap();
}

/// Jumeau du précédent pour `run_avec_agent`, seul chemin de la copie directe
/// (scp lancé chez la source) : un scp bavard au-delà du plafond ne doit pas
/// être annoncé réussi sans que son statut ait été lu.
#[tokio::test]
async fn run_avec_agent_au_plafond_ne_rend_pas_de_code_de_sortie() {
    let (port, etat) = spawn_test_sshd_inondation().await;
    let auth = test_auth();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");
    let issue = session.run_avec_agent("INONDE", None).await;
    let Err(e) = issue else {
        panic!("une sortie plafonnée ne doit pas rendre de code de sortie : {issue:?}")
    };
    let e = e.to_string();
    assert!(
        e.contains("plafond de 1 Mio") && e.contains("code de sortie inconnu"),
        "{e}"
    );
    attendre_close(&etat, "plafond de run_avec_agent").await;
    affirmer_flux_tari(&etat).await;
    session.disconnect().await.unwrap();
}

/// Un `timeout` posé par-dessus `run` lâcherait le canal sans le fermer, et un
/// serveur lent (jamais au plafond) inonderait la session de l'onglet.
/// `run_borne` ferme le canal à l'échéance : on vérifie l'erreur, la réception
/// de `CHANNEL_CLOSE`, le tarissement du flux et que la session reste utilisable.
#[tokio::test]
async fn la_sonde_d_os_ferme_son_canal_a_l_echeance() {
    let (port, etat) = spawn_test_sshd_inondation().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");

    // Débit lent : le plafond n'est jamais atteint, seule l'échéance tranche.
    let probe = session
        .run_borne("GOUTTE", std::time::Duration::from_millis(300))
        .await;
    assert!(
        probe.is_err(),
        "la sonde bornée aurait dû rendre une erreur d'échéance : {probe:?}"
    );

    attendre_close(&etat, "échéance").await;
    affirmer_flux_tari(&etat).await;

    let (ok, code) = session.run("echo ok").await.unwrap();
    assert_eq!(code, 0);
    assert!(ok.contains("CMD:echo ok"), "session inutilisable : {ok}");
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn pty_write_and_resize_roundtrip() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");

    let mut pty = session.open_pty(80, 24, "xterm-256color").await.unwrap();

    // Le banner PTY doit arriver
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), pty.out_rx.recv())
        .await
        .expect("timeout banner PTY")
        .expect("canal fermé");
    let banner = String::from_utf8_lossy(&first);
    assert!(
        banner.contains("PTY(xterm-256color 80x24)"),
        "banner : {banner}"
    );

    // Écrire au stdin doit revenir en ECHO:
    pty.in_tx.send(b"bonjour\r".to_vec()).await.unwrap();
    let echoed = tokio::time::timeout(std::time::Duration::from_secs(5), pty.out_rx.recv())
        .await
        .expect("timeout echo")
        .expect("canal fermé");
    let echo = String::from_utf8_lossy(&echoed);
    assert!(echo.contains("ECHO:bonjour"), "echo : {echo}");

    // Resize doit déclencher RESIZED:w×h
    pty.resize_tx.send((120, 40)).await.unwrap();
    let resized = tokio::time::timeout(std::time::Duration::from_secs(5), pty.out_rx.recv())
        .await
        .expect("timeout resize")
        .expect("canal fermé");
    let r = String::from_utf8_lossy(&resized);
    assert!(r.contains("RESIZED:120x40"), "resize : {r}");

    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn sftp_list_download_upload() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");
    let sftp = avash::sftp::SftpHandle::open(session)
        .await
        .expect("SFTP open");

    // list
    let entries = sftp.list("/").await.unwrap();
    assert!(
        entries.iter().any(|e| e.name == "rapport.md"),
        "entries : {entries:?}"
    );

    // download → fichier local temporaire
    let local = std::env::temp_dir().join(format!("avash-dl-{}.txt", std::process::id()));
    let n = sftp.download("/rapport.md", &local).await.unwrap();
    assert!(n > 0);
    let content = std::fs::read_to_string(&local).unwrap();
    assert_eq!(content, "CONTENU-FICHIER-TEST");

    // upload (le serveur factice accepte tout write)
    let up = std::env::temp_dir().join(format!("avash-up-{}.txt", std::process::id()));
    let payload: &[u8] = b"donnees-locales";
    std::fs::write(&up, payload).unwrap();
    let n = sftp.upload(&up, "/envoye.txt").await.unwrap();
    // Compare à la taille du contenu : une constante en dur dériverait dès
    // qu'on y touche.
    assert_eq!(n as usize, payload.len());

    sftp.close().await.unwrap();
}

/// Le panneau SFTP d'un onglet ouvre un canal sur la session du terminal, pas
/// une seconde connexion : le serveur ne doit voir qu'une session, et le
/// terminal doit rester utilisable pendant que le panneau travaille.
#[tokio::test]
async fn sftp_sur_la_session_du_terminal_ne_rouvre_pas_de_connexion() {
    use std::sync::atomic::Ordering;
    let (port, connexions) = spawn_test_sshd_compte().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion échouée");
    let mut pty = session.open_pty(80, 24, "xterm").await.expect("PTY");
    let _ = pty.out_rx.recv().await.expect("bannière du PTY");

    let sftp = avash::sftp::SftpHandle::open_on(&mut session)
        .await
        .expect("SFTP sur la session existante");
    let entries = sftp.list("/").await.unwrap();
    assert!(
        entries.iter().any(|e| e.name == "rapport.md"),
        "{entries:?}"
    );

    // Le terminal vit toujours sur la même session : l'écho du serveur revient.
    pty.in_tx.send(b"ping\n".to_vec()).await.unwrap();
    let echo = tokio::time::timeout(std::time::Duration::from_secs(5), pty.out_rx.recv())
        .await
        .expect("le PTY n'a plus répondu après l'ouverture du SFTP")
        .expect("PTY fermé");
    assert_ne!(echo, [] as [u8; 0]);

    assert_eq!(
        connexions.load(Ordering::SeqCst),
        1,
        "le serveur a vu plus d'une connexion pour un seul onglet"
    );
    sftp.close().await.unwrap();
    // La session mère n'est pas emportée par la fermeture du canal SFTP.
    let (out, code) = session.run("echo encore").await.unwrap();
    assert_eq!(code, 0, "{out}");
}

/// Une clé d'hôte qui CHANGE doit faire échouer la connexion.
///
/// C'est le scénario d'interception (MITM) : l'hôte est déjà connu, mais la clé
/// présentée ne correspond plus. OpenSSH refuse et affiche
/// REMOTE HOST IDENTIFICATION HAS CHANGED ; avash doit faire de même, sans
/// confondre « hôte inconnu » et « clé changée » ni réapprendre la clé.
#[tokio::test]
async fn changed_host_key_is_refused() {
    let port = spawn_test_sshd().await;
    let auth = test_auth(); // positionne HOME sur le home virtuel

    // On inscrit volontairement une cle qui n'est PAS celle du serveur.
    let decoy = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let decoy_pub = decoy.public_key().clone();
    // On vise EXPLICITEMENT le fichier que le code consultera. La résolution
    // implicite de russh passe par `std::env::home_dir()`, qui sous Windows
    // consulte `USERPROFILE` et ignore notre home de test : le leurre
    // atterrirait ailleurs et la connexion passerait pour un premier contact.
    let known_hosts = avash::ssh::chemin_known_hosts().expect("chemin known_hosts");
    avash::testutil::remplacer_par_leurre("127.0.0.1", port, &decoy_pub, &known_hosts)
        .expect("ecriture known_hosts");

    // Le serveur presente sa vraie cle : elle differe de celle memorisee.
    let res = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
    let err = res
        .err()
        .expect("une cle d'hote modifiee doit etre refusee");

    // Pas de `forget_host_key_at` ici : cette réécriture complète du
    // `known_hosts` PARTAGÉ pourrait perdre les ajouts des tests parallèles. On
    // APPREND la vraie clé du serveur pour ce port : `juger_cle_hote` accepte
    // une clé parmi plusieurs, et le leurre peut rester sans nuire.
    avash::testutil::memoriser_cle_hote("127.0.0.1", port, CLE_HOTE.public_key(), &known_hosts)
        .expect("apprentissage de la vraie clé");

    // Le message doit etre exploitable tel quel dans l'interface : un
    // "Unknown key" opaque ne dit pas a l'utilisateur ce qui se passe ni quoi
    // faire. Il partirait sinon sur stderr, invisible dans une GUI.
    let msg = format!("{err:#}");
    assert!(
        msg.contains("CLÉ D'HÔTE A CHANGÉ"),
        "le message doit nommer le probleme : {msg}"
    );
    assert!(
        msg.contains("known_hosts"),
        "le message doit dire comment s'en sortir : {msg}"
    );
}

/// TOFU : un hote inconnu est appris au premier contact, la connexion passe.
#[tokio::test]
async fn unknown_host_is_learned_on_first_contact() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();

    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("premier contact : la connexion doit passer (TOFU)");
    drop(session);

    // La clé doit maintenant être mémorisée. Le vérifier DANS LE FICHIER : se
    // contenter d'une seconde connexion réussie ne prouve rien, puisqu'un
    // second « premier contact » passerait tout aussi bien.
    let known_hosts = avash::ssh::chemin_known_hosts().expect("chemin known_hosts");
    let apprises =
        russh::keys::known_hosts::known_host_keys_path("127.0.0.1", port, &known_hosts).unwrap();
    assert_eq!(apprises.len(), 1, "la clé d'hôte n'a pas été mémorisée");

    // Et la reconnexion passe, cette fois en « hôte connu ».
    avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("reconnexion sur hote connu : doit passer");
}

/// La barre d'état de sécurité d'une session ne doit rien affirmer que la
/// poignée de main n'ait établi : premier contact puis
/// hôte connu, algorithmes réellement négociés, méthode qui a abouti.
#[tokio::test]
async fn l_etat_de_securite_dit_ce_que_la_poignee_de_main_a_etabli() {
    use avash::ssh::{EtatCleHote, MethodeAuth};
    let port = spawn_test_sshd().await;
    let auth = test_auth();

    let premiere = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("premier contact");
    let etat = premiere.securite();
    assert_eq!(
        etat.cle_hote,
        Some(EtatCleHote::PremierContact),
        "une clé apprise à l'instant ne doit pas passer pour une clé connue"
    );
    assert_eq!(etat.authentification, Some(MethodeAuth::Cle));
    assert_eq!(
        etat.empreinte_cle_hote,
        CLE_HOTE
            .public_key()
            .fingerprint(russh::keys::HashAlg::Sha256)
            .to_string(),
        "l'empreinte affichée doit être celle de la clé du serveur"
    );
    assert!(etat.empreinte_cle_hote.starts_with("SHA256:"));
    // La clé entière, sans commentaire : c'est elle qu'une copie directe exige.
    let publique = russh::keys::PublicKey::from_openssh(&etat.cle_hote_publique).unwrap();
    assert_eq!(publique.key_data(), CLE_HOTE.public_key().key_data());
    assert_eq!(etat.cle_hote_publique.split(' ').count(), 2);
    let pour_la_page = serde_json::to_string(&etat).unwrap();
    assert!(!pour_la_page.contains("cle_hote_publique"));
    assert_ne!(etat.algorithme_cle_hote, "");
    assert!(
        !etat.echange_de_cles.is_empty(),
        "échange de clés non relevé"
    );
    assert!(!etat.chiffrement.is_empty(), "chiffrement non relevé");
    // Un chiffrement qui authentifie lui-même n'affiche pas de code à côté, et
    // un chiffrement qui ne le fait pas en affiche forcément un.
    let integre = etat.chiffrement.contains("gcm") || etat.chiffrement.contains("poly1305");
    assert_eq!(etat.integrite.is_none(), integre, "{etat:?}");
    drop(premiere);

    let seconde = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("reconnexion");
    assert_eq!(seconde.securite().cle_hote, Some(EtatCleHote::Connue));
}

/// Un serveur en configuration restreinte peut n'offrir que l'ECDH sur une
/// courbe NIST : la connexion doit aboutir, par cet échange.
#[tokio::test]
async fn un_serveur_limite_a_l_ecdh_nist_est_joint() {
    for echange in [
        russh::kex::ECDH_SHA2_NISTP256,
        russh::kex::ECDH_SHA2_NISTP384,
        russh::kex::ECDH_SHA2_NISTP521,
    ] {
        let port = spawn_test_sshd_echanges(&[echange]).await;
        let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &test_auth())
            .await
            .unwrap_or_else(|e| panic!("{} : {e}", echange.as_ref()));
        assert_eq!(session.securite().echange_de_cles, echange.as_ref());
    }
}

/// La clé d'hôte s'écrit dans `known_hosts` pendant l'échange de clés, avant
/// l'authentification : une première tentative ratée (mot de passe refusé) ne
/// doit pas faire passer la suivante pour une « clé connue » et taire le
/// premier contact.
#[tokio::test]
async fn une_cle_apprise_par_une_tentative_ratee_reste_un_premier_contact() {
    use avash::ssh::EtatCleHote;
    let port = spawn_test_sshd().await;
    std::sync::LazyLock::force(&HOME_POSE);
    // « refuse » : le compte du serveur de test qui rejette la clé et tout mot
    // de passe autre que le sien.
    let mauvais = avash::ssh::ClientAuth {
        user: "refuse".into(),
        key_path: None,
        password: Some(zeroize::Zeroizing::new("mot-de-passe-faux".to_owned())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    assert!(
        avash::ssh::AvashSession::connect("127.0.0.1", port, &mauvais)
            .await
            .is_err(),
        "la tentative au mauvais mot de passe devait échouer"
    );

    let reussie = avash::ssh::AvashSession::connect("127.0.0.1", port, &test_auth())
        .await
        .expect("seconde tentative");
    assert_eq!(
        reussie.securite().cle_hote,
        Some(EtatCleHote::PremierContact),
        "la clé a été apprise par la tentative ratée : personne n'a encore vu ce premier contact"
    );
    // Redemander l'état de la même session ne change pas sa réponse.
    assert_eq!(
        reussie.securite().cle_hote,
        Some(EtatCleHote::PremierContact)
    );
    drop(reussie);

    // Une fois montré, le premier contact est soldé.
    let suivante = avash::ssh::AvashSession::connect("127.0.0.1", port, &test_auth())
        .await
        .expect("troisième connexion");
    assert_eq!(suivante.securite().cle_hote, Some(EtatCleHote::Connue));
}

/// Chaque maillon d'un `ProxyJump` vérifie sa clé, et l'état de chacun remonte :
/// un rebond vu pour la première fois (qui a pu être intercepté et a reçu ses
/// identifiants) derrière une cible connue ne laisse pas la barre sur « clé
/// d'hôte connue ».
#[tokio::test]
async fn le_premier_contact_d_un_rebond_est_nomme() {
    use avash::ssh::EtatCleHote;
    let rebond = spawn_test_sshd().await;
    let cible = spawn_test_sshd().await;
    // La cible est connue de longue date : contact direct, montré, soldé.
    let directe = avash::ssh::AvashSession::connect("127.0.0.1", cible, &test_auth())
        .await
        .expect("contact direct avec la cible");
    assert_eq!(
        directe.securite().cle_hote,
        Some(EtatCleHote::PremierContact)
    );
    drop(directe);

    let saut = || avash::ssh::Hop {
        addr: "127.0.0.1".into(),
        port: rebond,
        auth: test_auth(),
    };
    let session =
        avash::ssh::AvashSession::connect_via(&[saut()], "127.0.0.1", cible, &test_auth())
            .await
            .expect("connexion via le rebond");
    let etat = session.securite();
    assert_eq!(
        etat.cle_hote,
        Some(EtatCleHote::Connue),
        "la cible est connue"
    );
    assert_eq!(
        etat.rebonds_premier_contact,
        vec![format!("127.0.0.1:{rebond}")],
        "le rebond vient d'être appris : il doit être nommé"
    );
    drop(session);

    // Montré une fois, le rebond est connu à son tour.
    let seconde =
        avash::ssh::AvashSession::connect_via(&[saut()], "127.0.0.1", cible, &test_auth())
            .await
            .expect("seconde connexion via le rebond");
    assert_eq!(
        seconde.securite().rebonds_premier_contact,
        Vec::<String>::new(),
        "montré une fois, le rebond n'a plus à être nommé"
    );
}

/// Attend la fin du terminal, puis rend ce que le cœur en dit.
async fn coupure_du_terminal(mut pty: avash::ssh::PtyChannel) -> Option<avash::ssh::Coupure> {
    let fin = async { while pty.out_rx.recv().await.is_some() {} };
    tokio::time::timeout(std::time::Duration::from_secs(10), fin)
        .await
        .expect("le terminal n'a pas vu la fin de la session");
    let coupure = pty.coupure.lock().unwrap().clone();
    coupure
}

/// Un shell quitté n'est pas une coupure ; une fin annoncée par le serveur en
/// est une, avec son message, assaini.
#[tokio::test]
async fn la_fin_du_shell_ne_se_confond_pas_avec_une_fin_annoncee() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    for (frappe, attendu) in [
        ("FIN_DU_SHELL", None),
        (
            "FIN_ANNONCEE",
            Some(avash::ssh::Coupure::Serveur {
                message: "arrêt prévu [2J".into(),
            }),
        ),
    ] {
        let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
            .await
            .expect("connexion échouée");
        let pty = session.open_pty(80, 24, "xterm").await.unwrap();
        pty.in_tx.send(frappe.into()).await.unwrap();
        assert_eq!(coupure_du_terminal(pty).await, attendu, "{frappe}");
    }
}

/// Un shell qui a rendu son code de sortie est fini, même si le serveur lâche
/// ensuite la connexion sans fermer le canal.
#[tokio::test]
async fn un_shell_fini_dont_le_serveur_lache_la_connexion_n_est_pas_coupe() {
    let port = spawn_test_sshd().await;
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &test_auth())
        .await
        .expect("connexion échouée");
    let pty = session.open_pty(80, 24, "xterm").await.unwrap();
    pty.in_tx.send("STATUT_SEUL".into()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    pty.in_tx.send("LACHE_TOUT".into()).await.unwrap();
    assert_eq!(coupure_du_terminal(pty).await, None);
}

/// Un collage bien plus grand que la fenêtre du serveur, qui en renvoie
/// l'écho : les deux sens avancent ensemble, rien ne se bloque.
#[tokio::test]
async fn un_gros_collage_ne_gele_pas_le_terminal() {
    const TAILLE: usize = 2 * 1024 * 1024;
    let serveur = lancer_serveur_regle(|c| {
        c.window_size = 16 * 1024;
        // Le serveur de test ne vide pas ses canaux : au-delà de ce tampon, il
        // se bloquerait lui-même.
        c.channel_buffer_size = 4096;
    })
    .await;
    let mut session = connect_for_tunnel(serveur.port).await;
    let mut pty = session.open_pty(80, 24, "xterm").await.unwrap();
    pty.in_tx.send(vec![b'x'; TAILLE]).await.unwrap();
    let echo = async {
        let mut recus = 0;
        while recus < TAILLE {
            let bloc = pty.out_rx.recv().await.expect("terminal fermé en route");
            recus += String::from_utf8_lossy(&bloc).matches('x').count();
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), echo)
        .await
        .expect("le collage s'est bloqué");
    assert_eq!(serveur.frappes.lock().unwrap().len(), TAILLE);
}

/// Fermer l'onglet pendant qu'un collage attend un programme qui ne lit plus :
/// le terminal se termine quand même, et la session avec lui.
#[tokio::test]
async fn fermer_pendant_un_collage_bloque_termine_le_terminal() {
    let serveur = lancer_serveur_regle(|c| c.window_size = 16 * 1024).await;
    let mut session = connect_for_tunnel(serveur.port).await;
    let pty = session.open_pty(80, 24, "xterm").await.unwrap();
    pty.in_tx.send("NE_LIT_PLUS".into()).await.unwrap();
    pty.in_tx.send(vec![b'x'; 1024 * 1024]).await.unwrap();
    // Un Ctrl+C tapé avant de fermer attend derrière le collage.
    pty.in_tx.send(vec![3]).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let avash::ssh::PtyChannel {
        in_tx, mut out_rx, ..
    } = pty;
    drop(in_tx);
    let fin = async { while out_rx.recv().await.is_some() {} };
    tokio::time::timeout(std::time::Duration::from_secs(5), fin)
        .await
        .expect("la fermeture n'a pas atteint le terminal bloqué");
}

/// `HostKeyAlias` : la clé se cherche sous ce nom, sans port. Une autre clé
/// épinglée là se refuse, au lieu d'être prise pour un premier contact.
#[tokio::test]
async fn une_cle_epinglee_sous_un_hostkeyalias_est_celle_qui_compte() {
    let port = spawn_test_sshd().await;
    std::sync::LazyLock::force(&HOME_POSE);
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    let autre = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    for (nom, cle) in [
        ("alias-connu.invalid", CLE_HOTE.public_key()),
        ("alias-autre.invalid", autre.public_key()),
    ] {
        avash::testutil::memoriser_cle_hote(nom, 22, cle, &known_hosts).unwrap();
    }
    let sous = |nom: &str| {
        let mut auth = test_auth();
        auth.regles.nom_de_cle = Some(nom.into());
        auth
    };
    let session =
        avash::ssh::AvashSession::connect("127.0.0.1", port, &sous("alias-connu.invalid"))
            .await
            .expect("la clé de l'alias est la bonne");
    assert_eq!(
        session.securite().cle_hote,
        Some(avash::ssh::EtatCleHote::Connue)
    );
    let e = avash::ssh::AvashSession::connect("127.0.0.1", port, &sous("alias-autre.invalid"))
        .await
        .err()
        .map(|e| format!("{e:#}"))
        .expect("une autre clé est épinglée sous cet alias");
    assert!(e.contains("[AVASH_HOST_KEY_CHANGED]"), "{e}");
    assert!(e.contains("alias-autre.invalid:22"), "{e}");
}

/// `StrictHostKeyChecking yes` : un hôte inconnu se refuse, et rien ne
/// s'apprend ; une clé connue passe.
#[tokio::test]
async fn un_hote_inconnu_se_refuse_sous_stricthostkeychecking() {
    let port = spawn_test_sshd().await;
    let mut auth = test_auth();
    auth.regles.cle_connue_exigee = true;
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    let connues =
        || russh::keys::known_hosts::known_host_keys_path("127.0.0.1", port, &known_hosts).unwrap();
    let e = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .err()
        .map(|e| format!("{e:#}"))
        .expect("premier contact refusé");
    assert!(e.contains("StrictHostKeyChecking"), "{e}");
    assert!(e.contains("SHA256:"), "{e}");
    assert!(connues().is_empty(), "une clé a été apprise");
    avash::testutil::memoriser_cle_hote("127.0.0.1", port, CLE_HOTE.public_key(), &known_hosts)
        .unwrap();
    avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("une clé connue passe");
}

/// Des redimensionnements pendant un gros collage, sortie non lue un moment :
/// rien ne se bloque, et tout l'écho finit par arriver.
#[tokio::test]
async fn redimensionner_pendant_un_gros_collage_ne_gele_rien() {
    const TAILLE: usize = 2 * 1024 * 1024;
    let serveur = lancer_serveur_regle(|c| {
        c.window_size = 16 * 1024;
        c.channel_buffer_size = 4096;
    })
    .await;
    let mut session = connect_for_tunnel(serveur.port).await;
    let mut pty = session.open_pty(80, 24, "dumb").await.unwrap();
    pty.in_tx.send(vec![b'x'; TAILLE]).await.unwrap();
    let tailles = pty.resize_tx.clone();
    let redimensions = tokio::spawn(async move {
        for i in 0..400u32 {
            if tailles.send((80 + i % 40, 24)).await.is_err() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let echo = async {
        let mut recus = 0;
        while recus < TAILLE {
            let bloc = pty.out_rx.recv().await.expect("terminal fermé en route");
            recus += String::from_utf8_lossy(&bloc).matches("xx").count() * 2;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), echo)
        .await
        .expect("le terminal s'est bloqué");
    redimensions.await.unwrap();
}

/// `UserKnownHostsFile` : une clé épinglée dans ce fichier vaut, même sous
/// `StrictHostKeyChecking yes` ; une autre clé se refuse, sans rien apprendre.
#[tokio::test]
async fn une_cle_epinglee_dans_un_autre_fichier_compte() {
    let port = spawn_test_sshd().await;
    std::sync::LazyLock::force(&HOME_POSE);
    let d = dossier_temp("autre-known-hosts");
    let autre = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let (bon, mauvais) = (d.join("prod"), d.join("piege"));
    avash::testutil::memoriser_cle_hote("127.0.0.1", port, CLE_HOTE.public_key(), &bon).unwrap();
    avash::testutil::memoriser_cle_hote("127.0.0.1", port, autre.public_key(), &mauvais).unwrap();
    let avec = |fichiers: Vec<std::path::PathBuf>| {
        let mut auth = test_auth();
        auth.regles.cle_connue_exigee = true;
        auth.regles.autres_known_hosts = fichiers;
        auth
    };
    let session =
        avash::ssh::AvashSession::connect("127.0.0.1", port, &avec(vec![d.join("absent"), bon]))
            .await
            .expect("la clé est épinglée dans ce fichier");
    assert_eq!(
        session.securite().cle_hote,
        Some(avash::ssh::EtatCleHote::Connue)
    );
    let e = avash::ssh::AvashSession::connect("127.0.0.1", port, &avec(vec![mauvais]))
        .await
        .err()
        .map(|e| format!("{e:#}"))
        .expect("une autre clé est épinglée");
    assert!(e.contains("UserKnownHostsFile"), "{e}");
    // Les règles de `known_hosts` valent là aussi : une clé révoquée, une
    // autorité de certification ou un fichier illisible refusent, sans rien
    // apprendre d'un premier contact.
    let cle = CLE_HOTE.public_key().to_openssh().unwrap();
    for (ligne, attendu) in [
        (format!("@revoked [127.0.0.1]:{port} {cle}\n"), "révoquée"),
        (format!("@cert-authority * {cle}\n"), "autorité"),
        (
            format!("[127.0.0.1]:{port} ssh-ed25519 pas-du-base64\n"),
            "illisible",
        ),
    ] {
        let fichier = d.join("regle");
        std::fs::write(&fichier, ligne).unwrap();
        let mut auth = avec(vec![fichier]);
        auth.regles.cle_connue_exigee = false;
        let e = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
        let e = format!("{:#}", e.err().expect(attendu));
        assert!(e.contains(attendu), "{e}");
    }
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    assert!(
        russh::keys::known_hosts::known_host_keys_path("127.0.0.1", port, &known_hosts)
            .unwrap()
            .is_empty(),
        "rien ne s'apprend"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// `UserKnownHostsFile` sans le fichier de l'utilisateur : une clé que lui seul
/// connaît ne suffit ni devant une autre clé épinglée, ni sous
/// `StrictHostKeyChecking yes`, comme chez `ssh`.
#[tokio::test]
async fn un_fichier_declare_l_emporte_sur_known_hosts() {
    let port = spawn_test_sshd().await;
    std::sync::LazyLock::force(&HOME_POSE);
    let d = dossier_temp("remplace-known-hosts");
    let autre = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    let (bon, mauvais) = (d.join("bon"), d.join("mauvais"));
    for (cle, fichier) in [
        (CLE_HOTE.public_key(), &known_hosts),
        (CLE_HOTE.public_key(), &bon),
        (autre.public_key(), &mauvais),
    ] {
        avash::testutil::memoriser_cle_hote("127.0.0.1", port, cle, fichier).unwrap();
    }
    let absent = d.join("absent");
    // (fichier déclaré, celui de l'utilisateur est remplacé, strict, refus attendu)
    for (fichier, remplace, stricte, refus) in [
        (&mauvais, true, false, Some("n'est pas celle de")),
        (&mauvais, false, true, None),
        (&absent, true, true, Some("Aucun fichier de")),
        (&absent, true, false, None),
        (&absent, false, true, None),
        (&bon, true, true, None),
    ] {
        let mut auth = test_auth();
        auth.regles.cle_connue_exigee = stricte;
        auth.regles.known_hosts_remplace = remplace;
        auth.regles.autres_known_hosts = vec![fichier.clone()];
        let issue = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
        let vu = issue.err().map(|e| format!("{e:#}"));
        match (refus, &vu) {
            (None, None) => {}
            (Some(attendu), Some(e)) if e.contains(attendu) => {}
            _ => panic!("{} {remplace} {stricte} : {vu:?}", fichier.display()),
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Le fichier déclaré épingle la clé ECDSA, `known_hosts` connaît l'Ed25519 : le
/// type épinglé se négocie, sans refus à tort.
#[tokio::test]
async fn le_type_epingle_se_negocie_avant_celui_de_known_hosts() {
    let nouvelle = |algo| PrivateKey::random(&mut rand::rng(), algo).unwrap();
    let ecdsa = nouvelle(russh::keys::Algorithm::Ecdsa {
        curve: russh::keys::EcdsaCurve::NistP256,
    });
    let ed = nouvelle(russh::keys::Algorithm::Ed25519);
    let (cle_ecdsa, cle_ed) = (ecdsa.public_key().clone(), ed.public_key().clone());
    let serveur = lancer_serveur_regle(|c| c.keys = vec![ed, ecdsa]).await;
    std::sync::LazyLock::force(&HOME_POSE);
    let d = dossier_temp("type-epingle");
    let epingle = d.join("epingle");
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    avash::testutil::memoriser_cle_hote("127.0.0.1", serveur.port, &cle_ed, &known_hosts).unwrap();
    avash::testutil::memoriser_cle_hote("127.0.0.1", serveur.port, &cle_ecdsa, &epingle).unwrap();
    let mut auth = test_auth();
    auth.regles.known_hosts_remplace = true;
    auth.regles.autres_known_hosts = vec![epingle];
    avash::ssh::AvashSession::connect("127.0.0.1", serveur.port, &auth)
        .await
        .expect("la clé épinglée n'a pas été négociée");
    let _ = std::fs::remove_dir_all(&d);
}

/// `known_hosts` ne porte que la clé ECDSA d'un serveur qui offre aussi une
/// Ed25519 : comme `ssh`, on négocie le type connu au lieu de crier au
/// changement de clé.
#[tokio::test]
async fn un_type_de_cle_deja_connu_est_negocie_en_premier() {
    let ecdsa = PrivateKey::random(
        &mut rand::rng(),
        russh::keys::Algorithm::Ecdsa {
            curve: russh::keys::EcdsaCurve::NistP256,
        },
    )
    .unwrap();
    let connue = ecdsa.public_key().clone();
    let serveur = lancer_serveur_regle(|c| c.keys.push(ecdsa)).await;
    std::sync::LazyLock::force(&HOME_POSE);
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    avash::testutil::memoriser_cle_hote("127.0.0.1", serveur.port, &connue, &known_hosts).unwrap();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", serveur.port, &test_auth())
        .await
        .expect("la clé connue n'a pas été négociée");
    assert_eq!(
        session.securite().cle_hote,
        Some(avash::ssh::EtatCleHote::Connue)
    );
}

/// Le transport qui tombe sans un mot est une coupure du réseau.
#[tokio::test]
async fn un_transport_coupe_se_dit_reseau() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let ecoute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relais = ecoute.local_addr().unwrap().port();
    let tache = tokio::spawn(async move {
        let (mut client, _) = ecoute.accept().await.unwrap();
        let mut serveur = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut serveur).await;
    });
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", relais, &auth)
        .await
        .expect("connexion échouée");
    let mut pty = session.open_pty(80, 24, "xterm").await.unwrap();
    pty.out_rx.recv().await.expect("bannière du PTY");
    tache.abort();
    assert_eq!(
        coupure_du_terminal(pty).await,
        Some(avash::ssh::Coupure::Reseau)
    );
}

/// Abandonner le canal de resize ne doit ni tuer la session, ni faire tourner
/// le pump à vide : un canal fermé rend `Ready(None)` sans fin, et un bras de
/// `select!` qui l'ignore ferait tourner la boucle à 100 % de CPU.
#[tokio::test]
async fn dropping_resize_channel_keeps_pty_alive_and_idle() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion echouee");

    let mut pty = session.open_pty(80, 24, "xterm-256color").await.unwrap();

    // Banner initial
    tokio::time::timeout(std::time::Duration::from_secs(5), pty.out_rx.recv())
        .await
        .expect("timeout banner")
        .expect("canal ferme");

    // On abandonne le resize : le front peut le lacher sans fermer l'onglet.
    let resize = std::mem::replace(&mut pty.resize_tx, {
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        tx
    });
    drop(resize);

    // La session doit rester utilisable : le clavier passe toujours.
    pty.in_tx
        .send(b"bonjour".to_vec())
        .await
        .expect("stdin ferme");
    let echoed = tokio::time::timeout(std::time::Duration::from_secs(5), pty.out_rx.recv())
        .await
        .expect("timeout apres abandon du resize")
        .expect("canal ferme apres abandon du resize");
    assert!(
        String::from_utf8_lossy(&echoed).contains("bonjour"),
        "le PTY doit rester vivant : {:?}",
        String::from_utf8_lossy(&echoed)
    );
}

// ---------- Tunnels ----------

use avash::tunnel::{Tunnel, TunnelDef, TunnelKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn connect_for_tunnel(port: u16) -> avash::ssh::AvashSession {
    avash::ssh::AvashSession::connect("127.0.0.1", port, &test_auth())
        .await
        .expect("connexion")
}

#[tokio::test]
async fn tunnel_local_relaie_les_octets_dans_les_deux_sens() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    // Port 0 : on laisse l'OS choisir, puis on lit le port lie.
    let mut def = TunnelDef::new("test", TunnelKind::Local, 1, "db.interne", 5432, "");
    def.bind_port = 0;
    // validate() refuse 0 pour un humain ; ici on contourne pour le test en
    // ouvrant sur un port libre trouve nous-memes.
    let free = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    def.bind_port = free.local_addr().unwrap().port();
    drop(free);
    let tunnel = Tunnel::open(session, def)
        .await
        .expect("ouverture tunnel -L");
    assert_eq!(tunnel.bound_port(), tunnel.def().bind_port);

    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", tunnel.bound_port()))
        .await
        .expect("le port local doit accepter");
    client.write_all(b"ping").await.unwrap();
    let mut buf = vec![0u8; 64];
    let n = tokio::time::timeout(std::time::Duration::from_secs(3), client.read(&mut buf))
        .await
        .expect("reponse dans les temps")
        .unwrap();
    assert_eq!(
        &buf[..n],
        b"ECHO:ping",
        "les octets doivent traverser le tunnel"
    );
    drop(client);

    // Les compteurs refletent la connexion.
    let snap = attendre_compteurs(
        &tunnel,
        |s| s.total == 1 && s.active == 0 && s.bytes_up == 4,
        "une connexion terminée, 4 octets montants",
    )
    .await;
    assert!(snap.alive);
    assert_eq!(snap.total, 1);
    assert_eq!(snap.active, 0, "connexion terminee");
    assert_eq!(snap.bytes_up, 4);
    assert_eq!(snap.bytes_down, "ECHO:ping".len() as u64);

    tunnel.close().await;
}

#[tokio::test]
async fn tunnel_local_signale_une_destination_injoignable() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let free = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let bind = free.local_addr().unwrap().port();
    drop(free);
    let def = TunnelDef::new("test", TunnelKind::Local, bind, "injoignable", 1, "");
    let tunnel = Tunnel::open(session, def).await.unwrap();

    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", bind))
        .await
        .unwrap();
    // Le serveur refuse le canal : notre cote ferme la connexion locale.
    let mut buf = [0u8; 8];
    let n = tokio::time::timeout(std::time::Duration::from_secs(3), client.read(&mut buf))
        .await
        .expect("fermeture dans les temps")
        .unwrap();
    assert_eq!(n, 0, "connexion fermee sans donnees");
    let snap = attendre_compteurs(
        &tunnel,
        |s| s.last_error.is_some(),
        "une erreur de destination injoignable",
    )
    .await;
    assert!(snap.alive, "le tunnel lui-meme reste debout");
    assert!(
        snap.last_error
            .as_deref()
            .unwrap_or("")
            .contains("injoignable:1"),
        "l'erreur doit nommer la destination : {:?}",
        snap.last_error
    );
    tunnel.close().await;
}

#[tokio::test]
async fn tunnel_dynamique_negocie_socks5_puis_relaie() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let free = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let bind = free.local_addr().unwrap().port();
    drop(free);
    let def = TunnelDef::new("test", TunnelKind::Dynamic, bind, "", 0, "");
    let tunnel = Tunnel::open(session, def).await.unwrap();

    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", bind))
        .await
        .unwrap();
    c.write_all(&[5, 1, 0]).await.unwrap();
    let mut rep = [0u8; 2];
    c.read_exact(&mut rep).await.unwrap();
    assert_eq!(rep, [5, 0]);
    let mut req = vec![5, 1, 0, 3, 9];
    req.extend_from_slice(b"intranet.");
    req.extend_from_slice(&80u16.to_be_bytes());
    c.write_all(&req).await.unwrap();
    let mut ok = [0u8; 10];
    c.read_exact(&mut ok).await.unwrap();
    assert_eq!(ok[1], 0, "CONNECT accepte");

    c.write_all(b"GET /").await.unwrap();
    let mut buf = vec![0u8; 64];
    let n = tokio::time::timeout(std::time::Duration::from_secs(3), c.read(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf[..n], b"ECHO:GET /");
    tunnel.close().await;
}

#[tokio::test]
async fn tunnel_distant_relaie_vers_un_service_local() {
    // Service local que le serveur doit atteindre a travers nous.
    let local = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let local_port = local.local_addr().unwrap().port();
    // Réponse propre à CE test : un test parallèle pousse aussi dans le
    // statique partagé REMOTE_REPLY. On marque la réponse par le port local
    // (unique au test) et on filtre dessus.
    let attendu = format!("HELLO-{local_port}");
    let reponse = attendu.clone();
    tokio::spawn(async move {
        let (mut s, _) = local.accept().await.unwrap();
        let mut buf = [0u8; 16];
        let _ = s.read(&mut buf).await.unwrap();
        s.write_all(reponse.as_bytes()).await.unwrap();
    });

    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let def = TunnelDef::new(
        "test",
        TunnelKind::Remote,
        40_000,
        "127.0.0.1",
        local_port,
        "",
    );
    let tunnel = Tunnel::open(session, def).await.expect("ouverture -R");
    assert_eq!(tunnel.bound_port(), 40_000);

    // Le serveur de test ouvre le canal de lui-meme et attend la reponse.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        if REMOTE_REPLY
            .lock()
            .await
            .iter()
            .any(|r| r == attendu.as_bytes())
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "aucune reponse marquée recue via -R"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // `bytes_up` compte le sens serveur -> service local (le « hello » de 5
    // octets), `bytes_down` le retour service local -> serveur (notre réponse
    // marquée) : cf. ForwardCounters::relay(a = canal serveur, b = local).
    let attendu_len = attendu.len() as u64;
    let snap = attendre_compteurs(
        &tunnel,
        |s| s.total == 1 && s.bytes_up == 5 && s.bytes_down == attendu_len,
        "un aller de 5 octets et le retour marqué de ce test",
    )
    .await;
    assert_eq!(snap.total, 1);
    assert_eq!(snap.bytes_up, 5, "« hello » vers le service local");
    assert_eq!(
        snap.bytes_down, attendu_len,
        "la réponse marquée vers le serveur"
    );
    tunnel.close().await;
}

// ---------- SFTP : dossiers, renommage, suppression, progression ----------

#[tokio::test]
async fn sftp_mkdir_rename_remove_atteignent_le_serveur() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    sftp.mkdir("/srv/nouveau").await.unwrap();
    sftp.rename("/srv/a.txt", "/srv/b.txt").await.unwrap();
    sftp.remove("/srv/b.txt", false).await.unwrap();
    sftp.remove("/srv/vide", true).await.unwrap();
    let err = sftp.remove("/srv/plein", true).await.unwrap_err();
    assert!(
        err.to_string().contains("doit être vide"),
        "le message doit expliquer pourquoi : {err:#}"
    );
    let ops = SFTP_OPS.lock().await.clone();
    for expected in [
        "mkdir /srv/nouveau",
        "rename /srv/a.txt /srv/b.txt",
        "remove /srv/b.txt",
        "rmdir /srv/vide",
    ] {
        assert!(
            ops.iter().any(|o| o == expected),
            "{expected} absent de {ops:?}"
        );
    }
    sftp.close().await.unwrap();
}

#[tokio::test]
async fn sftp_realpath_resout_le_point_en_chemin_absolu() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    assert_eq!(sftp.realpath(".").await, "/home/testuser");
    // Un chemin deja absolu revient tel quel.
    assert_eq!(sftp.realpath("/srv").await, "/srv");
    sftp.close().await.unwrap();
}

#[tokio::test]
async fn sftp_download_rapporte_sa_progression() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let local = std::env::temp_dir().join(format!("avash-progress-{}.bin", std::process::id()));
    let mut seen = Vec::new();
    let n = sftp
        .download_with("/srv/fichier.txt", &local, |done, _total| seen.push(done))
        .await
        .unwrap();
    assert_eq!(n, "CONTENU-FICHIER-TEST".len() as u64);
    assert_eq!(
        seen.last().copied(),
        Some(n),
        "la derniere progression = total transfere"
    );
    assert_eq!(std::fs::read(&local).unwrap(), b"CONTENU-FICHIER-TEST");
    let _ = std::fs::remove_file(&local);
    sftp.close().await.unwrap();
}

/// La cible ne doit pas être touchée tant que le transfert n'a pas abouti.
///
/// Un `File::create` direct tronquerait d'emblée la cible, et une coupure
/// laisserait à sa place un fichier tronqué portant le bon nom. Un
/// téléchargement voué à l'échec laisse le fichier local intact et ne sème pas
/// de `.part`.
#[tokio::test]
async fn un_telechargement_qui_echoue_ne_touche_pas_le_fichier_local() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let local = std::env::temp_dir().join(format!("avash-intact-{}.bin", std::process::id()));
    std::fs::write(&local, b"PRECIEUX").unwrap();

    // Coupure APRÈS le premier bloc : un échec à l'ouverture n'écrit rien, le
    // tester ne prouverait rien.
    let echec = sftp
        .download_with("/srv/coupure.bin", &local, |_, _| {})
        .await;

    assert!(echec.is_err(), "le téléchargement aurait dû échouer");
    assert_eq!(
        std::fs::read(&local).unwrap(),
        b"PRECIEUX",
        "le fichier local a été touché alors que le transfert a échoué"
    );
    let partiel = local.with_extension("bin.avash-part");
    assert!(
        !partiel.exists(),
        "un .part orphelin est resté : {}",
        partiel.display()
    );

    let _ = std::fs::remove_file(&local);
    sftp.close().await.unwrap();
}

/// Quand le renommage final échoue, l'erreur dit où est le fichier complet et
/// le `.part` reste.
///
/// Le transfert termine par `rename(.part, cible)`. Sous Windows, ce
/// remplacement échoue si la cible est ouverte ailleurs sans
/// `FILE_SHARE_DELETE` ou en lecture seule, alors que le `.part` est complet.
/// On force le même échec sous Unix (cible qui est un répertoire : EISDIR) et
/// l'on exige que l'erreur pointe le `.part` et que celui-ci survive.
#[tokio::test]
async fn un_renommage_final_impossible_pointe_le_part_complet() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    // `/srv/fichier.txt` est petit : chemin séquentiel de `download_with`.
    let local = std::env::temp_dir().join(format!("avash-verrou-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&local);
    let _ = std::fs::remove_file(&local);
    std::fs::create_dir(&local).unwrap();

    let issue = sftp
        .download_with("/srv/fichier.txt", &local, |_, _| {})
        .await;

    let e = issue.expect_err("le renommage vers un répertoire aurait dû échouer");
    let msg = format!("{e:#}");
    assert!(
        msg.contains("le fichier complet est dans"),
        "l'erreur ne dit pas où est le fichier complet : {msg}"
    );
    // Le `.part` porte le transfert complet et n'a pas été supprimé.
    let partiel = std::path::PathBuf::from(format!("{}.avash-part", local.display()));
    assert_eq!(
        std::fs::read(&partiel).unwrap(),
        b"CONTENU-FICHIER-TEST",
        "le .part complet doit rester à côté de la cible"
    );

    let _ = std::fs::remove_file(&partiel);
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Le téléchargement en bandes parallèles doit rendre EXACTEMENT le fichier.
///
/// `File` de russh-sftp n'émet qu'une requête de lecture à la fois : on lit
/// donc par bandes, à décalages distincts, ce qui n'a de valeur que si le
/// réassemblage est juste. Le serveur de test honore décalage et longueur, et
/// chaque octet dépend de sa position : une bande mal placée se verrait.
#[tokio::test]
async fn un_telechargement_en_bandes_rend_le_fichier_a_l_octet_pres() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let local = std::env::temp_dir().join(format!("avash-bandes-{}.bin", std::process::id()));

    let mut progression = Vec::new();
    let n = sftp
        .download_with("/srv/gros.bin", &local, |fait, total| {
            progression.push((fait, total));
        })
        .await
        .unwrap();

    let attendu: &[u8] = &GROS_FICHIER;
    assert_eq!(n as usize, attendu.len(), "taille annoncée");
    assert_eq!(
        std::fs::read(&local).unwrap(),
        attendu,
        "le réassemblage des bandes ne rend pas le fichier d'origine"
    );
    // La progression reste croissante et finit sur le total, malgré des bandes
    // qui avancent en parallèle.
    assert_eq!(progression.last().map(|(f, _)| *f), Some(n));
    assert!(
        progression.windows(2).all(|p| p[0].0 <= p[1].0),
        "progression non monotone"
    );

    let _ = std::fs::remove_file(&local);
    sftp.close().await.unwrap();
}

/// Sans mot de passe, un refus doit porter le marqueur que l'interface guette.
///
/// C'est lui qui déclenche la demande de saisie puis la nouvelle tentative :
/// sans marqueur, l'utilisateur voit un échec sec et sans recours.
#[tokio::test]
async fn un_refus_sans_mot_de_passe_porte_le_marqueur_attendu() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "refuse".into();
    auth.password = None;

    let issue = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
    let Err(e) = issue else {
        panic!("un refus doit remonter")
    };
    let e = e.to_string();
    assert!(
        e.contains(avash::ssh::PASSWORD_REQUIRED),
        "l'interface ne saura pas qu'il faut demander un mot de passe : {e}"
    );
}

/// Un serveur qui n'accepte que les clés ne doit pas faire demander de mot de
/// passe : la requête `none` dit ce qu'il accepte.
#[tokio::test]
async fn un_serveur_a_cles_seules_ne_reclame_pas_de_mot_de_passe() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "cles-seules".into();
    auth.password = None;
    auth.key_path = None;

    let issue = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
    let Err(e) = issue else {
        panic!("sans clé acceptée, la connexion doit échouer")
    };
    let e = e.to_string();
    assert!(
        !e.contains(avash::ssh::PASSWORD_REQUIRED),
        "un mot de passe serait demandé pour rien : {e}"
    );
    assert!(
        e.contains("publickey"),
        "le message doit dire ce que le serveur propose : {e}"
    );
}

/// Un serveur qui ouvre la session sur `none` l'ouvre, sans
/// demander de mot de passe, et la barre de sécurité le dit.
#[tokio::test]
async fn un_serveur_sans_authentification_ouvre_sans_rien_demander() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "sans-auth".into();
    auth.password = None;
    auth.key_path = None;

    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("le serveur n'exige rien");
    assert_eq!(
        session.securite().authentification,
        Some(avash::ssh::MethodeAuth::Aucune)
    );
}

/// Avec un mauvais mot de passe, le message doit dire l'échec, et PAS porter le
/// marqueur de saisie manquante : un refus a le sien, que l'interface borne à
/// trois essais.
#[tokio::test]
async fn un_mauvais_mot_de_passe_ne_porte_pas_le_marqueur() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "refuse".into();
    auth.password = Some(avash::secrets::Zeroizing::new("mauvais".into()));

    let issue = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
    let Err(e) = issue else {
        panic!("un mauvais mot de passe doit remonter")
    };
    let e = e.to_string();
    assert!(
        !e.contains(avash::ssh::PASSWORD_REQUIRED),
        "marqueur en trop : {e}"
    );
    assert!(
        e.contains("Authentification échouée"),
        "message inattendu : {e}"
    );
    // Le message doit dire ce que le serveur accepte encore : sans cela,
    // l'utilisateur ne peut pas distinguer « mauvais mot de passe » de
    // « cette méthode n'est pas proposée », qui appellent des gestes opposés.
    assert!(
        e.contains("Le serveur propose encore"),
        "l'échec ne nomme pas les méthodes restantes : {e}"
    );
}

/// Le bon mot de passe passe : sans ce cas, les deux tests ci-dessus
/// pourraient passer sur un serveur qui refuse tout, quoi qu'on lui envoie.
#[tokio::test]
async fn le_bon_mot_de_passe_est_accepte() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "refuse".into();
    auth.password = Some(avash::secrets::Zeroizing::new("le-bon".into()));

    assert!(avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .is_ok());
}

/// Un mot de passe refusé par un serveur qui en accepte encore un porte le
/// marqueur de refus : l'interface redemande alors la saisie, comme OpenSSH,
/// au lieu de fermer l'onglet. Vaut aussi pour un mot de passe mémorisé
/// périmé, essayé d'office.
#[tokio::test]
async fn un_mot_de_passe_refuse_porte_le_marqueur_de_refus() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "refuse".into();
    auth.password = Some(avash::secrets::Zeroizing::new("mauvais".into()));

    let Err(e) = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await else {
        panic!("un mauvais mot de passe doit remonter")
    };
    let e = format!("{e:#}");
    assert!(
        e.starts_with(avash::ssh::PASSWORD_REFUSED),
        "l'interface ne saura pas redemander le mot de passe : {e}"
    );
    assert!(
        e.contains("Authentification échouée"),
        "message inattendu : {e}"
    );
}

/// Même refus par la conversation PAM (`keyboard-interactive` seul) : le
/// serveur propose encore cette méthode, une nouvelle saisie a un sens.
#[tokio::test]
async fn un_refus_par_pam_porte_le_marqueur_de_refus() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let auth = avash::ssh::ClientAuth {
        user: "pam-seul".into(),
        key_path: None,
        password: Some(avash::secrets::Zeroizing::new("mauvais".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let Err(e) = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await else {
        panic!("un mauvais mot de passe doit remonter")
    };
    let e = format!("{e:#}");
    assert!(
        e.contains(avash::ssh::PASSWORD_REFUSED),
        "marqueur de refus absent : {e}"
    );
}

/// Un serveur qui, après le refus, ne propose plus que la clé : redemander
/// ferait taper un mot de passe en vain. Aucun marqueur, l'échec est final.
#[tokio::test]
async fn un_refus_sans_autre_essai_possible_ne_porte_aucun_marqueur() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let mut auth = test_auth();
    auth.user = "refuse-definitif".into();
    auth.password = Some(avash::secrets::Zeroizing::new("mauvais".into()));

    let Err(e) = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await else {
        panic!("le refus doit remonter")
    };
    let e = format!("{e:#}");
    assert!(
        !e.contains("[AVASH_"),
        "aucune nouvelle saisie ne doit être proposée : {e}"
    );
    assert!(
        e.contains("publickey"),
        "le message doit dire ce que le serveur propose : {e}"
    );
}

/// Un serveur qui annonce plus qu'il ne sert ne doit pas produire un « succès ».
///
/// Les bandes écrivent à des décalages disjoints : si les dernières tombent sur
/// une fin de fichier prématurée, le `.part` contient les premières données,
/// **des zéros au milieu** : il ne doit pas être promu sur la cible.
#[tokio::test]
async fn un_fichier_plus_court_que_promis_ne_passe_pas_pour_un_succes() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let local = std::env::temp_dir().join(format!("avash-troue-{}.bin", std::process::id()));
    let _ = std::fs::remove_file(&local);

    let issue = sftp
        .download_with("/srv/gros-tronque.bin", &local, |_, _| {})
        .await;

    let Err(e) = issue else {
        panic!("un fichier incomplet ne doit pas être un succès")
    };
    assert!(
        e.to_string().contains("Transfert incomplet"),
        "message inattendu : {e}"
    );
    assert!(
        !local.exists(),
        "la cible ne doit pas exister : {}",
        local.display()
    );
    let partiel = local.with_extension("bin.avash-part");
    assert!(!partiel.exists(), "un .part orphelin est resté");

    sftp.close().await.unwrap();
}

/// Jumeau séquentiel du test précédent : un PETIT fichier (<= 128 Kio, donc
/// chemin séquentiel de `download_with`) tronqué en cours de lecture ne doit
/// pas non plus passer pour un succès.
///
/// Un journal distant tronqué pendant la lecture atteint un EOF propre plus tôt
/// (`stat` annonce 80, `read` sert 20 puis Eof) : sans garde `done == total`,
/// le préfixe serait promu sur la cible.
#[tokio::test]
async fn un_petit_fichier_tronque_ne_passe_pas_pour_un_succes() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let local =
        std::env::temp_dir().join(format!("avash-petit-tronque-{}.bin", std::process::id()));
    let _ = std::fs::remove_file(&local);

    let issue = sftp
        .download_with("/srv/petit-tronque.bin", &local, |_, _| {})
        .await;

    let Err(e) = issue else {
        panic!("un petit fichier incomplet ne doit pas être un succès")
    };
    assert!(
        e.to_string().contains("Transfert incomplet"),
        "message inattendu : {e}"
    );
    assert!(
        !local.exists(),
        "la cible ne doit pas exister : {}",
        local.display()
    );
    let partiel = local.with_extension("bin.avash-part");
    assert!(!partiel.exists(), "un .part orphelin est resté");

    sftp.close().await.unwrap();
}

/// Miroir du précédent : un PETIT fichier qui a GROSSI pendant la lecture
/// (`stat` annonce 20, `read` en sert 40 puis Eof) reste un transfert complet
/// et doit RÉUSSIR : d'où une garde `done < total`, et non
/// `done != total` qui rejetterait à tort un journal en cours d'écriture.
#[tokio::test]
async fn un_petit_fichier_qui_a_grossi_reste_un_succes() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let local =
        std::env::temp_dir().join(format!("avash-petit-agrandi-{}.bin", std::process::id()));
    let _ = std::fs::remove_file(&local);

    let n = sftp
        .download_with("/srv/petit-agrandi.bin", &local, |_, _| {})
        .await
        .expect("un fichier complet, même plus gros qu'annoncé, doit réussir");

    assert_eq!(n, 40, "les 40 octets réellement servis sont écrits");
    assert_eq!(
        std::fs::read(&local).unwrap(),
        (0..40u8).collect::<Vec<u8>>(),
        "la cible porte les octets servis, pas le préfixe annoncé"
    );
    let partiel = local.with_extension("bin.avash-part");
    assert!(!partiel.exists(), "un .part orphelin est resté");

    let _ = std::fs::remove_file(&local);
    sftp.close().await.unwrap();
}

/// Un utilisateur de la forme `DOMAINE\utilisateur` doit arriver INTACT au serveur.
///
/// C'est la forme d'un compte de domaine (sssd, winbind).
/// La contre-oblique traverse la saisie, l'IPC de Tauri (donc du JSON, où elle
/// s'échappe) et la requête d'authentification SSH : si l'une de ces étapes la
/// mangeait ou la doublait, le serveur verrait un autre compte et refuserait,
/// sans que rien n'indique pourquoi.
#[tokio::test]
async fn un_compte_de_domaine_arrive_intact_au_serveur() {
    let (port, dernier) = spawn_test_sshd_observe().await;
    let _home = virtual_home();

    let auth = avash::ssh::ClientAuth {
        user: "EXEMPLE\\alice".into(),
        key_path: None,
        password: Some(avash::secrets::Zeroizing::new("secret".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");

    assert_eq!(
        dernier.lock().unwrap().as_deref(),
        Some("EXEMPLE\\alice"),
        "le nom de domaine n'est pas arrivé intact"
    );
    session.disconnect().await.unwrap();
}

/// Un serveur qui n'accepte QUE `keyboard-interactive` doit être joignable.
///
/// C'est la configuration courante d'un hôte qui authentifie par PAM :
/// `PasswordAuthentication` désactivé, la conversation confiée à PAM : le
/// client doit basculer seul, comme OpenSSH.
#[tokio::test]
async fn un_serveur_qui_n_accepte_que_pam_est_joignable() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let auth = avash::ssh::ClientAuth {
        user: "pam-seul".into(),
        key_path: None,
        password: Some(avash::secrets::Zeroizing::new("le-bon".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("un serveur en keyboard-interactive doit être joignable");
    session.disconnect().await.unwrap();
}

/// Plusieurs invites masquées d'affilée : chacune reçoit le mot de passe.
#[tokio::test]
async fn plusieurs_invites_masquees_sont_toutes_honorees() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let auth = avash::ssh::ClientAuth {
        user: "pam-double".into(),
        key_path: None,
        password: Some(avash::secrets::Zeroizing::new("le-bon".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    assert!(avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .is_ok());
}

/// Le serveur choisit le nombre d'invites : au-delà de ce qu'un mot de passe
/// justifie (lui et sa confirmation), Avash renonce plutôt que d'en semer
/// autant de copies, qu'il ne peut pas effacer une fois remises à russh.
#[tokio::test]
async fn des_invites_masquees_en_nombre_ne_recoivent_pas_le_mot_de_passe() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let auth = avash::ssh::ClientAuth {
        user: "pam-multiple".into(),
        key_path: None,
        password: Some(avash::secrets::Zeroizing::new("le-bon".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let issue = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
    let Err(e) = issue else {
        panic!("quarante invites masquées ne doivent pas recevoir le mot de passe")
    };
    assert!(e.to_string().contains("invites"), "{e}");
}

/// Une invite EN CLAIR n'est pas un mot de passe (code à usage unique,
/// question de sécurité). Y envoyer le mot de passe le livrerait à l'écran du
/// serveur sans aboutir. On renonce en nommant ce qui était demandé.
#[tokio::test]
async fn une_invite_en_clair_n_est_pas_remplie_avec_le_mot_de_passe() {
    let port = spawn_test_sshd().await;
    let _home = virtual_home();
    let auth = avash::ssh::ClientAuth {
        user: "pam-otp".into(),
        key_path: None,
        password: Some(avash::secrets::Zeroizing::new("le-bon".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let issue = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth).await;
    let Err(e) = issue else {
        panic!("une invite en clair ne doit pas être remplie à l'aveugle")
    };
    let msg = e.to_string();
    assert!(
        msg.contains("Code à usage unique"),
        "l'invite doit être citée : {msg}"
    );
    assert!(
        !msg.contains("le-bon"),
        "le mot de passe ne doit pas fuiter dans le message"
    );
}

/// Une clé chiffrée par phrase de passe ne doit pas faire échouer la connexion
/// avant l'essai de l'agent ou du mot de passe. L'utilisateur « refuse »
/// rejette la clé publique : un agent SSH local ne peut pas aboutir, et l'on
/// éprouve bien le repli par mot de passe.
#[tokio::test]
async fn une_cle_chiffree_ne_bloque_pas_le_repli_mot_de_passe() {
    let port = spawn_test_sshd().await;
    std::sync::LazyLock::force(&HOME_POSE); // pose HOME
    let cle = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let chiffree = cle.encrypt(&mut rand::rng(), "phrase-de-passe").unwrap();
    let pem = chiffree
        .to_openssh(russh::keys::ssh_key::LineEnding::LF)
        .unwrap();
    let path = virtual_home().join(format!("id_chiffree-{}", std::process::id()));
    std::fs::write(&path, pem.as_bytes()).unwrap();
    // Garde-fou : la clé ne doit PAS se charger sans phrase, sinon le test ne
    // prouverait rien.
    assert!(
        russh::keys::load_secret_key(&path, None).is_err(),
        "la clé de test doit être chiffrée"
    );

    // Clé chiffrée + mot de passe accepté : la connexion aboutit par le mot de
    // passe, au lieu d'échouer au chargement de la clé.
    let auth = avash::ssh::ClientAuth {
        user: "refuse".into(),
        key_path: Some(path.clone()),
        password: Some(avash::secrets::Zeroizing::new("le-bon".into())),
        regles: avash::ssh::ReglesSsh::default(),
    };
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("le mot de passe doit prendre le relais d'une clé chiffrée");
    let (out, _) = session.run("echo ok").await.unwrap();
    assert!(out.contains("CMD:echo ok"), "{out:?}");
    session.disconnect().await.unwrap();

    // Sans mot de passe : l'échec porte le marqueur (l'interface demandera un
    // mot de passe) et nomme la clé inutilisable.
    let auth_sans = avash::ssh::ClientAuth {
        user: "refuse".into(),
        key_path: Some(path.clone()),
        password: None,
        regles: avash::ssh::ReglesSsh::default(),
    };
    let err = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth_sans)
        .await
        .err()
        .expect("sans mot de passe, la connexion doit échouer");
    let msg = format!("{err:#}");
    assert!(
        msg.contains(avash::ssh::PASSWORD_REQUIRED),
        "le marqueur d'invite de mot de passe est attendu : {msg}"
    );
    assert!(
        msg.contains("id_chiffree"),
        "la clé inutilisable doit être nommée : {msg}"
    );
    let _ = std::fs::remove_file(&path);
}

// ---------- ProxyJump ----------

#[tokio::test]
async fn proxy_jump_connecte_la_cible_a_travers_un_rebond() {
    // Deux serveurs : un rebond (jump) et la cible. On se connecte a la cible
    // UNIQUEMENT via le rebond, comme `ssh -J jump cible`.
    let jump_port = spawn_test_sshd().await;
    let target_port = spawn_test_sshd().await;
    let hop = avash::ssh::Hop {
        addr: "127.0.0.1".into(),
        port: jump_port,
        auth: test_auth(),
    };
    let mut session =
        avash::ssh::AvashSession::connect_via(&[hop], "127.0.0.1", target_port, &test_auth())
            .await
            .expect("connexion via rebond");
    // On atteint bien la cible : elle repond a l'exec.
    let (out, code) = session.run("echo via-jump").await.unwrap();
    assert!(
        out.contains("CMD:echo via-jump"),
        "réponse de la cible : {out:?}"
    );
    assert_eq!(code, 0);
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn proxy_jump_a_deux_rebonds() {
    // Chaine de deux rebonds avant la cible.
    let j1 = spawn_test_sshd().await;
    let j2 = spawn_test_sshd().await;
    let target = spawn_test_sshd().await;
    let hops = vec![
        avash::ssh::Hop {
            addr: "127.0.0.1".into(),
            port: j1,
            auth: test_auth(),
        },
        avash::ssh::Hop {
            addr: "127.0.0.1".into(),
            port: j2,
            auth: test_auth(),
        },
    ];
    let mut session =
        avash::ssh::AvashSession::connect_via(&hops, "127.0.0.1", target, &test_auth())
            .await
            .expect("connexion via 2 rebonds");
    let (out, _) = session.run("echo deux-rebonds").await.unwrap();
    assert!(out.contains("CMD:echo deux-rebonds"), "{out:?}");
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn un_rebond_a_cle_changee_garde_le_marqueur_sous_le_format_alterne() {
    // `connect_via` enrobe l'échec d'un rebond d'un « Rebond hôte:port » : le
    // `Display` d'anyhow (`to_string()`) n'affiche que ce contexte et perd le
    // marqueur `[AVASH_HOST_KEY_CHANGED]` que l'interface repère par inclusion.
    // `{e:#}` déroule toute la chaîne, marqueur compris.
    let jump_port = spawn_test_sshd().await;
    let _auth = test_auth(); // pose HOME
                             // Fausse clé mémorisée pour le REBOND : sa clé d'hôte « a changé ».
    let decoy = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    // Le port a pu servir à un test précédent, qui y a appris la vraie clé des
    // serveurs de test : on rejoue ce cas à chaque passage. Le leurre doit la
    // remplacer, pas s'y ajouter (voir `testutil::remplacer_par_leurre`).
    avash::testutil::memoriser_cle_hote(
        "127.0.0.1",
        jump_port,
        CLE_HOTE.public_key(),
        &known_hosts,
    )
    .unwrap();
    avash::testutil::remplacer_par_leurre("127.0.0.1", jump_port, decoy.public_key(), &known_hosts)
        .unwrap();

    let hop = avash::ssh::Hop {
        addr: "127.0.0.1".into(),
        port: jump_port,
        auth: test_auth(),
    };
    let err = avash::ssh::AvashSession::connect_via(&[hop], "127.0.0.1", jump_port, &test_auth())
        .await
        .err()
        .expect("une clé de rebond changée doit être refusée");

    let _ = avash::ssh::forget_host_key_at("127.0.0.1", jump_port, &known_hosts);

    let alterne = format!("{err:#}");
    assert!(
        alterne.contains("Rebond"),
        "le contexte du rebond est attendu : {alterne}"
    );
    assert!(
        alterne.contains(avash::ssh::HOST_KEY_CHANGED),
        "le marqueur doit survivre au format alterné : {alterne}"
    );
    assert!(
        !err.to_string().contains(avash::ssh::HOST_KEY_CHANGED),
        "to_string() n'affiche que le contexte externe et perd le marqueur : {err}"
    );
}

#[tokio::test]
async fn connect_via_sans_rebond_equivaut_a_connect() {
    let port = spawn_test_sshd().await;
    let mut session = avash::ssh::AvashSession::connect_via(&[], "127.0.0.1", port, &test_auth())
        .await
        .expect("connexion directe via liste vide");
    let (out, _) = session.run("echo direct").await.unwrap();
    assert!(out.contains("CMD:echo direct"), "{out:?}");
    session.disconnect().await.unwrap();
}

// ---------- known_hosts : oubli d'une clé ----------

#[tokio::test]
async fn forget_host_key_retire_la_cle_apprise() {
    // Fichier known_hosts dedie : aucune dependance a HOME, donc aucune course
    // avec les autres tests (HOME est global au processus).
    let path = std::env::temp_dir().join(format!(
        "avash-kh-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&path);
    let key =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    // Apprend une cle pour un hote fictif dans CE fichier.
    russh::keys::known_hosts::learn_known_hosts_path("10.9.8.7", 2222, key.public_key(), &path)
        .unwrap();

    let before = russh::keys::known_hosts::known_host_keys_path("10.9.8.7", 2222, &path).unwrap();
    assert_eq!(before.len(), 1, "cle apprise");

    let removed = avash::ssh::forget_host_key_at("10.9.8.7", 2222, &path).unwrap();
    assert_eq!(removed, 1);
    let after = russh::keys::known_hosts::known_host_keys_path("10.9.8.7", 2222, &path).unwrap();
    assert!(after.is_empty(), "cle oubliee");

    // Oublier une cle absente ne casse rien.
    assert_eq!(
        avash::ssh::forget_host_key_at("10.9.8.7", 2222, &path).unwrap(),
        0
    );
    let _ = std::fs::remove_file(&path);
}

/// Un commentaire en tête du fichier ne doit pas décaler la numérotation :
/// russh ne compte pas les lignes `# …`, et un oubli qui les compterait
/// retirerait la clé d'un autre hôte, dont le TOFU repartirait de zéro.
#[tokio::test]
async fn forget_host_key_ne_touche_pas_a_un_autre_hote_apres_un_commentaire() {
    let path = std::env::temp_dir().join(format!(
        "avash-kh-cmt-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_file(&path);
    let cle_a =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let cle_b =
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    // Un commentaire, puis deux hôtes distincts. La forme d'une entrée
    // known_hosts est « hôte type base64 » : c'est ce qu'écrit `to_openssh`.
    let ligne = |hote: &str, k: &russh::keys::PrivateKey| {
        format!("{hote} {}\n", k.public_key().to_openssh().unwrap())
    };
    let contenu = format!(
        "# mes serveurs\n{}{}",
        ligne("hoteA", &cle_a),
        ligne("hoteB", &cle_b)
    );
    std::fs::write(&path, &contenu).unwrap();

    let retirees = avash::ssh::forget_host_key_at("hoteB", 22, &path).unwrap();
    assert_eq!(retirees, 1, "une seule clé retirée");
    let reste = std::fs::read_to_string(&path).unwrap();
    assert!(
        reste.contains("hoteA "),
        "la clé de hoteA doit rester :\n{reste}"
    );
    assert!(
        !reste.contains("hoteB "),
        "la clé de hoteB doit partir :\n{reste}"
    );
    assert!(
        reste.contains("# mes serveurs"),
        "le commentaire doit rester"
    );
    // hoteA reste effectivement reconnu par russh après l'opération.
    let a = russh::keys::known_hosts::known_host_keys_path("hoteA", 22, &path).unwrap();
    assert_eq!(a.len(), 1, "hoteA toujours connu");
    let _ = std::fs::remove_file(&path);
}

/// Une ligne de `known_hosts` hachée comme l'écrit `HashKnownHosts yes` :
/// sel, HMAC-SHA1 du nom, les deux en base64.
fn ligne_hachee(nom: &str, cle: &russh::keys::PublicKey) -> String {
    use hmac::{KeyInit as _, Mac as _};
    let sel: [u8; 20] = rand::random();
    let mut mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(&sel).unwrap();
    mac.update(nom.as_bytes());
    format!(
        "|1|{}|{} {}",
        data_encoding::BASE64.encode(&sel),
        data_encoding::BASE64.encode(&mac.finalize().into_bytes()),
        cle.to_openssh().unwrap()
    )
}

/// Se connecte à `localhost:port` après avoir posé `ligne` dans le
/// `known_hosts` partagé, puis retire cette ligne et ce que la connexion a pu
/// apprendre pour ce port, pour ne pas fausser un test qui reprendrait le port.
async fn connecter_localhost_avec_ligne(
    port: u16,
    ligne: &str,
) -> anyhow::Result<avash::ssh::AvashSession> {
    let auth = test_auth();
    let known_hosts = avash::ssh::chemin_known_hosts().unwrap();
    avash::testutil::ajouter_ligne_known_hosts(&known_hosts, ligne).unwrap();
    let issue = avash::ssh::AvashSession::connect("localhost", port, &auth).await;
    let appris = format!("[localhost]:{port} ");
    avash::testutil::retirer_lignes_known_hosts(&known_hosts, &[ligne, &appris]).unwrap();
    issue
}

/// OpenSSH abaisse le nom d'hôte avant de chercher et d'écrire : une clé
/// épinglée sous une autre casse vise le même hôte, et une autre clé présentée
/// est un changement, pas un premier contact.
#[tokio::test]
async fn une_cle_epinglee_sous_une_autre_casse_est_verifiee() {
    let port = spawn_test_sshd().await;
    let leurre = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let ligne = format!(
        "[LocalHost]:{port} {}",
        leurre.public_key().to_openssh().unwrap()
    );
    let issue = connecter_localhost_avec_ligne(port, &ligne).await;
    let e = issue
        .err()
        .expect("une autre clé que celle épinglée doit être refusée");
    assert!(format!("{e:#}").contains("CLÉ D'HÔTE A CHANGÉ"), "{e:#}");
}

/// Une ligne à motif (`*.prod.exemple.fr`, distribuée par une équipe) épingle
/// la clé de tous les hôtes qu'elle couvre, comme chez `ssh(1)`.
#[tokio::test]
async fn une_cle_epinglee_par_un_motif_est_verifiee() {
    let port = spawn_test_sshd().await;
    let leurre = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let ligne = format!(
        "[local*]:{port} {}",
        leurre.public_key().to_openssh().unwrap()
    );
    let issue = connecter_localhost_avec_ligne(port, &ligne).await;
    let e = issue
        .err()
        .expect("une autre clé que celle du motif doit être refusée");
    assert!(format!("{e:#}").contains("CLÉ D'HÔTE A CHANGÉ"), "{e:#}");
}

/// `HashKnownHosts yes` (défaut de Debian et d'Ubuntu) : une entrée hachée
/// épingle la clé comme une entrée en clair, dans les deux sens.
#[tokio::test]
async fn une_entree_hachee_est_verifiee_dans_les_deux_sens() {
    let port = spawn_test_sshd().await;
    let leurre = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let nom = format!("[localhost]:{port}");
    let issue =
        connecter_localhost_avec_ligne(port, &ligne_hachee(&nom, leurre.public_key())).await;
    let e = issue
        .err()
        .expect("une clé changée face à une entrée hachée doit être refusée");
    assert!(format!("{e:#}").contains("CLÉ D'HÔTE A CHANGÉ"), "{e:#}");

    let session = connecter_localhost_avec_ligne(port, &ligne_hachee(&nom, CLE_HOTE.public_key()))
        .await
        .expect("la vraie clé, hachée, est reconnue");
    assert_eq!(
        session.securite().cle_hote,
        Some(avash::ssh::EtatCleHote::Connue),
        "reconnue, pas apprise une seconde fois"
    );
    session.disconnect().await.unwrap();
}

// ---------- Transferts : dossiers, reprise, bandes montantes, annulation, relais ----------

/// Un dossier temporaire à ce test, vide.
fn dossier_temp(nom: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("avash-transferts-{}-{nom}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// Un contenu où chaque octet dépend de sa position : un réassemblage faux se voit.
fn motif(n: usize, graine: u32) -> Vec<u8> {
    (0..n)
        .map(|i| ((i as u32).wrapping_mul(31).wrapping_add(graine) % 251) as u8)
        .collect()
}

async fn sftp_de_test() -> avash::sftp::SftpHandle {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    avash::sftp::SftpHandle::open(session).await.unwrap()
}

/// Un dossier distant entier arrive avec ses sous-dossiers, ses fichiers
/// (dont un assez gros pour les bandes) et ses dossiers vides.
#[tokio::test]
async fn un_dossier_distant_se_telecharge_entier() {
    let gros = motif(300 * 1024, 1);
    fs_poser("/fs/dl/a.txt", b"alpha");
    fs_poser("/fs/dl/sous/b.bin", &gros);
    fs_dossiers()
        .as_mut()
        .unwrap()
        .insert("/fs/dl/vide".to_owned());
    let sftp = sftp_de_test().await;
    let local = dossier_temp("dl");
    let mut dernier = avash::sftp::Avancement::default();
    let n = sftp
        .download_dir_with("/fs/dl", &local, None, |a| {
            dernier = a;
        })
        .await
        .unwrap();
    assert_eq!(n as usize, 5 + gros.len());
    assert_eq!(std::fs::read(local.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(
        std::fs::read(local.join("sous").join("b.bin")).unwrap(),
        gros
    );
    assert!(local.join("vide").is_dir(), "le dossier vide est recréé");
    assert_eq!((dernier.termines, dernier.nombre, dernier.fait), (2, 2, n));
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Un dossier local entier part avec son arborescence ; le gros fichier
/// arrive à l'octet près.
#[tokio::test]
async fn un_dossier_local_se_televerse_entier() {
    let gros = motif(300 * 1024 + 11, 2);
    let local = dossier_temp("up");
    std::fs::create_dir_all(local.join("sous").join("creux")).unwrap();
    std::fs::write(local.join("a.txt"), b"alpha").unwrap();
    std::fs::write(local.join("sous").join("b.bin"), &gros).unwrap();
    let sftp = sftp_de_test().await;
    let mut dernier = avash::sftp::Avancement::default();
    let n = sftp
        .upload_dir_with(&local, "/fs/up/arbre", None, |a| {
            dernier = a;
        })
        .await
        .unwrap();
    assert_eq!(n as usize, 5 + gros.len());
    assert_eq!(fs_lire("/fs/up/arbre/a.txt").unwrap(), b"alpha");
    assert_eq!(fs_lire("/fs/up/arbre/sous/b.bin").unwrap(), gros);
    assert!(fs_est_dossier("/fs/up/arbre/sous/creux"));
    assert_eq!((dernier.termines, dernier.nombre), (2, 2));
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Annulé en route, un téléchargement garde son `.part` et sa carte ; relancé,
/// il rend le fichier entier et ne laisse aucune trace.
///
/// Huit mégaoctets : huit bandes de seize blocs. Avec deux blocs par bande,
/// les bandes pourraient finir avant que la boucle de progression, qui pose le
/// drapeau, ne les ait vues. Le drapeau est vérifié par chaque bande avant
/// chaque bloc : avec seize blocs par bande, il est vu.
#[tokio::test]
async fn un_telechargement_annule_reprend_et_rend_le_fichier_entier() {
    let gros = motif(8 * 1024 * 1024, 3);
    fs_poser("/fs/reprise/gros.bin", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("reprise").join("gros.bin");
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let issue = sftp
        .download_reprise(
            "/fs/reprise/gros.bin",
            &local,
            Some(&annulation),
            move |fait, _| {
                if fait >= 1024 * 1024 {
                    a.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        )
        .await;
    let e = issue.expect_err("l'annulation doit se voir");
    assert!(e.to_string().contains(avash::sftp::ANNULE), "{e:#}");
    let partiel = local.with_file_name("gros.bin.avash-part");
    let carte = local.with_file_name("gros.bin.avash-part.reprise");
    // La carte n'existe que si une bande a fini avant l'annulation, ce que
    // huit bandes menées de front ne garantissent pas ; le .part, lui, reste.
    assert!(partiel.exists(), "le .part reste pour la reprise");
    let n = sftp
        .download_reprise("/fs/reprise/gros.bin", &local, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    assert_eq!(
        std::fs::read(&local).unwrap(),
        gros,
        "le fichier repris est faux"
    );
    assert!(
        !partiel.exists() && !carte.exists(),
        "plus de trace après la reprise"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// La reprise ne redemande pas les bandes que la carte dit complètes : avec
/// une carte posée à la main (première et dernière bandes faites, leurs
/// octets déjà dans le `.part`), aucune lecture ne tombe dans ces bandes, et
/// le fichier rendu est entier. Déterministe, là où l'annulation en cours de
/// route ne garantit pas qu'une bande ait fini.
#[tokio::test]
async fn la_reprise_ne_relit_pas_les_bandes_que_la_carte_dit_faites() {
    let gros = motif(2 * 1024 * 1024, 5);
    fs_poser("/fs/reprise2/gros.bin", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("reprise2").join("gros.bin");
    let partiel = local.with_file_name("gros.bin.avash-part");
    let carte = local.with_file_name("gros.bin.avash-part.reprise");
    // Huit bandes de 256 Kio : la première et la dernière sont « faites ».
    let bande = 256 * 1024u64;
    let faites = vec![(0, bande), (7 * bande, 8 * bande)];
    let mut part = vec![0u8; gros.len()];
    for (d, f) in &faites {
        let (d, f) = (*d as usize, *f as usize);
        part[d..f].copy_from_slice(&gros[d..f]);
    }
    std::fs::write(&partiel, &part).unwrap();
    // Même taille et même date que le serveur de test, même source : la
    // carte vaut.
    std::fs::write(
        &carte,
        serde_json::json!({
            "taille": gros.len(), "mtime": 1_700_000_000u64, "faites": faites,
            "source": "/fs/reprise2/gros.bin",
        })
        .to_string(),
    )
    .unwrap();

    fs_oublier_lectures();
    let n = sftp
        .download_reprise("/fs/reprise2/gros.bin", &local, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    assert_eq!(
        std::fs::read(&local).unwrap(),
        gros,
        "le fichier repris est faux"
    );
    assert!(
        !partiel.exists() && !carte.exists(),
        "plus de trace après la reprise"
    );
    let lectures = fs_lectures_de("/fs/reprise2/gros.bin");
    assert!(!lectures.is_empty(), "les six bandes manquantes se lisent");
    for o in lectures {
        assert!(
            !faites.iter().any(|(d, f)| *d <= o && o < *f),
            "la reprise a relu le décalage {o}, dans une bande déjà faite {faites:?}"
        );
    }
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Une carte disant une bande « faite » alors que le `.part` est plus court
/// que cette bande ne doit pas promouvoir un fichier faux.
///
/// Après une coupure de courant, la carte durable peut promettre une bande
/// que le `.part` n'a pas reçue : sans contrôle, la reprise promouvrait un
/// fichier troué. Ici, la carte annonce `(0, bande)` faite mais le `.part`
/// s'arrête à `bande / 2` : la reprise doit refuser cette carte, relire la
/// bande 0 et rendre le fichier entier.
#[tokio::test]
async fn une_carte_de_reprise_survit_a_un_part_tronque() {
    let gros = motif(2 * 1024 * 1024, 6);
    fs_poser("/fs/reprise3/gros.bin", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("reprise3").join("gros.bin");
    let partiel = local.with_file_name("gros.bin.avash-part");
    let carte = local.with_file_name("gros.bin.avash-part.reprise");
    // Huit bandes de 256 Kio : la carte prétend la première faite, mais le
    // `.part` s'arrête au milieu de cette bande (crash entre la donnée non
    // durable et la carte durable).
    let bande = 256 * 1024u64;
    let faites = vec![(0u64, bande)];
    let tronque = (bande / 2) as usize;
    std::fs::write(&partiel, &gros[..tronque]).unwrap();
    std::fs::write(
        &carte,
        serde_json::json!({
            "taille": gros.len(), "mtime": 1_700_000_000u64, "faites": faites,
            "source": "/fs/reprise3/gros.bin",
        })
        .to_string(),
    )
    .unwrap();

    let n = sftp
        .download_reprise("/fs/reprise3/gros.bin", &local, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    assert_eq!(
        std::fs::read(&local).unwrap(),
        gros,
        "un .part tronqué sous une carte optimiste ne doit pas être promu tel quel"
    );
    assert!(
        !partiel.exists() && !carte.exists(),
        "plus de trace après la reprise"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Même chose en montée : la carte `.envoi.reprise` note ce qui est
/// sûrement écrit, la reprise repart de là et le fichier distant finit entier.
///
/// Une annulation vide la file d'écritures puis inscrit TOUT ce qui est parti
/// (`fait`, et non le dernier point de contrôle) : l'annulation étant levée dès
/// 9 Mio, multiple de 64 Kio, la reprise repart pile de 9 Mio, et la seconde
/// passe n'écrit que la fin.
#[tokio::test]
async fn un_envoi_annule_reprend_sans_renvoyer_les_bandes_faites() {
    let gros = motif(12 * 1024 * 1024 + 5, 4);
    let local = dossier_temp("envoi").join("gros.bin");
    std::fs::write(&local, &gros).unwrap();
    let sftp = sftp_de_test().await;
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let issue = sftp
        .upload_reprise(
            &local,
            "/fs/envoi/gros.bin",
            true,
            Some(&annulation),
            move |fait, _| {
                if fait >= 9 * 1024 * 1024 {
                    a.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        )
        .await;
    assert!(issue.is_err());
    let partiel = &sftp.partiel_d_envoi(&local, "/fs/envoi/gros.bin");
    let carte = sftp.carte_d_envoi(&local, partiel).unwrap();
    assert!(carte.exists(), "la carte d'envoi reste");
    assert!(
        fs_lire("/fs/envoi/gros.bin").is_none(),
        "un envoi interrompu ne laisse pas de fichier tronqué sous le nom attendu"
    );
    assert!(
        !local.with_file_name("gros.bin.envoi.reprise").exists(),
        "aucune carte à côté du fichier envoyé"
    );
    let mut premiere = None;
    fs_oublier_octets_ecrits(partiel);
    let n = sftp
        .upload_reprise(&local, "/fs/envoi/gros.bin", true, None, |fait, _| {
            premiere.get_or_insert(fait);
        })
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    let reprise = 9 * 1024 * 1024u64;
    assert_eq!(
        premiere,
        Some(reprise),
        "la reprise repart de tout ce que l'annulation a vidé"
    );
    assert_eq!(
        fs_octets_ecrits(partiel),
        gros.len() as u64 - reprise,
        "la seconde passe ne réécrit que la fin"
    );
    assert_eq!(fs_lire("/fs/envoi/gros.bin").unwrap(), gros);
    assert!(fs_lire(partiel).is_none(), "renommé, pas recopié");
    assert!(!carte.exists());
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Ajoute `n` octets à la fin d'un fichier local, comme un journal vivant.
fn faire_grossir(chemin: &std::path::Path, n: usize) {
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(chemin)
        .unwrap();
    f.write_all(&motif(n, 9)).unwrap();
}

/// Un fichier local qui grossit pendant l'envoi (journal vivant) est tenu pour
/// complet, comme dans `upload_with` et le téléchargement : tout part, et le
/// total annoncé suit ce qui part, sans que la progression dépasse 100 %.
#[tokio::test]
async fn un_fichier_qui_grossit_pendant_l_envoi_ne_depasse_pas_cent_pour_cent() {
    let gros = motif(3 * 1024 * 1024, 5);
    let local = dossier_temp("grossit").join("journal.log");
    std::fs::write(&local, &gros).unwrap();
    let sftp = sftp_de_test().await;
    let mut grossi = false;
    let mut annonces: Vec<(u64, u64)> = Vec::new();
    let n = sftp
        .upload_reprise(
            &local,
            "/fs/grossit/journal.log",
            true,
            None,
            |fait, total| {
                if !grossi && fait > 0 {
                    grossi = true;
                    faire_grossir(&local, 300_000);
                }
                annonces.push((fait, total));
            },
        )
        .await
        .expect("un fichier qui a grossi reste un envoi complet");
    assert_eq!(n as usize, gros.len() + 300_000);
    assert!(
        annonces.iter().all(|(fait, total)| fait <= total),
        "progression au-delà du total : {:?}",
        annonces.iter().find(|(f, t)| f > t)
    );
    assert_eq!(annonces.last(), Some(&(n, n)), "100 % à la fin, pas plus");
    assert_eq!(
        fs_lire("/fs/grossit/journal.log").unwrap(),
        std::fs::read(&local).unwrap()
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Même cas côté dossier : le total d'un dossier est fixé au parcours, et un
/// fichier qui grossit pendant l'envoi ne doit pas le faire dépasser.
#[tokio::test]
async fn un_dossier_dont_un_fichier_grossit_ne_depasse_pas_cent_pour_cent() {
    let racine = dossier_temp("grossit-dossier");
    std::fs::write(racine.join("journal.log"), motif(3 * 1024 * 1024, 6)).unwrap();
    let sftp = sftp_de_test().await;
    let mut grossi = false;
    let mut depasse: Option<(u64, u64)> = None;
    let journal = racine.join("journal.log");
    sftp.upload_dir_with(&racine, "/fs/grossit-dossier", None, |a| {
        if !grossi && a.fait > 0 {
            grossi = true;
            faire_grossir(&journal, 300_000);
        }
        if a.fait > a.total {
            depasse.get_or_insert((a.fait, a.total));
        }
    })
    .await
    .expect("le dossier part en entier");
    assert_eq!(depasse, None, "progression du dossier au-delà du total");
    assert_eq!(
        fs_lire("/fs/grossit-dossier/journal.log").unwrap(),
        std::fs::read(&journal).unwrap()
    );
    let _ = std::fs::remove_dir_all(&racine);
    sftp.close().await.unwrap();
}

/// Un partiel d'envoi plus court que sa carte ne le promet (serveur nettoyé, disque
/// restauré) ne vaut plus : l'envoi repart de zéro.
#[tokio::test]
async fn un_partiel_d_envoi_raccourci_repart_de_zero() {
    let gros = motif(12 * 1024 * 1024 + 5, 7);
    let local = dossier_temp("raccourci").join("gros.bin");
    std::fs::write(&local, &gros).unwrap();
    let sftp = sftp_de_test().await;
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let issue = sftp
        .upload_reprise(
            &local,
            "/fs/raccourci/gros.bin",
            true,
            Some(&annulation),
            move |fait, _| {
                if fait >= 9 * 1024 * 1024 {
                    a.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        )
        .await;
    assert!(issue.is_err());
    assert!(sftp
        .carte_d_envoi(
            &local,
            &sftp.partiel_d_envoi(&local, "/fs/raccourci/gros.bin")
        )
        .unwrap()
        .exists());
    fs_poser(
        &sftp.partiel_d_envoi(&local, "/fs/raccourci/gros.bin"),
        &gros[..1024 * 1024],
    );
    sftp.upload_reprise(&local, "/fs/raccourci/gros.bin", true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(fs_lire("/fs/raccourci/gros.bin").unwrap(), gros);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Un nom apparu pendant l'envoi n'est pas écrasé ; un dépôt où l'on ne peut pas
/// renommer reçoit le fichier directement ; deux envois vers le même nom ne se
/// mêlent pas.
#[tokio::test]
async fn un_envoi_se_termine_sans_jamais_ecraser_ni_se_meler() {
    let contenu = motif(300 * 1024, 71);
    let dir = dossier_temp("envoi-fin");
    let (a, b) = (dir.join("a.bin"), dir.join("b.bin"));
    std::fs::write(&a, &contenu).unwrap();
    std::fs::write(&b, motif(300 * 1024, 72)).unwrap();
    let sftp = sftp_de_test().await;
    let apparu = "/fs/envoi-fin/apparu.bin";
    let e = sftp
        .upload_reprise(&a, apparu, true, None, |_, _| fs_poser(apparu, b"un autre"))
        .await
        .expect_err("apparu pendant l'envoi");
    assert!(
        e.to_string().contains("apparu.bin.") && e.to_string().contains(".avash-part"),
        "{e:#}"
    );
    assert_eq!(fs_lire(apparu).unwrap(), b"un autre");
    let depot = "/fs/envoi-fin/sansrenommage/x.bin";
    sftp.upload_reprise(&a, depot, true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(fs_lire(depot).unwrap(), contenu);
    assert!(fs_lire(&format!("{depot}.avash-part")).is_none());
    let meme = "/fs/envoi-fin/meme.bin";
    let (un, deux) = tokio::join!(
        sftp.upload_reprise(&a, meme, true, None, |_, _| {}),
        sftp.upload_reprise(&b, meme, true, None, |_, _| {}),
    );
    assert!(un.is_ok() && deux.is_err(), "{un:?} {deux:?}");
    assert_eq!(fs_lire(meme).unwrap(), contenu);
    // Un nom aux limites du disque : le provisoire, plus long, se raccourcit.
    let long = format!("/fs/envoi-fin/{}", "é".repeat(125));
    sftp.upload_reprise(&a, &long, true, None, |_, _| {})
        .await
        .unwrap();
    let recu = dir.join("é".repeat(125));
    sftp.download_reprise(&long, &recu, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(&recu).unwrap(), contenu);
    let _ = std::fs::remove_dir_all(&dir);
    sftp.close().await.unwrap();
}

/// `create(remote)` tronquerait une cible du même nom sans un mot. Avec
/// `refuser_ecrasement`, une cible distante déjà présente fait refuser l'envoi et
/// reste intacte ; vers un chemin libre, le même envoi passe.
#[tokio::test]
async fn un_envoi_unitaire_ne_remplace_pas_une_cible_existante() {
    let sftp = sftp_de_test().await;
    let local = dossier_temp("envoi_ecrase").join("note.txt");
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    std::fs::write(&local, b"nouveau contenu").unwrap();
    fs_poser("/fs/ecrase/note.txt", b"precieux, a garder");

    let issue = sftp
        .upload_reprise(&local, "/fs/ecrase/note.txt", true, None, |_, _| {})
        .await;
    assert!(
        issue.is_err(),
        "un envoi ne doit pas écraser une cible existante"
    );
    assert_eq!(
        fs_lire("/fs/ecrase/note.txt").as_deref(),
        Some(&b"precieux, a garder"[..]),
        "la cible existante doit rester intacte"
    );

    // Vers un chemin libre, le même envoi passe.
    let n = sftp
        .upload_reprise(&local, "/fs/ecrase/neuf.txt", true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(n, b"nouveau contenu".len() as u64);
    assert_eq!(fs_lire("/fs/ecrase/neuf.txt").unwrap(), b"nouveau contenu");

    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Une source illisible (lien symbolique vers un fichier supprimé) ne doit pas
/// valoir `total = 0` : elle échoue SANS créer ni tronquer la cible.
#[tokio::test]
async fn relayer_vers_echoue_sur_une_source_illisible_sans_toucher_la_cible() {
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    // Cible préexistante non vide : elle ne doit être ni tronquée ni écrasée.
    fs_poser("/fs/relaisko/garde.txt", b"contenu-precieux");

    let issue = source
        .relayer_vers(
            "/fs/relaisko/absente.log",
            &cible,
            "/fs/relaisko/garde.txt",
            false,
            None,
            |_, _| {},
        )
        .await;
    assert!(issue.is_err(), "une source illisible doit échouer");
    assert_eq!(
        fs_lire("/fs/relaisko/garde.txt").as_deref(),
        Some(&b"contenu-precieux"[..]),
        "la cible existante doit rester intacte"
    );

    // Vers une cible neuve : aucun fichier vide ne doit être créé.
    let issue2 = source
        .relayer_vers(
            "/fs/relaisko/absente2.log",
            &cible,
            "/fs/relaisko/neuf.bin",
            false,
            None,
            |_, _| {},
        )
        .await;
    assert!(issue2.is_err(), "une source illisible doit échouer");
    assert!(
        fs_lire("/fs/relaisko/neuf.bin").is_none(),
        "aucune cible vide ne doit être créée"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Avec `refuser_ecrasement`, une cible existante chez l'autre hôte fait
/// refuser la copie et reste intacte (le serveur en mémoire honore
/// `OpenFlags::TRUNCATE`, la troncature serait donc visible sinon).
#[tokio::test]
async fn relayer_vers_ne_remplace_pas_une_cible_existante() {
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    fs_poser("/fs/copie/src.bin", &motif(200 * 1024, 7));
    fs_poser("/fs/copie/deja.bin", b"a garder chez la cible");

    let issue = source
        .relayer_vers(
            "/fs/copie/src.bin",
            &cible,
            "/fs/copie/deja.bin",
            true,
            None,
            |_, _| {},
        )
        .await;
    assert!(
        issue.is_err(),
        "la copie ne doit pas écraser une cible existante"
    );
    assert_eq!(
        fs_lire("/fs/copie/deja.bin").as_deref(),
        Some(&b"a garder chez la cible"[..]),
        "la cible existante doit rester intacte"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un fichier en lecture seule s'envoie, se renvoie et se copie d'un hôte à
/// l'autre ; un dépôt qui refuse le nom provisoire reçoit le fichier quand même.
#[cfg(unix)]
#[tokio::test]
async fn un_fichier_en_lecture_seule_se_transfere_et_se_retransfere() {
    use std::os::unix::fs::PermissionsExt as _;
    let contenu = motif(3 * 1024 * 1024, 8);
    let dir = dossier_temp("lecture-seule");
    let local = dir.join("objet");
    std::fs::write(&local, &contenu).unwrap();
    std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o444)).unwrap();
    let (source, cible) = (sftp_de_test().await, sftp_de_test().await);
    for tour in 0..2 {
        let b = source
            .upload_dir_bilan(&dir, "/fs/lecture-seule", None, |_| {})
            .await
            .unwrap();
        assert!(b.refuses.is_empty(), "tour {tour} : {:?}", b.refuses);
    }
    fs_poser_attributs("/fs/lecture-seule/objet", (0o444, 1000, 1000));
    source
        .relayer_vers(
            "/fs/lecture-seule/objet",
            &cible,
            "/fs/lecture-seule/copie",
            true,
            None,
            |_, _| {},
        )
        .await
        .expect("la source en 0444 se copie");
    assert!(fs_lire("/fs/lecture-seule/copie").unwrap() == contenu);
    source
        .upload_reprise(&local, "/fs/sansprovisoire/objet", true, None, |_, _| {})
        .await
        .expect("sous le nom demandé, alors");
    // Ni renommage ni suppression : l'envoi réussit, et le reste se dit une fois.
    let depot = "/fs/sansrenommage/sansretrait";
    let b = source
        .upload_dir_bilan(&dir, depot, None, |_| {})
        .await
        .expect("le dossier arrive entier");
    assert!(b.refuses.is_empty(), "{:?}", b.refuses);
    assert!(fs_lire(&format!("{depot}/objet")).unwrap() == contenu);
    let restes = source.restes_de(depot);
    assert_eq!(restes.len(), 1, "{restes:?}");
    assert_eq!(source.restes_de(depot), Vec::<String>::new());
    // Le serveur est connu : l'envoi suivant n'essaie plus de nom provisoire.
    source
        .upload_reprise(&local, &format!("{depot}/second"), true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(source.restes_de(depot), Vec::<String>::new());
    assert!(fs_lire("/fs/sansprovisoire/objet").unwrap() == contenu);
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un gros fichier illisible d'un dossier ne laisse ni partiel ni carte, et le
/// dossier garde sa marque : le relancer le complète, au même endroit.
#[tokio::test]
async fn un_gros_fichier_refuse_ne_laisse_rien_et_le_dossier_se_complete() {
    let gros = motif(1024 * 1024, 5);
    fs_poser("/fs/journaux-dl/ok.bin", b"lisible");
    fs_poser("/fs/journaux-dl/secret-refus.log", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("dl-refuse").join("recu");
    let b = sftp
        .download_dir_bilan("/fs/journaux-dl", &local, None, |_| {})
        .await
        .unwrap();
    assert_eq!(b.refuses, ["secret-refus.log"]);
    let noms: Vec<String> = std::fs::read_dir(&local)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(noms, ["ok.bin"], "aucun reste");
    assert!(local.with_file_name("recu.avash-part").exists());
    sftp.close().await.unwrap();
}

/// Le nom d'un partiel se devine : un fichier qu'un autre compte y aurait posé,
/// lisible par tous, n'est jamais ouvert ; envoi et relais repartent d'un neuf.
#[cfg(unix)]
#[tokio::test]
async fn un_partiel_pose_par_un_autre_n_est_jamais_ouvert() {
    use std::os::unix::fs::PermissionsExt as _;
    let contenu = motif(3 * 1024 * 1024, 7);
    let local = dossier_temp("partiel-pose").join("cle.bin");
    std::fs::write(&local, &contenu).unwrap();
    std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o600)).unwrap();
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let piege = |chemin: &str| {
        fs_poser(chemin, b"pose par un autre");
        fs_poser_attributs(chemin, (0o666, 4242, 4242));
    };

    piege(&source.partiel_d_envoi(&local, "/fs/pose/cle.bin"));
    source
        .upload_reprise(&local, "/fs/pose/cle.bin", true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(fs_attributs("/fs/pose/cle.bin"), (0o600, 1000, 1000));

    // Le nom du partiel d'un relais, lu pendant une première copie.
    let nom = std::sync::Arc::new(std::sync::Mutex::new(None));
    for _ in 0..2 {
        let vu = nom.clone();
        source
            .relayer_vers(
                "/fs/pose/cle.bin",
                &cible,
                "/fs/pose/copie.bin",
                false,
                None,
                move |_, _| {
                    let partiel = fs_fichiers().as_ref().and_then(|f| {
                        f.keys()
                            .find(|k| k.starts_with("/fs/pose/copie") && k.ends_with(".avash-part"))
                            .cloned()
                    });
                    if partiel.is_some() {
                        *vu.lock().unwrap() = partiel;
                    }
                },
            )
            .await
            .unwrap();
        assert_eq!(fs_attributs("/fs/pose/copie.bin").0, 0o600);
        assert_eq!(fs_attributs("/fs/pose/copie.bin").1, 1000);
        let partiel = nom.lock().unwrap().clone().expect("un partiel");
        fs_fichiers().as_mut().unwrap().remove("/fs/pose/copie.bin");
        piege(&partiel);
    }
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un relais annulé en route ne doit pas laisser chez la cible un fichier
/// tronqué et troué à la place de l'homologue valide, surtout en mode fusion
/// (`refuser_ecrasement = false`) de la copie de dossier. Le relais écrit dans
/// un partiel et ne touche le fichier final qu'une fois tous les octets arrivés.
#[tokio::test]
async fn le_relais_annule_ne_laisse_pas_de_fichier_tronque() {
    // Huit mégaoctets : huit bandes de seize blocs, chaque bande relit le
    // drapeau avant chaque bloc, l'annulation est vue (même dosage que pour
    // le téléchargement annulé).
    let gros = motif(8 * 1024 * 1024, 9);
    fs_poser("/fs/relaispart/src.bin", &gros);
    fs_poser("/fs/relaispart/deja.bin", b"la version deja chez la cible");
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let issue = source
        .relayer_vers(
            "/fs/relaispart/src.bin",
            &cible,
            "/fs/relaispart/deja.bin",
            // Fusion, comme la copie de dossier : le mode où le fichier
            // homologue déjà présent chez la cible est en jeu.
            false,
            Some(&annulation),
            move |fait, _| {
                if fait >= 1024 * 1024 {
                    a.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        )
        .await;
    let e = issue.expect_err("l'annulation doit se voir");
    assert!(e.to_string().contains(avash::sftp::ANNULE), "{e:#}");
    // Comparaison sans `assert_eq!` : la cible fautive porte des mégaoctets,
    // que le vidage d'un `assert_eq!` déverserait dans le journal de la chaîne.
    let apres = fs_lire("/fs/relaispart/deja.bin");
    assert!(
        apres.as_deref() == Some(&b"la version deja chez la cible"[..]),
        "un relais annulé ne doit pas laisser la cible tronquée (elle porte {} octets)",
        apres.map_or(0, |c| c.len())
    );
    assert!(
        fs_lire("/fs/relaispart/deja.bin.avash-part").is_none(),
        "un relais annulé ne doit pas laisser de partiel chez la cible"
    );

    // Relancé sans annulation, le même relais remplace bien la cible, entière.
    let n = source
        .relayer_vers(
            "/fs/relaispart/src.bin",
            &cible,
            "/fs/relaispart/deja.bin",
            false,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    assert_eq!(fs_lire("/fs/relaispart/deja.bin").unwrap(), gros);
    assert!(
        fs_lire("/fs/relaispart/deja.bin.avash-part").is_none(),
        "le partiel disparaît quand le relais aboutit"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// OpenSSH refuse `SSH_FXP_RENAME` dès que la cible existe : la promotion du
/// partiel passe alors par « écarter la cible, puis renommer ». Le serveur de
/// test refuse comme OpenSSH : on le vérifie d'abord, puis on exige que le
/// relais promeuve quand même son partiel par-dessus l'homologue déjà présent.
#[tokio::test]
async fn le_relais_promeut_son_partiel_meme_quand_le_serveur_refuse_le_renommage() {
    let gros = motif(300 * 1024 + 7, 11);
    fs_poser("/fs/relaisrenom/src.bin", &gros);
    fs_poser("/fs/relaisrenom/deja.bin", b"la version deja chez la cible");
    fs_poser("/fs/relaisrenom/temoin.bin", b"temoin");
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;

    // Sans ce refus, le relais sortirait par la première branche et la seconde
    // (la seule qu'emprunte un vrai serveur) resterait sans épreuve.
    assert!(
        cible
            .rename("/fs/relaisrenom/temoin.bin", "/fs/relaisrenom/deja.bin")
            .await
            .is_err(),
        "le serveur de test doit refuser de renommer sur une cible existante, comme OpenSSH"
    );

    let n = source
        .relayer_vers(
            "/fs/relaisrenom/src.bin",
            &cible,
            "/fs/relaisrenom/deja.bin",
            false,
            None,
            |_, _| {},
        )
        .await
        .expect("le relais doit promouvoir son partiel malgré le refus de renommage");
    assert_eq!(n as usize, gros.len());
    assert_eq!(fs_lire("/fs/relaisrenom/deja.bin").unwrap(), gros);
    assert!(
        fs_lire("/fs/relaisrenom/deja.bin.avash-part").is_none(),
        "le partiel disparaît quand le relais aboutit"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// La promotion du partiel a deux branches : un `rename` direct, atomique, quand
/// le serveur remplace une cible existante à la POSIX, sinon `remove` puis
/// `rename`. Un segment « posix » du chemin rend le serveur de test
/// complaisant pour éprouver la première branche, et le journal des
/// suppressions prouve que la cible n'a jamais été retirée : pas un instant
/// sans fichier chez la cible.
#[tokio::test]
async fn le_relais_promeut_par_renommage_direct_quand_le_serveur_le_permet() {
    let gros = motif(64 * 1024 + 3, 17);
    fs_poser("/fs/posix/src.bin", &gros);
    fs_poser("/fs/posix/deja.bin", b"la version deja chez la cible");
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let n = source
        .relayer_vers(
            "/fs/posix/src.bin",
            &cible,
            "/fs/posix/deja.bin",
            false,
            None,
            |_, _| {},
        )
        .await
        .expect("le relais doit aboutir sur un serveur qui renomme à la POSIX");
    assert_eq!(n as usize, gros.len());
    assert_eq!(fs_lire("/fs/posix/deja.bin").unwrap(), gros);
    assert!(
        fs_lire("/fs/posix/deja.bin.avash-part").is_none(),
        "le partiel disparaît quand le relais aboutit"
    );
    let supprimes = FS_SUPPRESSIONS.lock().await.clone();
    assert!(
        !supprimes.iter().any(|c| c == "/fs/posix/deja.bin"),
        "sur un serveur qui renomme à la POSIX, la cible ne doit jamais être retirée : {supprimes:?}"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// `refuser_ecrasement` protège aussi le partiel chez la cible : copier
/// « rapport.pdf » ne doit pas tronquer un « rapport.pdf.avash-part » présent, qui
/// peut porter les seuls octets complets d'une promotion échouée.
#[tokio::test]
async fn le_relais_qui_refuse_d_ecraser_epargne_aussi_un_partiel_deja_present() {
    fs_poser("/fs/relaisgarde/src.bin", &motif(200 * 1024, 13));
    // Le partiel d'une copie précédente dont la promotion a échoué : ces octets
    // sont la seule copie complète du fichier.
    fs_poser(
        "/fs/relaisgarde/deja.bin.avash-part",
        b"les seuls octets complets",
    );
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;

    source
        .relayer_vers(
            "/fs/relaisgarde/src.bin",
            &cible,
            "/fs/relaisgarde/deja.bin",
            true,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
    assert_eq!(
        fs_lire("/fs/relaisgarde/deja.bin.avash-part").as_deref(),
        Some(&b"les seuls octets complets"[..]),
        "un fichier qui n'est pas à cette copie reste intact"
    );
    assert!(fs_lire("/fs/relaisgarde/deja.bin").is_some());
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un dossier passe d'un serveur à un autre par la machine locale sans rien y écrire :
/// deux serveurs, deux sessions, et les octets identiques à l'arrivée.
#[tokio::test]
async fn un_dossier_se_relaie_d_un_serveur_a_l_autre() {
    let gros = motif(300 * 1024 + 3, 5);
    fs_poser("/fs/relais/src/x.bin", &gros);
    fs_poser("/fs/relais/src/sous/y.txt", b"y");
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let temp = std::env::temp_dir();
    let mut dernier = avash::sftp::Avancement::default();
    // Vérifier après coup laisserait passer un relais qui passe par le disque
    // puis nettoie : on OBSERVE pendant le transfert. À chaque progression,
    // aucun `*.part` du relais ne doit apparaître dans le répertoire temporaire
    // (300 Kio, donc plusieurs bandes et plusieurs rappels).
    let mut vu_part_en_vol = false;
    let n = source
        .relayer_dir_vers("/fs/relais/src", &cible, "/fs/relais/dst", None, |a| {
            dernier = a;
            if let Ok(entrees) = std::fs::read_dir(&temp) {
                if entrees.flatten().any(|e| {
                    let nom = e.file_name();
                    let nom = nom.to_string_lossy();
                    nom.contains("x.bin.avash-part") || nom.contains("y.txt.avash-part")
                }) {
                    vu_part_en_vol = true;
                }
            }
        })
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len() + 1);
    assert_eq!(fs_lire("/fs/relais/dst/x.bin").unwrap(), gros);
    assert_eq!(fs_lire("/fs/relais/dst/sous/y.txt").unwrap(), b"y");
    assert_eq!((dernier.termines, dernier.nombre), (2, 2));
    assert!(
        !vu_part_en_vol,
        "le relais a écrit un .part sur le disque du poste pendant le transfert"
    );
    // Et rien ne subsiste après coup non plus.
    assert!(
        !std::fs::read_dir(&temp)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains("x.bin.avash-part")),
        "le relais a laissé un .part sur le disque du poste"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un lien symbolique (ici cassé, comme un `current -> releases/1.2.3` dont la
/// cible a disparu) dans un dossier distant ne doit pas faire échouer tout le
/// téléchargement : il est ignoré (comme `scp -r` sans `-L`) et le reste arrive.
#[tokio::test]
async fn un_lien_symbolique_dans_un_dossier_ne_casse_pas_le_telechargement() {
    fs_poser("/fs/liens/a.txt", b"alpha");
    fs_poser("/fs/liens/b.txt", b"bravo");
    // Lien cassé « courant » : listé, mais ni ouvrable ni statable.
    fs_poser_lien("/fs/liens/courant", 14);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("liens");
    let mut dernier = avash::sftp::Avancement::default();
    let bilan = sftp
        .download_dir_bilan("/fs/liens", &local, None, |a| {
            dernier = a;
        })
        .await
        .expect("le lien doit être ignoré, pas faire échouer le dossier");
    assert_eq!(bilan.octets, b"alpha".len() as u64 + b"bravo".len() as u64);
    assert_eq!(bilan.liens, ["courant"], "passé, mais dit");
    assert_eq!(std::fs::read(local.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(std::fs::read(local.join("b.txt")).unwrap(), b"bravo");
    assert!(
        !local.join("courant").exists(),
        "le lien n'a pas à être matérialisé en local"
    );
    // Seuls les deux fichiers réguliers comptent, la progression ne compte pas le lien.
    assert_eq!((dernier.termines, dernier.nombre), (2, 2));
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Même cas sur le relais serveur à serveur (`relayer_dir_vers` réutilise
/// `parcourir`) : le lien est ignoré, aucun fichier vide n'est créé à sa place
/// chez la cible.
#[tokio::test]
async fn un_lien_symbolique_dans_un_dossier_ne_casse_pas_le_relais() {
    fs_poser("/fs/lienrelais/src/x.bin", b"donnees");
    fs_poser_lien("/fs/lienrelais/src/courant", 14);
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let mut dernier = avash::sftp::Avancement::default();
    let n = source
        .relayer_dir_vers(
            "/fs/lienrelais/src",
            &cible,
            "/fs/lienrelais/dst",
            None,
            |a| {
                dernier = a;
            },
        )
        .await
        .expect("le lien doit être ignoré, pas faire échouer le relais");
    assert_eq!(n, b"donnees".len() as u64);
    assert_eq!(fs_lire("/fs/lienrelais/dst/x.bin").unwrap(), b"donnees");
    assert!(
        fs_lire("/fs/lienrelais/dst/courant").is_none(),
        "aucun fichier vide ne doit être créé à la place du lien"
    );
    assert_eq!((dernier.termines, dernier.nombre), (1, 1));
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un fichier remplacé chez la cible garde ses droits et son propriétaire : en
/// root, le fichier du service ne devient pas à root ni lisible par tous. Un
/// compte ordinaire, qui ne peut pas rendre un fichier à un autre, écrit dedans.
#[tokio::test]
async fn un_relais_garde_les_droits_et_le_proprietaire_du_fichier_remplace() {
    use avash::testutil::serveur_ssh::{fs_attributs, fs_poser_attributs};
    for racine in ["/fs/droits/root", "/fs/droits/sansroot"] {
        fs_poser(&format!("{racine}/src/secret.env"), b"neuf");
        fs_poser(&format!("{racine}/src/cle"), b"privee");
        fs_poser_attributs(&format!("{racine}/src/cle"), (0o600, 1000, 1000));
        let cible_env = format!("{racine}/dst/secret.env");
        fs_poser(&cible_env, b"un contenu plus long que le neuf");
        fs_poser_attributs(&cible_env, (0o640, 33, 34));
        let (source, cible) = (sftp_de_test().await, sftp_de_test().await);
        source
            .relayer_dir_vers(
                &format!("{racine}/src"),
                &cible,
                &format!("{racine}/dst"),
                None,
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(fs_lire(&cible_env).unwrap(), b"neuf", "{racine}");
        assert_eq!(fs_attributs(&cible_env), (0o640, 33, 34), "{racine}");
        assert!(fs_lire(&format!("{cible_env}.avash-part")).is_none());
        // Un fichier neuf prend les droits de la source.
        let cle = format!("{racine}/dst/cle");
        assert_eq!(fs_attributs(&cle).0, 0o600, "{racine}");
        source.close().await.unwrap();
        cible.close().await.unwrap();
    }
}

/// Une clé privée envoyée ne devient pas lisible par tous ; les liens du dossier
/// envoyé se disent.
#[cfg(unix)]
#[tokio::test]
async fn un_envoi_garde_les_droits_et_dit_les_liens() {
    use avash::testutil::serveur_ssh::fs_attributs;
    use std::os::unix::fs::PermissionsExt as _;
    let local = dossier_temp("envoi-droits").join("d");
    std::fs::create_dir(&local).unwrap();
    for (nom, taille, droits) in [("cle", 10, 0o600), ("deploy.sh", 200 * 1024, 0o755)] {
        std::fs::write(local.join(nom), motif(taille, 7)).unwrap();
        std::fs::set_permissions(local.join(nom), std::fs::Permissions::from_mode(droits)).unwrap();
    }
    std::os::unix::fs::symlink("cle", local.join("actuelle")).unwrap();
    let sftp = sftp_de_test().await;
    let bilan = sftp
        .upload_dir_bilan(&local, "/fs/envoi-droits", None, |_| {})
        .await
        .unwrap();
    assert_eq!(fs_attributs("/fs/envoi-droits/cle").0, 0o600);
    assert_eq!(fs_attributs("/fs/envoi-droits/deploy.sh").0, 0o755);
    assert_eq!(bilan.liens, ["actuelle"]);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Une annulation posée avant le départ arrête tout, en le disant.
#[tokio::test]
async fn un_transfert_annule_avant_de_partir_le_dit() {
    fs_poser("/fs/annule/f.txt", b"abc");
    let sftp = sftp_de_test().await;
    let annulation: avash::sftp::Annulation =
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let local = dossier_temp("annule");
    let e = sftp
        .download_dir_with("/fs/annule", &local, Some(&annulation), |_| {})
        .await
        .expect_err("annulé");
    assert!(e.to_string().contains(avash::sftp::ANNULE), "{e:#}");
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Un serveur qui nomme une entrée « ../evasion.txt » ne doit rien faire
/// écrire hors du dossier local.
#[tokio::test]
async fn un_serveur_qui_nomme_une_entree_hors_du_dossier_est_refuse() {
    fs_dossiers()
        .as_mut()
        .unwrap()
        .insert("/fs/hostile".to_owned());
    let sftp = sftp_de_test().await;
    let local = dossier_temp("hostile").join("recu");
    let e = sftp
        .download_dir_with("/fs/hostile", &local, None, |_| {})
        .await
        .expect_err("le nom doit être refusé");
    assert!(e.to_string().contains("nom interdit"), "{e:#}");
    assert!(
        !local.parent().unwrap().join("evasion.txt").exists(),
        "un fichier a été écrit hors du dossier de réception"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Sous `AVASH_HOME`, les téléchargements restent sous ce toit : le dossier
/// Téléchargements de l'utilisateur ne doit pas recevoir les fichiers d'un bac à
/// sable (`dirs::download_dir()` ignore la variable sous Windows). Le
/// sous-dossier des téléchargements est pris dès qu'il existe.
#[test]
fn sous_avash_home_les_telechargements_restent_sous_le_foyer() {
    std::sync::LazyLock::force(&HOME_POSE);
    let foyer = std::path::PathBuf::from(std::env::var_os("AVASH_HOME").unwrap());
    assert!(
        avash::sftp::default_local_dir().starts_with(&foyer),
        "{:?} hors de {foyer:?}",
        avash::sftp::default_local_dir()
    );
    let telechargements = foyer.join("Téléchargements");
    std::fs::create_dir_all(&telechargements).unwrap();
    assert_eq!(avash::sftp::default_local_dir(), telechargements);
}

/// Le plafond de sortie d'une commande est d'un mébioctet, pas de deux
/// kibioctets : trois kilo-octets reviennent entiers, par `run` comme par
/// `run_avec_agent`, qui rend aussi la sortie et le code. Tue les mutants
/// `Ok((String::new(), 0))`, `1024 + 1024` et `<` sur le plafond.
#[tokio::test]
async fn les_deux_executions_rendent_toute_une_sortie_de_trois_kilo_octets() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    let long = "x".repeat(3000);
    let (out, code) = session.run(&format!("echo {long}")).await.unwrap();
    assert_eq!(code, 0);
    assert!(
        out.contains(&long) && !out.contains("tronquée"),
        "sortie coupée : {} octets",
        out.len()
    );
    let (out, code) = session
        .run_avec_agent(&format!("echo {long} ; exit 7"), None)
        .await
        .unwrap();
    assert_eq!(code, 7, "le code de sortie de run_avec_agent");
    assert!(
        out.contains("CMD:echo") && out.contains(&long) && !out.contains("tronquée"),
        "sortie de run_avec_agent : {} octets",
        out.len()
    );
    session.disconnect().await.unwrap();
}

/// Rien ne garantit qu'un bloc `CHANNEL_DATA` s'arrête sur une frontière de
/// caractère : décodée bloc par bloc, un « é » coupé deviendrait deux U+FFFD.
/// Le serveur de test coupe ici deux caractères entre deux blocs.
#[tokio::test]
async fn un_caractere_coupe_entre_deux_blocs_reste_entier() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    let (out, code) = session.run("UTF8_COUPE").await.unwrap();
    assert_eq!(code, 0);
    assert_eq!(out, "avant é après", "sortie de run");
    let (out, code) = session.run_avec_agent("UTF8_COUPE", None).await.unwrap();
    assert_eq!(code, 0);
    assert_eq!(out, "avant é après", "sortie de run_avec_agent");
    session.disconnect().await.unwrap();
}

/// Une copie directe (scp) interrompue, canal fermé sans statut, ne doit pas
/// passer pour réussie : sans statut de sortie, la commande échoue.
#[tokio::test]
async fn run_avec_agent_echoue_quand_le_canal_ferme_sans_statut() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    // Le serveur de test ferme le canal sans exit-status sur ce marqueur.
    let err = session
        .run_avec_agent("echo SANS_STATUT", None)
        .await
        .expect_err("une fermeture sans statut doit échouer");
    assert!(
        err.to_string().contains("sans code de sortie"),
        "message inattendu : {err}"
    );
    // Une commande normale, elle, rend toujours son code.
    let (_out, code) = session
        .run_avec_agent("echo ok ; exit 3", None)
        .await
        .unwrap();
    assert_eq!(code, 3);
}

/// Dans `run_avec_agent`, le bras `ExitSignal` doit aussi fermer le canal :
/// `russh::Channel` n'envoie PAS de `CHANNEL_CLOSE` à sa chute et le client
/// réalimente sa fenêtre, si bien qu'une copie directe tuée par un signal
/// laisserait un canal exec que le serveur alimenterait toute la vie de la
/// session.
///
/// Le serveur de test émet `exit-signal` PUIS garde le canal ouvert en
/// continuant d'émettre : seule la fermeture par le client peut l'arrêter, et
/// `close_recu` en est la preuve (il n'est levé que par un vrai `CHANNEL_CLOSE`
/// venu du client, pas par la chute silencieuse du canal).
#[tokio::test]
async fn run_avec_agent_ferme_le_canal_quand_la_commande_est_tuee_par_un_signal() {
    use std::sync::atomic::Ordering;
    let (port, etat) = spawn_test_sshd_inondation().await;
    let auth = test_auth();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    // On repart de zéro : seule la fermeture du canal de CETTE commande compte.
    etat.close_recu.store(false, Ordering::SeqCst);
    let err = session
        .run_avec_agent("echo SIGNAL_SANS_CLOTURE", None)
        .await
        .expect_err("une commande tuée par un signal ne doit pas passer pour un succès");
    assert!(
        err.to_string().contains("interrompue par un signal"),
        "le message doit nommer le signal : {err}"
    );
    // La fermeture part juste avant que l'erreur ne remonte ; on laisse au
    // serveur le temps de la constater plutôt que de courir après l'ordonnanceur.
    for _ in 0..100 {
        if etat.close_recu.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        etat.close_recu.load(Ordering::SeqCst),
        "le canal exec doit être refermé même quand la commande meurt d'un signal : \
         sans CHANNEL_CLOSE, le serveur continue d'alimenter la fenêtre ({} octets déjà remis)",
        etat.octets.load(Ordering::SeqCst)
    );
}

/// Contre un serveur durci `AllowAgentForwarding no` (`CHANNEL_FAILURE`), le
/// verdict de redirection est consommé AVANT `exec` : un refus rend une erreur
/// qui nomme la vraie cause, au lieu d'un `scp` qui échouerait en accusant la
/// clé ; une acceptation laisse la commande se dérouler normalement.
///
/// Le simulacre émet un vrai `CHANNEL_SUCCESS`/`CHANNEL_FAILURE` dans
/// `agent_request` (« sans-agent » = refus) : le défaut de russh 0.63
/// répondrait par un message GLOBAL invisible du client (cf. le handler).
#[tokio::test]
async fn run_avec_agent_signale_le_refus_de_redirection_d_agent() {
    let port = spawn_test_sshd().await;
    // Compte refusé pour la redirection : le serveur répond CHANNEL_FAILURE.
    let auth_refuse = avash::ssh::ClientAuth {
        user: "sans-agent".into(),
        key_path: Some(temp_key_path()),
        password: None,
        regles: avash::ssh::ReglesSsh::default(),
    };
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth_refuse)
        .await
        .expect("connexion");
    let err = session
        .run_avec_agent("true", None)
        .await
        .expect_err("un refus de redirection d'agent doit échouer");
    assert!(
        err.to_string().contains("refuse la redirection d'agent"),
        "le message doit nommer le refus de redirection, pas la clé : {err}"
    );

    // Le chemin passant, lui, se déroule : le serveur accepte la redirection
    // (CHANNEL_SUCCESS) et la commande rend sa sortie et son code.
    let auth_ok = test_auth();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth_ok)
        .await
        .expect("connexion");
    let (out, code) = session
        .run_avec_agent("echo ok ; exit 5", None)
        .await
        .expect("une redirection acceptée laisse la commande aboutir");
    assert_eq!(code, 5);
    assert!(out.contains("CMD:echo"), "sortie inattendue : {out}");

    // `sshd` refuse toute demande après la première, qui sert encore : la copie
    // directe enchaîne `ssh -V` et `scp`, et peut se refaire dans le même onglet.
    for _ in 0..2 {
        let (_, code) = session
            .run_avec_agent("echo ok ; exit 5", None)
            .await
            .expect("la redirection déjà acceptée sert encore");
        assert_eq!(code, 5);
    }
}

/// Se déconnecter ferme la session, et `is_closed` le dit.
#[tokio::test]
async fn la_deconnexion_ferme_la_session() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    assert!(!session.is_closed(), "ouverte tant qu'on ne l'a pas fermée");
    session.disconnect().await.unwrap();
    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    while !session.is_closed() {
        assert!(
            tokio::time::Instant::now() < echeance,
            "la session ne se ferme pas après disconnect"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Une clé marquée `@revoked` dans `known_hosts` est refusée, par la vraie
/// lecture du fichier et pas seulement par la fonction pure. La ligne, hachée
/// pour `[localhost]:port`, révoque la clé même du serveur de test : les autres
/// tests ne la voient pas, et elle est retirée ensuite.
#[tokio::test]
async fn un_hote_marque_revoked_dans_known_hosts_est_refuse() {
    let port = spawn_test_sshd().await;
    let ligne = format!(
        "@revoked {}",
        ligne_hachee(&format!("[localhost]:{port}"), CLE_HOTE.public_key())
    );
    let issue = connecter_localhost_avec_ligne(port, &ligne).await;
    let Err(e) = issue else {
        panic!("une clé révoquée a été acceptée");
    };
    assert!(format!("{e:#}").contains("@revoked"), "{e:#}");
}

/// Une autorité de certification à joker qui couvre l'hôte : Avash ne sait pas
/// valider de certificat et refuse d'apprendre la clé ordinaire présentée.
#[tokio::test]
async fn un_hote_sous_autorite_de_certification_n_est_pas_appris() {
    let port = spawn_test_sshd().await;
    let autorite = PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let ligne = format!(
        "@cert-authority [local*]:{port} {}",
        autorite.public_key().to_openssh().unwrap()
    );
    let issue = connecter_localhost_avec_ligne(port, &ligne).await;
    let Err(e) = issue else {
        panic!("un hôte couvert par une autorité a été appris");
    };
    assert!(format!("{e:#}").contains("@cert-authority"), "{e:#}");
}

/// Une redirection distante demandée sur le port 0 prend le port que le
/// serveur choisit (40 000 chez le serveur de test), et c'est celui-là qui est
/// rendu et qui relaie (tue les mutants sur `port == 0 && bound != 0`).
#[tokio::test]
async fn une_redirection_distante_en_port_zero_prend_le_port_du_serveur() {
    let local = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let local_port = local.local_addr().unwrap().port();
    // Réponse marquée par le port local : le statique REMOTE_REPLY est partagé
    // avec `tunnel_distant_relaie_vers_un_service_local`, et la réponse de
    // l'AUTRE test ne doit pas satisfaire celui-ci.
    let attendu = format!("HELLO-{local_port}");
    let reponse = attendu.clone();
    tokio::spawn(async move {
        let (mut s, _) = local.accept().await.unwrap();
        let mut buf = [0u8; 16];
        let _ = s.read(&mut buf).await.unwrap();
        s.write_all(reponse.as_bytes()).await.unwrap();
    });
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    // Directement par la session : la définition d'un tunnel refuse le port 0
    // (validation_refuse_un_port_d_ecoute_a_zero), c'est la couche SSH qui
    // sait laisser le serveur choisir.
    // Compteurs de CE tunnel : c'est le vrai garde-fou. Sous un mutant qui
    // garderait le calcul de `bound` mais supprimerait la ré-indexation
    // `f.insert(bound, dest)` (ssh.rs), la table reste clée sur 0, le canal
    // forwarded-tcpip sur 40 000 est refusé et ces compteurs restent à zéro,
    // quel que soit l'état de REMOTE_REPLY.
    let compteurs = Arc::new(avash::ssh::ForwardCounters::default());
    let bound = session
        .remote_forward("localhost", 0, "127.0.0.1", local_port, compteurs.clone())
        .await
        .expect("redirection distante en port 0");
    assert_eq!(bound, 40_000, "le port choisi par le serveur");
    // Le relais est asynchrone : attente bornée sur l'Arc<ForwardCounters>
    // (attendre_compteurs ne prend qu'un &Tunnel). `bytes_up` = « hello » du
    // serveur vers le service local (5), `bytes_down` = notre réponse marquée
    // vers le serveur ; cf. ForwardCounters::relay(a = canal serveur, b = local).
    let attendu_len = attendu.len() as u64;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        use std::sync::atomic::Ordering::Relaxed;
        let compteurs_ok = compteurs.total.load(Relaxed) == 1
            && compteurs.bytes_up.load(Relaxed) == 5
            && compteurs.bytes_down.load(Relaxed) == attendu_len;
        let reply_ok = REMOTE_REPLY
            .lock()
            .await
            .iter()
            .any(|r| r == attendu.as_bytes());
        if compteurs_ok && reply_ok {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "le relais en port 0 n'a pas atteint MON service : total={}, up={}, down={}",
            compteurs.total.load(Relaxed),
            compteurs.bytes_up.load(Relaxed),
            compteurs.bytes_down.load(Relaxed),
        );
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }
}

/// En port 0, une connexion peut frapper le port alloué avant le retour de la
/// demande d'écoute : elle ne doit pas être refusée faute d'entrée dans la
/// table. Le serveur de test ouvre ici le canal avant même de répondre, l'ordre
/// le plus défavorable.
#[tokio::test]
async fn une_connexion_arrivee_avant_le_port_alloue_n_est_pas_refusee() {
    let local = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let local_port = local.local_addr().unwrap().port();
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let compteurs = Arc::new(avash::ssh::ForwardCounters::default());
    let bound = session
        .remote_forward(
            "course-port-zero",
            0,
            "127.0.0.1",
            local_port,
            compteurs.clone(),
        )
        .await
        .expect("redirection distante en port 0");
    assert_eq!(bound, 40_001, "le port choisi par le serveur");
    let accepte = tokio::time::timeout(std::time::Duration::from_secs(5), local.accept()).await;
    assert!(
        matches!(accepte, Ok(Ok(_))),
        "la première connexion, arrivée avant le port alloué, a été refusée"
    );
    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    while compteurs.total.load(std::sync::atomic::Ordering::Relaxed) != 1 {
        assert!(
            tokio::time::Instant::now() < echeance,
            "le relais n'a pas été compté"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

/// La garde `server_channel_open_agent_forward` empêche un serveur déjà
/// accepté par TOFU d'emprunter l'agent local hors d'une commande lancée avec
/// redirection. Ce test tue les mutants qui inversent le drapeau,
/// l'initialisent à `true` ou vident le `Drop` de `GardeAgent`.
///
/// Le serveur de test ouvre un canal d'agent hors commande (`run`) puis pendant
/// une commande à redirection (`run_avec_agent`) et rapporte le verdict rendu
/// par le client. Les DEUX moitiés sont nécessaires : le `Drop` du handle de
/// russh rejette déjà en `AdministrativelyProhibited` quand la réponse est
/// simplement lâchée, donc « refusé hors commande » seul ne prouverait pas que
/// le drapeau commande le prêt. C'est le passage à `ConnectFailed` sous
/// `run_avec_agent` (drapeau levé, la garde atteint l'agent, absent ici) qui le
/// prouve. La troisième sonde vérifie la retombée : le `Drop` de `GardeAgent`
/// remet le drapeau à false, et l'agent n'est plus prêté ensuite.
#[cfg(unix)]
#[tokio::test]
async fn un_canal_d_agent_hors_commande_est_refuse_mais_prete_le_temps_d_une_commande() {
    // `HOME_POSE` a posé `SSH_AUTH_SOCK` sur un chemin inexistant : aucun agent
    // n'est joignable, la garde refuse en `ConnectFailed` quand le drapeau est
    // levé, sans dépendre d'un agent local ni le muter.
    std::sync::LazyLock::force(&HOME_POSE);
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");

    // 1) Hors commande : le serveur ne doit pas obtenir l'agent local.
    let (out, _) = session.run("sonde-agent").await.unwrap();
    assert!(
        out.contains("AdministrativelyProhibited"),
        "hors commande, le canal d'agent doit être administrativement refusé : {out}"
    );

    // 2) Pendant `run_avec_agent` : le drapeau est levé, la garde laisse passer
    // et échoue plus loin faute d'agent joignable : verdict distinct, preuve que
    // le drapeau a bien changé avec la commande.
    let (out, _) = session.run_avec_agent("sonde-agent", None).await.unwrap();
    assert!(
        out.contains("ConnectFailed"),
        "pendant une commande à redirection, la garde doit atteindre l'agent (absent ici) : {out}"
    );

    // 3) Retombée : après la commande, le `Drop` de `GardeAgent` a remis le
    // drapeau à false ; un canal d'agent est de nouveau refusé.
    let (out, _) = session.run("sonde-agent").await.unwrap();
    assert!(
        out.contains("AdministrativelyProhibited"),
        "après la commande, l'agent ne doit plus être prêté : {out}"
    );

    session.disconnect().await.unwrap();
}

/// Jumeau du précédent pour `server_channel_open_forwarded_tcpip` : le serveur
/// ouvre un canal `forwarded-tcpip` sur un port JAMAIS enregistré par
/// `remote_forward`, et le client doit refuser cette destination locale
/// arbitraire (le chemin acceptant est éprouvé par
/// `une_redirection_distante_en_port_zero...`).
///
/// Le refus se lit `ConnectFailed` (et non `AdministrativelyProhibited`) : c'est
/// le code de rejet que pose `server_channel_open_forwarded_tcpip` pour une
/// destination inconnue (ssh.rs). Ce qui compte est que le canal soit REFUSÉ
/// (jamais `SONDE:ok`, qui signifierait un relais accordé) : un mutant qui
/// accepterait le canal produirait `SONDE:ok` et ferait rougir l'assertion.
#[tokio::test]
async fn un_forwarded_tcpip_sur_un_port_non_enregistre_est_refuse() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    let (out, _) = session.run("sonde-forward").await.unwrap();
    assert!(
        out.contains("ChannelOpenFailure(ConnectFailed)"),
        "un forwarded-tcpip sur un port non enregistré doit être refusé : {out}"
    );
    session.disconnect().await.unwrap();
}

/// Une commande tuée par un signal côté distant (OOM-killer, `kill -9`,
/// SIGPIPE) n'est pas une réussite pour `executer_borne` (le corps commun de
/// `run` et `run_borne`) : sinon `key_deploy`, qui teste `code == 0`,
/// annoncerait un succès pour un `ssh-copy-id` tué en route.
#[tokio::test]
async fn run_echoue_quand_la_commande_est_tuee_par_un_signal() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    // Le serveur de test répond exit-signal (et jamais exit-status) sur ce
    // marqueur, comme le fait un vrai serveur pour un processus tué.
    let err = session
        .run("echo TUE_PAR_SIGNAL")
        .await
        .expect_err("une commande tuée par un signal ne doit pas passer pour un succès");
    assert!(
        err.to_string().contains("interrompue par un signal"),
        "le message doit nommer le signal : {err}"
    );
    // Même verdict par le chemin borné, qui partage la même boucle.
    let err = session
        .run_borne("echo TUE_PAR_SIGNAL", std::time::Duration::from_secs(5))
        .await
        .expect_err("run_borne doit refuser tout autant");
    assert!(
        err.to_string().contains("interrompue par un signal"),
        "le message doit nommer le signal : {err}"
    );
    // Une commande normale rend toujours sa sortie et son code.
    let (out, code) = session.run("echo ok ; exit 4").await.expect("cas nominal");
    assert_eq!(code, 4);
    assert!(out.contains("CMD:echo"), "sortie inattendue : {out}");
    session.disconnect().await.unwrap();
}

/// Même famille que le test précédent : un canal fermé sans le moindre
/// `exit-status` (lien coupé, processus disparu) ne vaut pas 0. Sans statut de
/// sortie, on ne conclut pas au succès.
#[tokio::test]
async fn run_echoue_quand_le_canal_ferme_sans_statut() {
    let port = spawn_test_sshd().await;
    let auth = test_auth();
    let mut session = avash::ssh::AvashSession::connect("127.0.0.1", port, &auth)
        .await
        .expect("connexion");
    let err = session
        .run("echo SANS_STATUT")
        .await
        .expect_err("une fermeture sans statut doit échouer");
    assert!(
        err.to_string().contains("sans code de sortie"),
        "message inattendu : {err}"
    );
    session.disconnect().await.unwrap();
}

// ---------- Saturation, parallélisme des dossiers, binaire ----------

/// Quand la sortie du terminal sature (le front ne suit pas), le pump ne doit
/// pas attendre DANS le bras de sortie, sans quoi Ctrl+C resterait dans la
/// file. Ici personne ne lit la sortie ; la frappe doit quand même atteindre le
/// serveur.
#[tokio::test]
async fn une_frappe_passe_pendant_que_la_sortie_sature() {
    let serveur = lancer_serveur().await;
    let mut session = connect_for_tunnel(serveur.port).await;
    let pty = session.open_pty(80, 24, "rafale").await.unwrap();
    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while pty.out_rx.len() < 256 {
        assert!(
            tokio::time::Instant::now() < echeance,
            "le canal de sortie ne s'est jamais rempli ({} blocs)",
            pty.out_rx.len()
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    pty.in_tx.send(b"\x03".to_vec()).await.unwrap();
    let echeance = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    while !serveur.frappes.lock().unwrap().contains(&0x03) {
        assert!(
            tokio::time::Instant::now() < echeance,
            "Ctrl+C n'a pas atteint le serveur pendant que la sortie saturait"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    drop(pty);
}

/// Un petit fichier ne lit ses attributs qu'une fois (pas de second `STAT` par
/// `download_with` après `download_reprise`) : un aller-retour par fichier
/// d'un dossier compte.
#[tokio::test]
async fn un_petit_fichier_ne_lit_ses_attributs_qu_une_fois() {
    fs_poser("/fs/stat-unique/a.txt", b"alpha");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("stat-unique");
    let n = sftp
        .download_reprise(
            "/fs/stat-unique/a.txt",
            &local.join("a.txt"),
            None,
            |_, _| {},
        )
        .await
        .unwrap();
    assert_eq!(n, 5);
    assert_eq!(fs_stats_de("/fs/stat-unique/a.txt"), 1, "un seul STAT");
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Huit petits fichiers sous `racine`, au contenu propre à chacun.
fn huit_petits_fichiers(racine: &str) -> Vec<(String, Vec<u8>)> {
    (0..8)
        .map(|i| {
            let chemin = format!("{racine}/f{i}.txt");
            let contenu = format!("contenu {i}").into_bytes();
            fs_poser(&chemin, &contenu);
            (chemin, contenu)
        })
        .collect()
}

/// Seize petits fichiers sous `racine` (un dossier `lent` : le serveur fait
/// attendre chaque lecture et chaque écriture, ce qui laisse au client le
/// temps d'ouvrir tout ce qu'il peut avant qu'un premier fichier ne se ferme).
fn seize_petits_fichiers(racine: &str) -> Vec<(String, Vec<u8>)> {
    (0..16)
        .map(|i| {
            let chemin = format!("{racine}/f{i:02}.txt");
            let contenu = format!("contenu {i}").into_bytes();
            fs_poser(&chemin, &contenu);
            (chemin, contenu)
        })
        .collect()
}

/// Un dossier fait passer seize petits fichiers à la fois, pas un après
/// l'autre. Le téléchargement émet les seize ouvertures dans le même tour, mais
/// sur une machine chargée le premier fichier peut se fermer avant que la
/// dernière n'arrive : on exige la moitié, ce qu'un parallélisme réduit à
/// quatre ne peut pas atteindre.
#[tokio::test]
async fn un_dossier_de_petits_fichiers_garde_plusieurs_descripteurs_ouverts_a_la_fois() {
    let fichiers = seize_petits_fichiers("/fs/lent/en-vol-dl");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("en-vol-dl");
    let mut dernier = avash::sftp::Avancement::default();
    let n = sftp
        .download_dir_with("/fs/lent/en-vol-dl", &local, None, |a| dernier = a)
        .await
        .unwrap();
    for (chemin, contenu) in &fichiers {
        let nom = chemin.rsplit('/').next().unwrap();
        assert_eq!(&std::fs::read(local.join(nom)).unwrap(), contenu, "{nom}");
    }
    let attendu: usize = fichiers.iter().map(|(_, c)| c.len()).sum();
    assert_eq!(n as usize, attendu);
    assert_eq!(
        (dernier.termines, dernier.nombre, dernier.fait),
        (16, 16, n)
    );
    let max = fs_max_ouverts_sous("/fs/lent/en-vol-dl/");
    assert!(
        max >= 8,
        "{max} fichier(s) en vol à la fois, au lieu de seize"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Même promesse pour l'envoi d'un dossier. Chaque envoi lit d'abord les
/// attributs de son fichier local (sur la réserve de fils de tokio), d'où un
/// ordre d'ouverture qui n'est pas figé : on exige la moitié, ce qu'un
/// parallélisme réduit à quatre ne peut pas atteindre.
#[tokio::test]
async fn un_envoi_de_dossier_garde_plusieurs_fichiers_en_vol() {
    let local = dossier_temp("en-vol-up");
    for i in 0..16 {
        std::fs::write(local.join(format!("f{i:02}.txt")), format!("envoi {i}")).unwrap();
    }
    let sftp = sftp_de_test().await;
    let mut dernier = avash::sftp::Avancement::default();
    sftp.upload_dir_with(&local, "/fs/lent/en-vol-up", None, |a| dernier = a)
        .await
        .unwrap();
    for i in 0..16 {
        assert_eq!(
            fs_lire(&format!("/fs/lent/en-vol-up/f{i:02}.txt")).unwrap(),
            format!("envoi {i}").into_bytes()
        );
    }
    assert_eq!((dernier.termines, dernier.nombre), (16, 16));
    let max = fs_max_ouverts_sous("/fs/lent/en-vol-up/");
    assert!(
        max >= 8,
        "{max} fichier(s) en vol à la fois, au lieu de seize"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Même promesse pour le relais d'un dossier d'un serveur à l'autre (même
/// réserve que l'envoi : chaque relais commence par des allers-retours chez
/// la cible, l'ordre des ouvertures chez la source n'est pas figé).
#[tokio::test]
async fn un_relais_de_dossier_garde_plusieurs_fichiers_en_vol() {
    let fichiers = seize_petits_fichiers("/fs/lent/en-vol-src");
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let mut dernier = avash::sftp::Avancement::default();
    source
        .relayer_dir_vers("/fs/lent/en-vol-src", &cible, "/fs/en-vol-dst", None, |a| {
            dernier = a;
        })
        .await
        .unwrap();
    for (chemin, contenu) in &fichiers {
        let copie = chemin.replace("lent/en-vol-src", "en-vol-dst");
        assert_eq!(&fs_lire(&copie).unwrap(), contenu, "{copie}");
    }
    assert_eq!((dernier.termines, dernier.nombre), (16, 16));
    let max = fs_max_ouverts_sous("/fs/lent/en-vol-src/");
    assert!(
        max >= 8,
        "{max} fichier(s) relayé(s) à la fois, au lieu de seize"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un fichier que les droits interdisent n'emporte pas le dossier : le reste
/// arrive, et il se dit. Quand tout est refusé, c'est une erreur.
#[tokio::test]
async fn un_fichier_refuse_se_dit_sans_arreter_le_dossier() {
    huit_petits_fichiers("/fs/err-dl");
    fs_poser("/fs/err-dl/x-refus.txt", b"interdit");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("err-dl");
    let bilan = sftp
        .download_dir_bilan("/fs/err-dl", &local, None, |_| {})
        .await
        .unwrap();
    assert_eq!(bilan.refuses, ["x-refus.txt"]);
    let noms: Vec<_> = std::fs::read_dir(&local)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(noms.len(), 8, "{noms:?}");
    assert!(!noms.iter().any(|n| n.contains(".avash-part")), "{noms:?}");
    fs_poser("/fs/err-tout/a-refus.txt", b"interdit");
    let e = sftp
        .download_dir_with("/fs/err-tout", &local.join("tout"), None, |_| {})
        .await
        .expect_err("rien n'est arrivé");
    assert!(format!("{e:#}").contains("a-refus.txt"), "{e:#}");
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Un répertoire personnel vierge, avec `~/.ssh/config` pour le binaire.
fn bac_cli(nom: &str, config: &str) -> std::path::PathBuf {
    let bac = dossier_temp(nom);
    std::fs::create_dir_all(bac.join(".ssh")).unwrap();
    std::fs::write(bac.join(".ssh").join("config"), config).unwrap();
    bac
}

/// `avash run` : le binaire se connecte au serveur de test, exécute, rend le
/// code du serveur, et apprend la clé d'hôte au premier contact (TOFU).
#[tokio::test]
async fn avash_run_execute_et_rend_le_code_du_serveur() {
    let port = spawn_test_sshd().await;
    let bac = bac_cli(
        "avash-run",
        &format!(
            "Host prod\n  HostName 127.0.0.1\n  Port {port}\n  User testuser\n  IdentityFile {}\n",
            temp_key_path().display()
        ),
    );
    // `tokio::process` et non `std` : le serveur tourne sur ce même runtime,
    // une attente bloquante l'empêcherait de répondre.
    let sortie = tokio::process::Command::new(env!("CARGO_BIN_EXE_avash"))
        .args(["run", "prod", "echo ok ; exit 4"])
        .env("AVASH_HOME", &bac)
        .env("HOME", &bac)
        .env("SSH_AUTH_SOCK", bac.join("pas-d-agent.sock"))
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&sortie.stdout);
    assert_eq!(
        sortie.status.code(),
        Some(4),
        "stdout : {stdout}\nstderr : {}",
        String::from_utf8_lossy(&sortie.stderr)
    );
    assert!(stdout.contains("CMD:echo ok ; exit 4"), "{stdout}");
    let appris = std::fs::read_to_string(bac.join(".ssh").join("known_hosts")).unwrap();
    assert!(appris.contains(&format!("[127.0.0.1]:{port}")), "{appris}");
    let _ = std::fs::remove_dir_all(&bac);
}

/// `avash run` sur une sortie de plus de 1 Mio rend le premier
/// Mio, dit la troncature sur la sortie d'erreur, par une dernière ligne
/// claire, et sort avec le vrai code du serveur (7), lu après la purge.
#[tokio::test]
async fn avash_run_dit_la_troncature_et_rend_le_vrai_code() {
    let port = spawn_test_sshd().await;
    let bac = bac_cli(
        "avash-run-tronque",
        &format!(
            "Host prod\n  HostName 127.0.0.1\n  Port {port}\n  User testuser\n  IdentityFile {}\n",
            temp_key_path().display()
        ),
    );
    let sortie = tokio::process::Command::new(env!("CARGO_BIN_EXE_avash"))
        .args(["run", "prod", "DEBORDE_PUIS_SORT"])
        .env("AVASH_HOME", &bac)
        .env("HOME", &bac)
        .env("SSH_AUTH_SOCK", bac.join("pas-d-agent.sock"))
        .output()
        .await
        .unwrap();
    let stderr = String::from_utf8_lossy(&sortie.stderr);
    assert_eq!(sortie.status.code(), Some(7), "stderr : {stderr}");
    assert_eq!(
        sortie.stdout.len(),
        1024 * 1024,
        "le premier Mio, rien de plus"
    );
    assert!(
        stderr
            .trim_end()
            .lines()
            .last()
            .is_some_and(|l| l.contains("tronquée")),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(&bac);
}

/// Un port qui accepte le TCP et se tait ne fait pas attendre `avash run` (ni
/// l'onglet, le tunnel, le dépôt de clé) sans fin. `AVASH_SSH_DELAI` règle le
/// délai de garde.
#[tokio::test]
async fn un_serveur_muet_fait_echouer_avash_run_en_temps_borne() {
    let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = ecoute.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut gardees = Vec::new();
        while let Ok((flux, _)) = ecoute.accept().await {
            gardees.push(flux);
        }
    });
    let bac = bac_cli(
        "avash-run-muet",
        &format!("Host muet\n  HostName 127.0.0.1\n  Port {port}\n  User u\n"),
    );
    let debut = std::time::Instant::now();
    let lancement = tokio::process::Command::new(env!("CARGO_BIN_EXE_avash"))
        .args(["run", "muet", "true"])
        .env("AVASH_HOME", &bac)
        .env("HOME", &bac)
        .env("AVASH_SSH_DELAI", "1")
        .env("SSH_AUTH_SOCK", bac.join("pas-d-agent.sock"))
        .kill_on_drop(true)
        .output();
    let sortie = tokio::time::timeout(std::time::Duration::from_secs(10), lancement)
        .await
        .expect("avash run doit rendre la main en temps borné")
        .unwrap();
    assert!(!sortie.status.success());
    assert!(
        debut.elapsed() < std::time::Duration::from_secs(6),
        "{:?}",
        debut.elapsed()
    );
    let stderr = String::from_utf8_lossy(&sortie.stderr);
    assert!(stderr.contains(&format!("127.0.0.1:{port}")), "{stderr}");
    assert!(stderr.contains("n'a pas répondu en 1 s"), "{stderr}");
    let _ = std::fs::remove_dir_all(&bac);
}

// ---------- Débit SFTP sous latence ----------

/// Une session SFTP sur un serveur neuf, avec ce que son sous-système observe.
async fn sftp_observe() -> (avash::sftp::SftpHandle, ObservationSftp) {
    let serveur = lancer_serveur().await;
    let session = connect_for_tunnel(serveur.port).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    (sftp, serveur.sftp)
}

/// russh-sftp 4 règle la session sur UNE écriture en vol par défaut : chaque
/// bloc de 64 Kio attendrait l'accusé du précédent. Le serveur de test fait
/// attendre chaque écriture sous `/fs/lent` ; le client a donc le temps d'en
/// empiler, et l'observation compte celles qui attendent leur réponse, sans
/// horloge.
#[tokio::test]
async fn l_envoi_garde_plusieurs_ecritures_en_vol() {
    let contenu = motif(2 * 1024 * 1024, 7);
    let local = dossier_temp("ecritures-en-vol").join("gros.bin");
    std::fs::write(&local, &contenu).unwrap();
    let (sftp, obs) = sftp_observe().await;
    let n = sftp
        .upload_reprise(&local, "/fs/lent/ecritures.bin", true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(n as usize, contenu.len());
    assert_eq!(fs_lire("/fs/lent/ecritures.bin").unwrap(), contenu);
    let max = obs.max_ecritures_en_vol();
    assert!(
        max >= 4,
        "{max} écriture(s) en vol à la fois : la montée attend chaque accusé"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Le même défaut, vu comme l'utilisateur le voit : derrière un relais qui
/// retarde chaque sens de 100 ms (200 ms d'aller-retour), 4 Mio montés une
/// écriture de 64 Kio à la fois coûtent au moins 64 allers-retours (12,8 s).
/// Pipelinés par huit, une dizaine (2 s). Le seuil de 24 allers-retours
/// (4,8 s) laisse donc plusieurs secondes au temps de calcul, qui s'ajoute aux
/// allers-retours : sur des cœurs lents et une suite lancée en parallèle, il
/// approche la seconde. La charge d'un exécuteur ne peut que ralentir, jamais
/// faire passer un envoi séquentiel sous ce seuil.
#[tokio::test]
async fn un_envoi_sous_latence_garde_plusieurs_ecritures_en_vol() {
    const ALLER_RETOUR: std::time::Duration = std::time::Duration::from_millis(200);
    let contenu = motif(4 * 1024 * 1024, 8);
    let local = dossier_temp("envoi-latence").join("gros.bin");
    std::fs::write(&local, &contenu).unwrap();
    let port = spawn_test_sshd().await;
    let relais = relais_a_latence(port, ALLER_RETOUR / 2).await;
    let session = connect_for_tunnel(relais).await;
    let sftp = avash::sftp::SftpHandle::open(session).await.unwrap();
    let depart = std::time::Instant::now();
    let n = sftp
        .upload_reprise(&local, "/fs/latence/envoi.bin", true, None, |_, _| {})
        .await
        .unwrap();
    let duree = depart.elapsed();
    assert_eq!(n as usize, contenu.len());
    assert_eq!(fs_lire("/fs/latence/envoi.bin").unwrap(), contenu);
    assert!(
        duree < ALLER_RETOUR * 24,
        "4 Mio montés en {duree:?} à 200 ms d'aller-retour : une écriture à la fois"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Un petit fichier d'un dossier ne relit pas par `STAT` la taille que le
/// `READDIR` du parcours vient de donner : une ouverture, une lecture, la
/// lecture de fin de fichier (gardée : un fichier qui grossit pendant la
/// lecture est lu jusqu'au bout), et la fermeture, que personne n'attend.
#[tokio::test]
async fn un_petit_fichier_d_un_dossier_descend_sans_relire_ses_attributs() {
    fs_poser("/fs/petit-dl/a.txt", &motif(4096, 9));
    let (sftp, obs) = sftp_observe().await;
    let local = dossier_temp("petit-dl");
    sftp.download_dir_with("/fs/petit-dl", &local, None, |_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(local.join("a.txt")).unwrap(), motif(4096, 9));
    let requetes = obs.requetes_pour("/fs/petit-dl/a.txt");
    assert!(
        !requetes.iter().any(|r| *r == "STAT" || *r == "LSTAT"),
        "attributs relus : {requetes:?}"
    );
    assert_eq!(
        requetes.iter().filter(|r| **r == "READ").count(),
        2,
        "{requetes:?}"
    );
    assert_eq!(requetes.first(), Some(&"OPEN"), "{requetes:?}");
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Même chose en montée : un fichier d'un dossier envoyé sans carte de
/// reprise ne lit pas les attributs distants. Le `STAT` ne servait qu'à
/// valider une carte ou à refuser un écrasement, qu'un dossier ne refuse pas.
#[tokio::test]
async fn un_petit_fichier_d_un_dossier_monte_sans_lire_les_attributs_distants() {
    let local = dossier_temp("petit-up");
    std::fs::write(local.join("a.txt"), motif(4096, 10)).unwrap();
    let (sftp, obs) = sftp_observe().await;
    sftp.upload_dir_with(&local, "/fs/petit-up", None, |_| {})
        .await
        .unwrap();
    assert_eq!(fs_lire("/fs/petit-up/a.txt").unwrap(), motif(4096, 10));
    let requetes = obs.requetes_pour("/fs/petit-up/a.txt");
    assert_eq!(requetes, ["OPEN", "WRITE", "CLOSE"], "{requetes:?}");
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// L'envoi UNITAIRE, lui, garde son `STAT` : c'est lui qui refuse d'écraser
/// une cible existante.
#[tokio::test]
async fn un_envoi_unitaire_lit_encore_les_attributs_pour_refuser_l_ecrasement() {
    let local = dossier_temp("petit-unitaire").join("a.txt");
    std::fs::write(&local, b"alpha").unwrap();
    let (sftp, obs) = sftp_observe().await;
    sftp.upload_reprise(&local, "/fs/petit-unitaire/a.txt", true, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(
        obs.requetes_pour("/fs/petit-unitaire/a.txt").first(),
        Some(&"STAT")
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Les cartes de reprise d'envois abandonnés ne s'accumulent pas dans les
/// données locales : un envoi retire celles de plus de trente jours, garde
/// les récentes et ne touche à rien d'autre dans le dossier.
#[tokio::test]
async fn un_envoi_retire_les_cartes_d_envoi_de_plus_de_trente_jours() {
    let local = dossier_temp("purge-cartes").join("a.txt");
    std::fs::write(&local, b"alpha").unwrap();
    let sftp = sftp_de_test().await;
    let carte = sftp
        .carte_d_envoi(&local, "/fs/purge-cartes/a.txt")
        .unwrap();
    let dossier = carte.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dossier).unwrap();
    // Des noms qu'aucune autre carte ne prend (empreintes hors d'atteinte).
    let vieille = dossier.join(format!("{}.json", "0a".repeat(32)));
    let recente = dossier.join(format!("{}.json", "0b".repeat(32)));
    let etranger = dossier.join("0c-etranger.txt");
    for f in [&vieille, &recente, &etranger] {
        std::fs::write(f, b"{}").unwrap();
    }
    let il_y_a_31_jours = std::time::SystemTime::now() - std::time::Duration::from_hours(31 * 24);
    for f in [&vieille, &etranger] {
        std::fs::File::options()
            .write(true)
            .open(f)
            .unwrap()
            .set_modified(il_y_a_31_jours)
            .unwrap();
    }
    sftp.upload_reprise(&local, "/fs/purge-cartes/a.txt", true, None, |_, _| {})
        .await
        .unwrap();
    assert!(!vieille.exists(), "la carte de plus de trente jours reste");
    assert!(recente.exists(), "une carte récente a été retirée");
    assert!(
        etranger.exists(),
        "un fichier qui n'est pas une carte a été retiré"
    );
    for f in [&recente, &etranger] {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Quatre gros fichiers d'un dossier, huit bandes chacun, demanderaient 8 Mio
/// d'un coup : le serveur répondant dans l'ordre au débit du lien, la dernière
/// réponse dépasserait le délai de russh-sftp sur un lien lent. Les lectures
/// d'une session se partagent un budget de 2 Mio ; l'observation additionne
/// les longueurs demandées et pas encore servies.
#[tokio::test]
async fn un_dossier_de_gros_fichiers_ne_demande_pas_plus_que_le_budget_de_la_session() {
    let fichiers: Vec<(String, Vec<u8>)> = (0..4)
        .map(|i| {
            let chemin = format!("/fs/lent/budget/g{i}.bin");
            let contenu = motif(2 * 1024 * 1024, 20 + i);
            fs_poser(&chemin, &contenu);
            (chemin, contenu)
        })
        .collect();
    let (sftp, obs) = sftp_observe().await;
    let local = dossier_temp("budget");
    sftp.download_dir_with("/fs/lent/budget", &local, None, |_| {})
        .await
        .unwrap();
    for (chemin, contenu) in &fichiers {
        let nom = chemin.rsplit('/').next().unwrap();
        assert_eq!(&std::fs::read(local.join(nom)).unwrap(), contenu, "{nom}");
    }
    let max = obs.max_octets_lus_en_vol();
    assert!(
        max <= 2 * 1024 * 1024,
        "{max} octets de lecture demandés à la fois, au-delà du budget de 2 Mio"
    );
    assert!(
        max > 1024 * 1024,
        "{max} octets en vol : les bandes ne sont plus menées de front"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Avec seize écritures en vol, une coupure en plein envoi (ici, le serveur
/// refuse tout ce qui dépasse 9 Mio,
/// sans le vidage qu'une annulation fait) perd les écritures en vol. La carte
/// de reprise ne doit promettre que ce qu'un vidage a fait accuser, jamais ce
/// qui était seulement parti : relancé, l'envoi rend un fichier exact. C'est
/// le chemin du point de contrôle, que l'annulation ne prend pas : le premier
/// tombe à 4 Mio, un suivant n'est posé qu'après deux secondes.
#[tokio::test]
async fn une_coupure_en_plein_envoi_ne_promet_que_ce_qui_est_accuse() {
    let gros = motif(12 * 1024 * 1024 + 3, 11);
    let local = dossier_temp("coupe-envoi").join("gros.bin");
    std::fs::write(&local, &gros).unwrap();
    let distant = "/fs/coupe-envoi/gros.bin";
    let sftp = sftp_de_test().await;
    FS_COUPE_ENVOI.store(true, std::sync::atomic::Ordering::SeqCst);
    let issue = sftp
        .upload_reprise(&local, distant, true, None, |_, _| {})
        .await;
    FS_COUPE_ENVOI.store(false, std::sync::atomic::Ordering::SeqCst);
    let e = issue.expect_err("la coupure doit se voir");
    assert!(!e.to_string().contains(avash::sftp::ANNULE), "{e:#}");
    let mut premiere = None;
    let n = sftp
        .upload_reprise(&local, distant, true, None, |fait, _| {
            premiere.get_or_insert(fait);
        })
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    let premiere = premiere.unwrap();
    assert!(
        premiere <= COUPE_ENVOI_A,
        "la reprise repart de {premiere}, au-delà de ce que le serveur a accepté"
    );
    assert!(
        premiere >= 4 * 1024 * 1024,
        "la reprise repart de {premiere} : le premier point de contrôle (4 Mio) manque"
    );
    assert_eq!(
        fs_lire(distant).unwrap(),
        gros,
        "le fichier repris est faux"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

// ---------- Tunnels : client muet ----------

/// Un service local qui débite sans fin vers chaque client, comme `yes`.
async fn service_bavard() -> u16 {
    let ecoute = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = ecoute.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = ecoute.accept().await {
            tokio::spawn(async move {
                let bloc = vec![b'y'; 64 * 1024];
                while c.write_all(&bloc).await.is_ok() {}
            });
        }
    });
    port
}

/// Un port local libre, pour un tunnel.
async fn port_libre() -> u16 {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    l.local_addr().unwrap().port()
}

/// Un client local qui ne lit plus ne doit pas bloquer la boucle de la session
/// russh du tunnel (file du canal pleine) et rendre muettes les autres
/// connexions. Le premier client ne lit rien ; le second doit être servi, et
/// le premier finit coupé, la ligne du tunnel le disant.
#[tokio::test]
async fn un_client_local_muet_ne_gele_pas_les_autres_connexions_du_tunnel() {
    let service = service_bavard().await;
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let bind = port_libre().await;
    let def = TunnelDef::new("test", TunnelKind::Local, bind, "127.0.0.1", service, "");
    let tunnel = Tunnel::open(session, def).await.unwrap();

    let muet = tokio::net::TcpStream::connect(("127.0.0.1", bind))
        .await
        .unwrap();
    // De quoi remplir tampons de socket et file du canal plusieurs fois.
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;

    let mut second = tokio::net::TcpStream::connect(("127.0.0.1", bind))
        .await
        .unwrap();
    let mut buf = vec![0u8; 1024];
    let n = tokio::time::timeout(std::time::Duration::from_secs(3), second.read(&mut buf))
        .await
        .expect("le second client attend : le tunnel est gelé")
        .unwrap();
    assert!(n > 0 && buf[..n].iter().all(|&o| o == b'y'));
    drop(second);

    let snap = attendre_compteurs(
        &tunnel,
        |s| s.last_error.is_some(),
        "la coupure du client muet, dite dans la ligne du tunnel",
    )
    .await;
    assert!(
        snap.last_error.as_deref().unwrap_or("").contains(
            "ne \
         lisait plus"
        ),
        "{:?}",
        snap.last_error
    );
    assert!(snap.alive, "le tunnel lui-même reste debout");
    drop(muet);
    tunnel.close().await;
}

/// Un client qui se connecte au mandataire SOCKS sans rien envoyer ne tient
/// pas sa tâche et sa socket pour toujours : arrêter le tunnel termine ses
/// relais, et la socket du client muet est fermée.
#[tokio::test]
async fn arreter_le_tunnel_termine_ses_relais() {
    let port = spawn_test_sshd().await;
    let session = connect_for_tunnel(port).await;
    let bind = port_libre().await;
    let def = TunnelDef::new("test", TunnelKind::Dynamic, bind, "", 0, "");
    let tunnel = Tunnel::open(session, def).await.unwrap();
    let mut muet = tokio::net::TcpStream::connect(("127.0.0.1", bind))
        .await
        .unwrap();
    // Que la connexion soit acceptée et sa négociation en attente.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    tunnel.close().await;
    let mut buf = [0u8; 8];
    let lu = tokio::time::timeout(std::time::Duration::from_secs(3), muet.read(&mut buf))
        .await
        .expect("le relais survit à l'arrêt du tunnel");
    assert!(matches!(lu, Ok(0) | Err(_)), "{lu:?}");
}

/// La copie directe d'un dossier d'un serveur à un autre n'écrit rien en
/// local : un nom à deux-points ne la fait pas échouer sous Windows. Le relais
/// n'applique que la règle d'évasion de dossier ; le test vaut partout.
#[tokio::test]
async fn le_relais_accepte_un_nom_a_deux_points() {
    fs_poser("/fs/noms-windows-src/1700000000.M1P2.hote:2,S", b"message");
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    source
        .relayer_dir_vers(
            "/fs/noms-windows-src",
            &cible,
            "/fs/noms-windows-dst",
            None,
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(
        fs_lire("/fs/noms-windows-dst/1700000000.M1P2.hote:2,S").unwrap(),
        b"message"
    );
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Le téléchargement d'un dossier qui porte un nom impossible sous Windows
/// réussit et n'en perd rien : sous Windows, l'entrée arrive sous son nom
/// transcrit, rendu dans le bilan ; ailleurs, elle arrive telle quelle.
#[tokio::test]
async fn un_nom_impossible_sous_windows_ne_fait_pas_echouer_le_dossier() {
    fs_poser("/fs/noms-windows-dl/propre.txt", b"propre");
    fs_poser("/fs/noms-windows-dl/sauvegarde-10:00.tar", b"horodate");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("noms-windows-dl");
    let bilan = sftp
        .download_dir_bilan("/fs/noms-windows-dl", &local, None, |_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(local.join("propre.txt")).unwrap(), b"propre");
    if cfg!(windows) {
        assert_eq!(bilan.ecartes, Vec::<String>::new());
        assert_eq!(
            bilan.transcrits,
            [(
                "sauvegarde-10:00.tar".to_owned(),
                "sauvegarde-10%3A00.tar".to_owned()
            )]
        );
        assert_eq!(bilan.octets, 14);
        assert_eq!(
            std::fs::read(local.join("sauvegarde-10%3A00.tar")).unwrap(),
            b"horodate"
        );
    } else {
        assert_eq!(bilan.ecartes, Vec::<String>::new());
        assert_eq!(
            std::fs::read(local.join("sauvegarde-10:00.tar")).unwrap(),
            b"horodate"
        );
    }
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Un fichier unique au nom impossible sous NTFS ne s'écrit pas dans un flux
/// de données alternatif
/// (`cur:x` dans le fichier `cur`) : sous Windows, le téléchargement est refusé
/// sans rien créer ; ailleurs, le nom est légitime et le fichier arrive.
#[tokio::test]
async fn un_fichier_unique_au_nom_ntfs_impossible_n_est_pas_cache_dans_un_flux() {
    fs_poser("/fs/flux-alternatif/cur:x", b"message");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("flux-alternatif");
    // Les deux entrées publiques du fichier unique : simple et avec reprise.
    for avec_reprise in [false, true] {
        let chemin = local.join("cur:x");
        let issue = if avec_reprise {
            sftp.download_reprise("/fs/flux-alternatif/cur:x", &chemin, None, |_, _| {})
                .await
        } else {
            sftp.download_with("/fs/flux-alternatif/cur:x", &chemin, |_, _| {})
                .await
        };
        if cfg!(windows) {
            let e = issue.expect_err("refusé sous Windows").to_string();
            assert!(e.contains("cur:x") && e.contains("Windows"), "{e}");
            assert!(!local.join("cur").exists(), "aucun fichier porteur de flux");
        } else {
            assert_eq!(issue.unwrap(), 7);
            assert_eq!(std::fs::read(&chemin).unwrap(), b"message");
            std::fs::remove_file(&chemin).unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

// ---------- Transferts : partiels, homonymes, tailles annoncées ----------

/// Deux téléchargements menés de front vers le même chemin local (deux
/// serveurs, deux fichiers de même nom) ne doivent jamais écrire dans le même
/// partiel : au plus un aboutit, et ce qu'il promeut est exactement sa source.
#[tokio::test]
async fn deux_telechargements_vers_le_meme_chemin_ne_se_melangent_pas() {
    let un = motif(1024 * 1024, 21);
    let deux = motif(1024 * 1024, 22);
    fs_poser("/fs/lent/homonyme-un/syslog", &un);
    fs_poser("/fs/lent/homonyme-deux/syslog", &deux);
    let (a, b) = tokio::join!(sftp_de_test(), sftp_de_test());
    let local = dossier_temp("homonymes").join("syslog");
    let (ra, rb) = tokio::join!(
        a.download_reprise("/fs/lent/homonyme-un/syslog", &local, None, |_, _| {}),
        b.download_reprise("/fs/lent/homonyme-deux/syslog", &local, None, |_, _| {}),
    );
    assert!(
        ra.is_err() || rb.is_err(),
        "deux téléchargements ont abouti sur le même fichier"
    );
    if ra.is_ok() || rb.is_ok() {
        let attendu = if ra.is_ok() { &un } else { &deux };
        let recu = std::fs::read(&local).unwrap();
        assert!(&recu == attendu, "le fichier promu mêle deux sources");
    }
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    a.close().await.unwrap();
    b.close().await.unwrap();
}

/// Un dossier qui contient `a` et `a.part` (un téléchargement de navigateur,
/// par exemple) arrive intact : le partiel de `a` ne porte pas le nom d'une
/// entrée voisine.
#[tokio::test]
async fn un_dossier_qui_contient_x_et_x_part_arrive_intact() {
    let gros = motif(1024 * 1024, 23);
    let petit = motif(10 * 1024, 24);
    fs_poser("/fs/lent/voisins/a", &gros);
    fs_poser("/fs/lent/voisins/a.part", &petit);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("voisins");
    sftp.download_dir_bilan("/fs/lent/voisins", &local, None, |_| {})
        .await
        .unwrap();
    assert!(
        std::fs::read(local.join("a")).unwrap() == gros,
        "a est faux"
    );
    assert!(
        std::fs::read(local.join("a.part")).unwrap() == petit,
        "a.part est faux"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Un `disk.img.part` déjà présent dans le dossier de réception (laissé par un
/// navigateur, ou à l'utilisateur) n'est ni tronqué ni consommé par le
/// téléchargement de `disk.img`.
#[tokio::test]
async fn un_part_deja_present_n_est_pas_tronque() {
    let gros = motif(1024 * 1024, 25);
    fs_poser("/fs/part-present/disk.img", &gros);
    let sftp = sftp_de_test().await;
    let dossier = dossier_temp("part-present");
    std::fs::write(dossier.join("disk.img.part"), b"a moi").unwrap();
    sftp.download_reprise(
        "/fs/part-present/disk.img",
        &dossier.join("disk.img"),
        None,
        |_, _| {},
    )
    .await
    .unwrap();
    assert!(std::fs::read(dossier.join("disk.img")).unwrap() == gros);
    assert_eq!(
        std::fs::read(dossier.join("disk.img.part")).unwrap(),
        b"a moi",
        "le fichier de l'utilisateur a été touché"
    );
    let _ = std::fs::remove_dir_all(&dossier);
    sftp.close().await.unwrap();
}

/// `\` est un caractère licite sous Unix (unités systemd échappées) : un
/// dossier qui en porte se télécharge entier, de Linux à Linux.
#[cfg(unix)]
#[tokio::test]
async fn un_nom_a_antislash_se_telecharge_sous_unix() {
    fs_poser(
        "/fs/antislash/dev-disk-by\\x2duuid-1234.device.wants/unite.service",
        b"[Unit]",
    );
    fs_poser("/fs/antislash/simple.txt", b"simple");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("antislash");
    let bilan = sftp
        .download_dir_bilan("/fs/antislash", &local, None, |_| {})
        .await
        .unwrap();
    assert_eq!(bilan.ecartes, Vec::<String>::new());
    assert_eq!(
        std::fs::read(
            local
                .join("dev-disk-by\\x2duuid-1234.device.wants")
                .join("unite.service")
        )
        .unwrap(),
        b"[Unit]"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Un fichier dont le serveur n'annonce pas la taille (`/proc`, `/sys`, ou un
/// serveur qui n'envoie pas l'attribut) se relaie en entier, comme il se
/// télécharge : la taille 0 veut dire « inconnue », pas « vide ».
#[tokio::test]
async fn le_relais_d_un_fichier_sans_taille_annoncee_copie_son_contenu() {
    let contenu = motif(300 * 1024 + 5, 26);
    fs_poser("/fs/sans-taille-src/cpuinfo", &contenu);
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let n = source
        .relayer_vers(
            "/fs/sans-taille-src/cpuinfo",
            &cible,
            "/fs/sans-taille-dst/cpuinfo",
            true,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
    assert_eq!(n as usize, contenu.len());
    assert!(fs_lire("/fs/sans-taille-dst/cpuinfo").unwrap() == contenu);
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un `READDIR` qui annonce des tailles de `u64::MAX` ne fait paniquer ni le
/// total du dossier ni le découpage en bandes : le transfert échoue proprement.
#[tokio::test]
async fn un_serveur_qui_annonce_des_tailles_enormes_ne_fait_pas_paniquer() {
    fs_poser("/fs/tailles/enorme-a", b"a");
    fs_poser("/fs/tailles/enorme-b", b"b");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("tailles");
    let issue = tokio::spawn(async move {
        let r = sftp
            .download_dir_bilan("/fs/tailles", &local, None, |_| {})
            .await
            .map(|_| ());
        let _ = std::fs::remove_dir_all(&local);
        r
    })
    .await;
    let r = issue.expect("le transfert a paniqué");
    assert!(r.is_err(), "des tailles mensongères ne font pas un succès");
}

// ---------- Envoi : cartes de reprise hors de l'arbre envoyé ----------

/// Les fichiers d'un arbre local, chemins relatifs, triés.
fn arbre_local(racine: &std::path::Path) -> Vec<String> {
    let mut vus = Vec::new();
    let mut pile = vec![racine.to_path_buf()];
    while let Some(d) = pile.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                pile.push(p);
            } else {
                // Séparateur `/` sur toutes les plateformes : les assertions
                // comparent des chemins relatifs écrits une fois.
                vus.push(
                    p.strip_prefix(racine)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    vus.sort();
    vus
}

/// Un envoi de dossier interrompu n'écrit pas sa carte de reprise dans le
/// dossier envoyé : relancé, il reprend et n'envoie que les vrais fichiers.
///
/// La cible est sous `/fs/lent` : l'annulation d'un dossier n'atteint ses
/// fichiers qu'à la relecture suivante (vingt millisecondes au plus), et un
/// serveur en mémoire avale les trois derniers mébioctets plus vite que cela
/// en profil release. Chaque écriture y attend cinq millisecondes : il en
/// reste une cinquantaine quand l'annulation part.
#[tokio::test]
async fn un_envoi_de_dossier_interrompu_ne_laisse_aucune_carte_dans_l_arbre_source() {
    let gros = motif(12 * 1024 * 1024 + 5, 31);
    let local = dossier_temp("envoi-dossier-carte");
    std::fs::create_dir_all(local.join("sous")).unwrap();
    std::fs::write(local.join("sous").join("gros.bin"), &gros).unwrap();
    std::fs::write(local.join("petit.txt"), b"petit").unwrap();
    let sftp = sftp_de_test().await;
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let issue = sftp
        .upload_dir_with(
            &local,
            "/fs/lent/envoi-dossier-carte",
            Some(&annulation),
            move |av| {
                if av.fait >= 9 * 1024 * 1024 {
                    a.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        )
        .await;
    assert!(issue.is_err(), "l'envoi est annulé");
    assert_eq!(
        arbre_local(&local),
        ["petit.txt", "sous/gros.bin"],
        "l'arbre envoyé ne porte que ses fichiers"
    );
    sftp.upload_dir_with(&local, "/fs/lent/envoi-dossier-carte", None, |_| {})
        .await
        .unwrap();
    assert!(fs_lire("/fs/lent/envoi-dossier-carte/sous/gros.bin").unwrap() == gros);
    let envoyes: Vec<String> = fs_fichiers()
        .as_ref()
        .unwrap()
        .keys()
        .filter(|c| c.starts_with("/fs/lent/envoi-dossier-carte/"))
        .cloned()
        .collect();
    assert!(
        envoyes.iter().all(|c| !c.ends_with(".reprise")),
        "une carte est partie chez le serveur : {envoyes:?}"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Une carte `x.envoi.reprise` laissée dans un dossier par une version
/// précédente n'est jamais téléversée avec lui.
#[tokio::test]
async fn une_carte_d_envoi_d_une_version_precedente_n_est_pas_envoyee() {
    let local = dossier_temp("envoi-vieille-carte");
    std::fs::write(local.join("a.txt"), b"alpha").unwrap();
    std::fs::write(
        local.join("a.txt.envoi.reprise"),
        br#"{"taille":5,"mtime":1,"faites":[[0,5]]}"#,
    )
    .unwrap();
    let sftp = sftp_de_test().await;
    sftp.upload_dir_with(&local, "/fs/envoi-vieille-carte", None, |_| {})
        .await
        .unwrap();
    assert_eq!(fs_lire("/fs/envoi-vieille-carte/a.txt").unwrap(), b"alpha");
    assert!(
        fs_lire("/fs/envoi-vieille-carte/a.txt.envoi.reprise").is_none(),
        "la vieille carte a été envoyée"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

// ---------- Transferts : cibles, reprises de dossier, seuils, cartes ----------

/// La date de modification d'un fichier local, en secondes depuis l'époque Unix.
fn date_locale(chemin: &std::path::Path) -> u64 {
    std::fs::metadata(chemin)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Pose la date de modification d'un fichier local (secondes depuis l'époque).
fn dater_local(chemin: &std::path::Path, secondes: u64) {
    std::fs::File::options()
        .write(true)
        .open(chemin)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secondes))
        .unwrap();
}

/// La date que le serveur de test annonce pour tout fichier de `/fs`.
const DATE_DU_SERVEUR: u64 = 1_700_000_000;

/// Nombre d'ouvertures de `chemin` que le serveur a servies sous `/fs`.
fn fs_ouvertures_de(chemin: &str) -> usize {
    FS_DESCRIPTEURS
        .lock()
        .unwrap()
        .iter()
        .filter(|(c, ouvre)| c == chemin && *ouvre)
        .count()
}

/// Mène un scénario entier (serveur compris) sur ce fil, et rend avec son
/// issue les avertissements émis pendant ce temps.
fn avec_le_journal<F: std::future::Future>(scenario: F) -> (F::Output, Vec<String>) {
    avash::testutil::avertissements_pendant(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(scenario)
    })
}

/// L'interface choisit la cible d'un fichier d'après cet état : un nom libre
/// est pris, un partiel laissé par ce même téléchargement est repris, et tout
/// le reste (fichier présent, partiel ou carte d'un autre) fait glisser vers
/// un autre nom au lieu d'être écrasé.
#[tokio::test]
async fn l_etat_d_une_cible_de_fichier_distingue_libre_a_reprendre_et_prise() {
    use avash::sftp::EtatCible::{Libre, Prise, Reprendre};
    let sftp = sftp_de_test().await;
    let d = dossier_temp("etat-fichier");
    let source = "/fs/etat/f.bin";
    let etat = |nom: &str| sftp.etat_cible(&d.join(nom), source, false);
    let partiel = |nom: &str| {
        std::fs::write(d.join(format!("{nom}.avash-part")), b"debut").unwrap();
    };
    let carte = |nom: &str, de: &str| {
        std::fs::write(
            d.join(format!("{nom}.avash-part.reprise")),
            serde_json::json!({"taille": 10, "mtime": 1, "faites": [], "source": de}).to_string(),
        )
        .unwrap();
    };
    assert_eq!(etat("libre.bin"), Libre);

    std::fs::write(d.join("present.bin"), b"x").unwrap();
    assert_eq!(etat("present.bin"), Prise, "un fichier déjà là");

    partiel("orphelin.bin");
    assert_eq!(etat("orphelin.bin"), Prise, "un partiel sans carte");

    partiel("a-nous.bin");
    carte("a-nous.bin", source);
    assert_eq!(etat("a-nous.bin"), Reprendre, "partiel et carte à nous");

    carte("carte-seule.bin", source);
    assert_eq!(etat("carte-seule.bin"), Reprendre, "carte à nous seule");

    partiel("d-un-autre.bin");
    carte("d-un-autre.bin", "/fs/etat/autre.bin");
    assert_eq!(etat("d-un-autre.bin"), Prise, "partiel d'une autre source");

    carte("carte-d-un-autre.bin", "/fs/etat/autre.bin");
    assert_eq!(
        etat("carte-d-un-autre.bin"),
        Prise,
        "carte d'une autre source"
    );

    std::fs::write(d.join("fini.bin"), b"x").unwrap();
    partiel("fini.bin");
    carte("fini.bin", source);
    assert_eq!(etat("fini.bin"), Prise, "le fichier final est déjà là");

    let _ = std::fs::remove_dir_all(&d);
    sftp.close().await.unwrap();
}

/// Même choix pour un dossier, d'après son marqueur : sans rien, le nom est
/// libre ; avec le marqueur de ce téléchargement, on reprend dedans ; un
/// dossier déjà là ou le marqueur d'un autre font prendre un autre nom.
#[tokio::test]
async fn l_etat_d_une_cible_de_dossier_suit_son_marqueur() {
    use avash::sftp::EtatCible::{Libre, Prise, Reprendre};
    let sftp = sftp_de_test().await;
    let d = dossier_temp("etat-dossier");
    let source = "/fs/etat/logs";
    let etat = |nom: &str| sftp.etat_cible(&d.join(nom), source, true);
    let marqueur = |nom: &str, de: &str| {
        std::fs::write(
            d.join(format!("{nom}.avash-part")),
            serde_json::json!({"dossier_origine": null, "dossier_source": de}).to_string(),
        )
        .unwrap();
    };
    assert_eq!(etat("libre"), Libre);

    std::fs::create_dir(d.join("present")).unwrap();
    assert_eq!(etat("present"), Prise, "un dossier déjà là, sans marqueur");

    std::fs::create_dir(d.join("commence")).unwrap();
    marqueur("commence", source);
    assert_eq!(etat("commence"), Reprendre, "dossier et marqueur à nous");

    marqueur("marque-seul", source);
    assert_eq!(etat("marque-seul"), Reprendre, "marqueur à nous seul");

    std::fs::create_dir(d.join("d-un-autre")).unwrap();
    marqueur("d-un-autre", "/fs/etat/www");
    assert_eq!(etat("d-un-autre"), Prise, "marqueur d'un autre dossier");

    marqueur("marque-d-un-autre", "/fs/etat/www");
    assert_eq!(etat("marque-d-un-autre"), Prise);

    std::fs::write(d.join("fichier.avash-part"), b"pas un marqueur").unwrap();
    assert_eq!(etat("fichier"), Prise, "un fichier quelconque sous ce nom");

    let _ = std::fs::remove_dir_all(&d);
    sftp.close().await.unwrap();
}

/// Le nom du serveur, posé une fois, sépare les reprises : la carte d'un
/// envoi change de place, et un partiel laissé par un autre serveur (même
/// chemin distant) n'est plus tenu pour le nôtre.
#[tokio::test]
async fn l_origine_posee_separe_les_reprises_de_deux_serveurs() {
    use avash::sftp::EtatCible::{Prise, Reprendre};
    let sftp = sftp_de_test().await;
    let d = dossier_temp("origine");
    let (local, source) = (d.join("syslog"), "/fs/origine/syslog");
    let carte = |origine: Option<&str>| {
        std::fs::write(
            d.join("syslog.avash-part.reprise"),
            serde_json::json!({
                "taille": 10, "mtime": 1, "faites": [], "source": source, "origine": origine,
            })
            .to_string(),
        )
        .unwrap();
    };
    let etat = || sftp.etat_cible(&local, source, false);
    let carte_anonyme = sftp.carte_d_envoi(&local, source).unwrap();
    carte(None);
    assert_eq!(etat(), Reprendre, "sans origine, le chemin distant suffit");

    sftp.poser_origine("alice@srv1:22".to_owned());
    assert_ne!(
        sftp.carte_d_envoi(&local, source).unwrap(),
        carte_anonyme,
        "la carte d'envoi ne dépend pas du serveur"
    );
    assert_eq!(etat(), Prise, "une carte sans serveur n'est plus la nôtre");
    carte(Some("alice@srv2:22"));
    assert_eq!(etat(), Prise, "la carte d'un autre serveur");
    carte(Some("alice@srv1:22"));
    assert_eq!(etat(), Reprendre);

    // Une fois posé, le nom ne change plus.
    sftp.poser_origine("alice@srv2:22".to_owned());
    assert_eq!(etat(), Reprendre, "l'origine a été remplacée");

    let _ = std::fs::remove_dir_all(&d);
    sftp.close().await.unwrap();
}

/// Une reprise commencée avec une version précédente porte l'ancien nom du
/// serveur. Elle continue s'il ne désigne que lui ; sinon elle se range à part,
/// sans se mêler ni échouer.
#[tokio::test]
async fn une_reprise_d_une_version_precedente_continue_sans_se_meler() {
    use avash::sftp::EtatCible::{Prise, Reprendre};
    let source = "/fs/ancienne/etc";
    fs_poser("/fs/ancienne/etc/hostname", b"machine\n");
    let d = dossier_temp("ancienne");
    let local = d.join("etc");
    std::fs::create_dir_all(&local).unwrap();
    let marque = d.join("etc.avash-part");
    let ancienne = serde_json::json!({
        "dossier_origine": "root@10.0.0.5:22", "dossier_source": source,
    });
    std::fs::write(&marque, ancienne.to_string()).unwrap();

    let ambigu = sftp_de_test().await;
    ambigu.poser_origine("machine root@10.0.0.5:22 (site-b)".to_owned());
    assert_eq!(ambigu.etat_cible(&local, source, true), Prise);

    let sur = sftp_de_test().await;
    sur.poser_origine("machine root@10.0.0.5:22".to_owned());
    sur.poser_ancienne_origine("root@10.0.0.5:22".to_owned());
    assert_eq!(sur.etat_cible(&local, source, true), Reprendre);
    sur.download_dir_with(source, &local, None, |_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(local.join("hostname")).unwrap(), b"machine\n");
    assert!(!marque.exists());

    // Un envoi, dont la carte se range sous une empreinte du serveur.
    let gros = motif(9 * 1024 * 1024, 6);
    let fichier = d.join("gros.bin");
    std::fs::write(&fichier, &gros).unwrap();
    let avant = sftp_de_test().await;
    avant.poser_origine("root@10.0.0.5:22".to_owned());
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let lever = move |fait, _| {
        if fait >= 6 * 1024 * 1024 {
            a.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    };
    let distant = "/fs/ancienne/gros.bin";
    let coupe = avant.upload_reprise(&fichier, distant, true, Some(&annulation), lever);
    assert!(coupe.await.is_err());
    let mut premiere = None;
    sur.upload_reprise(&fichier, distant, true, None, |fait, _| {
        premiere.get_or_insert(fait);
    })
    .await
    .unwrap();
    assert_eq!(premiere, Some(6 * 1024 * 1024), "l'envoi repart de zéro");
    assert_eq!(fs_lire(distant).unwrap(), gros);
    let _ = std::fs::remove_dir_all(&d);
}

/// Un lien sans cible occupe son nom, bien que `stat` le dise absent : l'envoi
/// se refuse au lieu de créer la cible, même s'il est posé pendant l'envoi. Et ce
/// refus ne passe pas pour un serveur qui ne sait pas renommer, sans quoi la
/// session perdrait ses noms provisoires.
#[tokio::test]
async fn un_envoi_ne_traverse_pas_un_lien_sans_cible() {
    let d = dossier_temp("lien-pendant");
    let local = d.join("rapport.txt");
    let contenu = motif(3 * 1024 * 1024, 8);
    std::fs::write(&local, &contenu).unwrap();
    let sftp = sftp_de_test().await;

    fs_poser_lien("/fs/pendant/rapport.txt", 12);
    let e = sftp
        .upload_reprise(&local, "/fs/pendant/rapport.txt", true, None, |_, _| {})
        .await
        .unwrap_err();
    assert!(e.to_string().contains("existe déjà"), "{e:#}");
    assert!(fs_lire("/fs/pendant/rapport.txt").is_none());

    let e = sftp
        .upload_reprise(&local, "/fs/pendant/tard.txt", true, None, |_, _| {
            fs_poser_lien("/fs/pendant/tard.txt", 12);
        })
        .await
        .unwrap_err();
    assert!(e.to_string().contains("est apparu"), "{e:#}");
    assert!(fs_lire("/fs/pendant/tard.txt").is_none());

    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let a = annulation.clone();
    let issue = sftp
        .upload_reprise(
            &local,
            "/fs/pendant/suite.txt",
            true,
            Some(&annulation),
            move |fait, _| {
                if fait >= 1024 * 1024 {
                    a.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
        )
        .await;
    assert!(issue.is_err());
    assert!(
        fs_lire("/fs/pendant/suite.txt").is_none(),
        "la session écrit désormais sous les noms définitifs"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// Un arrêt brutal laisse des partiels de petits fichiers sans carte de reprise.
/// Dans un dossier dont le marqueur est le nôtre, ils sont à nous : la relance
/// les reprend de zéro et finit le dossier.
#[tokio::test]
async fn un_dossier_coupe_net_se_reprend_malgre_ses_partiels_sans_carte() {
    let source = "/fs/coupenet";
    let gros = motif(700 * 1024, 5);
    for i in 0..4 {
        fs_poser(
            &format!("{source}/f{i}.txt"),
            format!("contenu {i}").as_bytes(),
        );
    }
    fs_poser(&format!("{source}/gros.bin"), &gros);
    let d = dossier_temp("coupenet");
    let local = d.join("coupenet");
    std::fs::create_dir_all(&local).unwrap();
    let marque = serde_json::json!({ "dossier_origine": null, "dossier_source": source });
    std::fs::write(d.join("coupenet.avash-part"), marque.to_string()).unwrap();
    for reste in [
        "f1.txt.avash-part",
        "f3.txt.avash-part",
        "gros.bin.avash-part",
    ] {
        std::fs::write(local.join(reste), b"debut tronque, plus long que le vrai").unwrap();
    }
    // Un lien posé sous le nom d'un partiel ne mène nulle part.
    #[cfg(unix)]
    {
        std::fs::write(d.join("ailleurs"), b"intact").unwrap();
        std::os::unix::fs::symlink(d.join("ailleurs"), local.join("f2.txt.avash-part")).unwrap();
    }
    let sftp = sftp_de_test().await;
    let bilan = sftp
        .download_dir_bilan(source, &local, None, |_| {})
        .await
        .unwrap();
    assert!(bilan.refuses.is_empty(), "{bilan:?}");
    for i in 0..4 {
        let lu = std::fs::read_to_string(local.join(format!("f{i}.txt"))).unwrap();
        assert_eq!(lu, format!("contenu {i}"));
    }
    assert_eq!(std::fs::read(local.join("gros.bin")).unwrap(), gros);
    #[cfg(unix)]
    assert_eq!(std::fs::read(d.join("ailleurs")).unwrap(), b"intact");
    let restes: Vec<_> = std::fs::read_dir(&local)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains("avash-part"))
        .collect();
    assert!(restes.is_empty(), "{restes:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Un partiel n'est lisible que de son propriétaire, pendant le transfert comme
/// après une annulation ; le fichier fini a les droits du serveur, dans ce que
/// l'umask permet.
#[cfg(unix)]
#[tokio::test]
async fn un_partiel_ne_se_lit_pas_par_les_autres_comptes() {
    use std::os::unix::fs::PermissionsExt as _;
    let droits = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let d = dossier_temp("prive");
    std::fs::write(d.join("neuf"), b"").unwrap();
    let ici = droits(&d.join("neuf"));
    let sftp = sftp_de_test().await;
    for (nom, chez_lui, attendu) in [
        ("prive.sql", 0o600, 0o600),
        ("public.sql", 0o644, 0o644 & ici),
        ("script.sh", 0o755, 0o755 & (ici | ((ici & 0o444) >> 2))),
    ] {
        let distant = format!("/fs/prive/{nom}");
        // Assez gros pour que l'annulation arrive avant la fin : un petit
        // fichier peut être entier dès la première progression.
        fs_poser(&distant, &motif(8 * 1024 * 1024, 7));
        fs_poser_attributs(&distant, (chez_lui, 1000, 1000));
        let local = d.join(nom);
        let partiel = d.join(format!("{nom}.avash-part"));
        let annulation: avash::sftp::Annulation = std::sync::Arc::default();
        let mut vus = Vec::new();
        let issue = sftp
            .download_reprise(&distant, &local, Some(&annulation), |fait, _| {
                vus.push(droits(&partiel));
                if fait > 0 {
                    annulation.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            })
            .await;
        assert!(issue.is_err());
        assert!(vus.iter().all(|v| *v == 0o600), "{nom} : {vus:?}");
        assert_eq!(droits(&partiel), 0o600, "{nom}");
        // Une version précédente l'aurait laissé ouvert : la reprise le referme.
        std::fs::set_permissions(&partiel, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut repris = Vec::new();
        sftp.download_reprise(&distant, &local, None, |_, _| repris.push(droits(&partiel)))
            .await
            .unwrap();
        assert!(repris.iter().all(|v| *v == 0o600), "{nom} : {repris:?}");
        assert_eq!(droits(&local), attendu, "{nom}");
    }
    // Sans droits annoncés (`download`), ceux d'un fichier neuf, comme avant.
    sftp.download("/fs/prive/prive.sql", &d.join("simple"))
        .await
        .unwrap();
    assert_eq!(droits(&d.join("simple")), ici);
    let restes = std::fs::read_dir(&d)
        .unwrap()
        .filter(|e| {
            let nom = e.as_ref().unwrap().file_name();
            nom.to_string_lossy().contains("avash-part")
        })
        .count();
    assert_eq!(restes, 0);
    let _ = std::fs::remove_dir_all(&d);
}

/// Un sous-dossier que la cible refuse de créer se dit, et le reste du dossier
/// se copie, comme à l'envoi.
#[tokio::test]
async fn un_sous_dossier_refuse_n_arrete_pas_un_relais() {
    fs_poser("/fs/relais-src/app/a/1", b"un");
    fs_poser("/fs/relais-src/app/scelle/c/2", b"deux");
    fs_poser("/fs/relais-dst/app/scelle/deja", b"la");
    let (source, cible) = (sftp_de_test().await, sftp_de_test().await);
    let bilan = source
        .relayer_dir_bilan(
            "/fs/relais-src/app",
            &cible,
            "/fs/relais-dst/app",
            None,
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(fs_lire("/fs/relais-dst/app/a/1").unwrap(), b"un");
    assert_eq!(bilan.refuses, ["scelle/c", "scelle/c/2"]);
}

/// Accepter la clé qu'un serveur vient de présenter n'accepte qu'elle : si une
/// autre se présente à la connexion suivante, elle se refuse, comme en RDP.
#[tokio::test]
async fn accepter_une_cle_changee_n_en_laisse_pas_entrer_une_autre() {
    use avash::ssh::{accepter_cle_presentee, AvashSession, EtatCleHote};
    let mut auth = test_auth();
    auth.regles.nom_de_cle = Some("machine-remplacee".into());
    let neuve = || PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
    let vrai = spawn_test_sshd().await;
    let cle_intrus = neuve();
    let empreinte_intrus = cle_intrus
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string();
    let intrus = lancer_serveur_regle(|c| c.keys = vec![cle_intrus])
        .await
        .port;
    let connus = avash::ssh::chemin_known_hosts().unwrap();
    avash::testutil::memoriser_cle_hote("machine-remplacee", 22, neuve().public_key(), &connus)
        .unwrap();
    let connecter = |port| {
        let auth = auth.clone();
        async move { AvashSession::connect("127.0.0.1", port, &auth).await }
    };
    let refus = |issue: anyhow::Result<AvashSession>| format!("{:#}", issue.err().unwrap());

    assert!(refus(connecter(vrai).await).contains(avash::ssh::HOST_KEY_CHANGED));
    let empreinte = CLE_HOTE
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string();
    assert!(accepter_cle_presentee("machine-remplacee", 22, "SHA256:autre").is_err());
    assert_eq!(
        accepter_cle_presentee("machine-remplacee", 22, &empreinte).unwrap(),
        1
    );

    // Sous `StrictHostKeyChecking yes`, rien ne se propose ni ne s'accepte.
    let mut stricte = auth.clone();
    stricte.regles.cle_connue_exigee = true;
    let e = refus(AvashSession::connect("127.0.0.1", intrus, &stricte).await);
    assert!(!e.contains(avash::ssh::HOST_KEY_CHANGED), "{e}");
    assert!(e.contains("à la main"), "{e}");
    assert!(accepter_cle_presentee("machine-remplacee", 22, &empreinte_intrus).is_err());

    let e = refus(connecter(intrus).await);
    assert!(e.contains(avash::ssh::HOST_KEY_CHANGED), "{e}");
    let session = connecter(vrai).await.unwrap();
    // Montrée une fois comme apprise à l'instant, puis connue.
    assert_eq!(
        session.securite().cle_hote,
        Some(EtatCleHote::PremierContact)
    );
    let session = connecter(vrai).await.unwrap();
    assert_eq!(session.securite().cle_hote, Some(EtatCleHote::Connue));
}

/// Relancé, le téléchargement d'un dossier reprend dans le dossier que son
/// marqueur désigne : un fichier déjà arrivé (taille et date du serveur) n'est
/// pas redemandé, un fichier d'un essai précédent qui ne correspond plus est
/// remplacé, le reste arrive, et chaque fichier reçu prend la date du serveur
/// pour que la reprise suivante le reconnaisse.
#[tokio::test]
async fn la_reprise_d_un_dossier_ne_redemande_pas_ce_qui_est_arrive() {
    let gros = motif(300 * 1024, 40);
    fs_poser("/fs/reprise-dossier/a.txt", b"alpha");
    fs_poser("/fs/reprise-dossier/c.txt", b"charlie du serveur");
    fs_poser("/fs/reprise-dossier/sous/b.bin", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("reprise-dossier").join("recu");
    let marqueur = local.with_file_name("recu.avash-part");
    std::fs::create_dir(&local).unwrap();
    // Même taille et même date que chez le serveur, autre contenu : s'il est
    // redemandé, cela se voit.
    std::fs::write(local.join("a.txt"), b"ALPHA").unwrap();
    dater_local(&local.join("a.txt"), DATE_DU_SERVEUR);
    std::fs::write(local.join("c.txt"), b"vieux").unwrap();
    std::fs::write(
        &marqueur,
        serde_json::json!({"dossier_origine": null, "dossier_source": "/fs/reprise-dossier"})
            .to_string(),
    )
    .unwrap();
    assert_eq!(
        sftp.etat_cible(&local, "/fs/reprise-dossier", true),
        avash::sftp::EtatCible::Reprendre
    );

    let mut dernier = avash::sftp::Avancement::default();
    let bilan = sftp
        .download_dir_bilan("/fs/reprise-dossier", &local, None, |a| dernier = a)
        .await
        .unwrap();
    let attendu = (5 + 18 + gros.len()) as u64;
    assert_eq!(bilan.octets, attendu, "un fichier déjà arrivé compte");
    assert_eq!(
        (dernier.termines, dernier.nombre, dernier.fait),
        (3, 3, attendu)
    );
    assert_eq!(
        std::fs::read(local.join("a.txt")).unwrap(),
        b"ALPHA",
        "un fichier déjà arrivé a été redemandé"
    );
    assert_eq!(
        fs_lectures_de("/fs/reprise-dossier/a.txt"),
        Vec::<u64>::new()
    );
    assert_eq!(
        std::fs::read(local.join("c.txt")).unwrap(),
        b"vieux",
        "un fichier modifié depuis est à l'utilisateur : la reprise l'a écrasé"
    );
    assert_eq!(bilan.differents, ["c.txt"], "gardé, et dit");
    assert!(std::fs::read(local.join("sous").join("b.bin")).unwrap() == gros);
    let recu = local.join("sous").join("b.bin");
    assert_eq!(date_locale(&recu), DATE_DU_SERVEUR);
    assert!(
        !marqueur.exists(),
        "le marqueur reste après un dossier complet"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Le marqueur d'un autre téléchargement (autre dossier distant, autre
/// serveur, ou un fichier quelconque sous son nom) arrête le dossier avant
/// qu'il n'écrive : on ne reprend pas dans le dossier d'un autre, et son
/// marqueur n'est pas remplacé.
#[tokio::test]
async fn le_marqueur_d_un_autre_telechargement_arrete_le_dossier() {
    fs_poser("/fs/marqueur-etranger/a.txt", b"alpha");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("marqueur-etranger").join("recu");
    let marqueur = local.with_file_name("recu.avash-part");
    let source = "/fs/marqueur-etranger";
    let essayer = |contenu: String| {
        let (sftp, local, marqueur) = (&sftp, &local, &marqueur);
        async move {
            std::fs::write(marqueur, &contenu).unwrap();
            let issue = sftp.download_dir_bilan(source, local, None, |_| {}).await;
            if issue.is_err() {
                assert_eq!(
                    std::fs::read_to_string(marqueur).unwrap(),
                    contenu,
                    "le marqueur d'un autre a été touché"
                );
            }
            issue
        }
    };
    let marque = |origine: Option<&str>, de: &str| {
        serde_json::json!({"dossier_origine": origine, "dossier_source": de}).to_string()
    };
    for etranger in [
        marque(None, "/fs/un-autre-dossier"),
        marque(Some("bob@ailleurs:22"), source),
        "les notes de l'utilisateur".to_owned(),
    ] {
        let e = essayer(etranger.clone())
            .await
            .expect_err("le marqueur d'un autre arrête le dossier");
        assert!(
            e.to_string().contains("ne vient pas de ce téléchargement"),
            "{etranger} : {e:#}"
        );
        assert!(!local.exists(), "{etranger} : le dossier a été créé");
    }
    // Une fois le serveur nommé, un marqueur du même dossier distant venu
    // d'un autre serveur, ou sans serveur, reste étranger.
    sftp.poser_origine("alice@srv1:22".to_owned());
    for etranger in [marque(Some("alice@srv2:22"), source), marque(None, source)] {
        essayer(etranger.clone())
            .await
            .expect_err("le marqueur d'un autre serveur arrête le dossier");
        assert!(!local.exists(), "{etranger} : le dossier a été créé");
    }
    // Le nôtre, lui, laisse passer.
    if let Err(e) = essayer(marque(Some("alice@srv1:22"), source)).await {
        panic!("notre marqueur doit laisser passer : {e:#}");
    }
    assert_eq!(std::fs::read(local.join("a.txt")).unwrap(), b"alpha");
    assert!(
        !marqueur.exists(),
        "le marqueur reste après un dossier complet"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Un dossier déjà présent sans marqueur n'est pas une reprise : ce qu'il
/// contient appartient à l'utilisateur. Un fichier de même nom, même à la
/// taille et à la date du serveur, n'est ni tenu pour arrivé ni remplacé.
#[tokio::test]
async fn un_dossier_deja_la_sans_marqueur_n_est_pas_une_reprise() {
    fs_poser("/fs/sans-marqueur/a.txt", b"alpha");
    let sftp = sftp_de_test().await;
    let local = dossier_temp("sans-marqueur").join("recu");
    std::fs::create_dir(&local).unwrap();
    std::fs::write(local.join("a.txt"), b"ALPHA").unwrap();
    dater_local(&local.join("a.txt"), DATE_DU_SERVEUR);
    let e = sftp
        .download_dir_bilan("/fs/sans-marqueur", &local, None, |_| {})
        .await
        .expect_err("un fichier de l'utilisateur est en travers");
    assert!(format!("{e:#}").contains("existe déjà"), "{e:#}");
    assert_eq!(
        std::fs::read(local.join("a.txt")).unwrap(),
        b"ALPHA",
        "le fichier de l'utilisateur a été remplacé"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Le téléchargement d'un dossier n'écrit au journal que ce qu'il écarte :
/// une entrée au nom dérivé d'Avash y est nommée, un dossier sans histoire
/// n'y laisse rien (ni entrée écartée, ni marqueur manqué).
#[test]
fn un_telechargement_de_dossier_ne_signale_que_ce_qu_il_ecarte() {
    fs_poser("/fs/journal-dl/propre/a.txt", b"alpha");
    fs_poser("/fs/journal-dl/derive/a.txt", b"alpha");
    fs_poser("/fs/journal-dl/derive/b.txt.avash-part", b"partiel");
    let telecharger = |distant: &'static str, nom: &'static str| {
        avec_le_journal(async move {
            let sftp = sftp_de_test().await;
            let local = dossier_temp(nom);
            let n = sftp.download_dir_with(distant, &local, None, |_| {}).await;
            let _ = std::fs::remove_dir_all(&local);
            sftp.close().await.unwrap();
            n.unwrap()
        })
    };
    let (n, journal) = telecharger("/fs/journal-dl/propre", "journal-dl-propre");
    assert_eq!(n, 5);
    assert!(
        !journal
            .iter()
            .any(|l| l.contains("non téléchargée") || l.contains("Marqueur")),
        "{journal:?}"
    );
    let (n, journal) = telecharger("/fs/journal-dl/derive", "journal-dl-derive");
    assert_eq!(n, 5);
    assert!(
        journal
            .iter()
            .any(|l| l.contains("non téléchargée") && l.contains("b.txt.avash-part")),
        "l'entrée écartée est nommée au journal : {journal:?}"
    );
}

/// Un marqueur qui ne peut pas s'écrire (ici, son nom dépasse ce que le
/// disque accepte) n'arrête pas le dossier, mais le journal le dit : la
/// relance ne reprendra pas dans ce dossier.
#[cfg(unix)]
#[cfg(unix)]
#[test]
fn un_marqueur_impossible_a_ecrire_est_signale_sans_arreter_le_dossier() {
    use std::os::unix::fs::PermissionsExt as _;
    fs_poser("/fs/marqueur-long/a.txt", b"alpha");
    // Le dossier est là, son parent n'admet plus rien de neuf.
    let local = dossier_temp("marqueur-long").join("recu");
    std::fs::create_dir(&local).unwrap();
    let parent = local.parent().unwrap().to_owned();
    let droits = |m| std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(m)).unwrap();
    droits(0o555);
    let cible = local.clone();
    let (n, journal) = avec_le_journal(async move {
        let sftp = sftp_de_test().await;
        let n = sftp
            .download_dir_with("/fs/marqueur-long", &cible, None, |_| {})
            .await;
        sftp.close().await.unwrap();
        n.unwrap()
    });
    assert_eq!(n, 5);
    assert_eq!(std::fs::read(local.join("a.txt")).unwrap(), b"alpha");
    assert!(
        journal
            .iter()
            .any(|l| l.contains("Marqueur") && l.contains("non écrit")),
        "{journal:?}"
    );
    droits(0o755);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
}

/// Même règle pour le relais d'un dossier : seule une entrée écartée (ici un
/// nom à `\`, qu'une cible Windows lirait comme un séparateur) est signalée.
#[test]
fn un_relais_de_dossier_ne_signale_que_ce_qu_il_ecarte() {
    fs_poser("/fs/journal-relais/propre/a.txt", b"alpha");
    fs_poser("/fs/journal-relais/antislash/a.txt", b"alpha");
    fs_poser("/fs/journal-relais/antislash/b\\c.txt", b"evasion");
    let relayer = |distant: &'static str, chez_cible: &'static str| {
        avec_le_journal(async move {
            let source = sftp_de_test().await;
            let cible = sftp_de_test().await;
            let n = source
                .relayer_dir_vers(distant, &cible, chez_cible, None, |_| {})
                .await;
            source.close().await.unwrap();
            cible.close().await.unwrap();
            n.unwrap()
        })
    };
    let (n, journal) = relayer("/fs/journal-relais/propre", "/fs/journal-relais/dst-propre");
    assert_eq!(n, 5);
    assert!(
        !journal.iter().any(|l| l.contains("non copiée")),
        "{journal:?}"
    );
    let (n, journal) = relayer(
        "/fs/journal-relais/antislash",
        "/fs/journal-relais/dst-antislash",
    );
    assert_eq!(n, 5);
    assert!(
        journal
            .iter()
            .any(|l| l.contains("non copiée") && l.contains("b\\\\c.txt")),
        "l'entrée écartée est nommée au journal : {journal:?}"
    );
    assert!(fs_lire("/fs/journal-relais/dst-antislash/b\\c.txt").is_none());
}

/// Les bandes parallèles ne commencent qu'au-delà de deux blocs : un fichier
/// de deux blocs tout juste se lit d'un seul descripteur (chaque ouverture
/// est un aller-retour de plus), un fichier plus gros en ouvre un par bande.
#[tokio::test]
async fn les_bandes_ne_commencent_qu_au_dela_de_deux_blocs() {
    let deux_blocs = motif(2 * 64 * 1024, 41);
    let au_dela = motif(300 * 1024, 42);
    fs_poser("/fs/seuil-bandes/deux-blocs.bin", &deux_blocs);
    fs_poser("/fs/seuil-bandes/au-dela.bin", &au_dela);
    let sftp = sftp_de_test().await;
    let d = dossier_temp("seuil-bandes");

    let n = sftp
        .download_with(
            "/fs/seuil-bandes/deux-blocs.bin",
            &d.join("simple.bin"),
            |_, _| {},
        )
        .await
        .unwrap();
    assert_eq!(n as usize, deux_blocs.len());
    assert!(std::fs::read(d.join("simple.bin")).unwrap() == deux_blocs);
    assert_eq!(fs_ouvertures_de("/fs/seuil-bandes/deux-blocs.bin"), 1);

    // Le téléchargement à reprise a le même seuil.
    sftp.download_reprise(
        "/fs/seuil-bandes/deux-blocs.bin",
        &d.join("reprise.bin"),
        None,
        |_, _| {},
    )
    .await
    .unwrap();
    assert!(std::fs::read(d.join("reprise.bin")).unwrap() == deux_blocs);
    assert_eq!(fs_ouvertures_de("/fs/seuil-bandes/deux-blocs.bin"), 2);

    sftp.download_with(
        "/fs/seuil-bandes/au-dela.bin",
        &d.join("bandes.bin"),
        |_, _| {},
    )
    .await
    .unwrap();
    assert!(std::fs::read(d.join("bandes.bin")).unwrap() == au_dela);
    assert_eq!(
        fs_ouvertures_de("/fs/seuil-bandes/au-dela.bin"),
        4,
        "300 Kio se lisent en quatre bandes"
    );
    let _ = std::fs::remove_dir_all(&d);
    sftp.close().await.unwrap();
}

/// Un fichier local tronqué pendant un envoi simple atteint sa fin plus tôt :
/// le distant recevrait un fichier court annoncé réussi. L'envoi le dit.
#[tokio::test]
async fn un_fichier_local_tronque_pendant_l_envoi_simple_ne_passe_pas_pour_un_succes() {
    let local = dossier_temp("envoi-simple-tronque").join("journal.log");
    std::fs::write(&local, motif(512 * 1024, 43)).unwrap();
    let sftp = sftp_de_test().await;
    let a_tronquer = local.clone();
    let mut tronque = false;
    let issue = sftp
        .upload_with(&local, "/fs/envoi-simple-tronque/journal.log", |fait, _| {
            // Au premier bloc parti, le fichier perd tout ce qui suit.
            if !std::mem::replace(&mut tronque, true) {
                std::fs::File::options()
                    .write(true)
                    .open(&a_tronquer)
                    .unwrap()
                    .set_len(fait)
                    .unwrap();
            }
        })
        .await;
    let e = issue.expect_err("un envoi tronqué n'est pas un succès");
    assert!(e.to_string().contains("Envoi incomplet"), "{e:#}");
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Un bloc de 64 Kio part en une seule écriture SFTP : avec la préférence
/// par défaut de russh-sftp (32 Kio par paquet), chaque bloc en coûterait
/// trois, et autant d'accusés à attendre.
#[tokio::test]
async fn un_bloc_part_en_une_seule_ecriture() {
    let contenu = motif(4 * 64 * 1024, 44);
    let local = dossier_temp("un-bloc").join("quatre-blocs.bin");
    std::fs::write(&local, &contenu).unwrap();
    let (sftp, obs) = sftp_observe().await;
    sftp.upload_reprise(
        &local,
        "/fs/un-bloc/quatre-blocs.bin",
        true,
        None,
        |_, _| {},
    )
    .await
    .unwrap();
    assert!(fs_lire("/fs/un-bloc/quatre-blocs.bin").unwrap() == contenu);
    let requetes = obs.requetes_pour(&sftp.partiel_d_envoi(&local, "/fs/un-bloc/quatre-blocs.bin"));
    assert_eq!(
        requetes.iter().filter(|r| **r == "WRITE").count(),
        4,
        "{requetes:?}"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Pose la carte de reprise de l'envoi de `local` vers `distant`, telle
/// qu'un envoi interrompu l'aurait laissée.
fn poser_carte_d_envoi(
    sftp: &avash::sftp::SftpHandle,
    local: &std::path::Path,
    distant: &str,
    carte: &serde_json::Value,
) -> std::path::PathBuf {
    let chemin = sftp.carte_d_envoi(local, distant).unwrap();
    std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
    std::fs::write(&chemin, carte.to_string()).unwrap();
    chemin
}

/// Une carte d'envoi ne fait sauter des octets que si elle vaut encore : le
/// même fichier (taille, date), la même cible, et une reprise à l'intérieur
/// du fichier. Sinon l'envoi repart de zéro, faute de quoi le distant
/// garderait le début d'un autre contenu sous un transfert annoncé réussi.
#[tokio::test]
async fn une_carte_d_envoi_qui_ne_vaut_plus_ne_fait_sauter_aucun_octet() {
    // (nom, écart à la carte valable, octets que l'envoi doit écrire)
    type Cas = (&'static str, fn(&mut serde_json::Value), u64);
    let contenu = motif(300 * 1024, 45);
    let ancien = motif(300 * 1024, 46);
    let (taille, reprise) = (contenu.len() as u64, 128 * 1024u64);
    let d = dossier_temp("carte-envoi-perimee");
    let sftp = sftp_de_test().await;
    let cas: [Cas; 6] = [
        ("valable", |_| {}, taille - reprise),
        // La carte vaut, mais un autre fichier a pris la place chez le serveur.
        ("remplace", |_| {}, taille),
        (
            "autre-date",
            |c| c["mtime"] = (c["mtime"].as_u64().unwrap() + 1).into(),
            taille,
        ),
        (
            "autre-taille",
            |c| c["taille"] = (c["taille"].as_u64().unwrap() + 1).into(),
            taille,
        ),
        (
            "autre-cible",
            |c| c["cible"] = "/fs/carte-envoi-perimee/ailleurs.bin".into(),
            taille,
        ),
        (
            "deja-entier",
            |c| c["faites"][0][1] = c["taille"].clone(),
            taille,
        ),
    ];
    for (nom, alterer, a_ecrire) in cas {
        let local = d.join(format!("{nom}.bin"));
        let distant = format!("/fs/carte-envoi-perimee/{nom}.bin");
        std::fs::write(&local, &contenu).unwrap();
        // Chez le serveur, un fichier de même longueur et d'un autre contenu,
        // sauf quand la reprise vaut : il porte alors ce qui était parti.
        let mut en_place = ancien.clone();
        if nom == "valable" {
            en_place[..reprise as usize].copy_from_slice(&contenu[..reprise as usize]);
        }
        fs_poser(&distant, &en_place);
        let mut carte = serde_json::json!({
            "taille": taille, "mtime": date_locale(&local),
            "faites": [[0, reprise]], "cible": distant,
        });
        alterer(&mut carte);
        let chemin = poser_carte_d_envoi(&sftp, &local, &distant, &carte);
        fs_oublier_octets_ecrits(&distant);
        let n = sftp
            .upload_reprise(&local, &distant, false, None, |_, _| {})
            .await
            .unwrap();
        assert_eq!(n, taille, "{nom}");
        assert_eq!(fs_octets_ecrits(&distant), a_ecrire, "{nom}");
        assert!(
            fs_lire(&distant).unwrap() == contenu,
            "{nom} : le distant garde des octets d'un autre contenu"
        );
        assert!(!chemin.exists(), "{nom} : la carte reste après l'envoi");
    }
    let _ = std::fs::remove_dir_all(&d);
    sftp.close().await.unwrap();
}

/// Un envoi unitaire interrompu, puis un autre fichier déposé au même endroit :
/// la reprise y grefferait notre fin. Elle est refusée, et ce fichier reste
/// entier, qu'il soit plus long ou de la même longueur.
#[tokio::test]
async fn une_reprise_d_envoi_ne_se_greffe_pas_sur_un_autre_fichier() {
    let contenu = motif(300 * 1024, 61);
    let local = dossier_temp("greffe-envoi").join("a.bin");
    std::fs::write(&local, &contenu).unwrap();
    let sftp = sftp_de_test().await;
    for (nom, longueur) in [("pareil", 300 * 1024), ("plus-long", 400 * 1024)] {
        let distant = format!("/fs/greffe-envoi/{nom}.bin");
        let autre = motif(longueur, 62);
        fs_poser(&distant, &autre);
        poser_carte_d_envoi(
            &sftp,
            &local,
            &distant,
            &serde_json::json!({
                "taille": contenu.len(), "mtime": date_locale(&local),
                "faites": [[0, 128 * 1024]], "cible": distant,
            }),
        );
        let e = sftp
            .upload_reprise(&local, &distant, true, None, |_, _| {})
            .await
            .expect_err("la reprise doit être refusée")
            .to_string();
        assert!(e.contains("a changé") && e.contains("reprise"), "{e}");
        assert!(fs_lire(&distant).unwrap() == autre, "{nom} : touché");
    }
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Un fichier apparu chez la cible pendant une copie unitaire n'est pas
/// supprimé à la fin : la copie échoue et dit où sont les octets.
#[tokio::test]
async fn un_relais_ne_remplace_pas_un_fichier_apparu_pendant_la_copie() {
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    fs_poser("/fs/relais-course/src.bin", &motif(200 * 1024, 63));
    let e = source
        .relayer_vers(
            "/fs/relais-course/src.bin",
            &cible,
            "/fs/relais-course/dst.bin",
            true,
            None,
            |_, _| fs_poser("/fs/relais-course/dst.bin", b"arrive entre-temps"),
        )
        .await
        .expect_err("la copie doit échouer");
    let e = format!("{e:#}");
    let partiel = e.split(['(', ' ', ')']).find(|m| m.contains(".avash-part"));
    let partiel = partiel.expect(&e).to_owned();
    assert_eq!(
        fs_lire("/fs/relais-course/dst.bin").as_deref(),
        Some(&b"arrive entre-temps"[..])
    );
    assert!(fs_lire(&partiel).is_some(), "{partiel}");
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un rebond qui n'accepte qu'un mot de passe : l'erreur le nomme, sans le
/// marqueur qui ferait demander celui de la cible, à qui il partirait.
#[tokio::test]
async fn un_rebond_sans_mot_de_passe_ne_fait_pas_demander_celui_de_la_cible() {
    let port = spawn_test_sshd().await;
    for password in [None, Some("mauvais".to_owned().into())] {
        let mut auth = test_auth();
        auth.user = "refuse".into();
        auth.password = password;
        let hop = avash::ssh::Hop {
            addr: "127.0.0.1".into(),
            port,
            auth,
        };
        let e = avash::ssh::AvashSession::connect_via(&[hop], "127.0.0.1", port, &test_auth())
            .await
            .err()
            .map(|e| format!("{e:#}"))
            .expect("le rebond doit être refusé");
        assert!(!e.contains("[AVASH_PASSWORD"), "{e}");
        assert!(e.contains(&format!("refuse@127.0.0.1:{port}")), "{e}");
    }
}

/// Une carte qui ne promet aucun octet (envoi annulé avant son premier bloc)
/// n'est pas une reprise : devant une cible déjà là, le refus dit qu'elle
/// existe, pas qu'elle « a raccourci » depuis un envoi interrompu.
#[tokio::test]
async fn une_carte_d_envoi_vide_ne_fait_pas_dire_que_le_distant_a_raccourci() {
    let local = dossier_temp("carte-envoi-vide").join("a.bin");
    std::fs::write(&local, motif(300 * 1024, 47)).unwrap();
    let distant = "/fs/carte-envoi-vide/a.bin";
    fs_poser(distant, b"deja la");
    let sftp = sftp_de_test().await;
    let carte = poser_carte_d_envoi(
        &sftp,
        &local,
        distant,
        &serde_json::json!({
            "taille": 300 * 1024, "mtime": date_locale(&local),
            "faites": [[0, 0]], "cible": distant,
        }),
    );
    let e = sftp
        .upload_reprise(&local, distant, true, None, |_, _| {})
        .await
        .expect_err("une cible existante n'est pas écrasée");
    assert!(e.to_string().contains("existe déjà"), "{e:#}");
    assert!(!e.to_string().contains("raccourci"), "{e:#}");
    assert_eq!(fs_lire(distant).unwrap(), b"deja la");
    let _ = std::fs::remove_file(&carte);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Annulé avant de partir, l'envoi d'un petit fichier (deux blocs au plus) ne
/// crée rien chez le serveur et ne laisse aucune carte : sans quoi la relance
/// buterait sur un fichier distant vide qu'elle refuserait d'écraser.
#[tokio::test]
async fn un_petit_envoi_annule_avant_de_partir_ne_cree_rien_chez_le_serveur() {
    let local = dossier_temp("petit-envoi-annule").join("a.bin");
    std::fs::write(&local, motif(100 * 1024, 48)).unwrap();
    let distant = "/fs/petit-envoi-annule/a.bin";
    let sftp = sftp_de_test().await;
    let annulation: avash::sftp::Annulation =
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut annonces = 0;
    let e = sftp
        .upload_reprise(&local, distant, true, Some(&annulation), |_, _| {
            annonces += 1;
        })
        .await
        .expect_err("annulé");
    assert!(e.to_string().contains(avash::sftp::ANNULE), "{e:#}");
    assert!(fs_lire(distant).is_none(), "un fichier distant a été créé");
    assert!(!sftp.carte_d_envoi(&local, distant).unwrap().exists());
    assert_eq!(annonces, 0);
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// À la reprise d'un envoi, le premier point de contrôle tombe 4 Mio après le
/// point de reprise, pas avant : compté depuis le début du fichier, il
/// viderait la file d'écritures dès les premiers blocs, puis à chaque cadence.
#[tokio::test]
async fn a_la_reprise_d_un_envoi_le_premier_point_de_controle_attend_quatre_mio() {
    const MIO: u64 = 1024 * 1024;
    let contenu = motif(6 * MIO as usize, 49);
    let local = dossier_temp("point-apres-reprise").join("gros.bin");
    std::fs::write(&local, &contenu).unwrap();
    let distant = "/fs/point-apres-reprise/gros.bin";
    // Un envoi précédent a laissé 1 Mio chez le serveur, et sa carte.
    fs_poser(distant, &contenu[..MIO as usize]);
    let sftp = sftp_de_test().await;
    let carte = poser_carte_d_envoi(
        &sftp,
        &local,
        distant,
        &serde_json::json!({
            "taille": contenu.len(), "mtime": date_locale(&local),
            "faites": [[0, MIO]], "cible": distant,
        }),
    );
    let promis = || -> Option<u64> {
        let lue: serde_json::Value = serde_json::from_slice(&std::fs::read(&carte).ok()?).ok()?;
        lue["faites"][0][1].as_u64()
    };
    let (mut depart, mut a_4_mio, mut apres_5_mio) = (None, None, None);
    let n = sftp
        .upload_reprise(&local, distant, true, None, |fait, _| {
            depart.get_or_insert(fait);
            if fait == 4 * MIO {
                a_4_mio = promis();
            }
            if fait == 5 * MIO + 64 * 1024 {
                apres_5_mio = promis();
            }
        })
        .await
        .unwrap();
    assert_eq!(n as usize, contenu.len());
    assert_eq!(depart, Some(MIO), "l'envoi reprend à 1 Mio");
    assert_eq!(
        a_4_mio,
        Some(MIO),
        "un point de contrôle est tombé moins de 4 Mio après la reprise"
    );
    assert_eq!(
        apres_5_mio,
        Some(5 * MIO),
        "le premier point de contrôle tombe 4 Mio après la reprise"
    );
    assert!(fs_lire(distant).unwrap() == contenu);
    assert!(!carte.exists());
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Une carte de téléchargement dont le fichier distant a changé depuis (autre
/// date) ne fait garder aucune bande : les octets du partiel viennent de
/// l'ancien contenu, et les garder rendrait un fichier mêlé.
#[tokio::test]
async fn une_carte_de_telechargement_perimee_ne_garde_aucune_bande() {
    let gros = motif(2 * 1024 * 1024, 50);
    fs_poser("/fs/carte-dl-perimee/gros.bin", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("carte-dl-perimee").join("gros.bin");
    let partiel = local.with_file_name("gros.bin.avash-part");
    let carte = local.with_file_name("gros.bin.avash-part.reprise");
    // Le partiel de l'ancien contenu, entier, et sa carte : même taille, mais
    // la date d'avant.
    std::fs::write(&partiel, motif(gros.len(), 51)).unwrap();
    let bande = 256 * 1024u64;
    std::fs::write(
        &carte,
        serde_json::json!({
            "taille": gros.len(), "mtime": DATE_DU_SERVEUR - 1,
            "faites": [[0, bande], [7 * bande, 8 * bande]],
            "source": "/fs/carte-dl-perimee/gros.bin",
        })
        .to_string(),
    )
    .unwrap();
    let n = sftp
        .download_reprise("/fs/carte-dl-perimee/gros.bin", &local, None, |_, _| {})
        .await
        .unwrap();
    assert_eq!(n as usize, gros.len());
    assert!(
        std::fs::read(&local).unwrap() == gros,
        "des bandes de l'ancien contenu ont été gardées"
    );
    assert!(!partiel.exists() && !carte.exists());
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Une bande que le serveur coupe court (il annonçait plus d'octets qu'il
/// n'en sert) n'est pas notée faite dans la carte de reprise : la relance la
/// tiendrait pour acquise et promouvrait un fichier troué.
#[tokio::test]
async fn une_bande_coupee_court_n_est_pas_notee_faite() {
    // « enorme » : le serveur de test annonce `u64::MAX` octets.
    fs_poser("/fs/bande-courte/enorme.bin", &motif(300 * 1024, 52));
    let sftp = sftp_de_test().await;
    let local = dossier_temp("bande-courte").join("enorme.bin");
    let carte = local.with_file_name("enorme.bin.avash-part.reprise");
    sftp.download_reprise("/fs/bande-courte/enorme.bin", &local, None, |_, _| {})
        .await
        .expect_err("le fichier est plus court qu'annoncé");
    assert!(!local.exists(), "un fichier incomplet a été promu");
    let lue: serde_json::Value = serde_json::from_slice(&std::fs::read(&carte).unwrap()).unwrap();
    assert_eq!(
        lue["faites"],
        serde_json::json!([]),
        "la carte promet une bande que le serveur n'a pas servie en entier"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Une copie coupée se relance : le partiel qu'elle a laissé chez la cible est à
/// elle, et la copie suivante le remplace au lieu d'y buter.
#[tokio::test]
async fn une_copie_coupee_se_relance() {
    let contenu = motif(200 * 1024, 53);
    fs_poser("/fs/relais-relance/src.bin", &contenu);
    let (source, cible) = (sftp_de_test().await, sftp_de_test().await);
    let dst = "/fs/relais-relance/dst.bin";
    // Un premier passage coupé : un fichier apparaît, le partiel reste.
    let e = source
        .relayer_vers(
            "/fs/relais-relance/src.bin",
            &cible,
            dst,
            true,
            None,
            |_, _| {
                fs_poser(dst, b"gene");
            },
        )
        .await
        .expect_err("coupé");
    assert!(e.to_string().contains(".avash-part"), "{e:#}");
    avash::testutil::serveur_ssh::fs_fichiers()
        .as_mut()
        .unwrap()
        .remove(dst);
    source
        .relayer_vers(
            "/fs/relais-relance/src.bin",
            &cible,
            dst,
            true,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
    assert_eq!(fs_lire(dst).unwrap(), contenu);
    source.close().await.unwrap();
    cible.close().await.unwrap();
}

/// Un fichier dont le serveur n'annonce pas la taille peut rendre une requête
/// entière : il la prend sur le budget, et seize de ces fichiers ne demandent
/// jamais plus de 2 Mio à la fois.
#[tokio::test]
async fn des_fichiers_sans_taille_annoncee_respectent_le_budget_de_lecture() {
    // « sans-taille » : le serveur de test n'annonce aucune taille.
    let fichiers = seize_petits_fichiers("/fs/lent/sans-taille-budget");
    let (sftp, obs) = sftp_observe().await;
    let local = dossier_temp("sans-taille-budget");
    sftp.download_dir_with("/fs/lent/sans-taille-budget", &local, None, |_| {})
        .await
        .unwrap();
    for (chemin, contenu) in &fichiers {
        let nom = chemin.rsplit('/').next().unwrap();
        assert_eq!(&std::fs::read(local.join(nom)).unwrap(), contenu, "{nom}");
    }
    let max = obs.max_octets_lus_en_vol();
    assert!(
        max <= 2 * 1024 * 1024,
        "{max} octets de lecture demandés à la fois, au-delà du budget de 2 Mio"
    );
    let _ = std::fs::remove_dir_all(&local);
    sftp.close().await.unwrap();
}

/// Lève `annulation` quand il reste moins d'un bloc à annoncer, sans que le
/// transfert soit fini.
///
/// À cet instant, chaque bande a passé son dernier contrôle d'annulation et
/// attend sa dernière lecture : russh-sftp sert une bande de 256 Kio en une
/// requête de 256 Kio moins son en-tête, puis une seconde pour les quelques
/// octets qui manquent. L'ordre ne dépend donc d'aucune horloge.
fn annuler_au_dernier_bloc(annulation: &avash::sftp::Annulation) -> impl FnMut(u64, u64) {
    let a = annulation.clone();
    move |fait, total| {
        if fait < total && total - fait < 64 * 1024 {
            a.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// Une annulation qui arrive pendant le dernier bloc ne jette pas un fichier
/// dont tous les octets sont déjà demandés : chaque bande finit sa lecture en
/// cours, et le fichier, complet, est promu sans laisser de partiel.
#[tokio::test]
async fn une_annulation_pendant_le_dernier_bloc_laisse_finir_le_telechargement() {
    let gros = motif(2 * 1024 * 1024, 54);
    fs_poser("/fs/annule-trop-tard/gros.bin", &gros);
    let sftp = sftp_de_test().await;
    let local = dossier_temp("annule-trop-tard").join("gros.bin");
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let n = sftp
        .download_reprise(
            "/fs/annule-trop-tard/gros.bin",
            &local,
            Some(&annulation),
            annuler_au_dernier_bloc(&annulation),
        )
        .await
        .unwrap();
    assert!(
        annulation.load(std::sync::atomic::Ordering::Relaxed),
        "l'annulation n'a pas été levée en route : le test ne prouve plus rien"
    );
    assert_eq!(n as usize, gros.len());
    assert!(std::fs::read(&local).unwrap() == gros);
    assert!(
        !local.with_file_name("gros.bin.avash-part").exists()
            && !local.with_file_name("gros.bin.avash-part.reprise").exists(),
        "un fichier complet laisse un partiel ou une carte"
    );
    let _ = std::fs::remove_dir_all(local.parent().unwrap());
    sftp.close().await.unwrap();
}

/// Même promesse pour le relais : annulé pendant son dernier bloc, il finit
/// la copie déjà demandée et la promeut chez la cible.
#[tokio::test]
async fn une_annulation_pendant_le_dernier_bloc_laisse_finir_le_relais() {
    let gros = motif(2 * 1024 * 1024, 55);
    fs_poser("/fs/relais-trop-tard/src.bin", &gros);
    let source = sftp_de_test().await;
    let cible = sftp_de_test().await;
    let annulation: avash::sftp::Annulation = std::sync::Arc::default();
    let n = source
        .relayer_vers(
            "/fs/relais-trop-tard/src.bin",
            &cible,
            "/fs/relais-trop-tard/dst.bin",
            true,
            Some(&annulation),
            annuler_au_dernier_bloc(&annulation),
        )
        .await
        .unwrap();
    assert!(
        annulation.load(std::sync::atomic::Ordering::Relaxed),
        "l'annulation n'a pas été levée en route : le test ne prouve plus rien"
    );
    assert_eq!(n as usize, gros.len());
    assert!(fs_lire("/fs/relais-trop-tard/dst.bin").unwrap() == gros);
    assert!(fs_lire("/fs/relais-trop-tard/dst.bin.avash-part").is_none());
    source.close().await.unwrap();
    cible.close().await.unwrap();
}
