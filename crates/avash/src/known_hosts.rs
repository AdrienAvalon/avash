//! Lecture de `known_hosts` selon les règles d'OpenSSH (`sshd(8)`, section
//! « `SSH_KNOWN_HOSTS FILE FORMAT` »).
//!
//! russh ne compare un hôte aux lignes du fichier que par égalité de chaîne :
//! ni casse, ni motif (`*.exemple.fr`, `!bastion`), ni marqueur, et, tel
//! qu'Avash le compile (sans sa fonctionnalité `hash-sha1`), aucune ligne
//! hachée (`HashKnownHosts yes`, le défaut de Debian et d'Ubuntu). Un hôte
//! épinglé par l'un de ces moyens passait pour un premier contact, et la clé
//! présentée, quelle qu'elle soit, était apprise. La recherche se fait donc
//! ici, comme `ssh(1)` :
//!
//! - le nom cherché est l'hôte en minuscules, ou `[hôte]:port` hors du port 22 ;
//! - une ligne vaut pour l'hôte si l'un de ses motifs le couvre (`*`, `?`, sans
//!   tenir compte de la casse), si son condensat `|1|sel|hmac` est celui du
//!   nom, et si aucun motif nié (`!motif`) ne le couvre ;
//! - `@revoked` refuse la clé qu'il porte, pas l'hôte : une autre clé suit la
//!   vérification ordinaire ;
//! - `@cert-authority` : Avash ne valide pas les certificats. Un hôte couvert
//!   par une autorité n'est jamais appris comme un premier contact.
//!
//! Les lignes se numérotent comme dans un éditeur (commentaires et lignes
//! vides compris), ce que `ssh-keygen -F` affiche aussi.

use russh::keys::PublicKey;

/// Le nom sous lequel OpenSSH cherche et écrit l'hôte : en minuscules, et
/// `[hôte]:port` hors du port 22.
#[must_use]
pub(crate) fn nom_de_recherche(hote: &str, port: u16) -> String {
    let hote = hote.to_ascii_lowercase();
    if port == 22 {
        hote
    } else {
        format!("[{hote}]:{port}")
    }
}

/// Un motif haché (`|1|sel|condensat`, HMAC-SHA1 du nom, clé = le sel) vise-t-il
/// `nom` ? `None` si le sel ou le condensat est illisible.
fn hache_vise(motif: &str, nom: &str) -> Option<bool> {
    use hmac::{KeyInit as _, Mac as _};
    let reste = motif.strip_prefix("|1|")?;
    let mut parties = reste.split('|');
    let decoder = |p: Option<&str>| p.and_then(|p| data_encoding::BASE64.decode(p.as_bytes()).ok());
    let sel = decoder(parties.next())?;
    let condensat = decoder(parties.next())?;
    let mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(&sel).ok()?;
    Some(
        mac.chain_update(nom.as_bytes())
            .verify_slice(&condensat)
            .is_ok(),
    )
}

/// Comment une liste de motifs (le premier champ d'une ligne) couvre un nom.
/// L'ordre compte : un nom cité vaut mieux qu'un motif à joker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Portee {
    /// La ligne ne vise pas ce nom, ou un motif nié l'en exclut.
    Aucune,
    /// Seul un motif à joker (`*`, `?`) couvre le nom.
    Motif,
    /// Le nom y figure en toutes lettres, ou haché.
    Nom,
}

/// La portée d'une liste de motifs sur `nom` (déjà en minuscules), comme
/// `match_hostname` d'OpenSSH. Un motif haché illisible ne couvre rien.
#[must_use]
pub(crate) fn portee(motifs: &str, nom: &str) -> Portee {
    let mut portee = Portee::Aucune;
    for entree in motifs.split(',').filter(|e| !e.is_empty()) {
        if entree.starts_with("|1|") {
            if hache_vise(entree, nom) == Some(true) {
                portee = portee.max(Portee::Nom);
            }
            continue;
        }
        let (nie, motif) = match entree.strip_prefix('!') {
            Some(m) => (true, m),
            None => (false, entree),
        };
        let motif = motif.to_ascii_lowercase();
        if crate::glob_match(&motif, nom) {
            if nie {
                return Portee::Aucune;
            }
            let p = if motif.contains(['*', '?']) {
                Portee::Motif
            } else {
                Portee::Nom
            };
            portee = portee.max(p);
        }
    }
    portee
}

