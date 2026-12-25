//! Avash : sidecar client RDP (IronRDP), isolé de russh.
//!
//! Sert le bureau distant à Avash via un **WebSocket local binaire** (vrai
//! ArrayBuffer côté webview : pas de base64, pas de JSON, débit maximal, même
//! en haute définition). Écoute sur 127.0.0.1:<port aléatoire> et n'accepte qu'un
//! client présentant le bon jeton. Imprime « PORT TOKEN » sur stdout au départ.
//!
//! Messages WebSocket (binaires, auto-délimités) :
//!   sidecar -> app : [1]=CONNECTED w:u16 h:u16 · [2]=FRAME x,y,w,h:u16 + RGBA
//!                     · [13]=FRAMES n:u8 puis n × (x,y,w,h:u16 + RGBA)
//!                     · [7]=STATS fps:u16 kbps:u32 lat:u16 · [8]=CLIPBOARD utf8
//!                     · [14]=PRESSE-PAPIERS DISTANT VIDÉ (sans charge)
//!                     · [15]/[17]/[18] fichiers du presse-papiers (JSON, voir plus bas)
//!                     · [20]=SON (onde PCM, voir son.rs) · [21]=VOLUME
//!                     · [23]=REPRISE (sans charge) : un tour de redirection ou
//!                       de reprise avec le canal graphique commence après un
//!                       premier [1] ; l'onglet repasse en « connexion » jusqu'au
//!                       [1] suivant
//!                     · [24]=SÉCURITÉ STANDARD (sans charge) : la session est
//!                       chiffrée en RC4, serveur non authentifié
//!                     · [25]=FIN VOLONTAIRE (sans charge) : l'utilisateur a
//!                       quitté la session lui-même ; précède la fermeture
//!                     · [26]=VNC EN CLAIR (sans charge) : la session VNC n'est
//!                       pas chiffrée et sort de la boucle locale
//!                     · [27]=COPIE DISTANTE TROP LONGUE (sans charge) : écartée,
//!                       la session continue
//!                     · [28]=CLAVIER SANS ÉQUIVALENT utf8 (RDP seulement) : la
//!                       variante du poste n'existe pas sous Windows
//!                     ([3]=ERROR est réservé et géré côté front, mais nous ne
//!                      l'émettons pas : un échec avant connexion sort sur
//!                      stderr, un échec en session ferme le WebSocket et le
//!                      diagnostic est relu par `rdp_diagnostic`)
//!   app -> sidecar : [1]MOUSE_MOVE x,y · [2]BUTTON b,down,x,y · [3]WHEEL delta:i16
//!                     · [4]KEY sc:u16,down · [5]RESIZE w,h · [6]ACK images:u32 · [8]CLIPBOARD utf8
//!                     · [9]REFRESH · [10]LOCKS bits:u8 · [11]PAUSE pause:u8
//!                     · [12]CLIPBOARD_AUTORISE autorise:u8
//!                     · [14]KEYSYM keysym:u32,down (VNC seulement)
//!                     · [22]COLLER (VNC seulement : pousse le presse-papiers mémorisé)
//!                     · [16]RECEVOIR (signal de départ, voir ACCORD plus bas) · [19]OFFRIR json [chemins]
//!                     (fichiers par le presse-papiers ; en retour
//!                      [15]FICHIERS_DISTANTS, [17]FICHIERS_PROGRESSION,
//!                      [18]FICHIERS_TERMINE, en JSON)
//!
//! Usage : avash-rdp --host H [--port 3389] -u USER [--width W --height H] [--domain D] [--shot out.png] [--layout fr] [--sans-nla] [--tls-herite] [--securite-rdp-standard]
//!         avash-rdp --vnc --host H [--port 5900] [-u USER] [--vnc-clair]
//!         Le mot de passe se lit toujours sur la première ligne de l'entrée
//!         standard, jamais en argument. Hors
//!         `--shot`, la fin de l'entrée standard (le parent a disparu) met fin
//!         au processus.
//!
//! Protocole avec le parent (Avash, natif), canal que la page n'atteint pas :
//!   stdin, une ligne par message, après le mot de passe :
//!     · `AUTORISE <chemin>` : un fichier ou dossier que l'utilisateur a désigné
//!       (boîte native, dépôt sur la fenêtre) ; seuls ces chemins s'offrent au
//!       distant (`[19]`).
//!     · `ACCORD <lot> <empreinte> <dossier>` : l'utilisateur a accepté, dans
//!       la boîte native du parent, de recevoir le lot `<lot>` dont la liste a
//!       l'empreinte `<empreinte>` (SHA-256 hexadécimal, celle de l'annonce) ;
//!       le parent a créé `<dossier>` (absolu, neuf) pour lui. Un `[16]` sans
//!       accord de son lot et de sa liste est refusé ; un accord ne sert
//!       qu'une fois, et tous sont oubliés à chaque nouveau lot comme à chaque
//!       tour de session ; les numéros de lot ne se répètent pas dans le
//!       processus. Le message `[16]` ne porte ni dossier ni consentement.
//!       Une ligne `ACCORD` malformée est journalisée sur stderr et ignorée.
//!   stdout, une ligne par message :
//!     · `PORT JETON` au départ, une fois ;
//!     · `FICHIERS <json>` quand le distant copie des fichiers :
//!       `{"lot", "empreinte", "nombre", "caches", "octets",
//!       "fichiers": [{"chemin","taille","dossier"}]}` (les vingt premiers
//!       éléments ; `caches` compte les noms à point de toute la liste), ce
//!       que la boîte native montre ;
//!     · `FICHIERS_CADUC` quand le distant change son presse-papiers : le lot
//!       annoncé n'existe plus, les accords en attente sont oubliés ;
//!     · `SECURITE_STANDARD` quand la session RDP s'ouvre en sécurité standard,
//!       `VNC_CLAIR` quand la session VNC s'ouvre sans chiffrement hors de la
//!       boucle locale : le parent n'inscrit un accord durable qu'alors.

