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

/// Variables `{{nom}}` d'une commande, dans l'ordre, pour demander leur
/// valeur avant l'envoi.
#[tauri::command]
#[must_use]
pub fn snippet_vars(command: String) -> Vec<String> {
    avash::snippet::extract_vars(&command)
}

/// Crée (`id` absent) ou modifie un snippet.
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

/// Le texte d'un snippet tel que le journal le note, dans un `Zeroizing` pour
/// ne pas laisser de copie en clair dans le tas après l'envoi.
fn texte_a_noter(payload: &[u8]) -> Zeroizing<String> {
    Zeroizing::new(String::from_utf8_lossy(payload).into_owned())
}

/// Envoie une commande (variables déjà substituées côté front) à une ou
/// plusieurs sessions. Rend le nombre de sessions atteintes.
///
/// Une session fermée entre-temps est ignorée ; une erreur n'interrompt pas
/// l'envoi aux autres.
#[tauri::command]
pub async fn snippet_send(
    state: tauri::State<'_, SessionStore>,
    session_ids: Vec<u64>,
    command: String,
    run: bool,
    collage_entre_crochets: Option<bool>,
) -> Result<usize, String> {
    // Insertion (`run == false`) : par défaut on entoure de « bracketed paste »
    // pour ne pas valider les lignes intermédiaires d'un snippet multiligne.
    // Le front peut passer `false` quand le distant ne gère pas DECSET 2004 ;
    // il avertit alors l'utilisateur.
    let crochets = collage_entre_crochets.unwrap_or(!run);
    // Un snippet peut porter un mot de passe : chaque copie que cette commande
    // tient est effacée en partant.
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
    // inséré d'un bloc, pas des frappes).
    let texte = texte_a_noter(&payload);
    let mut sent = 0;
    for (tx, journal) in senders {
        crate::journal_session::noter_entree(&journal, &texte, true, false);
        if tx.send(payload.to_vec()).await.is_ok() {
            sent += 1;
        } else {
            // Le collage est noté avant l'envoi : comme pour `pty_write`, le
            // journal dit qu'il n'est pas arrivé.
            crate::journal_session::noter_note(&journal, "snippet not delivered");
        }
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La copie du snippet notée au journal vit dans un `Zeroizing` (effacée
    /// à la libération), avec le texte exact.
    #[test]
    fn le_texte_note_d_un_snippet_s_efface_en_partant() {
        let texte: Zeroizing<String> = texte_a_noter("sudo -S\rmot de passe\r".as_bytes());
        assert_eq!(texte.as_str(), "sudo -S\rmot de passe\r");
    }
}