/// Extrait le nom d'hôte d'un motif, en retirant la forme `[hôte]:port` et un
/// éventuel `:port` nu. Un IPv6 littéral nu (plusieurs `:`) n'est pas tronqué.
fn hote_de_motif(motif: &str) -> &str {
    if let Some(reste) = motif.strip_prefix('[') {
        if let Some((h, _)) = reste.split_once("]:") {
            return h;
        }
        return reste.strip_suffix(']').unwrap_or(reste);
    }
    match motif.rsplit_once(':') {
        Some((h, port))
            if !h.contains(':') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            h
        }
        _ => motif,
    }
}

/// Une ligne marquée (`@revoked`, `@cert-authority`) vise-t-elle l'hôte ?
///
/// Plus large qu'une ligne ordinaire, puisqu'il s'agit de refuser : outre le
/// nom de recherche, le motif dépouillé de son port est comparé à l'hôte nu
/// (`@revoked [srv]:2222` vise aussi `srv:22`), et un motif haché illisible est
/// retenu. Un motif nié qui couvre le nom de recherche écarte la ligne.
fn marqueur_vise(motifs: &str, hote: &str, port: u16) -> bool {
    let nom = nom_de_recherche(hote, port);
    let hote = hote.to_ascii_lowercase();
    let avec_port = format!("[{hote}]:{port}");
    let mut vise = false;
    for entree in motifs.split(',').filter(|e| !e.is_empty()) {
        if entree.starts_with("|1|") {
            vise |= [&nom, &hote, &avec_port]
                .iter()
                .any(|n| hache_vise(entree, n) != Some(false));
            continue;
        }
        if let Some(motif) = entree.strip_prefix('!') {
            if crate::glob_match(&motif.to_ascii_lowercase(), &nom) {
                return false;
            }
            continue;
        }
        let motif = entree.to_ascii_lowercase();
        vise |= crate::glob_match(&motif, &nom) || crate::glob_match(hote_de_motif(&motif), &hote);
    }
    vise
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marqueur {
    Revoquee,
    Autorite,
}

/// Une ligne utile : numéro (à partir de 1, comme un éditeur), marqueur,
/// motifs et clé (`None` si illisible).
struct Ligne<'a> {
    numero: usize,
    marqueur: Option<Marqueur>,
    motifs: &'a str,
    cle: Option<PublicKey>,
}

/// Les lignes utiles de `contenu`. Commentaires, lignes vides, lignes sans clé
/// et marqueurs inconnus sont écartés, comme chez OpenSSH.
fn lignes(contenu: &str) -> impl Iterator<Item = Ligne<'_>> {
    contenu.lines().enumerate().filter_map(|(i, brute)| {
        let l = brute.trim();
        if l.is_empty() || l.starts_with('#') {
            return None;
        }
        let mut mots = l.split_whitespace();
        let mut premier = mots.next()?;
        let marqueur = if premier.starts_with('@') {
            let m = match premier {
                "@revoked" => Marqueur::Revoquee,
                "@cert-authority" => Marqueur::Autorite,
                _ => return None,
            };
            premier = mots.next()?;
            Some(m)
        } else {
            None
        };
        let _type = mots.next()?;
        let cle = mots
            .next()
            .and_then(|b| russh::keys::parse_public_key_base64(b).ok());
        Some(Ligne {
            numero: i + 1,
            marqueur,
            motifs: premier,
            cle,
        })
    })
}