// Lints stylistiques assumés pour ce petit binaire d'orchestration :
// noms de produits en prose (doc_markdown), main() qui séquence tout le
// flux (too_many_lines), et coordonnées/RGBA aux noms courts idiomatiques.
#![allow(
    clippy::doc_markdown,
    clippy::too_many_lines,
    clippy::many_single_char_names
)]

// Les modules vivent dans la bibliothèque `avash_rdp` (voir `src/lib.rs`) :
// le binaire n'en est qu'un appelant.
use anyhow::Result;
use avash_rdp::acces_local::Poste;
use avash_rdp::args::parse_args;
use avash_rdp::connexion::{FermeeApresAuthentification, FermeeParLeServeur, TOURS_MAX};
use avash_rdp::empreintes::chemin_canal_graphique;
use avash_rdp::session::{executer, EtatInterface, Suite};
use avash_rdp::{capture, egfx, fichiers, magnetoscope, vnc};

/// Sous cargo-llvm-cov (`cfg(coverage)`, posé par lui seul), le profil
/// d'exécution est réécrit toutes les secondes : la suite bout en bout arrête
/// ce processus sans sortie propre, et le profil ne s'écrirait jamais. Jamais
/// dans un binaire publié.
#[cfg(coverage)]
fn ecrire_le_profil_en_continu() {
    extern "C" {
        fn __llvm_profile_write_file() -> i32;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        // SAFETY: fonction du runtime de profilage, liée dès que le binaire
        // est instrumenté ; sans argument ni état partagé avec nous.
        let _ = unsafe { __llvm_profile_write_file() };
    });
}

