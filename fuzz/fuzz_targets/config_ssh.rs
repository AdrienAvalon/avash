//! `~/.ssh/config` : la surface d'entrée la plus exposée du cœur. Mêmes
//! invariants que le test de mutation déterministe de `lib.rs`, mais avec un
//! générateur guidé par la couverture au lieu d'une graine fixe.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Le parseur reçoit ce que `read_to_string` aurait rendu.
    let contenu = String::from_utf8_lossy(data);
    // Les blocs de réglages de dossier : les remettre à jour garde les hôtes et
    // se stabilise tout de suite.
    let recompose = avash::reglages_dossier::recomposer(&contenu);
    assert_eq!(
        avash::reglages_dossier::recomposer(&recompose),
        recompose,
        "recomposition instable"
    );
    assert_eq!(
        format!("{:?}", avash::parse_config_str(&recompose)),
        format!("{:?}", avash::parse_config_str(&contenu)),
        "hôtes changés par la recomposition"
    );
    for h in avash::parse_config_str(&contenu) {
        assert!(!h.alias.is_empty(), "alias vide");
        assert!(!h.alias.contains(['\n', '\r']), "alias multiligne");
        assert_ne!(h.port, Some(0), "port nul accepté");
        // La résolution des blocs à motif (`Host *`) ne doit ni paniquer ni
        // hériter d'un port nul. Elle peut rendre `None` sur une config
        // pathologique (`Host prod !prod` : la négation annule le bloc littéral),
        // d'où le `if let` plutôt qu'un `expect`.
        if let Some(resolu) = avash::resoudre_hote_dans(&contenu, &h.alias) {
            assert_eq!(resolu.alias, h.alias, "alias perdu à la résolution");
            assert_ne!(resolu.port, Some(0), "port nul hérité");
        }
        if let Some(pj) = &h.proxy_jump {
            for hop in avash::split_proxy_jump(pj) {
                // Résolution d'un maillon et repérage de son mandataire : ni
                // panique, ni port nul.
                let maillon = avash::resoudre_maillon_dans(&contenu, &hop.host);
                assert_ne!(maillon.port, Some(0), "port nul hérité par un rebond");
                let _ = avash::mandataire_dans(&contenu, &hop.host);
                assert_eq!(hop.host.trim(), hop.host, "rebond non rogné : {hop:?}");
                assert_ne!(hop.port, Some(0), "port de rebond nul");
                // Un bastion IPv6 littéral s'écrit `[2001:db8::1]:2222` ; les
                // crochets doivent être retirés (russh ne sait pas les lire).
                assert!(
                    !hop.host.starts_with('['),
                    "crochet IPv6 gardé dans l'hôte : {hop:?}"
                );
            }
        }
        // Ce que le parseur rend doit pouvoir être réécrit puis relu : un bloc
        // rendu illisible serait perdu à la prochaine sauvegarde.
        let bloc = avash::render_host_block(&h);
        let relu = avash::parse_config_str(&bloc);
        assert_eq!(relu.len(), 1, "bloc rendu illisible :\n{bloc}");
        assert_eq!(relu[0].alias, h.alias, "alias perdu au rendu :\n{bloc}");
        // Ce que l'écriture accepte ne doit jamais faire rejeter le fichier par
        // `ssh` : guillemets appariés sur chaque ligne rendue.
        if avash::valider_hote(&h).is_ok() {
            for ligne in bloc.lines() {
                assert!(avash::guillemets_apparies(ligne), "guillemets : {ligne:?}");
            }
        }
    }
});
