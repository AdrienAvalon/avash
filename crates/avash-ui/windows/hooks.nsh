; Crochets NSIS d'Avash (bundle.windows.nsis.installerHooks, tauri.conf.json).
;
; Quand la case « Supprimer les données de l'application » est cochée, et hors
; mise à jour, le désinstalleur de Tauri n'efface que les dossiers nommés
; d'après l'identifiant (dev.avash.app : l'état de la webview). Le cœur range
; les siens sous « avash » : la configuration (hôtes, dossiers, bureaux,
; empreintes, snippets) dans %APPDATA%\avash ; le journal des commandes, les
; enregistrements et le journal des sessions dans %LOCALAPPDATA%\avash
; (crates/avash/src/donnees_locales.rs). Mêmes conditions que le gabarit, même
; profil (installation pour l'utilisateur courant).
;
; ~/.ssh (configuration OpenSSH, clés, known_hosts) appartient à l'utilisateur
; et n'est jamais touché. Les mots de passe du Gestionnaire d'identification
; non plus : le README dit comment les effacer (« Désinstaller »).
; Garde : scripts/tests/nsis-desinstalle-etat-coeur.sh.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$APPDATA\avash"
    RmDir /r "$LOCALAPPDATA\avash"
  ${EndIf}
!macroend