/// Faut-il reprendre la connexion en accordant le canal graphique ?
///
/// Seulement si aucune image n'a été dessinée alors qu'on refusait le canal
/// graphique (`Observer`), ET que la session s'est terminée sans dessin :
/// `Suite::Fini`, ou fermeture par le serveur APRÈS authentification
/// (`FermeeApresAuthentification`, cas de GNOME Remote Desktop), ou une fois
/// la session active (`FermeeParLeServeur`, le même après une redirection). Un échec
/// pré-session (mot de passe, NLA, certificat, TCP) ne doit ni mémoriser ni
/// relancer.
fn faut_il_reprendre(issue: &Result<Suite>, graphique: egfx::Politique, dessine: bool) -> bool {
    if graphique != egfx::Politique::Observer || dessine {
        return false;
    }
    match issue {
        Ok(Suite::Fini) => true,
        Err(e) => {
            e.downcast_ref::<FermeeApresAuthentification>().is_some()
                || e.downcast_ref::<FermeeParLeServeur>().is_some()
        }
        Ok(_) => false,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    #[cfg(coverage)]
    ecrire_le_profil_en_continu();

    // Traces de diagnostic, sur une variable À NOUS et non sur RUST_LOG, souvent
    // exportée globalement : elles ne portent pas le mot de passe (voir
    // `traces`), mais nomment le serveur, le compte et le poste.
    if let Some(filtre) = std::env::var_os("AVASH_RDP_TRACE").and_then(|v| v.into_string().ok()) {
        // Pas sur stderr, que l'interface affiche après une fermeture : un
        // fichier dédié en 0600, dont seul le chemin est annoncé.
        // Nom imprévisible et create_new + O_NOFOLLOW : dans un /tmp partagé, un
        // lien symbolique planté d'avance détournerait les traces (CWE-59).
        let chemin = std::env::temp_dir().join(format!(
            "avash-rdp-trace-{}-{:016x}.log",
            std::process::id(),
            rand::random::<u64>()
        ));
        let mut ouverture = std::fs::OpenOptions::new();
        ouverture.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            ouverture.mode(0o600);
            ouverture.custom_flags(libc::O_NOFOLLOW);
        }
        match ouverture.open(&chemin) {
            Ok(fichier) => {
                eprintln!(
                    "avash-rdp : traces actives, écrites dans {} (0600). Elles ne \
                     contiennent pas le mot de passe, mais nomment le serveur, le \
                     compte et le poste : relisez-les avant de les transmettre.",
                    chemin.display()
                );
                avash_rdp::traces::installer(&filtre, fichier);
            }
            Err(e) => {
                // On refuse de retomber sur stderr, que l'interface affiche et que
                // le diagnostic exporté reprend : sans trace plutôt que des noms
                // de serveur et de compte là où personne ne les attend.
                eprintln!(
                    "avash-rdp : impossible d'ouvrir le fichier de trace {} ({e}), \
                     traces désactivées.",
                    chemin.display()
                );
            }
        }
    }
    // `--rejouer <enregistrement> [--image <png>]` : rejoue sans réseau et,
    // sur demande, écrit l'image finale : le moyen de voir si un défaut
    // d'affichage vient de notre décodage.
    if let Some(chemin) = std::env::args()
        .nth(1)
        .filter(|a| a == "--rejouer")
        .and(std::env::args().nth(2))
    {
        let e = magnetoscope::lire(&chemin)?;
        let args: Vec<String> = std::env::args().collect();
        let option = |nom: &str| {
            args.iter()
                .position(|a| a == nom)
                .and_then(|i| args.get(i + 1).cloned())
        };
        // --jusqu-a N : ne rejouer que les N premiers PDU (bissection d'un défaut).
        let limite = option("--jusqu-a")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(usize::MAX);
        let (r, image) = magnetoscope::rejouer_jusqu_a(&e, false, limite)?;
        println!(
            "rejeu : {} acceptés, {} graphiques refusés, {} hors périmètre, {} rectangles, empreinte {:016x}",
            r.acceptes, r.refuses, r.hors_perimetre, r.rectangles, r.empreinte
        );
        if let Some(png) = option("--image") {
            capture::ecrire_png(&image, &png)?;
            println!("image : {png} ({}×{})", image.width(), image.height());
        }
        return Ok(());
    }
    let args = parse_args()?;
    // Le mot de passe consommé (première ligne), stdin porte ensuite les
    // chemins que l'utilisateur désigne, annoncés par le parent : seuls ceux-là
    // pourront être offerts au distant (voir `fichiers::Designations`). Un fil
    // ordinaire, bloqué en lecture : ce flux ne presse jamais.
    //
    // Sa fin veut dire que le parent a disparu, et le processus avec lui : sinon
    // une session RDP authentifiée resterait ouverte sans personne. Sauf en
    // capture d'écran (`--shot`), où un script ferme stdin juste après le mot de
    // passe et où le délai de connexion borne déjà le processus.
    let lie_au_parent = args.lie_au_parent();
    std::thread::spawn(move || {
        use std::io::BufRead as _;
        for ligne in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Some(chemin) = fichiers::designation_depuis_ligne(&ligne) {
                fichiers::DESIGNATIONS.designer(chemin);
            } else if let Some(accord) = fichiers::accord_depuis_ligne(&ligne) {
                match accord {
                    Ok(accord) => fichiers::ACCORDS.accorder(accord),
                    Err(e) => eprintln!("avash-rdp : {e}"),
                }
            }
        }
        if lie_au_parent {
            eprintln!(
                "avash-rdp : entrée standard fermée, l'application a disparu : fin du processus."
            );
            // `exit` ne joue aucun destructeur : les fichiers temporaires
            // d'une réception en cours sont retirés ici.
            fichiers::retirer_les_partiels();
            std::process::exit(0);
        }
    });
    // VNC : même poste local, même protocole avec l'interface, un autre
    // dialogue avec le serveur ; ni redirection ni canal graphique.
    if args.vnc {
        return vnc::executer(&args).await;
    }
    // Une redirection oblige à tout refaire : nouvelle connexion TCP, nouvelle
    // négociation, en présentant cette fois le jeton de routage. GNOME Remote
    // Desktop s'en sert pour remettre le client du démon système au démon de la
    // session ; sans cette boucle, on décode la demande sans pouvoir y répondre.
    //
    // Bornée à trois tours : une chaîne de redirections sans fin serait un
    // serveur mal configuré, ou hostile.
    let mut redirection: Option<Box<ironrdp::session::redirection::Redirection>> = None;
    let mut poste: Option<Poste> = None;
    let memoire = chemin_canal_graphique();
    let cle = format!("{}:{}", args.host, args.port);
    let mut graphique = egfx::Politique::pour(&cle, memoire.as_deref());
    // Partage du presse-papiers et pause : ce que l'interface a dit vaut pour
    // tous les tours.
    let etat = EtatInterface::depuis(&args);
    for _ in 0..TOURS_MAX {
        let dessine = std::sync::atomic::AtomicBool::new(false);
        let issue = executer(
            &args,
            redirection.take(),
            &mut poste,
            graphique,
            &dessine,
            &etat,
        )
        .await;
        // Une session qui se termine sans avoir affiché la moindre image, alors
        // qu'on lui refusait le canal graphique, désigne un serveur qui n'a que
        // celui-là (GNOME Remote Desktop raccroche aussitôt). Reprendre évite de
        // deviner à l'avance à quelle famille de serveur on parle.
        let issue = if faut_il_reprendre(
            &issue,
            graphique,
            dessine.load(std::sync::atomic::Ordering::Relaxed),
        ) {
            Ok(Suite::ReprendreAvecGraphique)
        } else {
            issue
        };
        match issue? {
            Suite::ReprendreAvecGraphique => {
                eprintln!(
                    "egfx : ce serveur ne dessine pas par le chemin classique, \
                     reprise avec le canal graphique"
                );
                if let Some(m) = memoire.as_deref() {
                    egfx::memoriser(&cle, m);
                }
                graphique = egfx::Politique::Accepter;
            }
            Suite::Fini | Suite::FermeeParInterface => return Ok(()),
            Suite::Rediriger(r) => {
                eprintln!(
                    "redirection : jeton de {} octets, identifiants {}",
                    r.jeton.as_ref().map_or(0, Vec::len),
                    if r.utilisateur.is_some() {
                        "fournis"
                    } else {
                        "absents"
                    }
                );
                redirection = Some(r);
            }
        }
    }
    anyhow::bail!(
        "Le serveur nous redirige sans fin : {TOURS_MAX} tours n'ont pas suffi à ouvrir une session."
    )
}

