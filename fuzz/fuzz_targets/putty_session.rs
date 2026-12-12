//! Une session PuTTY (fichier `~/.putty/sessions/<nom>` sous Unix) et le
//! décodage `%XX` de son nom.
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
    let contenu = String::from_utf8_lossy(data);
    // Le nom vient du système de fichiers ; on lui donne la même entrée pour
    // exercer le décodage sur des séquences `%` tronquées ou invalides.
    let nom = avash::import::decoder_nom_putty(&contenu);
    if let Some(s) = avash::import::parse_putty_session(&nom, &contenu) {
        assert!(!s.host.alias.is_empty(), "alias vide");
        assert!(
            s.host.hostname.as_deref().is_some_and(|h| !h.is_empty()),
            "hôte vide"
        );
        assert_ne!(s.host.port, Some(0), "port nul");
        ecriture_relue(&s.host);
    }
});
