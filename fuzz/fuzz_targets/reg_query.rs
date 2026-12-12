//! La sortie de `reg query` (sessions PuTTY dans le registre Windows).
//!
//! Couvre le découpage de la sortie, le déséchappement `%XX` de `mungestr` et
//! la construction des sessions. Les campagnes tournent sous Linux, où
//! `decoder_nom_putty_windows` n'est qu'un repli UTF-8 : sa FFI vers
//! `MultiByteToWideChar` est couverte par les tests Windows de
//! `crates/avash/src/import.rs`, pas ici.
#![no_main]

use libfuzzer_sys::fuzz_target;

/// Un candidat que l'écriture accepterait (`valider_hote`) doit se rendre en
/// lignes aux guillemets appariés (sinon `ssh` rejette tout le fichier), et
/// se relire en un seul hôte aux mêmes champs.
fn ecriture_relue(h: &avash::SshHost) {
    if avash::valider_hote(h).is_err() {
        return;
    }
    let bloc = avash::render_host_block(h);
    for ligne in bloc.lines() {
        assert!(avash::guillemets_apparies(ligne), "guillemets : {ligne:?}");
    }
    let relu = avash::parse_config_str(&bloc);
    assert_eq!(relu.len(), 1, "bloc rendu illisible :\n{bloc}");
    let r = &relu[0];
    let net = |v: &Option<String>| {
        v.as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    assert_eq!(r.alias, h.alias.trim(), "alias :\n{bloc}");
    assert_eq!(r.hostname, net(&h.hostname), "HostName :\n{bloc}");
    assert_eq!(r.user, net(&h.user), "User :\n{bloc}");
    assert_eq!(
        r.identity_file,
        net(&h.identity_file),
        "IdentityFile :\n{bloc}"
    );
    assert_eq!(r.port.unwrap_or(22), h.port.unwrap_or(22), "Port :\n{bloc}");
}

fuzz_target!(|data: &[u8]| {
    let sortie = String::from_utf8_lossy(data);
    let lecture = avash::import::parse_reg_query(&sortie);
    for s in &lecture.sessions {
        assert!(!s.host.alias.is_empty(), "alias vide");
        assert_ne!(s.host.port, Some(0), "port nul");
        let h = &s.host;
        let champs = [
            Some(&h.alias),
            h.hostname.as_ref(),
            h.user.as_ref(),
            h.identity_file.as_ref(),
        ];
        assert!(
            !champs.iter().flatten().any(|c| c.contains('\u{fffd}')),
            "champ mal décodé repris : {s:?}"
        );
        ecriture_relue(&s.host);
    }
});
