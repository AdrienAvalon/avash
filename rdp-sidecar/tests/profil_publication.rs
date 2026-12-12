//! Le confinement des paniques des décodeurs (`catch_unwind` dans `egfx.rs`
//! et `progressif.rs`) suppose que les paniques se déroulent. Un profil
//! `panic = "abort"`, tentant pour la taille du binaire, ferait d'une image
//! illisible la fin de la session : cette garde le refuse.

#[test]
fn le_profil_du_processus_rdp_garde_le_deroulement_des_paniques() {
    let manifeste = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("Cargo.toml du processus RDP");
    for ligne in manifeste.lines() {
        let l: String = ligne
            .split('#')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(
            !l.starts_with("panic="),
            "« {ligne} » : les décodeurs comptent sur le déroulement des paniques"
        );
    }
}
