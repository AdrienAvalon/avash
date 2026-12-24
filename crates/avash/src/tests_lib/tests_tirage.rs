//! Tirage au hasard : des configurations inventées passent par le vrai chemin de
//! l'interface (`fiche_hote` puis `update_host`, `append_host`, `remove_host`,
//! réglages de dossier), et `ssh -G` juge la lecture et l'écriture.
//!
//! `AVASH_TIRAGE=5000` en joue plus, `AVASH_TIRAGE_DEPUIS` change de graine.
#![cfg(unix)]
use super::avis::Avis;
use super::*;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

struct Hasard(u64);

impl Hasard {
    fn sous(&mut self, borne: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % borne
    }
    fn parmi<'a>(&mut self, choix: &[&'a str]) -> &'a str {
        choix[self.sous(choix.len())]
    }
    fn sur_cent(&mut self, n: usize) -> bool {
        self.sous(100) < n
    }
}

const NOMS: [&str; 5] = ["web", "db", "app", "bast", "x.int"];

const BLOCS: &[&str] = &[
    "Host web",
    "Host db",
    "Host app",
    "Host bast",
    "Host x.int",
    "Host \"web\"",
    "Host 'db'",
    "Host we\"b\"",
    "Host=app",
    "Host = \"bast\"",
    "host\tweb # note",
    "Host web db",
    "Host \"app\" 'x.int'",
    "Host *",
    "Host \"*\"",
    "Host * !bast",
    "Host \"!bast\" *",
    "Host *.int !db",
    "Host w* b?st",
    "Host [w]eb",
];

const LIGNES: &[&str] = &[
    "HostName 10.0.0.1",
    "HostName 10.0.0.2",
    "HostName \"q.b\" # c",
    "HostName=%h.ex",
    "User u1",
    "User=\"u2\" # qui",
    "User 'u 3'",
    r"User DOM\\alice",
    r"User DOM\bob",
    r"User o\'brien",
    "\"User\" u6",
    "Port 23",
    "Port=24 # y",
    "Port \"25\"",
    "Port https",
    "ProxyJump bast",
    "ProxyJump u@bast:23 # saut",
    "ProxyJump \"bast\"",
    "ProxyJump bast#colle",
    "ProxyJump ssh://u@bast:24",
    "ProxyJump relais,bast",
    "ProxyJump none",
    "ProxyCommand none",
    "ProxyCommand nc %h %p # brut",
    "IdentityFile ~/k1",
    r"IdentityFile ~/ma\ cle",
    "IdentityFile \"~/k 2\" # note",
    r#"IdentityFile "~/k\ 3""#,
    r"IdentityFile \\nas\cles\id",
    r"IdentityFile C:\Users\Alice\id",
    "ForwardAgent yes",
    "SetEnv A=\"b c\"",
    "# dedans",
    "#Tags: a, b",
    "#Folder: P",
    "#Folder: P/Q",
    "Compression yes",
    "",
];

const INCLUDES: &[&str] = &[
    "conf.d/*",
    "conf.d/[0-9]*.conf",
    "conf.d/*.conf",
    "conf.d/[!0-9]*",
    "commun.conf",
    "absent.conf",
];

const NUES: &[&str] = &[
    "User nu\n",
    "Port 2022\n",
    "ProxyCommand nc relais %p\n",
    "ProxyJump u@bast:23\n",
    "IdentityFile ~/knue\n",
];

fn bloc(r: &mut Hasard, dir: Option<&str>) -> String {
    let mut s = format!("{}\n", r.parmi(BLOCS));
    let retrait = r.parmi(&["    ", "  ", "\t", ""]);
    for _ in 0..r.sous(6) {
        let l = match dir {
            Some(d) if r.sur_cent(5) => format!("Include {d}/{}", r.parmi(INCLUDES)),
            _ => r.parmi(LIGNES).to_owned(),
        };
        if !l.is_empty() {
            s.push_str(retrait);
        }
        s.push_str(&l);
        s.push('\n');
    }
    if r.sur_cent(60) {
        s.push('\n');
    }
    s
}

