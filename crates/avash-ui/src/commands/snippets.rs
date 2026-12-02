//! Snippets : définitions et envoi.

use super::SessionStore;
use avash::snippet::Snippet;
use avash::Verrou as _;
use zeroize::Zeroizing;

/// Une session ouverte, telle que le sélecteur de cibles l'affiche.
#[derive(serde::Serialize)]
pub struct SessionInfo {
    pub id: u64,
    pub label: String,
}

/// Sessions actuellement ouvertes (pour choisir les cibles d'un envoi).
#[tauri::command]
#[must_use]
pub fn open_sessions(state: tauri::State<'_, SessionStore>) -> Vec<SessionInfo> {
    state
        .inner
        .verrou()
        .iter()
        .map(|(id, h)| SessionInfo {
            id: *id,
            label: h.label.clone(),
        })
        .collect()
}

#[tauri::command(async)]
pub fn snippet_list() -> Result<Vec<Snippet>, String> {
    avash::snippet::load_snippets().map_err(|e| e.to_string())
}

/// Variables `{{nom}}` d'une commande, dans l'ordre — pour demander leur
/// valeur avant l'envoi.
#[tauri::command]
#[must_use]
pub fn snippet_vars(command: String) -> Vec<String> {
    avash::snippet::extract_vars(&command)
}

/// Cree (`id` absent) ou modifie un snippet.
#[tauri::command(async)]
pub fn snippet_save(
    id: Option<String>,
    name: String,
    command: String,
    run: bool,
    category: Option<String>,
) -> Result<Snippet, String> {
    let mut snip = Snippet::new(&name, &command, run, category.as_deref().unwrap_or(""));
    if let Some(id) = id.filter(|i| !i.is_empty()) {
        snip.id = id;
    }
    avash::snippet::upsert_snippet_in(&avash::snippet::snippets_path(), snip.clone())
        .map_err(|e| e.to_string())?;
    Ok(snip)
}

#[tauri::command(async)]
pub fn snippet_delete(id: String) -> Result<(), String> {
    avash::snippet::remove_snippet_in(&avash::snippet::snippets_path(), &id)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Le texte d'un snippet tel que le journal le note, dans un `Zeroizing` :
/// la copie en clair pour le journal était une `String` ordinaire, laissée
/// dans le tas après l'envoi (revue finale de la phase 1).
fn texte_a_noter(payload: &[u8]) -> Zeroizing<String> {
    Zeroizing::new(String::from_utf8_lossy(payload).into_owned())
}

/// Envoie une commande (variables deja substituees cote front) a une ou
/// plusieurs sessions. Rend le nombre de sessions atteintes.
///
/// Une session fermee entre-temps est ignoree ; une erreur n'interrompt pas
/// l'envoi aux autres — la multi-execution ne doit pas s'arreter au premier
/// serveur muet.
#[tauri::command]
pub async fn snippet_send(
    state: tauri::State<'_, SessionStore>,
    session_ids: Vec<u64>,
    command: String,
    run: bool,
    collage_entre_crochets: Option<bool>,
) -> Result<usize, String> {
    // Insertion (`run == false`) : par defaut on entoure de « bracketed paste »
    // pour ne pas valider les lignes intermediaires (audit du 7 septembre 2026 :
    // un snippet multi-lignes, case « Exécuter » decochee, executait toutes les
    // lignes sauf la derniere sur chaque cible). Le front peut passer `false`
    // quand le distant ne gere pas DECSET 2004 — il avertit alors l'utilisateur.
    let crochets = collage_entre_crochets.unwrap_or(!run);
    // Un snippet peut porter un mot de passe : chaque copie que cette commande
    // tient est effacée en partant (revue finale de la phase 1).
    let command = Zeroizing::new(command);
    let payload =
        Zeroizing::new(avash::snippet::terminal_payload(&command, run, crochets).into_bytes());
    let senders: Vec<_> = {
        let store = state.inner.verrou();
        session_ids
            .iter()
            .filter_map(|id| store.get(id).map(|h| (h.input.clone(), h.journal.clone())))
            .collect()
    };
    // Le snippet part par le canal clavier sans passer par `pty_write` : il
    // est noté ici au journal de chaque session, comme un collage (texte
    // inséré d'un bloc, pas des frappes). Le caractère secret d'un snippet
    // arrive avec la tâche 7.
    let texte = texte_a_noter(&payload);
    let mut sent = 0;
    for (tx, journal) in senders {
        crate::journal_session::noter_entree(&journal, &texte, true, false);
        if tx.send(payload.to_vec()).await.is_ok() {
            sent += 1;
        } else {
            // Ticket #166 (revue de `snippets.rs`, décembre 2026) : noté avant
            // l'envoi, le collage refusé par un canal fermé restait au journal
            // comme une commande que le serveur aurait reçue. Même règle que
            // `pty_write` : le journal dit qu'elle n'est pas arrivée.
            crate::journal_session::noter_note(&journal, "snippet not delivered");
        }
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revue finale de la phase 1 : la copie du snippet notée au journal
    /// restait dans le tas après l'envoi. Elle vit dans un `Zeroizing` (le
    /// type est la garantie : effacé à la libération), avec le texte exact.
    #[test]
    fn le_texte_note_d_un_snippet_s_efface_en_partant() {
        let texte: Zeroizing<String> = texte_a_noter("sudo -S\rmot de passe\r".as_bytes());
        assert_eq!(texte.as_str(), "sudo -S\rmot de passe\r");
    }
}