/// Ce qu'un fichier `known_hosts` dit d'un hôte et de la clé qu'il présente.
#[derive(Debug, Default)]
pub(crate) struct Examen {
    /// Clés des lignes ordinaires qui visent l'hôte, avec leur numéro de ligne.
    pub enregistrees: Vec<(usize, PublicKey)>,
    /// Ligne `@revoked` qui porte la clé présentée (ou une clé illisible).
    pub revoquee: Option<usize>,
    /// Ligne `@cert-authority` qui couvre l'hôte.
    pub autorite: Option<usize>,
    /// Ligne ordinaire qui vise l'hôte mais dont la clé ne se lit pas.
    pub illisible: Option<usize>,
}

/// Examine `contenu` pour `hote:port` et la clé `presentee`.
#[must_use]
pub(crate) fn examiner(contenu: &str, hote: &str, port: u16, presentee: &PublicKey) -> Examen {
    let nom = nom_de_recherche(hote, port);
    let mut examen = Examen::default();
    for ligne in lignes(contenu) {
        match ligne.marqueur {
            Some(Marqueur::Revoquee) => {
                // Une clé révoquée illisible pourrait être celle présentée :
                // dans le doute, refuser.
                let porte_la_cle = ligne.cle.as_ref().is_none_or(|k| k == presentee);
                if examen.revoquee.is_none()
                    && porte_la_cle
                    && marqueur_vise(ligne.motifs, hote, port)
                {
                    examen.revoquee = Some(ligne.numero);
                }
            }
            Some(Marqueur::Autorite) => {
                if examen.autorite.is_none() && marqueur_vise(ligne.motifs, hote, port) {
                    examen.autorite = Some(ligne.numero);
                }
            }
            None => {
                if portee(ligne.motifs, &nom) == Portee::Aucune {
                    continue;
                }
                match ligne.cle {
                    Some(k) => examen.enregistrees.push((ligne.numero, k)),
                    None => {
                        examen.illisible.get_or_insert(ligne.numero);
                    }
                }
            }
        }
    }
    examen
}

/// Les types des clés que des lignes ordinaires enregistrent pour `hote:port`.
#[must_use]
pub(crate) fn types_enregistres(
    contenu: &str,
    hote: &str,
    port: u16,
) -> Vec<russh::keys::Algorithm> {
    let nom = nom_de_recherche(hote, port);
    lignes(contenu)
        .filter(|l| l.marqueur.is_none() && portee(l.motifs, &nom) != Portee::Aucune)
        .filter_map(|l| l.cle.map(|k| k.algorithm()))
        .collect()
}

/// Les lignes ordinaires à retirer pour oublier `hote:port` : celles qui le
/// citent en toutes lettres (ou hachées), comme `ssh-keygen -R`. Rend en
/// second les lignes qui ne le couvrent que par un joker : elles épinglent
/// aussi d'autres hôtes, et ne se retirent pas d'un clic.
#[must_use]
pub(crate) fn lignes_a_oublier(contenu: &str, hote: &str, port: u16) -> (Vec<usize>, Vec<usize>) {
    let nom = nom_de_recherche(hote, port);
    let mut citees = Vec::new();
    let mut motifs = Vec::new();
    for ligne in lignes(contenu).filter(|l| l.marqueur.is_none()) {
        match portee(ligne.motifs, &nom) {
            Portee::Nom => citees.push(ligne.numero),
            Portee::Motif => motifs.push(ligne.numero),
            Portee::Aucune => {}
        }
    }
    (citees, motifs)
}

