// Le journal des commandes lu dans les journaux de session (phase 2,
// tâche 9, conception 6.11).

use super::commandes::{entrees_de, fusionner, lire_periode, lire_periode_annulable};
use super::lecture::{ResumeSession, SessionLue};
use super::modele::etapes;
use crate::journal::cles::{self, Provenance};
use crate::journal::index::Index;
use crate::journal::{Ecrivain, Etat, Evenement};
use crate::journal_commandes::{Entree, LECTURE_MAX};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Le 28 novembre 2026 à 14:30:12 UTC.
const OUVERTURE: u64 = 1_795_876_212;

fn session(evenements: Vec<Evenement>) -> SessionLue {
    SessionLue {
        resume: ResumeSession {
            id: "0123456789abcdef".into(),
            ouverture: UNIX_EPOCH + Duration::from_secs(OUVERTURE),
            fin: None,
            protocole: "ssh".into(),
            hote: "srv".into(),
            utilisateur: "ada".into(),
            alias: "prod".into(),
            decalage_min: None,
            etat: Etat::Intacte,
            en_cours: false,
        },
        evenements,
    }
}

fn entree(t: u64, data: &str) -> Evenement {
    Evenement::In {
        t,
        data: data.into(),
        paste: false,
    }
}

fn sortie(t: u64, data: &str) -> Evenement {
    Evenement::Out {
        t,
        data: data.into(),
    }
}

fn cmd(t: u64, line: &str, cwd: Option<&str>) -> Evenement {
    Evenement::Cmd {
        t,
        line: line.into(),
        cwd: cwd.map(str::to_owned),
    }
}

fn taper(evts: &mut Vec<Evenement>, t: u64, texte: &str) {
    for c in texte.chars() {
        evts.push(entree(t, &c.to_string()));
        evts.push(sortie(t, &c.to_string()));
    }
    evts.push(entree(t, "\r"));
    evts.push(sortie(t, "\r\n"));
}

fn ancienne(t: u64, commande: &str, code: Option<i32>) -> Entree {
    Entree {
        t,
        s: 7,
        session: "web".into(),
        cible: "ada@web:22".into(),
        commande: commande.into(),
        code,
        cwd: None,
    }
}

fn commandes(v: &[Entree]) -> Vec<&str> {
    v.iter().map(|e| e.commande.as_str()).collect()
}

/// Une commande de session journalisée apparaît, datée à la seconde, avec sa
/// machine, sa cible, son code et son répertoire.
#[test]
fn une_commande_de_session_apparait_avec_ses_attributs() {
    let mut evts = vec![sortie(0, "ada@srv:~$ ")];
    taper(&mut evts, 3_500, "uptime");
    evts.push(cmd(3_600, "uptime", Some("/srv/app")));
    evts.push(Evenement::Exit { t: 4_000, code: 2 });
    let v = entrees_de(&etapes(&session(evts)));
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0].commande, "uptime");
    assert_eq!(v[0].t, OUVERTURE + 3);
    assert_eq!(v[0].session, "prod");
    assert_eq!(v[0].cible, "ada@srv");
    assert_eq!(v[0].code, Some(2));
    assert_eq!(v[0].cwd.as_deref(), Some("/srv/app"));
}

/// Review Focus 1 : un mot de passe tapé à une invite sans écho (verdict
/// `secret` jamais écrit) n'est dans aucune entrée, ni en commande ni en
/// répertoire ; les octets `in` ne sortent nulle part.
#[test]
fn un_mot_de_passe_sans_echo_n_apparait_jamais() {
    let mut evts = vec![sortie(0, "ada@srv:~$ ")];
    evts.push(entree(1, "read -s\r"));
    evts.push(sortie(1, "read -s\r\n"));
    evts.push(cmd(2, "read -s", None));
    evts.push(entree(3, "hunter2\r"));
    evts.push(sortie(3, "\r\nada@srv:~$ "));
    taper(&mut evts, 4, "id");
    evts.push(cmd(5, "id", None));
    let v = entrees_de(&etapes(&session(evts)));
    assert_eq!(commandes(&v), ["read -s", "id"]);
    assert!(
        !format!("{v:?}").contains("hunter2"),
        "mot de passe visible : {v:?}"
    );
}

