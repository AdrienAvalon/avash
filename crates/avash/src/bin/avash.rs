//! Avash CLI : liste les hôtes de ~/.ssh/config.
//! Usage : avash [list|run ALIAS CMD]

use avash::parse_ssh_config;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(std::string::String::as_str) {
        Some("list") | None => {
            cmd_list();
            Ok(())
        }
        Some("run") => {
            // run ALIAS CMD… : connexion via russh, exécution, sortie
            let alias = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("Usage : avash run ALIAS 'commande'"))?;
            // `args.get(3..)` rend `Some(&[])` dès que `args[2]` existe : une
            // commande absente ou faite d'arguments vides est refusée ici, avant
            // toute résolution d'hôte, au lieu d'exécuter `""` sur le serveur.
            let command = args
                .get(3..)
                .filter(|s| !s.iter().all(|a| a.trim().is_empty()))
                .map(|s| s.join(" "))
                .ok_or_else(|| anyhow::anyhow!("Usage : avash run ALIAS 'commande'"))?;
            // `resoudre_hote_dans` : `avash run` doit appliquer les valeurs par
            // défaut d'un `Host *` (User, IdentityFile, Port), comme `ssh`, et
            // suivre la même route : rebonds `ProxyJump` compris, refus d'un
            // `ProxyCommand` plutôt qu'une connexion directe.
            let conf = avash::configuration_resolue()?;
            let host = avash::resoudre_hote_dans(&conf, alias)
                .ok_or_else(|| anyhow::anyhow!("Hôte introuvable : {alias}"))?;
            if let Some(refus) = avash::route_refusee(&conf, alias) {
                anyhow::bail!(refus);
            }
            let key_path = host.identity_file.as_deref().map(avash::developper_tilde);
            let jumps = avash::rebonds_dans(&conf, host.proxy_jump.as_deref(), key_path.as_ref())
                .map_err(|e| anyhow::anyhow!(e))?;
            // Le moteur SSH est tokio : runtime dédié sur ce thread.
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let regles = avash::regles_dans(&conf, &host.alias);
            rt.block_on(cmd_run(host, key_path, regles, jumps, command))
        }
        Some(other) => {
            eprintln!("Commande inconnue : {other}. Usage : avash [list|run ALIAS CMD]");
            std::process::exit(2);
        }
    }
}

fn cmd_list() {
    // `parse_ssh_config` rend une liste vide pour un fichier absent ;
    // `avash list` garde son conseil et son code 1 dans ce cas : on le lui dit
    // comme une erreur.
    let chemin = avash::ssh_config_path();
    let lu = parse_ssh_config().and_then(|h| {
        if h.is_empty() && !chemin.exists() {
            Err(anyhow::anyhow!("{} n'existe pas", chemin.display()))
        } else {
            Ok(h)
        }
    });
    let hosts = match lu {
        Ok(h) => h,
        Err(e) => {
            eprintln!("\n  Avash n'a trouvé aucun ~/.ssh/config lisible.");
            eprintln!("  Créez-le : mkdir -p ~/.ssh && touch ~/.ssh/config");
            eprintln!("  Détail : {e}\n");
            std::process::exit(1);
        }
    };
    println!("{:-<62}", "");
    println!(" Avash : {} hôtes trouvés dans ~/.ssh/config", hosts.len());
    println!("{:-<62}", "");
    for h in &hosts {
        // Résolu (blocs à motif compris) : la liste montre l'utilisateur, le
        // port et le rebond effectifs (ceux par lesquels `avash run` et `ssh`
        // passent), au lieu de « ? » quand ils viennent d'un `Host *`.
        let h = avash::resoudre_hote(&h.alias).unwrap_or_else(|| h.clone());
        println!("{}", ligne_hote(&h));
    }
}

/// Compose la ligne que `avash list` imprime pour un hôte.
///
/// Séparée de `cmd_list` pour être testable. `sans_controle` passe sur tout ce
/// qui vient du fichier : rien ne garantit que le `~/.ssh/config` lu vienne
/// d'Avash, et un `HostName srv\x1b]0;PWNED\x07` rejouerait sa séquence dans le
/// terminal. Le port est un entier : rien à neutraliser.
fn ligne_hote(h: &avash::SshHost) -> String {
    let cible = format!(
        "{}@{}:{}",
        avash::sans_controle(h.user.as_deref().unwrap_or("?")),
        avash::sans_controle(h.hostname.as_deref().unwrap_or(h.alias.as_str())),
        h.port.map_or_else(|| "22".into(), |p| p.to_string())
    );
    let rebond = h
        .proxy_jump
        .as_deref()
        .map_or_default(|j| format!("  (via {})", avash::sans_controle(j)));
    format!(
        "  • {:<20} → {cible}{rebond}",
        avash::sans_controle(&h.alias)
    )
}