fn configuration(r: &mut Hasard, dir: &str) -> String {
    let mut s = String::new();
    if r.sur_cent(20) {
        s.push_str(r.parmi(&["# entête\n\n", "User glob\n", "Port 2200\n", "# entête\n"]));
    }
    if r.sur_cent(35) {
        let quote = r.parmi(&["", "\"", "'"]);
        s.extend(["Include ", quote, dir, "/", r.parmi(INCLUDES), quote, "\n"]);
    }
    for _ in 0..=r.sous(5) {
        s.push_str(&bloc(r, Some(dir)));
    }
    if r.sur_cent(15) {
        s.pop();
    }
    if r.sur_cent(15) {
        s = s.replace('\n', "\r\n");
    }
    s
}

/// Ce que `ssh` vise, par nom d'hôte. Un hôte qui passe par lui-même est refusé
/// seul : son texte est alors `BOUCLE`.
type Vu = BTreeMap<String, String>;
const BOUCLE: &str = "refusé";

/// `None` si `ssh` refuse le fichier entier.
fn ssh_g(fichier: &Path, noms: &[&str]) -> Option<Vu> {
    noms.iter()
        .map(|n| {
            let sortie = Command::new("ssh")
                .args(["-G", "-F"])
                .arg(fichier)
                .arg(n)
                .stdin(Stdio::null())
                .output()
                .ok()?;
            let vu = if sortie.status.success() {
                String::from_utf8_lossy(&sortie.stdout).into_owned()
            } else if String::from_utf8_lossy(&sortie.stderr).contains("jumphost loop") {
                BOUCLE.to_owned()
            } else {
                return None;
            };
            Some((String::from(*n), vu))
        })
        .collect()
}

fn champ<'a>(vu: &'a str, cle: &str) -> &'a str {
    vu.lines()
        .find_map(|l| l.strip_prefix(cle)?.strip_prefix(' '))
        .unwrap_or("")
}

/// Une chaîne de rebonds sous une forme qui se compare, `ancien` devenu
/// `nouveau`.
fn rebond(valeur: &str, (ancien, nouveau): (&str, &str)) -> String {
    let mut maillons = split_proxy_jump(&valeur_de_rebond(valeur));
    for m in &mut maillons {
        if m.host == ancien {
            nouveau.clone_into(&mut m.host);
        }
    }
    format!("{maillons:?}")
}

/// Ce qui décide de la machine jointe et de la clé présentée.
const CONNEXION: [&str; 6] = [
    "hostname ",
    "user ",
    "port ",
    "proxyjump ",
    "proxycommand ",
    "identityfile ",
];

const PAREIL: (&str, &str) = ("", "");

/// La lecture d'Avash comparée à celle de `ssh`, ou rien si Avash refuse l'hôte.
fn ecart_de_lecture(conf: &str, nom: &str, vu: &str) -> Option<String> {
    let h = resoudre_hote_dans(conf, nom).filter(|_| vu != BOUCLE)?;
    let par_commande = !champ(vu, "proxycommand").is_empty();
    if route_refusee(conf, nom).is_some() {
        let raison = par_commande || port_incompris(conf, nom).is_some();
        return (!raison).then(|| "refusé sans raison".to_owned());
    }
    if par_commande {
        return Some("ProxyCommand passé sous silence".to_owned());
    }
    let (adresse, port, user) = adresse_de(&h);
    // `ssh` n'essaie qu'une fois une clé écrite deux fois.
    let mut cles: Vec<PathBuf> = Vec::new();
    for c in regles_dans(conf, nom).cles_declarees {
        if !cles.contains(&c) {
            cles.push(c);
        }
    }
    let de_ssh: Vec<PathBuf> = vu
        .lines()
        .filter_map(|l| l.strip_prefix("identityfile "))
        .filter(|c| !c.starts_with("~/.ssh/id_"))
        .map(developper_tilde)
        .collect();
    let lu = [
        adresse.to_lowercase(),
        port.to_string(),
        user,
        rebond(h.proxy_jump.as_deref().unwrap_or(""), PAREIL),
        format!("{cles:?}"),
    ];
    let voulu = [
        champ(vu, "hostname").to_owned(),
        champ(vu, "port").to_owned(),
        champ(vu, "user").to_owned(),
        rebond(champ(vu, "proxyjump"), PAREIL),
        format!("{de_ssh:?}"),
    ];
    (lu != voulu).then(|| format!("Avash {lu:?}, ssh {voulu:?}"))
}

