// Programme d'essai lancé à la main : un décor qui échoue doit s'arrêter net,
// d'où les `unwrap` et `expect`, que le lint `unwrap_used` signalerait.
#![allow(clippy::unwrap_used, clippy::expect_used)]

// Parle au VRAI trousseau du poste : un exemple reçoit la fonctionnalité
// `outils-de-test`, sous laquelle le cœur refuse cet accès hors dérogation
// (ticket #180). À lancer avec `AVASH_TESTS_TROUSSEAU_REEL=1`.
fn main() {
    let acc = "avash-verification-reelle@test:22";
    match avash::secrets::save(acc, "mot-de-passe-de-test") {
        Ok(()) => println!("  ✓ ecriture dans le trousseau"),
        Err(e) => {
            println!("  ✗ ecriture : {e}");
            return;
        }
    }
    match avash::secrets::load(acc) {
        Some(p) if p == "mot-de-passe-de-test" => println!("  ✓ relecture identique"),
        Some(p) => println!("  ✗ relu different : {p}"),
        None => println!("  ✗ rien relu"),
    }
    let _ = avash::secrets::forget(acc);
    match avash::secrets::load(acc) {
        None => println!("  ✓ suppression effective"),
        Some(_) => println!("  ✗ toujours present apres suppression"),
    }
}
