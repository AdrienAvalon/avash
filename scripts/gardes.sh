#!/usr/bin/env bash
# Les gardes du dépôt : les scripts de scripts/tests/ qui lisent les sources,
# les workflows, la documentation et les manifestes, sans construire
# l'application. Jouées par check.sh (donc par le hook de pré-commit quand il
# rejoue la porte), par le job `gardes` de ci.yml, et, pour celles de la chaîne
# de publication, par le job `securite` de release.yml avant toute signature.
#
# Usage : scripts/gardes.sh [--strict] [--chaine]
#   --strict  un contrôle qui ne peut pas tourner (PyYAML, gitleaks absents)
#             est un échec, et non une ligne jaune ;
#   --chaine  seulement les gardes de la chaîne de publication.
#
# Exécuté seul, il rend 0 si tout est vert, 1 sinon, et nomme les contrôles
# sautés. Chargé par check.sh (`. scripts/gardes.sh`), il emploie les fonctions
# d'affichage et le décompte de check.sh.
#
# Une garde qui ne peut pas conclure (outil absent) sort en 77 : elle est
# comptée comme sautée, jamais comme verte.

# Les contrôles de la chaîne de publication.
gardes_chaine() {
  run_yaml "release : publier attend la sécurité" "$ROOT" ./scripts/tests/release-publier-attend-securite.sh
  # Le manifeste de mise à jour (latest.json du workflow Release) annonce les
  # fichiers réellement construits, et refuse ceux qui ne portent pas la
  # version du tag.
  run_yaml "release : manifeste de mise à jour" "$ROOT" ./scripts/tests/manifeste-maj.sh
  # Chaque version sort en préversion ; elle ne devient publique qu'après
  # l'essai, sans reconstruction et sous approbation.
  run_yaml "release : promotion après essai" "$ROOT" ./scripts/tests/promotion-apres-essai.sh
  # Dans un bloc `files: |`, une ligne commençant par `#` fait partie de la
  # valeur : aucune liste de fichiers (`files`, `subject-path`) n'en porte.
  run_yaml "release : liste de fichiers sans commentaire" "$ROOT" ./scripts/tests/release-files-sans-commentaire.sh
  # La clé privée de mise à jour automatique ne sert que dans le job `signer`,
  # qui ne compile ni n'installe rien : dans l'environnement du build (vite,
  # build.rs, macros procédurales), une dépendance compromise pourrait la lire.
  run_yaml "release : clé de signature hors du build" "$ROOT" ./scripts/tests/release-cle-signature-hors-build.sh
  # Les jobs qui signent et publient passent par l'environnement protégé
  # `release` : une approbation humaine précède l'usage de la clé.
  run_yaml "release : environnement protégé" "$ROOT" ./scripts/tests/release-environnement-protege.sh
  # La publication se construit à froid : aucun cache restauré, tauri-cli
  # installé à part, aucune fonctionnalité cargo, binaire vérifié.
  run_yaml "release : construite sans cache ni webdriver" "$ROOT" ./scripts/tests/release-construit-sans-cache.sh
  # Les binaires Linux publiés sont construits sur la base la plus ancienne
  # annoncée et vérifiés contre sa glibc.
  run_yaml "release : binaires Linux sur la glibc d'Ubuntu 22.04" "$ROOT" ./scripts/tests/release-linux-base-glibc.sh
  # Chaque release publie un rapport de vérification (durcissement des
  # binaires, avis de sécurité, antivirus), fait de contrôles qui ont tourné
  # sur les paquets publiés et qui savent refuser.
  run_yaml "release : rapport de vérification publié et attesté" "$ROOT" ./scripts/tests/release-rapport-verification.sh
  # Les outils installés en CI sont en version exacte : Dependabot ne voit pas
  # ces lignes, et une plage prendrait la dernière publiée.
  run_yaml "CI : outils en version exacte et cohérente" "$ROOT" ./scripts/tests/ci-outils-epingles.sh
  # Le GITHUB_TOKEN ne reste pas dans .git/config, lisible des actions tierces.
  run_yaml "CI : checkouts sans jeton persistant" "$ROOT" ./scripts/tests/checkout-sans-jeton-persistant.sh
  # L'empreinte du manifeste winget vient d'un SHA256SUMS dont la provenance est
  # vérifiée.
  run_yaml "winget : provenance vérifiée avant l'empreinte" "$ROOT" ./scripts/tests/winget-manifeste-verifie-la-provenance.sh
  # Le binaire que télécharge l'action gitleaks a une version fixée ici.
  run_yaml "gitleaks : version du binaire fixée" "$ROOT" ./scripts/tests/gitleaks-binaire-epingle.sh
  # Sous Windows, le sidecar s'appelle avash-rdp.exe et Tauri (externalBin)
  # attend binaries/avash-rdp-<triple>.exe : la ligne de copie de release.sh se
  # rejoue pour les deux suffixes.
  run "release : suffixe .exe du sidecar (windows)" "$ROOT" ./scripts/tests/release-sidecar-suffixe-windows.sh
  # Le shell incorporé n'entre que dans les paquets Windows, dont la liste
  # `externalBin` remplace la liste commune : elle doit garder le processus
  # RDP. La publication le construit et le contrôle, les suites de bout en
  # bout l'ouvrent, la vérification des paquets l'exige là et le refuse ailleurs.
  run "release : shell incorporé livré sous Windows seul" "$ROOT" ./scripts/tests/shell-livre-sous-windows.sh
  # La publication cherche dans son binaire les littéraux du serveur WebDriver
  # embarqué : la garde doit rougir sur un binaire qui les porte.
  run "release : la garde webdriver rougit sur un binaire qui le porte" "$ROOT" ./scripts/tests/garde-webdriver-binaire.sh
  # Les crates membres héritent version, edition et license du workspace, et
  # les emplacements distincts (workspace, sidecar, tauri.conf.json,
  # web/package.json) s'accordent.
  run "release : version héritée du workspace et cohérente" "$ROOT" ./scripts/tests/version-heritee-et-coherente.sh
  # L'étape 1 de RELEASE.md énumère tout ce qu'un tag emporte : fichiers de
  # version, entrée `<release>` du metainfo, les deux Cargo.lock (builds
  # --frozen), et les trois plateformes du workflow.
  run "docs : RELEASE.md, emplacements de version complets" "$ROOT" ./scripts/tests/release-emplacements-version-complets.sh
  # La commande de vérification de provenance donnée aux utilisateurs impose le
  # workflow signataire, pas seulement le dépôt.
  run "docs : vérification de provenance par le workflow signataire" "$ROOT" ./scripts/tests/provenance-verification-complete.sh
  # Toute commande cargo de la CI porte --locked : sinon Cargo.lock serait
  # réécrit sur l'exécuteur pendant que le SBOM attesté décrit le verrou commité.
  run "CI : commandes cargo en --locked" "$ROOT" ./scripts/tests/ci-cargo-locked.sh
  # L'archive de mise à jour macOS, fabriquée par script hors de tauri-cli, a
  # la structure que le greffon updater installe.
  run "release : archive de mise à jour macOS conforme" "$ROOT" ./scripts/tests/release-archive-macos-structure.sh
  # signer et publier n'exécutent ou ne publient que des fichiers dont
  # l'empreinte vient du job qui les a produits, par une sortie de job.
  run_yaml "release : empreintes transmises par les jobs producteurs" "$ROOT" ./scripts/tests/release-empreintes-transmises.sh
  # Le tag s'accorde aux versions du dépôt et à main avant toute signature.
  run_yaml "release : tag accordé aux versions" "$ROOT" ./scripts/tests/release-tag-accorde-aux-versions.sh
  # Actions épinglées par SHA, jetons au plus juste, déclencheurs connus, aucune
  # entrée d'événement dans un script, délai sur chaque job, rien de tiers dans
  # un job qui écrit ou atteste.
  run_yaml "CI : moindre privilège des workflows" "$ROOT" ./scripts/tests/workflows-moindre-privilege.sh
  # Clé publique et adresse de la mise à jour, profils de compilation livrés,
  # politique de cargo-deny, versions des canaux d'emballage : ce que les
  # gardes ci-dessus ne lisent pas.
  run "release : configuration de la publication" "$ROOT" ./scripts/tests/configuration-publication.sh
  # check.sh et scripts/gardes.sh nomment ce qu'ils sautent, n'écrivent pas le
  # témoin du hook quand ils sautent, et en font un échec sous --strict.

  # Le relevé hebdomadaire des paquets portés ne conclut pas sans crates.io.
  run "paquets portés : pas de verdict sans l'amont" "$ROOT" ./scripts/tests/portes-amont-registre-injoignable.sh
  # clippy -D warnings sur chaque plateforme testée, audits hors du chemin des
  # tests, mutation qui ne se tait pas.
  run_yaml "CI : portes complètes sur chaque plateforme" "$ROOT" ./scripts/tests/ci-portes-completes.sh
  # Toute pré-version d'une dépendance livrée est listée avec sa raison :
  # aucun avis RustSec ne viendrait la signaler.
  run "dépendances : pré-versions listées" "$ROOT" ./scripts/tests/pre-versions-listees.sh
  # Les deux gardes qui rejouent d'autres gardes ne se rejouent pas
  # elles-mêmes (GARDES_IMBRIQUEES, posée par elles).
  if [ "${GARDES_IMBRIQUEES:-0}" != 1 ]; then
    run "porte : contrôles sautés visibles" "$ROOT" ./scripts/tests/check-controles-sautes-visibles.sh
    # Chaque neutralisation connue de la chaîne fait rougir au moins une garde.
    run_yaml "release : chaque neutralisation de la chaîne rougit" "$ROOT" ./scripts/tests/mutations-chaine.sh
  fi
}