/// Les lignes de `ssh -G` qui changent, hors celles qui portent le nom demandé.
/// Un rebond suit le renommage.
fn differences(avant: &str, apres: &str, renommage: (&str, &str)) -> Vec<String> {
    let lignes = |t: &str, r: (&str, &str)| -> Vec<String> {
        t.lines()
            .filter(|l| !l.starts_with("host "))
            .map(|l| match l.strip_prefix("proxyjump ") {
                Some(v) => format!("proxyjump {}", rebond(v, r)),
                None => l.to_owned(),
            })
            .collect()
    };
    let (a, b) = (lignes(avant, renommage), lignes(apres, PAREIL));
    let seules = |x: &[String], y: &[String], signe: char| -> Vec<String> {
        x.iter()
            .filter(|l| !y.contains(l))
            .map(|l| format!("{signe}{l}"))
            .collect()
    };
    let mut d = seules(&a, &b, '-');
    d.extend(seules(&b, &a, '+'));
    d
}

/// Le champ dont une ligne de `ssh -G` parle est-il annoncé par une alerte ?
fn annonce(ligne: &str, alertes: &[Avis]) -> bool {
    let cle = ligne[1..].split(' ').next().unwrap_or("");
    alertes.iter().any(|a| match a {
        Avis::SansEffet { champ, .. } | Avis::HeritageChange { champ, .. } => {
            champ.eq_ignore_ascii_case(cle) || (*champ == "ProxyJump" && cle == "proxycommand")
        }
        _ => false,
    })
}

type Sabotage = fn(String) -> String;

#[derive(Default)]
struct Bilan {
    lectures: usize,
    ecritures: BTreeMap<&'static str, usize>,
    refus: usize,
    alertes: usize,
    ecarts: Vec<String>,
}

const OPERATIONS: [&str; 9] = [
    "telle quelle",
    "telle quelle",
    "étiquette",
    "renommage",
    "renommage",
    "valeurs",
    "ajout",
    "suppression",
    "rangement",
];