/// Le fichier `known_hosts` commun à tous les comptes, que `ssh(1)` lit après
/// celui de l'utilisateur.
#[must_use]
pub(crate) fn chemin_global() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        std::env::var_os("PROGRAMDATA").map(|d| {
            std::path::PathBuf::from(d)
                .join("ssh")
                .join("ssh_known_hosts")
        })
    } else {
        Some(std::path::PathBuf::from("/etc/ssh/ssh_known_hosts"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une entrée hachée comme l'écrit `HashKnownHosts yes` : sel aléatoire,
    /// HMAC-SHA1 du nom, les deux en base64.
    fn hache(sel: &[u8], nom: &str) -> String {
        use hmac::{KeyInit as _, Mac as _};
        let mut mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(sel).unwrap();
        mac.update(nom.as_bytes());
        format!(
            "|1|{}|{}",
            data_encoding::BASE64.encode(sel),
            data_encoding::BASE64.encode(&mac.finalize().into_bytes())
        )
    }

    fn cle() -> PublicKey {
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519)
            .unwrap()
            .public_key()
            .clone()
    }

    fn texte(k: &PublicKey) -> String {
        k.to_openssh().unwrap()
    }

    // ---------- Marqueurs ----------

    /// `@revoked` et `@cert-authority` s'écrivent presque toujours avec un
    /// joker (`@revoked *` révoque une clé pour tous les hôtes, l'exemple de
    /// `sshd(8)`), et OpenSSH compare sans tenir compte de la casse.
    #[test]
    fn un_marqueur_a_joker_bloque_l_hote_couvert() {
        let k = cle();
        let c = format!("@revoked * {}\n", texte(&k));
        assert_eq!(examiner(&c, "srv", 22, &k).revoquee, Some(1));
        assert_eq!(examiner(&c, "srv", 2222, &k).revoquee, Some(1));
        let c = format!("@revoked SRV {}\n", texte(&k));
        assert_eq!(examiner(&c, "srv", 22, &k).revoquee, Some(1));
        let c = format!("@cert-authority *.interne {}\n", texte(&k));
        assert_eq!(examiner(&c, "db.interne", 22, &cle()).autorite, Some(1));
        assert_eq!(examiner(&c, "DB.Interne", 22, &cle()).autorite, Some(1));
        assert_eq!(examiner(&c, "interne.autre", 22, &cle()).autorite, None);
    }

    /// Comme chez OpenSSH, `@revoked` vise une CLÉ : une autre clé présentée
    /// par l'hôte suit la vérification ordinaire. Sans cela, `@revoked *`
    /// fermerait tous les hôtes.
    #[test]
    fn une_cle_revoquee_n_empeche_que_cette_cle() {
        let revoquee = cle();
        let c = format!("@revoked * {}\n", texte(&revoquee));
        let e = examiner(&c, "srv", 22, &cle());
        assert_eq!(e.revoquee, None);
        assert_eq!(e.enregistrees.len(), 0);
    }

    /// Un motif nié écarte la ligne marquée, comme une ligne ordinaire.
    #[test]
    fn un_motif_nie_ecarte_le_marqueur() {
        let k = cle();
        let c = format!("@revoked *.interne,!bastion.interne {}\n", texte(&k));
        assert_eq!(examiner(&c, "bastion.interne", 22, &k).revoquee, None);
        assert_eq!(examiner(&c, "db.interne", 22, &k).revoquee, Some(1));
    }

    /// Sous `HashKnownHosts yes`, `ssh-keygen -H` hache aussi les lignes
    /// marquées : la clé révoquée d'un hôte haché ne doit pas passer.
    #[test]
    fn un_marqueur_revoked_sur_un_hote_hache_bloque_la_connexion() {
        let k = cle();
        let c = format!(
            "@revoked {} {}\n",
            hache(b"sel-de-vingt-octets!", "srv"),
            texte(&k)
        );
        assert_eq!(examiner(&c, "srv", 22, &k).revoquee, Some(1));
        assert_eq!(
            examiner(&c, "autre", 22, &k).revoquee,
            None,
            "un autre hôte passe"
        );
    }

    /// La forme hachée d'un port non standard est celle de `[hôte]:port`.
    #[test]
    fn un_marqueur_sur_un_hote_hache_avec_port_bloque_la_connexion() {
        let c = format!(
            "@cert-authority {} {}\n",
            hache(b"autre-sel-aleatoire", "[srv]:2222"),
            texte(&cle())
        );
        assert_eq!(examiner(&c, "srv", 2222, &cle()).autorite, Some(1));
        assert_eq!(
            examiner(&c, "srv", 22, &cle()).autorite,
            None,
            "pas sur un autre port"
        );
    }

    /// Un sel ou un condensat illisible : on ne sait pas qui est visé, on
    /// retient le marqueur plutôt que d'accepter une clé peut-être marquée.
    #[test]
    fn un_marqueur_hache_illisible_est_retenu() {
        let k = cle();
        let c = format!("@revoked |1|pas*du*base64|%% {}\n", texte(&k));
        assert_eq!(examiner(&c, "srv", 22, &k).revoquee, Some(1));
    }

    /// Une clé révoquée illisible pourrait être celle présentée : refusée.
    #[test]
    fn une_cle_revoquee_illisible_est_retenue() {
        let c = "@revoked srv.example.com ssh-ed25519 AAAA\n";
        assert_eq!(examiner(c, "srv.example.com", 22, &cle()).revoquee, Some(1));
    }

    #[test]
    fn un_hote_sans_marqueur_ne_bloque_rien() {
        let k = cle();
        let c = format!(
            "@revoked autre.example.com {}\n@cert-authority autre.example.com {}\n",
            texte(&k),
            texte(&k)
        );
        let e = examiner(&c, "srv.example.com", 22, &k);
        assert_eq!((e.revoquee, e.autorite), (None, None));
    }

    #[test]
    fn un_fichier_ordinaire_ne_bloque_rien() {
        let k = cle();
        for c in [
            String::new(),
            format!("srv {}\n", texte(&k)),
            "# commentaire\n".to_owned(),
            format!("@inconnu srv {}\n", texte(&k)),
        ] {
            let e = examiner(&c, "srv", 22, &k);
            assert_eq!((e.revoquee, e.autorite), (None, None), "{c:?}");
        }
    }

    /// La forme crochetée `[hôte]:port` (port non standard, écrite par OpenSSH)
    /// et la forme `hôte:port` sans crochets visent l'hôte, quel que soit le
    /// port joint : pour un marqueur, mieux vaut refuser trop que pas assez.
    #[test]
    fn la_forme_avec_port_est_reconnue() {
        let k = cle();
        for motifs in [
            "[srv.example.com]:2222",
            "srv.example.com:2222",
            "autre,[srv.example.com]:2222",
        ] {
            let c = format!("@revoked {motifs} {}\n", texte(&k));
            assert_eq!(
                examiner(&c, "srv.example.com", 22, &k).revoquee,
                Some(1),
                "{c:?}"
            );
        }
    }

    /// Un IPv6 littéral nu ne doit pas être tronqué à son premier `:`.
    #[test]
    fn un_ipv6_litteral_n_est_pas_tronque() {
        let k = cle();
        let c = format!("@revoked 2001:db8::1 {}\n", texte(&k));
        assert_eq!(examiner(&c, "2001:db8::1", 22, &k).revoquee, Some(1));
        assert_eq!(examiner(&c, "2001", 22, &k).revoquee, None);
    }

    // ---------- Lignes ordinaires ----------

    /// OpenSSH abaisse l'hôte et le motif : `Srv.Exemple.fr` épinglé vise
    /// `srv.exemple.fr`, et inversement.
    #[test]
    fn la_casse_ne_compte_pas() {
        let k = cle();
        let c = format!("Srv.Exemple.fr {}\n", texte(&k));
        assert_eq!(examiner(&c, "srv.exemple.fr", 22, &k).enregistrees.len(), 1);
        assert_eq!(examiner(&c, "SRV.EXEMPLE.FR", 22, &k).enregistrees.len(), 1);
    }

    /// Un motif à joker épingle tous les hôtes qu'il couvre, sauf ceux qu'un
    /// motif nié en exclut (vérifié contre `ssh-keygen -F`).
    #[test]
    fn un_motif_epingle_les_hotes_couverts() {
        let k = cle();
        let c = format!("*.prod {k}\n!x.prod,*.prod {k}\n", k = texte(&k));
        let lignes: Vec<usize> = examiner(&c, "db.prod", 22, &k)
            .enregistrees
            .iter()
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(lignes, [1, 2]);
        let lignes: Vec<usize> = examiner(&c, "x.prod", 22, &k)
            .enregistrees
            .iter()
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(lignes, [1]);
        assert_eq!(examiner(&c, "prod", 22, &k).enregistrees.len(), 0);
    }

    /// Hors du port 22, le nom cherché est `[hôte]:port` : une ligne sans port
    /// ne vaut pas pour un autre port, comme chez OpenSSH.
    #[test]
    fn le_port_fait_partie_du_nom() {
        let k = cle();
        let c = format!("srv {k}\n[srv]:2222 {k}\n", k = texte(&k));
        let lignes = |port| -> Vec<usize> {
            examiner(&c, "srv", port, &k)
                .enregistrees
                .iter()
                .map(|(n, _)| *n)
                .collect()
        };
        assert_eq!(lignes(22), [1]);
        assert_eq!(lignes(2222), [2]);
        assert_eq!(lignes(2200), [] as [usize; 0]);
    }

    /// Une entrée hachée ordinaire est reconnue (russh, tel qu'Avash le
    /// compile, les ignorait toutes), port compris, et le hachage porte sur le
    /// nom en minuscules.
    #[test]
    fn une_entree_hachee_est_reconnue() {
        let k = cle();
        let c = format!(
            "{} {k}\n{} {k}\n",
            hache(b"un-sel", "srv"),
            hache(b"un-autre-sel", "[srv]:2222"),
            k = texte(&k)
        );
        assert_eq!(examiner(&c, "SRV", 22, &k).enregistrees.len(), 1);
        assert_eq!(examiner(&c, "srv", 2222, &k).enregistrees[0].0, 2);
        assert_eq!(examiner(&c, "autre", 22, &k).enregistrees.len(), 0);
    }

    /// Les numéros sont ceux d'un éditeur et de `ssh-keygen -F` :
    /// commentaires et lignes vides comptent.
    #[test]
    fn les_lignes_se_numerotent_comme_dans_un_editeur() {
        let k = cle();
        let c = format!("# serveurs\n\nautre {k}\nsrv\t{k}\n", k = texte(&k));
        assert_eq!(examiner(&c, "srv", 22, &k).enregistrees[0].0, 4);
    }

    /// Une ligne qui vise l'hôte mais dont la clé ne se lit pas est signalée :
    /// l'ignorer ferait d'un hôte épinglé un premier contact.
    #[test]
    fn une_cle_illisible_sur_l_hote_est_signalee() {
        let c = "srv ssh-ed25519 pas-une-cle\n";
        assert_eq!(examiner(c, "srv", 22, &cle()).illisible, Some(1));
        assert_eq!(examiner(c, "autre", 22, &cle()).illisible, None);
    }

    // ---------- Oubli ----------

    #[test]
    fn l_oubli_retire_les_lignes_qui_citent_l_hote_pas_les_motifs() {
        let k = cle();
        let c = format!(
            "# tête\nSRV {k}\n*.prod {k}\nautre {k}\n{} {k}\n",
            hache(b"sel", "srv"),
            k = texte(&k)
        );
        assert_eq!(lignes_a_oublier(&c, "srv", 22), (vec![2, 5], vec![]));
        assert_eq!(lignes_a_oublier(&c, "db.prod", 22), (vec![], vec![3]));
    }
}
