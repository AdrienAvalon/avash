//! `MobaXterm.ini` : sections `[Bookmarks]`, lignes `Nom=#109#…` (SSH) et
//! `Nom=#91#…` (bureau RDP) découpées sur `%`.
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
    // Le décodage réel du fichier (marque d'ordre, page ANSI), pas seulement
    // un `from_utf8_lossy`.
    let contenu = avash::import::texte_mobaxterm(data);
    let lecture = avash::import::parse_mobaxterm_ini(&contenu);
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
    for b in &lecture.bureaux {
        assert!(!b.name.is_empty(), "bureau sans nom");
        assert!(!b.host.is_empty(), "bureau sans hôte");
        assert_ne!(b.port, 0, "port RDP nul");
    }
});