/// Un tirage : lecture, puis une opération. `sabotage` s'applique au fichier
/// écrit, avant que `ssh` ne le juge.
// Un seul scénario, du fichier tiré au verdict : le couper en cacherait le fil.
#[allow(clippy::too_many_lines)]
fn jouer(graine: u64, bilan: &mut Bilan, sabotage: Sabotage) {
    let mut r = Hasard(graine.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..5 {
        r.sous(2);
    }
    let path = ssh_config_path();
    let ssh = path.parent().unwrap().to_path_buf();
    let _ = std::fs::remove_dir_all(&ssh);
    let _ = std::fs::remove_file(tunnel::defs_path());
    std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
    for nom in [
        "conf.d/10-a.conf",
        "conf.d/b.conf",
        "conf.d/.vieux.conf",
        "commun.conf",
    ] {
        // Le commentaire est en Latin-1, comme l'écrivent de vieux éditeurs.
        let mut octets = b"# acc\xe8s\n".to_vec();
        // Avant tout `Host` : pour l'appelant, et non pour le fichier précédent.
        if r.sur_cent(25) {
            octets.extend(r.parmi(NUES).bytes());
        }
        octets.extend(bloc(&mut r, None).bytes());
        std::fs::write(ssh.join(nom), octets).unwrap();
    }
    let dir = ssh.display().to_string();
    std::fs::write(&path, configuration(&mut r, &dir)).unwrap();
    if ssh_g(&path, &["web"]).is_none() {
        return;
    }
    if r.sur_cent(40) {
        let rebond = r.parmi(&["", "bast"]);
        let user = r.parmi(&["", "duo"]);
        if reglages_dossier::regler_at(&path, "P", user, "~/kp", rebond).is_err() {
            return;
        }
    }
    let texte = std::fs::read_to_string(&path).unwrap();
    let mut noms = NOMS.to_vec();
    noms.push("inconnu");
    let Some(avant) = ssh_g(&path, &noms) else {
        bilan
            .ecarts
            .push(format!("[{graine}] réglage refusé par ssh\n{texte}"));
        return;
    };
    let conf = configuration_resolue().unwrap();
    let decor = || {
        let lire = |n: &str| {
            String::from_utf8_lossy(&std::fs::read(ssh.join(n)).unwrap_or_default()).into_owned()
        };
        format!(
            "--- avant\n{texte}\n--- 10-a\n{}\n--- b\n{}\n--- commun\n{}",
            lire("conf.d/10-a.conf"),
            lire("conf.d/b.conf"),
            lire("commun.conf")
        )
    };
    // Un hôte déclaré par un `Include` écrit sous un autre bloc : écart connu, que
    // l'interface signale.
    if !contient_include_sous_un_hote(&conf) {
        for n in NOMS {
            bilan.lectures += 1;
            if let Some(e) = ecart_de_lecture(&conf, n, &avant[n]) {
                bilan
                    .ecarts
                    .push(format!("[{graine}] lecture de {n} : {e}\n{}", decor()));
            }
        }
    }

    let cible = r.parmi(&NOMS);
    let op = OPERATIONS[r.sous(OPERATIONS.len())];
    let nouveau = r.parmi(&["renomme", "web-2", "y.int"]);
    let mut voulu = fiche_hote(cible).unwrap().unwrap_or_default();
    let issue = match op {
        "ajout" => {
            voulu = SshHost {
                alias: "ajoute".into(),
                hostname: Some("192.0.2.9".into()),
                user: Some(r"DOM\moi".into()),
                port: Some(77),
                identity_file: Some("~/ma cle".into()),
                ..SshHost::default()
            };
            append_host(&voulu)
        }
        _ if voulu.alias.is_empty() => return,
        "suppression" => remove_host(cible),
        "rangement" => {
            let ou = r.parmi(&["", "Neuf"]);
            set_host_folder(cible, ou).map(|()| Vec::new())
        }
        _ => {
            match op {
                "étiquette" => voulu.tags.push("neuf".into()),
                "renommage" => voulu.alias = nouveau.into(),
                "valeurs" => {
                    voulu.hostname = Some("192.0.2.7".into());
                    voulu.user = Some("o'neuf".into());
                    voulu.port = Some(78);
                }
                _ => {}
            }
            update_host(cible, &voulu)
        }
    };
    let ecrit = std::fs::read_to_string(&path).unwrap();
    let Ok(alertes) = issue else {
        bilan.refus += 1;
        if ecrit != texte {
            bilan
                .ecarts
                .push(format!("[{graine}] {op} : échec, mais fichier écrit"));
        }
        return;
    };
    let ecrit = sabotage(ecrit);
    std::fs::write(&path, &ecrit).unwrap();
    *bilan.ecritures.entry(op).or_default() += 1;
    bilan.alertes += usize::from(!alertes.is_empty());
    let mut noter = |quoi: String| {
        bilan.ecarts.push(format!(
            "[{graine}] {op} de {cible} : {quoi} (alertes : {alertes:?})\n{}\n--- après\n{ecrit}",
            decor()
        ));
    };
    noms.extend(["ajoute", nouveau]);
    let Some(apres) = ssh_g(&path, &noms) else {
        return noter("ssh refuse le fichier écrit".to_owned());
    };
    let renommage = if op == "renommage" {
        (cible, nouveau)
    } else {
        PAREIL
    };
    for n in NOMS.iter().chain(&["inconnu"]) {
        if *n == cible && matches!(op, "renommage" | "valeurs" | "suppression") {
            continue;
        }
        let mut d = differences(&avant[*n], &apres[*n], renommage);
        // Sorti d'un dossier réglé, un hôte en perd les réglages : c'est demandé.
        if *n == cible && op == "rangement" && texte.contains("Settings") {
            d.clear();
        }
        // Un rebond écrit dans un fichier inclus garde l'ancien nom : c'est dit.
        if alertes.iter().any(|a| matches!(a, Avis::EncoreCite { .. })) {
            d.retain(|l| !l[1..].starts_with("proxyjump "));
        }
        if !d.is_empty() {
            noter(format!("{n} change : {d:?}"));
        }
    }
    let mesure = match op {
        "renommage" => nouveau,
        "ajout" => "ajoute",
        _ => cible,
    };
    // Sous un `Include` conditionnel, Avash ne savait déjà pas comme `ssh`.
    // Un hôte qui passait par lui-même n'a rien à comparer.
    let comparable = avant[cible] != BOUCLE && !contient_include_sous_un_hote(&conf);
    if op == "renommage" && comparable {
        let mut d = differences(&avant[cible], &apres[nouveau], renommage);
        // Les autres directives d'un motif (`SetEnv`) se perdent avec le nom.
        d.retain(|l| CONNEXION.iter().any(|c| l[1..].starts_with(c)) && !annonce(l, &alertes));
        if alertes.iter().any(|a| matches!(a, Avis::EncoreCite { .. })) {
            d.retain(|l| !l[1..].starts_with("proxyjump "));
        }
        // Sans adresse nulle part, `ssh` prend le nom lui-même.
        if voulu.hostname.is_none() {
            d.retain(|l| !l[1..].starts_with("hostname "));
        }
        if !d.is_empty() {
            noter(format!("l'hôte renommé change : {d:?}"));
        }
    }
    if matches!(op, "ajout" | "valeurs") {
        let vu = &apres[mesure];
        for (cle, v) in [
            ("hostname", voulu.hostname.clone()),
            ("user", voulu.user.clone()),
            ("port", voulu.port.map(|p| p.to_string())),
        ] {
            if v.as_deref() != Some(champ(vu, cle)) && !annonce(&format!("+{cle} "), &alertes) {
                noter(format!("{cle} saisi sans effet et sans un mot"));
            }
        }
        if op == "valeurs" && comparable {
            let mut d = differences(&avant[cible], vu, PAREIL);
            d.retain(|l| {
                ["proxy", "identityfile "]
                    .iter()
                    .any(|c| l[1..].starts_with(c))
            });
            if !d.is_empty() {
                noter(format!("un champ intact change : {d:?}"));
            }
        }
        if op == "ajout" && !vu.lines().any(|l| l == "identityfile ~/ma cle") {
            noter("clé saisie absente".to_owned());
        }
    }
    // Seul un fichier inclus peut garder l'ancien nom dans un rebond.
    let restent = citations::lignes_restantes(&ecrit, cible);
    if op == "renommage" && restent.iter().any(|l| l.contains("ProxyJump")) {
        noter(format!("rebonds oubliés : {restent:?}"));
    }
    // Rien de ce qui est écrit ne se perd ni ne change, hors ce qu'Avash tient.
    let triees = |t: &str| {
        let mut v: Vec<String> = t
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect();
        v.sort();
        v
    };
    if op == "telle quelle"
        && triees(&reglages_dossier::extraire(&ecrit).0)
            != triees(&reglages_dossier::extraire(&texte).0)
    {
        noter("des lignes ont changé".to_owned());
    }
}

fn nombre(variable: &str, defaut: u64) -> u64 {
    std::env::var(variable)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(defaut)
}

fn ssh_absent() -> bool {
    let absent = Command::new("ssh").arg("-V").output().is_err();
    assert!(
        !absent || std::env::var_os("CI").is_none(),
        "ssh absent en CI : le tirage ne peut pas tourner"
    );
    absent
}

#[test]
fn aucune_configuration_tiree_ne_separe_avash_de_ssh() {
    if ssh_absent() {
        return;
    }
    let _h = crate::testutil::temp_home();
    let mut bilan = Bilan::default();
    let depuis = nombre("AVASH_TIRAGE_DEPUIS", 1);
    for graine in depuis..depuis + nombre("AVASH_TIRAGE", 120) {
        jouer(graine, &mut bilan, |t| t);
    }
    println!(
        "lectures {}, écritures {:?}, refus {}, avec alerte {}, écarts {}",
        bilan.lectures,
        bilan.ecritures,
        bilan.refus,
        bilan.alertes,
        bilan.ecarts.len()
    );
    assert!(bilan.lectures > 200, "tirage sans portée");
    assert!(
        bilan.ecarts.is_empty(),
        "{} écarts, dont :\n{}",
        bilan.ecarts.len(),
        bilan
            .ecarts
            .iter()
            .take(usize::try_from(nombre("AVASH_TIRAGE_MONTRER", 4)).unwrap())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n=====\n")
    );
}

/// Le tirage sait échouer : chaque défaut glissé dans le fichier écrit est vu.
#[test]
fn le_tirage_voit_un_defaut_glisse_dans_le_fichier() {
    if ssh_absent() {
        return;
    }
    let _h = crate::testutil::temp_home();
    let sabotages: [(&str, Sabotage); 3] = [
        ("compte perdu", |t| t.replace("User ", "# User ")),
        ("rebond détourné", |t| t.replace("bast", "autre")),
        ("motif devant", |t| format!("Host *\n  Port 9\n\n{t}")),
    ];
    for (quoi, sabotage) in sabotages {
        let mut bilan = Bilan::default();
        for graine in 1..25 {
            jouer(graine, &mut bilan, sabotage);
        }
        println!("{quoi} : {} écarts", bilan.ecarts.len());
        assert!(!bilan.ecarts.is_empty(), "« {quoi} » passe inaperçu");
    }
}
