//! Les libellés fixes des documents générés, en français et en anglais
//! (conception 6.8 : la langue est un choix de l'utilisateur).
//!
//! Deux tables de mêmes clés plutôt qu'un `match` par libellé : la
//! traduction se relit d'un coup d'œil, et un test vérifie que les deux
//! tables ont exactement les mêmes clés, et que chaque clé appelée par le
//! rendu existe. Les gabarits portent des paramètres nommés entre accolades
//! (`{n}`), remplacés par [`texte_avec`].
//!
//! `GitGuardian` lit comme un mot de passe une valeur qui finit par
//! « password » ou « passphrase » suivie d'une autre ligne : aucune valeur
//! ici ne finit ainsi.

use super::rendu::Langue;

pub(super) const FR: &[(&str, &str)] = &[
    ("titre.procedure", "Procédure d'intervention"),
    ("titre.client", "Compte rendu d'intervention"),
    ("titre.audit", "Audit d'intervention"),
    ("profil.procedure", "Procédure"),
    ("profil.client", "Documentation client"),
    ("profil.audit", "Audit"),
    ("entete.document", "Document"),
    ("entete.date", "Date"),
    ("entete.duree", "Durée"),
    ("entete.machines", "Machines"),
    ("entete.auteur", "Auteur"),
    ("entete.chronologie", "Chronologie"),
    ("entete.omises", "Étapes omises"),
    ("entete.omises_secret", "{n}, dont {s} parce qu'elles touchent un secret"),
    (
        "entete.sans_releve",
        "Commandes lancées sans relevé (absentes de ce document)",
    ),
    (
        "audit.avertissement",
        "Attention : ce document contient des secrets en clair, ne pas diffuser.",
    ),
    ("reutilisable.titre", "Table de correspondance"),
    (
        "reutilisable.intro",
        "Les noms d'hôtes, les adresses IP et les noms d'utilisateurs de l'intervention sont remplacés par des marques. Retirer cette table avant de transmettre la procédure.",
    ),
    ("reutilisable.marque", "Marque"),
    ("reutilisable.valeur", "Valeur"),
    ("classif.echeance", "Échéance de la classification"),
    ("classif.autorite", "Autorité émettrice"),
    ("classif.auteur", "Auteur"),
    ("classif.date", "Date d'émission"),
    ("classif.enregistrement", "Numéro d'enregistrement"),
    ("classif.exemplaire", "Exemplaire n° {n} sur {total}"),
    ("classif.reference", "Référence du document"),
    (
        "session.tronquee",
        "Session tronquée (ouverte à {heure}) : le journal s'arrête avant la fin de la session.",
    ),
    (
        "session.alteree",
        "Session altérée : {motif} (ouverte à {heure}). Seul le début authentique du journal est repris.",
    ),
    (
        "session.en_cours",
        "Session en cours (ouverte à {heure}) : le document la reprend jusqu'au moment de sa génération.",
    ),
    ("alteration.manquante", "le fichier de la session a disparu"),
    ("alteration.renommee", "le fichier a été renommé ou déplacé"),
    ("alteration.hors_index", "fichier inconnu de l'index du journal"),
    ("alteration.cle_absente", "chiffrée par une clé absente de ce poste"),
    ("alteration.sceau", "plus courte que son dernier sceau, ou réécrite"),
    ("alteration.entete", "fichier vide ou en-tête incomplet"),
    ("alteration.nom", "nom de fichier inattendu"),
    ("alteration.illisible", "un enregistrement ne se déchiffre pas ou la chaîne est rompue"),
    ("section.reprise", "{machine} (reprise, {heure})"),
    ("section.vide", "Aucune étape retenue."),
    ("etape", "Étape {n}"),
    ("etape.code", "code de retour {code}"),
    ("etape.collage", "bloc collé"),
    ("etape.cwd", "Répertoire annoncé par le serveur"),
    (
        "etape.secret",
        "touche un secret : absente de la procédure et de la doc client",
    ),
    ("etape.omises", "… {n} lignes omises"),
    ("etape.plein_ecran", "Application plein écran : affichage non reproduit."),
    ("etape.secret_garde", "touche un secret, gardé en clair"),
    (
        "procedure.avertissement_mdp",
        "Attention : cette procédure contient des mots de passe en clair, ne pas diffuser.",
    ),
    ("repere", "Repère"),
    ("repere.masque", "titre masqué"),
    ("problemes.titre", "Problèmes rencontrés"),
    ("problemes.aucun", "Aucun problème rencontré."),
    ("secrets.titre", "Secrets saisis"),
    ("secrets.aucun", "Aucun secret saisi."),
    ("origine.no_echo", "saisie sans écho"),
    ("origine.prompt", "invite de mot de passe"),
    ("origine.injected", "injecté par Avash"),
];