#[cfg(test)]
mod tests_reprise {
    use super::{faut_il_reprendre, FermeeApresAuthentification, FermeeParLeServeur};
    use anyhow::Result;
    use avash_rdp::egfx::Politique;
    use avash_rdp::session::Suite;

    // La décision de reprendre avec le canal graphique ne doit dépendre QUE
    // d'une session ouverte puis fermée sans dessin, jamais d'un échec
    // pré-session.

    /// Un mot de passe refusé (CredSSP STATUS_LOGON_FAILURE) est un échec
    /// pré-session : ne ni mémoriser ni relancer, sinon deux tentatives d'auth
    /// avec le même mot de passe faux (double 4625 côté serveur).
    #[test]
    fn un_mot_de_passe_faux_ne_declenche_pas_de_reprise() {
        let issue: Result<Suite> = Err(anyhow::anyhow!("CredSSP … STATUS_LOGON_FAILURE"));
        assert!(!faut_il_reprendre(&issue, Politique::Observer, false));
    }

    /// Un délai NLA dépassé n'a jamais ouvert de session : pas de reprise.
    #[test]
    fn un_timeout_nla_ne_declenche_pas_de_reprise() {
        let issue: Result<Suite> = Err(anyhow::anyhow!(
            "[AVASH_RDP_SANS_NLA] L'authentification réseau (NLA) n'a pas abouti"
        ));
        assert!(!faut_il_reprendre(&issue, Politique::Observer, false));
    }

