//! Sous Windows (MSVC), lie le runtime Visual C++ statiquement et garde l'UCRT,
//! composant de Windows, en dynamique : exactement ce que tauri-build fait pour
//! avash.exe.
//!
//! Sans cela, avash-rdp.exe importe VCRUNTIME140.dll, absent d'un Windows
//! neuf : le processus meurt au lancement (0xC0000135, STATUS_DLL_NOT_FOUND).
//! La chaîne Windows vérifie les imports (scripts/verifier-runtime-windows.ps1).
//!
//! Sans effet hors MSVC : la fonction sort aussitôt.
fn main() {
    static_vcruntime::metabuild();
}
