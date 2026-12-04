#!/usr/bin/env bash
# Garde : les deux portes locales (check.sh et le crochet pre-commit) détournent
# le bus de session AVANT leurs tests Rust, pour que ceux-ci n'atteignent pas le
# trousseau du poste. Le 3 décembre 2026, un commit lancé sans cette précaution
# a ouvert une demande de déverrouillage à l'écran et attendu 1 h 08.
# Ticket #180 : la garde verrouille aussi le code, pour qu'un `cargo test` nu
# ne l'atteigne pas davantage (seconde moitié du fichier).
set -euo pipefail
cd "$(dirname "$0")/../.."
rouge=0
for f in check.sh scripts/hooks/pre-commit; do
  detour=$(grep -n 'DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent-avash-tests' "$f" | head -1 | cut -d: -f1 || true)
  tests=$(grep -n 'cargo test --locked --workspace' "$f" | head -1 | cut -d: -f1 || true)
  if [ -z "$detour" ] || [ -z "$tests" ] || [ "$detour" -ge "$tests" ]; then
    echo "✗ $f : le bus de session n'est pas détourné avant les tests Rust"
    rouge=1
  fi
  grep -q 'AVASH_TESTS_TROUSSEAU_REEL' "$f" || { echo "✗ $f : la dérogation AVASH_TESTS_TROUSSEAU_REEL a disparu"; rouge=1; }
done

# Ticket #180 : un `cargo test` nu, sans ces portes, ne l'atteint pas non plus.
# Le cœur refuse l'accès dans tout binaire de test, sauf dérogation ; les tests
# qui parlent exprès au vrai trousseau lisent la dérogation et passent sous un
# délai borné ; la chaîne d'intégration, elle, pose la dérogation.
secrets=crates/avash/src/secrets.rs
porte='#\[cfg(any(test, feature = "outils-de-test"))\]'
# 1. La porte précède chaque appel à `keyring` du code (hors tests) : les deux
#    constructeurs d'entrée et la migration Windows.
code=$(sed '/^mod tests {/,$d' "$secrets")
for fonction in 'fn entry(account: &str) -> Result<keyring::Entry> {' \
                'fn entree_locale(account: &str, cible: Option<&str>) -> Result<keyring::Entry> {' \
                'pub fn migrer_vers_la_persistance_locale() -> Result<usize> {'; do
  corps=$(printf '%s\n' "$code" | awk -v f="$fonction" 'index($0, f) {dans=1} dans {print} dans && /^}/ {exit}')
  if [ -z "$corps" ]; then
    # `entry` existe en deux variantes ; celle de Windows délègue à entree_locale.
    echo "✗ $secrets : « $fonction » introuvable, la garde ne sait plus quoi vérifier"; rouge=1; continue
  fi
  ligne_porte=$(printf '%s\n' "$corps" | grep -n 'refuser_hors_derogation()?;' | head -1 | cut -d: -f1 || true)
  ligne_keyring=$(printf '%s\n' "$corps" | grep -nE 'keyring(_core)?::Entry::' | head -1 | cut -d: -f1 || true)
  if [ -z "$ligne_porte" ] || [ -z "$ligne_keyring" ] || [ "$ligne_porte" -ge "$ligne_keyring" ]; then
    echo "✗ $secrets : « $fonction » atteint keyring sans passer par refuser_hors_derogation"; rouge=1
  fi
done
# Aucun autre endroit du code n'appelle keyring en direct.
directs=$(printf '%s\n' "$code" | grep -cE 'keyring(_core)?::Entry::(new|new_with_modifiers|search|store_status)' || true)
[ "$directs" = 6 ] || { echo "✗ $secrets : $directs appels directs à keyring hors tests (6 attendus, tous derrière la porte)"; rouge=1; }
# La porte est compilée dans les binaires de test des deux crates, et lit la
# même variable que les portes locales.
[ "$(grep -c "^$porte\$" "$secrets")" -ge 2 ] || { echo "✗ $secrets : la porte n'est plus compilée sous cfg(test) et outils-de-test"; rouge=1; }
grep -q 'var_os("AVASH_TESTS_TROUSSEAU_REEL").is_some_and(|v| v == "1")' "$secrets" \
  || { echo "✗ $secrets : la dérogation n'est plus AVASH_TESTS_TROUSSEAU_REEL=1"; rouge=1; }