# Les autres gardes : front, documentation, emballage, suite bout en bout.
gardes_autres() {
  run "garde"              "$ROOT" ./scripts/guard.sh
  # L'épinglage d'un bureau ne vaut que si la poignée de main TLS prouve la
  # possession de la clé : un seul montage TLS, qui vérifie la signature.
  run "TLS des bureaux : signature vérifiée" "$ROOT" ./scripts/tests/rdp-tls-signature-verifiee.sh
  # Une garde que rien n'appelle à distance ne garde rien.
  run "chaque garde est appelée en CI" "$ROOT" ./scripts/tests/gardes-toutes-appelees.sh
  # La garde front proscrit les dialogues natifs sous toutes leurs formes, y
  # compris préfixées (window.confirm(, globalThis.prompt(, self.alert().
  run "garde : dialogues natifs préfixés proscrits" "$ROOT" ./scripts/tests/guard-dialogues-natifs-globaux.sh
  # Proscrit les marqueurs qui désarment un contrôle (test négatif ignoré, fuzz
  # qui s'arrête à la première cible, publication qui n'attend pas la sécurité).
  run "garde : marqueurs Rust proscrits" "$ROOT" ./scripts/tests/guard-marqueurs-rust.sh
  # clippy ne signale pas un lint absent : `unwrap_used` et `expect_used` doivent
  # être déclarés.
  run "lints unwrap et expect déclarés" "$ROOT" ./scripts/tests/lint-panique-declare.sh
  # Toute commande Tauri exposée à la webview doit être appelée par le front :
  # une commande inutilisée élargit la surface d'attaque.
  run "IPC : commandes exposées toutes appelées" "$ROOT" ./scripts/tests/ipc-commandes-appelees-par-le-front.sh
  # Les compteurs de tests de chaque emplacement disent ce que docs/qualite.md
  # compte.
  run "docs : compteurs de tests partout" "$ROOT" ./scripts/tests/compteurs-tests-partout.sh
  # Les images des README ne dépendent pas d'un service qui interroge une API à
  # l'affichage : un tel badge peut casser sans que le dépôt change.
  run "docs : badges statiques des README" "$ROOT" ./scripts/tests/readme-badges-statiques.sh
  run "fuzz : toutes les cibles jouées" "$ROOT" ./scripts/tests/fuzz-continue-toutes-cibles.sh
  # Les verrous de fuzz/ et fuzz/rdp/ suivent les dépendances : sinon seule la
  # publication (--locked) le verrait.
  run "fuzz : verrous à jour" "$ROOT" ./scripts/tests/verrous-fuzz-a-jour.sh
  # THIRD_PARTY_LICENSES, embarqué dans les binaires, suit les dépendances
  # livrées : sinon un binaire partirait sans les avis que leurs licences exigent.
  run "licences : avis des dépendances à jour" "$ROOT" ./scripts/tests/avis-licences-a-jour.sh
  # Chaque commit d'une pull request porte la signature DCO de son auteur.
  run "DCO : signature des commits vérifiée" "$ROOT" ./scripts/tests/verifier-dco.sh
  # Chaque fichier du dépôt déclare sa licence et ses droits (REUSE.toml,
  # textes dans LICENSES/), comme l'exige la spécification REUSE.
  if command -v reuse >/dev/null 2>&1; then
    run "licences : dépôt conforme à REUSE" "$ROOT" reuse lint --quiet
  else
    saute "licences : dépôt conforme à REUSE" "reuse absent : pip install --require-hashes -r scripts/reuse-requirements.txt"
  fi
  run_yaml "CI : main jamais annulée, groupes Dependabot" "$ROOT" ./scripts/tests/ci-main-et-groupes-dependabot.sh
  # Un profil abîmé par l'arrêt de l'application ne doit pas faire refuser
  # toute la fusion de la couverture.
  run "couverture : profils abîmés écartés" "$ROOT" ./scripts/tests/ecarter-profils-abimes.sh
  # Le texte d'une invite du serveur n'atteint ni les marqueurs internes (qui
  # pilotent l'oubli d'une clé d'hôte) ni le terminal brut (séquences ANSI).
  # Les deux barrières se vérifient de bout en bout.
  run "texte distant neutralisé" "$ROOT" ./scripts/tests/texte-distant-neutralise.sh
  run "allowlist gitleaks étroite" "$ROOT" ./scripts/tests/gitleaks-allowlist-etroite.sh
  # Le résumé AppStream, le corps de la description et les mots-clés citent les
  # mêmes protocoles, d'accord avec la fiche winget.
  run "AppStream : la description couvre les protocoles annoncés" "$ROOT" ./scripts/tests/appstream-description-couvre-les-protocoles.sh
  # RELEASE.md et docs/feuille-de-route.md annoncent le même nombre de droits
  # Flathub à justifier que le manifeste n'en déclare : un droit oublié dans la
  # PR de soumission la fait bloquer. Assertion textuelle, jouée sans PyYAML
  # (relecture des finish-args à la main), donc hors du bloc ci-dessous.
  run "flathub : le compte des exceptions concorde" "$ROOT" ./scripts/tests/flathub-exceptions-nombre-coherent.sh
  # La feuille de route cite le tag que pointe réellement le manifeste Flathub.
  # Assertion textuelle elle aussi, donc hors du bloc PyYAML ci-dessous.
  run "flathub : tag cité par la feuille de route" "$ROOT" ./scripts/tests/flathub-tag-feuille-de-route.sh
  # L'étape « Couverture du front » de qualite.yml ne doit pas masquer l'échec
  # de Vitest dans un tube sans pipefail.
  run_yaml "qualité : échec vitest visible" "$ROOT" ./scripts/tests/qualite-couverture-front-echec.sh
  # Le job `fuzz` de securite.yml compile sur les PR : `check.sh` ne compile pas
  # le crate `fuzz` (hors espace de travail), une signature changée passerait.
  run_yaml "sécurité : fuzz compile sur PR" "$ROOT" ./scripts/tests/securite-fuzz-compile-pr.sh
  # Le job `fuzz` conserve le corpus enrichi par la couverture (`fuzz/corpus`,
  # ignoré par git) d'un passage à l'autre.
  run_yaml "sécurité : corpus de fuzz persistant" "$ROOT" ./scripts/tests/securite-fuzz-corpus-persistant.sh
  # Le manifeste Flathub accorde le son du bureau distant (--socket=pulseaudio)
  # et les consoles série (--device=all) : sans eux, ces deux fonctions sont
  # muettes dans le bac à sable. Les droits sont justifiés (RELEASE.md §8).
  run_yaml "flathub : son et série accordés" "$ROOT" ./scripts/tests/flathub-permissions-audio-serie.sh
  # Le .desktop Flathub déclare `StartupWMClass` égal au nom du binaire
  # (`avash-ui`), la classe que la fenêtre émet : sinon le bureau ne relie pas
  # la fenêtre à son entrée (icône générique, épinglage cassé).
  run_yaml "flathub : StartupWMClass = classe réelle" "$ROOT" ./scripts/tests/flathub-startupwmclass-classe-reelle.sh
  # Le `zap trash` du cask efface aussi l'état du cœur sous
  # `~/Library/Application Support/avash`, pas seulement celui de la webview.
  run_yaml "homebrew : zap efface l'état du cœur" "$ROOT" ./scripts/tests/homebrew-zap-etat-coeur.sh
  # Même chose pour le désinstalleur Windows : la case « Supprimer les données »
  # efface aussi %APPDATA%\avash et %LOCALAPPDATA%\avash (crochet NSIS).
  run "windows : désinstallation efface l'état du cœur" "$ROOT" ./scripts/tests/nsis-desinstalle-etat-coeur.sh
  # rust-cache ne cache par défaut que `./target` : chaque job qui bâtit le
  # sidecar ou les serveurs de test les déclare dans `workspaces`.
  run_yaml "CI : rust-cache couvre le sidecar" "$ROOT" ./scripts/tests/ci-cache-sidecar.sh
  # Le plancher TLS 1.0 du chemin hérité ne mord que sous SChannel et Secure
  # Transport : les jobs Windows et macOS refusent qu'il se saute.
  # Les prérequis d'avash-ui (web/dist, binaire du sidecar) sont fabriqués avant
  # le premier `cargo … --workspace`, et le dépôt du sidecar n'est pas tu par
  # `|| true`.
  run_yaml "check.sh : prerequis avant la section Rust" "$ROOT" ./scripts/tests/check-prerequis-avant-rust.sh
  # Chaque verrou npm est surveillé par Dependabot ou exclu avec sa raison.
  run_yaml "Dependabot : chaque verrou surveillé ou exclu" "$ROOT" ./scripts/tests/dependabot-couvre-tous-les-verrous.sh
  # Les groupes npm et cargo de Dependabot avancent séparément, et tauri-cli
  # ne compare pas les deux côtés (marqueur vide de crates/avash-ui) : l'API
  # JavaScript de Tauri et ses greffons suivent la mineure de leur crate.
  run "Tauri : versions npm et cargo accordées" "$ROOT" ./scripts/tests/tauri-versions-accordees.sh
  # Le hook de pré-commit vérifie l'arbre de travail : avec un ajout partiel
  # (git add -p, ou un fichier modifié après git add) l'index diverge de l'arbre,
  # et le verdict ne refléterait pas le commit produit. Le hook refuse donc la
  # divergence.
  run "hook : refuse un index qui diverge de l'arbre" "$ROOT" ./scripts/tests/hook-pre-commit-isole-index.sh
  # Le hook accepte le témoin de check.sh et rejoue tout dès que l'arbre a bougé :
  # la porte ne tourne pas deux fois.
  run "hook : accepte le témoin de check.sh" "$ROOT" ./scripts/tests/hook-pre-commit-temoin-check.sh
  # Le palier rapide ne dit pas « rien à vérifier » sur une référence qui ne
  # désigne aucun commit.
  run "palier rapide : référence inconnue refusée" "$ROOT" ./scripts/tests/verif-rapide-reference-inconnue.sh
  # Un port de serveur de test par scénario : deux scénarios sur le même port se
  # le voleraient au premier SIGTERM.
  run "e2e : aucun scénario ne sort sans rien affirmer" "$ROOT" ./scripts/tests/e2e-pas-de-return-silencieux.sh
  run "e2e : un port de serveur de test par scénario" "$ROOT" ./scripts/tests/e2e-ports-uniques.sh
  run "e2e : droits du sshd Windows par SID" "$ROOT" ./scripts/tests/e2e-sshd-windows-acl-par-sid.sh
  # Un `target` ne maigrit jamais. Le balayage ne retire que ce que cargo
  # n'énumère plus, et refuse de toucher à quoi que ce soit sans énumération.
  run "target : le balayage ne retire que les unités périmées" "$ROOT" ./scripts/tests/balayer-target.sh
  # Un test porté en échec doit rester visible : la porte imprime la sortie de
  # cargo au lieu de mourir dans le tube qui compte les tests.
  run "porté : un échec de test reste visible" "$ROOT" ./scripts/tests/porte-sidecar-echec-visible.sh
  # Chaque paquet porté est nommé dans les listes écrites à la main
  # (verifier-portes.sh, balayer-cibles.sh, THIRD_PARTY_NOTICES.md).
  run "porté : chaque paquet nommé dans chaque liste" "$ROOT" ./scripts/tests/paquets-portes-enumeres.sh
  # Les captures du README viennent de conteneurs neutres : ni le compte, ni le
  # trousseau, ni l'heure de la machine qui les lance.
  run "captures : environnement neutre" "$ROOT" ./scripts/tests/captures-environnement-neutre.sh
  # tracer-rdp.sh passe le mot de passe au sidecar par stdin : en argument, il
  # resterait lisible dans /proc/<pid>/cmdline pendant toute la capture.
  run "tracer-rdp : mot de passe au sidecar par stdin, pas en argument" "$ROOT" ./scripts/tests/tracer-rdp-mdp-par-stdin.sh
  # Un argument de conteneur inconnu (« xcfe », « tout ») rend un code non nul et
  # un usage, jamais un verdict vert sans contrôle joué ; conformite.sh refuse
  # aussi le vert quand aucun contrôle n'a tourné.
  run "conformite : argument de serveur inconnu refusé" "$ROOT" ./scripts/tests/conformite-argument-inconnu.sh
  # sudo journalise sa ligne de commande : aucun jeton de l'environnement n'y va.
  run "conformite SSH : rien de l'environnement dans les journaux" "$ROOT" ./scripts/tests/conformite-sshd-environnement.sh
  # Sous `set -euo pipefail`, l'affectation par grep qui ne trouve rien ou ne
  # peut lire mountinfo ne doit pas sortir avant le repli
  # `moi="$(hostname)"`.
  run "conformite-rdp : repli hostname atteignable sous set -e" "$ROOT" ./scripts/tests/conformite-rdp-repli-hostname-atteignable.sh
  # Dans un job conteneurisé, `hostname` n'est pas l'identifiant du conteneur :
  # `down` détache par l'identifiant, sans quoi le réseau ne se supprime pas.
  run "conformite-rdp : down détache par l'identifiant du conteneur" "$ROOT" ./scripts/tests/conformite-rdp-down-detache-par-identifiant.sh
  # Chaque lien relatif des docs de la racine se résout depuis leur dossier vers
  # une cible existante (un `../` de trop sort du dépôt sur GitHub).
  run "docs : liens relatifs de la racine valides" "$ROOT" ./scripts/tests/docs-liens-relatifs.sh
  # Les trois portes obligatoires jouent les crates hors workspace, et
  # CONTRIBUTING.md ne promet pas que le hook le fait.
  run "docs : règle des portes cohérente avec le hook" "$ROOT" ./scripts/tests/portes-crates-hors-workspace.sh
  # La somme des `it(` de e2e/specs fait foi : CONTRIBUTING.md et e2e/README.md
  # la citent.
  run "docs : compteur de scénarios e2e à jour" "$ROOT" ./scripts/tests/compteur-scenarios-e2e.sh
  run "e2e : binaire désigné, banc hors de la suite" "$ROOT" ./scripts/tests/e2e-binaire-designe.sh
  # e2e/README.md décrit les serveurs locaux comme le code les lance (onPrepare
  # ne monte que le sshd, chaque spec RDP/VNC lance le sien) et dit où
  # E2E_NO_RDP est posé.
  run_yaml "docs : e2e/README, serveurs locaux et E2E_NO_RDP exacts" "$ROOT" ./scripts/tests/e2e-readme-serveurs-locaux.sh
  # e2e/README.md énumère les browser.pause qui restent et pose la règle
  # « jamais de pause fixe devant une assertion négative ».
  run "docs : e2e/README, pauses conservées et règle assertion négative" "$ROOT" ./scripts/tests/e2e-readme-pauses-conservees.sh
  # Les overrides d'e2e/package.json retirés ne reviennent pas sans raison
  # écrite, le verrou ne contient aucune version vulnérable, et le README décrit
  # les overrides qui restent.
  run "docs : e2e/README, overrides et extract-zip évincé" "$ROOT" ./scripts/tests/e2e-readme-overrides.sh
  # Les types de commit canoniques de `git log` sont documentés dans
  # CONTRIBUTING.md, seule liste.
  run "docs : types de commit alignés sur l'historique" "$ROOT" ./scripts/tests/commit-types-alignes.sh
  # README.en.md porte une section Documentation aux mêmes cibles que celle de
  # README.md.
  run "docs : README.en.md porte la section Documentation" "$ROOT" ./scripts/tests/readme-en-section-documentation.sh
  # La section des versions supportées de SECURITY.md ne porte pas de numéro
  # périmé face à Cargo.toml.
  run "docs : SECURITY.md, versions supportées sans numéro périmé" "$ROOT" ./scripts/tests/securite-versions-supportees.sh
  # docs/architecture.md reprend trois vérités lues dans le code : formats de
  # distribution, protocoles couverts, add-ons xterm déclarés.
  run "docs : architecture.md, distribution/périmètre/add-ons à jour" "$ROOT" ./scripts/tests/architecture-distribution-et-perimetre.sh
  # La feuille de route décrit l'import des bureaux RDP MobaXterm (signets `#91`,
  # lus par crates/avash/src/import.rs) comme le code le fait.
  run "docs : feuille de route, import RDP MobaXterm décrit" "$ROOT" ./scripts/tests/feuille-de-route-import-rdp.sh
  # Les deux tableaux chiffrés de la feuille de route citent le décompte des
  # `it(` et le relevé de docs/qualite.md.
  run "docs : feuille de route, tableaux chiffrés accordés" "$ROOT" ./scripts/tests/feuille-de-route-compteurs-coherents.sh
  # La ligne « Serveurs de test » de docs/qualite.md cite le total et les
  # sous-comptes des `#[test]` des deux fichiers.
  run "docs : qualité, sous-comptes des serveurs de test" "$ROOT" ./scripts/tests/qualite-serveurs-de-test-sous-comptes.sh
  # Même règle pour la ligne « Shell incorporé » : les `#[test]` de shell/.
  run "docs : qualité, compte des essais du shell" "$ROOT" ./scripts/tests/qualite-shell-compte.sh
  # cargo-audit ne lit sa config que dans .cargo/audit.toml : la liste des avis
  # acceptés y est centralisée, sans --ignore résiduel, et deny.toml n'accepte
  # rien d'inconnu de cette liste ni ne s'en écarte sans l'écrire.
  run "audit : avis cargo-audit centralisés (.cargo/audit.toml)" "$ROOT" ./scripts/tests/audit-config-centralise.sh
  run "audit : avis acceptés déclarés à OSV-Scanner" "$ROOT" ./scripts/tests/osv-avis-acceptes.sh
  # Le fichier d'où sort le document VEX de chaque release liste exactement les
  # avis que les outils acceptent.
  run "audit : avis acceptés alignés avec le rapport (avis-acceptes.json)" "$ROOT" ./scripts/tests/avis-acceptes-alignes.sh
  run "CI : avis de licence vérifiés" "$ROOT" ./scripts/tests/ci-avis-licences.sh
  # flatpak-builder-tools est épinglé sur un commit et les sources générées
  # sont confrontées aux verrous.
  run "flathub : sources conformes aux verrous" "$ROOT" ./scripts/tests/flathub-sources-coherentes-avec-les-verrous.sh
  # Un avis dont le titre contient « ECONNRESET » ne passe pas pour une panne
  # du registre.
  run "npm audit : un avis n'est jamais une panne" "$ROOT" ./scripts/tests/npm-audit-avis-non-confondu-avec-panne.sh
  # Une commande Tauri synchrone s'exécute sur le fil principal : celles qui
  # attendent le trousseau (KWallet, Secret Service) sont asynchrones, sinon la
  # fenêtre ne se repeint plus.
  run "IPC : trousseau hors du fil principal" "$ROOT" ./scripts/tests/commandes-trousseau-hors-fil-principal.sh
  # La CSP pose base-uri et form-action, et connect-src n'admet que le
  # WebSocket du sidecar.
  run "CSP : directives fermées" "$ROOT" ./scripts/tests/csp-directives-fermees.sh
  # Les permissions de la webview se limitent à ce que le front appelle.
  run "capacités : permissions utilisées par le front" "$ROOT" ./scripts/tests/permissions-utilisees-par-le-front.sh
  # Chaque justification de RUSTSEC-2023-0071 dit la vérité sur l'arbre qu'elle
  # gouverne : avash signe le défi SSH avec une clé RSA privée, le sidecar tient
  # rsa de picky pour du X.509.
  run "audit : justification RUSTSEC-2023-0071 (Marvin) exacte" "$ROOT" ./scripts/tests/deny-justification-rsa-marvin.sh
  # Sous Windows, le harnais e2e modifie le sshd du système (port 22) : ce chemin
  # refuse de s'exécuter hors CI, sans quoi un `npm test` en terminal élevé
  # écraserait les clés d'administration de la machine.
  run "garde sshd windows (e2e)" "$ROOT" node --test scripts/tests/sshd-windows-garde.mjs
  # Le harnais e2e remet à zéro le stockage web (langue, santé…) entre fichiers
  # et le confine au bac à sable : sinon les scénarios fuient l'un sur l'autre et,
  # avec XDG_DATA_HOME exporté, écrivent dans les données de l'utilisateur.
  run "isolation stockage web (e2e)" "$ROOT" node --test scripts/tests/e2e-isolation-stockage-web.mjs
  # Le harnais e2e ne touche jamais le vrai trousseau : AVASH_TROUSSEAU=memoire
  # dans ENV_APP, dérogations simulées seulement.
  run "trousseau simulé (e2e)" "$ROOT" node --test scripts/tests/e2e-trousseau-isole.mjs
  # Les tests Rust des deux portes locales non plus.
  run "tests hors trousseau du système" "$ROOT" ./scripts/tests/tests-hors-trousseau-systeme.sh
  # Les processus RDP que les scénarios lancent eux-mêmes ont leur AVASH_HOME
  # jetable : sinon ils épingleraient le certificat de test dans le
  # rdp_known_hosts de l'utilisateur.
  run "processus RDP isolé (e2e)" "$ROOT" node --test scripts/tests/e2e-sidecar-isole.mjs
  # La relance du pilote WebDriver vit dans le lanceur (onWorkerStart), pas dans
  # beforeSession (processus fils de wdio) : là-bas la poignée tauriDriver vaut
  # undefined, et un pilote orphelin garderait le port 4444.
  run "relance pilote côté lanceur (e2e)" "$ROOT" node --test scripts/tests/e2e-relance-pilote-lanceur.mjs
  # En CI, une référence visuelle absente fait rougir l'étape : autoSaveBaseline
  # est off en CI (sinon un tag sans PNG refabrique sa référence et passe vert
  # sans rien comparer), rouvert par VISUEL_INIT pour amorcer.
  run "régression visuelle : rougit sans référence en CI (e2e)" "$ROOT" node --test scripts/tests/e2e-visuel-baseline-ci.mjs
  # `waitForPort` : deux connexions successives ne prouvent pas le retour de la
  # boucle d'acceptation (l'événement `connect` vient du backlog du noyau, sans
  # accept() serveur) ; le commentaire et le README le disent.
  run "waitForPort : justification honnête (e2e)" "$ROOT" node --test scripts/tests/e2e-waitforport-justification.mjs
  # Le sshd du harnais est vérifié au démarrage : onPrepare attend le port et
  # exige le fichier PID de notre sshd, et refuse un tauri-driver orphelin sur
  # 4444. Sans cela, un sshd orphelin tenant le port 2223 servirait à sa place.
  run "sshd vérifié au démarrage (e2e)" "$ROOT" node --test scripts/tests/e2e-sshd-verifie-au-demarrage.mjs
  # Les scénarios de journal-doc.spec.js attendent que le shell ait rendu la
  # main avant de taper la ligne suivante. La reconnaissance est une fonction
  # pure, fixée ici sur les invites connues, dont `utilisateur@machine C:\…>` de
  # cmd.exe derrière OpenSSH Server.
  run "retour du shell reconnu (e2e)" "$ROOT" node --test scripts/tests/e2e-retour-du-shell.mjs
  # Le bac à sable et les mkdtempSync des specs se suppriment : sur un tmpfs,
  # chaque passage consommerait de la mémoire vive jusqu'au redémarrage.
  run "nettoyage des temporaires (e2e)" "$ROOT" node --test scripts/tests/e2e-nettoyage-temporaires.mjs
  # Un dossier encore tenu (EBUSY sous Windows) se retire par la suppression
  # asynchrone, qui réessaie : rmSync ne réessaie pas sur ce code.
  run "e2e : suppressions réessayées sur EBUSY" "$ROOT" ./scripts/tests/e2e-suppression-reessayee.sh
  # Le banc de mesures ne juge pas les chiffres qu'il relève, mais ce qu'il
  # calcule (statistiques, verdict, ordre des exécutions) doit être juste : un
  # comparateur faux bloquerait une PR saine ou laisserait passer une régression.
  # t() échappe ses valeurs pour le HTML, tTexte() les rend brutes : ni tTexte()
  # dans un innerHTML, ni t() à variables dans un textContent (« &amp; »).
  run "i18n : valeurs échappées dans le HTML seulement" "$ROOT" node --test scripts/tests/i18n-html-echappe.test.mjs
  # innerHTML, outerHTML et insertAdjacentHTML ne reçoivent que du HTML écrit
  # dans le code : gabarits, icônes ic() et textes t(). Une autre valeur passe
  # par textContent, pour qu'un oubli d'échappement n'ouvre pas d'injection.
  run "interface : innerHTML sans valeur insérée" "$ROOT" ./scripts/tests/innerhtml-sans-valeur.sh
  # Le cœur écrit en français, l'interface anglaise traduit à l'affichage :
  # une phrase du Rust sans traduction, une traduction sans phrase ou une
  # erreur affichée sans messageCoeur() est refusée.
  run "i18n : messages du cœur traduits" "$ROOT" ./scripts/tests/messages-coeur-traduits.sh
  # Le site ne pose en lien de téléchargement qu'une URL de version du dépôt en
  # https : la réponse de l'API GitHub n'est pas prise telle quelle.
  run "site : liens de téléchargement sûrs" "$ROOT" node --test scripts/tests/site-liens-telechargement.test.mjs
  run "banc de mesures (calculs)" "$ROOT" node --test scripts/tests/banc-commun.test.mjs scripts/tests/banc-comparer.test.mjs scripts/tests/banc-lanceur.test.mjs
}