pub(super) const EN: &[(&str, &str)] = &[
    ("titre.procedure", "Intervention procedure"),
    ("titre.client", "Intervention report"),
    ("titre.audit", "Intervention audit"),
    ("profil.procedure", "Procedure"),
    ("profil.client", "Client documentation"),
    ("profil.audit", "Audit"),
    ("entete.document", "Document"),
    ("entete.date", "Date"),
    ("entete.duree", "Duration"),
    ("entete.machines", "Machines"),
    ("entete.auteur", "Author"),
    ("entete.chronologie", "Timeline"),
    ("entete.omises", "Steps left out"),
    ("entete.omises_secret", "{n}, including {s} because they touch a secret"),
    (
        "entete.sans_releve",
        "Commands run without a record (missing from this document)",
    ),
    (
        "audit.avertissement",
        "Warning: this document contains secrets in clear text, do not distribute.",
    ),
    ("reutilisable.titre", "Correspondence table"),
    (
        "reutilisable.intro",
        "Host names, IP addresses and user names of the intervention are replaced by placeholders. Remove this table before handing the procedure over.",
    ),
    ("reutilisable.marque", "Placeholder"),
    ("reutilisable.valeur", "Value"),
    ("classif.echeance", "Classification expiry"),
    ("classif.autorite", "Issuing authority"),
    ("classif.auteur", "Author"),
    ("classif.date", "Date of issue"),
    ("classif.enregistrement", "Registration number"),
    ("classif.exemplaire", "Copy no. {n} of {total}"),
    ("classif.reference", "Document reference"),
    (
        "session.tronquee",
        "Truncated session (opened at {heure}): the log stops before the end of the session.",
    ),
    (
        "session.alteree",
        "Altered session: {motif} (opened at {heure}). Only the authentic beginning of the log is used.",
    ),
    (
        "session.en_cours",
        "Session in progress (opened at {heure}): the document covers it up to the time it was generated.",
    ),
    ("alteration.manquante", "the session file is gone"),
    ("alteration.renommee", "the file was renamed or moved"),
    ("alteration.hors_index", "file unknown to the log index"),
    ("alteration.cle_absente", "encrypted with a key this computer does not have"),
    ("alteration.sceau", "shorter than its last seal, or rewritten"),
    ("alteration.entete", "empty file or incomplete header"),
    ("alteration.nom", "unexpected file name"),
    ("alteration.illisible", "a record does not decrypt or the chain is broken"),
    ("section.reprise", "{machine} (resumed, {heure})"),
    ("section.vide", "No step kept."),
    ("etape", "Step {n}"),
    ("etape.code", "exit code {code}"),
    ("etape.collage", "pasted block"),
    ("etape.cwd", "Directory reported by the server"),
    (
        "etape.secret",
        "touches a secret: left out of the procedure and the client documentation",
    ),
    ("etape.omises", "… {n} lines omitted"),
    ("etape.plein_ecran", "Full-screen application: display not reproduced."),
    ("etape.secret_garde", "touches a secret, kept in clear text"),
    (
        "procedure.avertissement_mdp",
        "Warning: this procedure contains passwords in clear text, do not distribute.",
    ),
    ("repere", "Marker"),
    ("repere.masque", "title hidden"),
    ("problemes.titre", "Issues encountered"),
    ("problemes.aucun", "No issue encountered."),
    ("secrets.titre", "Typed secrets"),
    ("secrets.aucun", "No secret typed."),
    ("origine.no_echo", "input without echo"),
    ("origine.prompt", "password prompt"),
    ("origine.injected", "injected by Avash"),
];

fn table(langue: Langue) -> &'static [(&'static str, &'static str)] {
    match langue {
        Langue::Fr => FR,
        Langue::En => EN,
    }
}

/// Le libellé `cle` dans `langue`. Une clé inconnue (bogue du rendu, que les
/// tests attrapent) rend la clé elle-même plutôt que de faire échouer la
/// génération.
#[must_use]
pub(super) fn texte(langue: Langue, cle: &'static str) -> &'static str {
    table(langue)
        .iter()
        .find(|(k, _)| *k == cle)
        .map_or(cle, |(_, v)| v)
}

/// Le gabarit `cle`, chaque `{nom}` remplacé par sa valeur. Les valeurs sont
/// insérées telles quelles : à l'appelant de les avoir échappées. Le
/// gabarit est parcouru une seule fois, pour qu'une valeur qui contient
/// `{heure}` (un motif d'altération) ne soit pas remplacée à son tour.
#[must_use]
pub(super) fn texte_avec(langue: Langue, cle: &'static str, valeurs: &[(&str, &str)]) -> String {
    let gabarit = texte(langue, cle);
    let mut s = String::with_capacity(gabarit.len());
    let mut reste = gabarit;
    while let Some(debut) = reste.find('{') {
        s.push_str(&reste[..debut]);
        let apres = &reste[debut + 1..];
        let remplacement = apres.find('}').and_then(|fin| {
            let nom = &apres[..fin];
            valeurs
                .iter()
                .find(|(n, _)| *n == nom)
                .map(|(_, v)| (*v, fin))
        });
        if let Some((valeur, fin)) = remplacement {
            s.push_str(valeur);
            reste = &apres[fin + 1..];
        } else {
            s.push('{');
            reste = apres;
        }
    }
    s.push_str(reste);
    s
}