    /// Un certificat changé (TOFU) fait échouer AVANT tout envoi
    /// d'identifiants : pas de reprise, pas d'écriture dans rdp_canal_graphique.
    #[test]
    fn un_certificat_change_ne_declenche_pas_de_reprise() {
        let issue: Result<Suite> = Err(anyhow::anyhow!("Le certificat de srv:3389 a changé."));
        assert!(!faut_il_reprendre(&issue, Politique::Observer, false));
    }

    /// Contrôle positif : un serveur qui n'a que le canal graphique et
    /// raccroche juste après l'authentification (GNOME Remote Desktop) doit,
    /// lui, reprendre.
    #[test]
    fn serveur_egfx_only_qui_raccroche_reprend() {
        let issue: Result<Suite> = Err(anyhow::Error::new(FermeeApresAuthentification(
            "session fermée après auth".to_owned(),
        )));
        assert!(faut_il_reprendre(&issue, Politique::Observer, false));
    }

    /// Après une redirection, GNOME Remote Desktop raccroche une fois la session
    /// active : même reprise, mais jamais si l'on a déjà dessiné ou si le canal
    /// était déjà accordé.
    #[test]
    fn serveur_qui_raccroche_en_session_active_reprend() {
        let issue: Result<Suite> = Err(anyhow::Error::new(FermeeParLeServeur));
        assert!(faut_il_reprendre(&issue, Politique::Observer, false));
        let issue: Result<Suite> = Err(anyhow::Error::new(FermeeParLeServeur));
        assert!(!faut_il_reprendre(&issue, Politique::Observer, true));
        let issue: Result<Suite> = Err(anyhow::Error::new(FermeeParLeServeur));
        assert!(!faut_il_reprendre(&issue, Politique::Accepter, false));
    }

    /// Une fin de session sans dessin, sous Observer, reste le cas légitime.
    #[test]
    fn une_session_finie_sans_dessin_reprend() {
        let issue: Result<Suite> = Ok(Suite::Fini);
        assert!(faut_il_reprendre(&issue, Politique::Observer, false));
    }

    /// L'onglet fermé sur l'écran encore noir ne dit rien du serveur : ni
    /// reprise, ni « canal graphique seulement » retenu pour lui.
    #[test]
    fn un_onglet_ferme_avant_la_premiere_image_ne_reprend_pas() {
        let issue: Result<Suite> = Ok(Suite::FermeeParInterface);
        assert!(!faut_il_reprendre(&issue, Politique::Observer, false));
    }

    /// Mais si quelque chose a été dessiné, le serveur sait dessiner par le
    /// chemin classique : aucune reprise, même sur une fin sans plus.
    #[test]
    fn une_session_qui_a_dessine_ne_reprend_pas() {
        let issue: Result<Suite> = Ok(Suite::Fini);
        assert!(!faut_il_reprendre(&issue, Politique::Observer, true));
    }

    /// Et sous une politique autre qu'Observer (le canal est déjà accordé),
    /// il n'y a rien à reprendre, même sur le marqueur d'après-auth.
    #[test]
    fn hors_observer_aucune_reprise() {
        let issue: Result<Suite> = Err(anyhow::Error::new(FermeeApresAuthentification(
            "session fermée après auth".to_owned(),
        )));
        assert!(!faut_il_reprendre(&issue, Politique::Accepter, false));
    }
}