gardes() {
  gardes_chaine
  [ "${GARDES_CHAINE_SEULE:-0}" = 1 ] || gardes_autres
}

# Une garde qui exige PyYAML : sautée, et dite, quand il manque.
run_yaml() { # run_yaml <libellé> <répertoire> <commande...>
  if python3 -c "import yaml" >/dev/null 2>&1; then
    run "$@"
  else
    saute "$1" "PyYAML absent : apt install python3-yaml"
  fi
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  set -uo pipefail
  ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  STRICT=0
  GARDES_CHAINE_SEULE=0
  for a in "$@"; do
    case "$a" in
      --strict) STRICT=1 ;;
      --chaine) GARDES_CHAINE_SEULE=1 ;;
      *) echo "usage : scripts/gardes.sh [--strict] [--chaine]" >&2; exit 2 ;;
    esac
  done
  FAILED=()
  SAUTES=()
  ok()   { printf '  \033[32m✓\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; }
  bad()  { printf '  \033[31m✗\033[0m %s\033[2m%s\033[0m\n' "$1" "$2"; FAILED+=("$1"); }
  saute() { # saute <libellé> <raison>
    if [ "$STRICT" = 1 ]; then
      bad "$1" " (sauté : $2)"
    else
      printf '  \033[33m~\033[0m %s\033[2m (sauté : %s)\033[0m\n' "$1" "$2"
      SAUTES+=("$1 ($2)")
    fi
  }
  run() { # run <libellé> <répertoire> <commande...>
    local label="$1" dir="$2" sortie code; shift 2
    sortie="$(mktemp)"
    (cd "$dir" && "$@") >"$sortie" 2>&1
    code=$?
    if [ "$code" = 0 ]; then
      ok "$label" ""
    elif [ "$code" = 77 ]; then
      saute "$label" "$(tail -1 "$sortie")"
    else
      bad "$label" ""
      tail -25 "$sortie" | sed 's/^/      /'
    fi
    rm -f "$sortie"
  }
  if [ "$GARDES_CHAINE_SEULE" = 1 ]; then titre="Gardes de la chaîne de publication"; else titre="Gardes"; fi
  printf '\n\033[1;36m▸ %s\033[0m\n' "$titre"
  gardes
  if [ ${#FAILED[@]} -ne 0 ]; then
    printf '\033[1;31m✗ %d garde(s) en échec :\033[0m\n' "${#FAILED[@]}"
    printf '  - %s\n' "${FAILED[@]}"
    exit 1
  fi
  if [ ${#SAUTES[@]} -ne 0 ]; then
    printf '\033[1;33m~ vert, mais %d garde(s) SAUTÉE(S) :\033[0m\n' "${#SAUTES[@]}"
    printf '  - %s\n' "${SAUTES[@]}"
    exit 0
  fi
  printf '\033[1;32m✓ Toutes les gardes sont vertes.\033[0m\n'
fi