async fn cmd_run(
    host: avash::SshHost,
    key_path: Option<std::path::PathBuf>,
    regles: avash::ssh::ReglesSsh,
    jumps: Vec<avash::ssh::Hop>,
    command: String,
) -> anyhow::Result<()> {
    let (addr, port, user) = avash::adresse_de(&host);
    let auth = avash::ssh::ClientAuth {
        user,
        key_path,
        password: None,
        regles,
    };
    let mut session = avash::ssh::AvashSession::connect_via(&jumps, &addr, port, &auth).await?;
    let resultat = session.run_detaille(&command).await?;
    print!("{}", resultat.texte);
    session.disconnect().await?;
    // Une sortie de plus de 1 Mio n'en garde que le début ; la dernière ligne
    // de la sortie d'erreur le dit, et le code de sortie est le
    // vrai, lu après coup, ou 255 (comme `ssh` en échec) s'il n'est pas venu.
    if resultat.tronquee {
        eprintln!(
            "\navash : sortie tronquée, seul le premier Mio est affiché{}.",
            if resultat.code.is_some() {
                ""
            } else {
                " ; code de sortie inconnu (pas arrivé dans les 2 s ou 64 Mio lus après)"
            }
        );
    }
    let Some(code) = resultat.code else {
        std::process::exit(255);
    };
    // Un code de sortie Unix tient sur 8 bits : borner évite le débordement
    // `u32` vers `i32`.
    std::process::exit(i32::from((code & 0xFF) as u8));
}

#[cfg(test)]
mod tests_affichage {
    use super::ligne_hote;

    #[test]
    fn la_ligne_de_avash_list_ne_rejoue_aucun_caractere_de_controle() {
        // Le `~/.ssh/config` lu peut venir d'un autre outil : une séquence
        // d'échappement dans un champ réécrirait le titre de la fenêtre ou le
        // presse-papiers (OSC 52) à chaque `avash list`.
        let piege = avash::SshHost {
            alias: "prod\u{1b}]0;PWNED\u{7}".into(),
            hostname: Some("srv\u{1b}]0;PWNED\u{7}".into()),
            user: Some("root\u{7f}".into()),
            proxy_jump: Some("bastion\u{9b}".into()),
            port: Some(2222),
            ..Default::default()
        };
        let ligne = ligne_hote(&piege);
        // ESC, BEL, DEL et un C1 (0x9B, CSI sur un octet) : chacun doit être
        // tombé, quel que soit le champ d'où il vient.
        assert!(
            !ligne.chars().any(char::is_control),
            "il reste un caractère de contrôle dans la ligne : {ligne:?}"
        );
        // Le texte reste montré : on neutralise, on ne censure pas, sans quoi
        // l'utilisateur ne verrait pas qu'un champ est piégé.
        assert!(ligne.contains("PWNED"), "ligne : {ligne:?}");
    }

    #[test]
    fn la_ligne_de_avash_list_reste_lisible_pour_un_hote_ordinaire() {
        // Le pendant du cas précédent : neutraliser ne doit rien changer à
        // l'affichage courant, accents compris.
        let sain = avash::SshHost {
            alias: "prod".into(),
            hostname: Some("prod.example.com".into()),
            user: Some("alice".into()),
            port: Some(2222),
            ..Default::default()
        };
        assert_eq!(
            ligne_hote(&sain),
            "  • prod                 → alice@prod.example.com:2222"
        );
        // Sans utilisateur ni port, `avash list` montre « ? » et 22 ; le
        // rebond, lui, s'ajoute entre parenthèses.
        let par_defaut = avash::SshHost {
            alias: "relais-été".into(),
            proxy_jump: Some("bastion".into()),
            ..Default::default()
        };
        assert_eq!(
            ligne_hote(&par_defaut),
            "  • relais-été           → ?@relais-été:22  (via bastion)"
        );
    }
}