/// Une `cmd` dont les frappes touchent une plage secrète est retirée en
/// entier, pas seulement masquée.
#[test]
fn une_commande_qui_touche_un_secret_est_retiree() {
    let mut evts = vec![sortie(0, "ada@srv:~$ ")];
    evts.push(entree(1, "mysql -p"));
    evts.push(sortie(1, "mysql -p"));
    evts.push(entree(2, "Zx9"));
    evts.push(Evenement::Secret {
        t: 2,
        from_seq: 1,
        from_byte: 0,
        to_byte: 3,
        origin: crate::journal::OrigineSecret::Injected,
    });
    evts.push(sortie(2, "Zx9"));
    evts.push(entree(3, " base\r"));
    evts.push(sortie(3, " base\r\nmysql>"));
    evts.push(cmd(4, "mysql -pZx9 base", None));
    let v = entrees_de(&etapes(&session(evts)));
    assert!(v.is_empty(), "{v:?}");
}

/// Un secret écrit dans la commande (`mysql -pS3cret`) apparaît masqué ; le
/// répertoire passe le même masquage.
#[test]
fn un_secret_dans_la_commande_est_masque() {
    let mut evts = vec![sortie(0, "ada@srv:~$ ")];
    taper(&mut evts, 1_000, "mysql -pS3cret base");
    evts.push(cmd(
        1_100,
        "mysql -pS3cret base",
        Some("/home/ada/TOKEN=abc123"),
    ));
    let v = entrees_de(&etapes(&session(evts)));
    assert_eq!(v.len(), 1);
    assert!(v[0].commande.starts_with("mysql -p"), "{v:?}");
    assert!(!format!("{v:?}").contains("S3cret"), "{v:?}");
    assert!(!format!("{v:?}").contains("abc123"), "{v:?}");
}

/// Même commande à la même seconde des deux côtés : une seule entrée, celle
/// de la session (qui a le répertoire), avec le code de l'ancienne au besoin.
#[test]
fn la_meme_commande_a_la_meme_seconde_ne_compte_qu_une_fois() {
    let mut s = ancienne(OUVERTURE + 3, "uptime", None);
    s.s = 1;
    s.cwd = Some("/srv".into());
    let v = fusionner(
        vec![s],
        vec![
            ancienne(OUVERTURE + 3, "uptime", Some(0)),
            ancienne(OUVERTURE + 5, "uptime", None),
            ancienne(OUVERTURE + 3, "df", None),
        ],
        &[],
    );
    assert_eq!(commandes(&v), ["uptime", "uptime", "df"]);
    assert_eq!(v[0].t, OUVERTURE + 5);
    assert_eq!(v[1].cwd.as_deref(), Some("/srv"), "celle de la session");
    assert_eq!(v[1].code, Some(0), "le code de l'ancienne comble le vide");
}

/// Les anciens fichiers restent lus, triés avec les sessions.
#[test]
fn les_anciennes_entrees_se_melangent_par_heure() {
    let v = fusionner(
        vec![ancienne(100, "b", None), ancienne(300, "d", None)],
        vec![ancienne(200, "c", None), ancienne(50, "a", None)],
        &[],
    );
    assert_eq!(commandes(&v), ["d", "c", "b", "a"]);
}

/// Le résultat est borné.
#[test]
fn le_resultat_est_borne() {
    let tout = (0..(LECTURE_MAX as u64 + 50))
        .map(|t| ancienne(t, &format!("c{t}"), None))
        .collect();
    let v = fusionner(Vec::new(), tout, &[]);
    assert_eq!(v.len(), LECTURE_MAX);
    assert_eq!(v[0].t, LECTURE_MAX as u64 + 49, "les plus récentes restent");
}

struct Bac(PathBuf);