# 2. Dans les tests, tout test qui appelle keyring en direct lit la dérogation
#    sous verrou et passe sous délai ; ceux qui interrogent le trousseau par
#    l'API passent sous délai.
tests=$(sed -n '/^mod tests {/,$p' "$secrets")
verifier_test() { # nom, motifs exigés…
  local nom=$1 corps; shift
  corps=$(printf '%s\n' "$tests" | awk -v f="    fn $nom(" 'index($0, f) {dans=1} dans {print} dans && /^    }/ {exit}')
  [ -n "$corps" ] || { echo "✗ $secrets : test $nom introuvable"; rouge=1; return; }
  for motif in "$@"; do
    printf '%s\n' "$corps" | grep -qF -- "$motif" || { echo "✗ $secrets : $nom n'a plus « $motif »"; rouge=1; }
  done
}
verifier_test le_backend_memoire_isole_du_trousseau_reel_du_poste 'if !derogation_accordee() {' 'sous_delai('
verifier_test une_entree_itinerante_devient_locale_sans_perdre_son_secret 'if !derogation_accordee() {' 'sous_delai('
verifier_test le_secret_relu_est_un_type_qui_s_efface 'sous_delai('
verifier_test load_rend_none_sur_une_entree_inexistante 'sous_delai('
verifier_test forget_ne_se_plaint_pas_sur_une_entree_absente 'sous_delai('
verifier_test sans_derogation_un_test_n_atteint_pas_le_vrai_trousseau 'AVASH_TESTS_TROUSSEAU_REEL'
verifier_test un_acces_fige_est_abandonne_au_delai 'dans_le_delai('
# Hors de ces deux tests et des outils du constat Windows, aucun test n'appelle
# keyring en direct.
hors_liste=$(printf '%s\n' "$tests" | awk '
  /^    fn / {nom=$2; sub(/\(.*/, "", nom)}
  /keyring(_core)?::Entry::/ && nom !~ /^(le_backend_memoire_isole_du_trousseau_reel_du_poste|une_entree_itinerante_devient_locale_sans_perdre_son_secret|constat_du_trousseau)$/ {print nom}' | sort -u | tr '\n' ' ')
[ -z "$hors_liste" ] || { echo "✗ $secrets : appel direct à keyring dans un test non gardé : $hors_liste"; rouge=1; }
grep -q 'std::process::exit(1)' <<<"$tests" || { echo "✗ $secrets : le délai dépassé n'arrête plus le binaire de test"; rouge=1; }

# 3. La chaîne d'intégration joue ces tests contre le vrai trousseau : la
#    dérogation accompagne chaque passage des tests du cœur (Linux, Windows,
#    macOS, et la chaîne GitLab).
ci=.github/workflows/ci.yml
for commande in 'cargo test --locked --workspace --all-targets' 'cargo test --locked -p avash --all-targets'; do
  lignes=$(grep -n "run: $commande\$" "$ci" | cut -d: -f1 || true)
  [ -n "$lignes" ] || { echo "✗ $ci : « $commande » introuvable"; rouge=1; }
  for l in $lignes; do
    sed -n "$((l > 4 ? l - 4 : 1)),${l}p" "$ci" | grep -q 'AVASH_TESTS_TROUSSEAU_REEL: "1"' \
      || { echo "✗ $ci:$l : « $commande » sans AVASH_TESTS_TROUSSEAU_REEL"; rouge=1; }
  done
done
[ "$(grep -c 'AVASH_TESTS_TROUSSEAU_REEL: "1"' "$ci")" = 3 ] || { echo "✗ $ci : la dérogation doit accompagner les trois passages des tests du cœur, pas plus"; rouge=1; }
grep -q 'AVASH_TESTS_TROUSSEAU_REEL=1 .*cargo test --locked --workspace --all-targets' .gitlab-ci.yml \
  || { echo "✗ .gitlab-ci.yml : les tests de l'espace de travail sans AVASH_TESTS_TROUSSEAU_REEL"; rouge=1; }
# Jamais posée d'office par une porte locale.
for f in check.sh scripts/hooks/pre-commit; do
  if grep -vE '^[[:space:]]*#' "$f" | grep -qE 'AVASH_TESTS_TROUSSEAU_REEL='; then
    echo "✗ $f : pose AVASH_TESTS_TROUSSEAU_REEL, les tests toucheraient le trousseau du poste"; rouge=1
  fi
done

# 4. La porte ne vit que dans les binaires de test : la fonctionnalité
#    `outils-de-test` n'entre pas dans les dépendances normales de
#    l'application, et un binaire release déjà construit n'en porte pas le
#    littéral (un binaire publié qui refuserait le trousseau serait inutilisable).
if cargo tree --locked --offline -p avash-ui -e normal,build -i avash -f '{f}' 2>/dev/null | grep -q 'outils-de-test'; then
  echo "✗ avash-ui : la fonctionnalité outils-de-test entre dans ses dépendances normales"; rouge=1
fi
for binaire in target/release/avash-ui target/release/avash; do
  if [ -f "$binaire" ] && grep -qa 'AVASH_TESTS_TROUSSEAU_REEL' "$binaire"; then
    echo "✗ $binaire : binaire release bâti avec la porte des tests (outils-de-test)"; rouge=1
  fi
done

[ "$rouge" = 0 ] && echo "✓ ni les portes locales ni un cargo test nu n'atteignent le trousseau du poste"
exit "$rouge"