impl Drop for Bac {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bac() -> Bac {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "avash-cmdjournal-{}-{}",
        std::process::id(),
        N.fetch_add(1, SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("répertoire temporaire");
    Bac(d)
}

/// Bout en bout sur de vrais fichiers chiffrés : seule la session de la
/// période est lue, sa commande sort, le mot de passe sans écho non.
#[test]
fn les_sessions_de_la_periode_sont_lues_sur_disque() {
    let d = bac();
    let jeu = cles::ephemere();
    let prov = Provenance::PhraseDePasse;
    let mut index = Index::ouvrir(&d.0, &jeu, prov).expect("index");
    let ecrire = |index: &mut Index, quand: SystemTime, hote: &str, ligne: &str| {
        let cle = jeu.cle_courante().expect("clé");
        let mut e = Ecrivain::creer_fichier(&d.0, cle, quand).expect("session");
        index.ouverte(e.id(), e.chemin());
        index.vider().expect("index");
        e.noter(Evenement::Meta {
            ts: crate::journal::ts_iso(quand),
            protocol: "ssh".into(),
            host: hote.into(),
            port: 22,
            user: Some("root".into()),
            alias: String::new(),
            host_key: None,
            app_version: "0.0.0".into(),
            tz_offset_min: 0,
        });
        e.noter(sortie(0, "root@h:~# "));
        e.noter(entree(1, "motdepasse-secret\r"));
        taper_dans(&mut e, 2, ligne);
        e.noter(cmd(3, ligne, None));
        e.vider().expect("vidage");
        e.synchroniser().expect("synchronisation");
        index.sceller(e.id(), e.sceau());
        index.vider().expect("index");
        let id = e.id().to_owned();
        let fin = e.clore("closed").expect("clôture");
        index.close(&id, fin.sceau);
        index.vider().expect("index");
    };
    let t0 = UNIX_EPOCH + Duration::from_secs(OUVERTURE);
    ecrire(&mut index, t0, "a.example", "uptime");
    ecrire(
        &mut index,
        t0 + Duration::from_hours(240),
        "b.example",
        "df -h",
    );
    let v = lire_periode(
        &d.0,
        &jeu,
        prov,
        t0 - Duration::from_secs(60),
        t0 + Duration::from_secs(60),
    )
    .expect("lecture")
    .entrees;
    assert_eq!(commandes(&v), ["uptime"], "{v:?}");
    assert_eq!(v[0].cible, "root@a.example");
}

fn taper_dans(e: &mut Ecrivain, t: u64, texte: &str) {
    for c in texte.chars() {
        e.noter(entree(t, &c.to_string()));
        e.noter(sortie(t, &c.to_string()));
    }
    e.noter(entree(t, "\r"));
    e.noter(sortie(t, "\r\n"));
}

/// Les deux horloges diffèrent de quelques centaines de millisecondes : la
/// même commande à une seconde près est un doublon, à deux secondes non.
#[test]
fn un_ecart_d_une_seconde_est_un_doublon_pas_deux() {
    let sessions = || vec![ancienne(100, "uptime", None)];
    for t in [99, 100, 101] {
        let v = fusionner(sessions(), vec![ancienne(t, "uptime", None)], &[]);
        assert_eq!(v.len(), 1, "t={t} : {v:?}");
    }
    for t in [98, 102] {
        let v = fusionner(sessions(), vec![ancienne(t, "uptime", None)], &[]);
        assert_eq!(v.len(), 2, "t={t} : {v:?}");
    }
}

/// Deux exécutions rapprochées de la même commande restent deux : chaque
/// entrée de session ne sert qu'à un doublon.
#[test]
fn deux_executions_rapprochees_restent_distinctes() {
    let deux = || vec![ancienne(100, "ls", None), ancienne(101, "ls", None)];
    // Une seule copie ancienne : une des deux de la session est la copie.
    let v = fusionner(deux(), vec![ancienne(100, "ls", None)], &[]);
    assert_eq!(v.len(), 2, "{v:?}");
    // Les deux copies anciennes : elles s'apparient aux deux de la session.
    let v = fusionner(
        deux(),
        vec![ancienne(100, "ls", None), ancienne(101, "ls", None)],
        &[],
    );
    assert_eq!(v.len(), 2, "{v:?}");
    // Une troisième ancienne, sans entrée de session libre : elle reste.
    let v = fusionner(
        deux(),
        vec![
            ancienne(100, "ls", None),
            ancienne(101, "ls", None),
            ancienne(101, "ls", None),
        ],
        &[],
    );
    assert_eq!(v.len(), 3, "{v:?}");
}

/// Une ancienne entrée masquée dans une session lue, sans équivalent côté
/// session (retirée comme secret ?), n'est pas montrée ; hors de toute
/// session, ou non masquée, elle reste.
#[test]
fn une_ancienne_entree_masquee_d_une_session_lue_est_ecartee() {
    let masquee = "mysql -p•••• base";
    let couv = [(OUVERTURE, OUVERTURE + 100)];
    let v = fusionner(
        Vec::new(),
        vec![
            ancienne(OUVERTURE + 10, masquee, None),
            ancienne(OUVERTURE + 20, "ls", None),
            ancienne(OUVERTURE + 500, masquee, None),
        ],
        &couv,
    );
    assert_eq!(
        commandes(&v),
        [masquee, "ls"],
        "seule celle de la session est écartée : {v:?}"
    );
    assert_eq!(v[0].t, OUVERTURE + 500);
    // Une session encore ouverte couvre jusqu'à maintenant.
    let v = fusionner(
        Vec::new(),
        vec![ancienne(OUVERTURE + 10_000, masquee, None)],
        &[(OUVERTURE, u64::MAX)],
    );
    assert!(v.is_empty(), "{v:?}");
    // La même commande masquée côté session : c'est un doublon, pas un retrait.
    let v = fusionner(
        vec![ancienne(OUVERTURE + 10, masquee, None)],
        vec![ancienne(OUVERTURE + 10, masquee, None)],
        &couv,
    );
    assert_eq!(v.len(), 1);
}

/// Comme l'ancien journal (`HISTCONTROL=ignorespace`) : une commande qui
/// commence par une espace n'est pas montrée, même si un journal la porte.
/// Le capteur de la page ne l'envoie déjà pas ; on le garantit ici aussi.
#[test]
fn une_commande_commencant_par_une_espace_n_est_pas_montree() {
    let mut evts = vec![sortie(0, "ada@srv:~$ ")];
    taper(&mut evts, 1_000, " echo discret");
    evts.push(cmd(1_100, " echo discret", None));
    taper(&mut evts, 2_000, "\techo tab");
    evts.push(cmd(2_100, "\techo tab", None));
    taper(&mut evts, 3_000, "echo visible");
    evts.push(cmd(3_100, "echo visible", None));
    let v = entrees_de(&etapes(&session(evts)));
    assert_eq!(commandes(&v), ["echo visible"], "{v:?}");
}

/// Une session ouverte avant la période mais encore active y a des
/// commandes ; une session finie avant la période, non ; une session très
/// ancienne sans fin connue, hors du retour borné, non plus.
#[test]
fn une_session_ouverte_avant_la_periode_mais_active_est_lue() {
    let d = bac();
    let jeu = cles::ephemere();
    let prov = Provenance::PhraseDePasse;
    let mut index = Index::ouvrir(&d.0, &jeu, prov).expect("index");
    let t0 = UNIX_EPOCH + Duration::from_secs(OUVERTURE);
    // Laissée ouverte (jamais close) : `cmd` à t0 + 2 jours.
    let ecrire = |index: &mut Index, quand: SystemTime, ligne: &str, close: bool| {
        let cle = jeu.cle_courante().expect("clé");
        let mut e = Ecrivain::creer_fichier(&d.0, cle, quand).expect("session");
        index.ouverte(e.id(), e.chemin());
        index.vider().expect("index");
        e.noter(Evenement::Meta {
            ts: crate::journal::ts_iso(quand),
            protocol: "ssh".into(),
            host: ligne.replace(' ', "-"),
            port: 22,
            user: Some("root".into()),
            alias: String::new(),
            host_key: None,
            app_version: "0.0.0".into(),
            tz_offset_min: 0,
        });
        e.noter(sortie(0, "root@h:~# "));
        taper_dans(&mut e, 2_000, ligne);
        e.noter(cmd(172_800_000, ligne, None));
        e.vider().expect("vidage");
        e.synchroniser().expect("synchronisation");
        index.sceller(e.id(), e.sceau());
        index.vider().expect("index");
        if close {
            let id = e.id().to_owned();
            let fin = e.clore("closed").expect("clôture");
            index.close(&id, fin.sceau);
            index.vider().expect("index");
        } else {
            // Un écrivain vivant garde son fichier : on le garde en vie.
            std::mem::forget(e);
        }
    };
    ecrire(&mut index, t0, "encore-active", false);
    ecrire(
        &mut index,
        t0 + Duration::from_secs(60),
        "finie-avant",
        true,
    );
    // La période commence un jour après l'ouverture, finit dans trois jours.
    let de = t0 + Duration::from_hours(24);
    let a = t0 + Duration::from_hours(72);
    let l = lire_periode(&d.0, &jeu, prov, de, a).expect("lecture");
    let cmds = commandes(&l.entrees);
    assert!(cmds.contains(&"encore-active"), "{cmds:?}");
    // La session « finie-avant » a sa `cmd` à + 2 jours : elle est dans la
    // période, mais elle est close à t0 + 60 s : hors recouvrement.
    assert!(!cmds.contains(&"finie-avant"), "{cmds:?}");
    assert_eq!(l.couvertures.len(), 1, "{:?}", l.couvertures);
    assert_eq!(l.couvertures[0].1, u64::MAX, "encore ouverte");
    // Revue finale de la phase 2 : une lecture qu'une demande plus récente a
    // remplacée s'arrête avant la session suivante, au lieu de tout
    // déchiffrer pour rien. Ici, la seule session retenue n'est pas lue.
    let lues = AtomicUsize::new(0);
    let e = lire_periode_annulable(&d.0, &jeu, prov, de, a, &|| {
        lues.fetch_add(1, SeqCst);
        false
    })
    .expect_err("annulée");
    assert!(
        format!("{e:#}").starts_with(super::lecture::LECTURE_ANNULEE),
        "{e:#}"
    );
    assert_eq!(
        lues.load(SeqCst),
        1,
        "consultée une fois, avant la première session"
    );
}

/// Vague 3 de la revue finale : l'arrêt anticipé à la borne n'avait pas de
/// test (l'index date la clôture à l'horloge murale). Cinq sessions closes
/// une minute après leur ouverture, à mille secondes d'écart, deux commandes
/// chacune ; borne de trois commandes : après les deux plus récentes, la
/// troisième commande la plus récente est plus récente que tout ce que la
/// suivante peut contenir, et la lecture s'arrête sans la déchiffrer.
#[test]
fn le_journal_des_commandes_s_arrete_des_que_la_borne_est_atteinte() {
    use super::commandes::lire_les_plus_recentes;
    use super::lecture::SessionAuJournal;
    let d = bac();
    let jeu = cles::ephemere();
    let cle = jeu.cle_courante().expect("clé");
    let t0 = UNIX_EPOCH + Duration::from_secs(OUVERTURE);
    let mut choisies = Vec::new();
    for k in 0..5u64 {
        let quand = t0 + Duration::from_secs(1_000 * k);
        let mut e = Ecrivain::creer_fichier(&d.0, cle, quand).expect("session");
        e.noter(Evenement::Meta {
            ts: crate::journal::ts_iso(quand),
            protocol: "ssh".into(),
            host: format!("h{k}"),
            port: 22,
            user: Some("root".into()),
            alias: String::new(),
            host_key: None,
            app_version: "0.0.0".into(),
            tz_offset_min: 0,
        });
        e.noter(sortie(0, "root@h:~# "));
        for (n, t) in [(1, 10_000), (2, 20_000)] {
            let ligne = format!("echo s{k}-{n}");
            taper_dans(&mut e, t, &ligne);
            e.noter(cmd(t + 1, &ligne, None));
            e.noter(sortie(t + 2, "root@h:~# "));
        }
        e.vider().expect("vidage");
        let id = e.id().to_owned();
        let fin = e.clore("closed").expect("clôture");
        choisies.push(SessionAuJournal::pour_test(
            &id,
            fin.chemin,
            quand,
            Some(quand + Duration::from_secs(60)),
        ));
    }
    let lues = AtomicUsize::new(0);
    let l = lire_les_plus_recentes(
        choisies,
        &jeu,
        t0,
        &|| {
            lues.fetch_add(1, SeqCst);
            true
        },
        3,
    )
    .expect("lecture");
    assert_eq!(lues.load(SeqCst), 2, "deux sessions déchiffrées, pas cinq");
    assert_eq!(
        commandes(&l.entrees),
        ["echo s4-2", "echo s4-1", "echo s3-2"]
    );
    // Les sessions non lues couvrent ce que l'index en dit.
    assert_eq!(l.couvertures.len(), 5, "{:?}", l.couvertures);
}

/// Vague 4 : une borne nulle faisait paniquer `tout[max - 1]`.
#[test]
fn une_borne_nulle_rend_une_lecture_vide_sans_panique() {
    use super::commandes::lire_les_plus_recentes;
    let jeu = cles::ephemere();
    let une = super::lecture::SessionAuJournal::pour_test(
        "absente",
        std::env::temp_dir().join("avash-session-absente.avj"),
        UNIX_EPOCH,
        None,
    );
    let l = lire_les_plus_recentes(vec![une], &jeu, UNIX_EPOCH, &|| true, 0).expect("lecture");
    assert_eq!(l.entrees.len(), 0);
}
