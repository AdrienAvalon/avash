# Argumentaire de sécurité

> **In English, in short.** This assurance case explains why Avash meets its
> security requirements: the threat model, the trust boundaries, the secure
> design principles applied, and how common weaknesses are countered and
> verified. Details live in [SECURITY.md](../SECURITY.md).

Ce document relie les exigences de sécurité d'Avash aux mesures qui les
tiennent et aux contrôles qui le vérifient. Le détail de chaque protection est
dans [SECURITY.md](../SECURITY.md) ; ce document n'en est que la synthèse.

## 1. Exigences

Ce qu'Avash garantit, et contre qui, est décrit dans le
[modèle de menace](../SECURITY.md#modèle-de-menace) :

- quelqu'un sur le chemin réseau ne peut ni lire la session ni se faire passer
  pour le serveur sans que la connexion soit refusée ;
- un serveur malveillant ou défaillant n'obtient qu'une session qui se ferme,
  et n'écrit rien hors de ce que l'utilisateur lui a confié ;
- un autre compte de la machine ne lit ni les secrets ni les fichiers d'état ;
- quelqu'un qui lit ou modifie le disque sans la clé du journal ne lit pas les
  sessions enregistrées, et une modification se voit ;
- un fichier `~/.ssh/config` fourni par un tiers ne peut pas injecter de
  directive.

Le même modèle dit ce qui est hors de portée : un attaquant qui contrôle déjà
le compte ou la machine, le trousseau du système lui-même, l'accès physique à
une session ouverte.

## 2. Frontières de confiance

| Frontière | Ce qui la traverse | Comment elle est tenue |
|---|---|---|
| Réseau, vers Avash | réponses des serveurs SSH, RDP, VNC, SFTP | identité du serveur vérifiée au premier contact puis à chaque connexion, refus au changement ; canal chiffré ; toute réponse traitée comme entrée non fiable (tailles bornées, décodeurs exercés par fuzzing) |
| Page de l'interface, vers le cœur natif | appels de commandes | seules les commandes enregistrées et les permissions déclarées sont accessibles ; politique de contenu `default-src 'self'` ; les consentements qui prêtent l'agent, reçoivent des fichiers, oublient une clé d'hôte ou acceptent un canal faible se donnent dans des boîtes natives que la page ne peut pas accepter ; « sans NLA » et « TLS hérité » se demandent encore dans la page |
| Cœur, vers le processus de bureau distant | ordres et identifiants | processus séparé, sans accès au trousseau ; canal local avec jeton à usage unique et contrôle d'origine ; mot de passe par l'entrée standard |
| Avash, vers un shell de l'ordinateur | l'identifiant d'un shell de la liste du cœur, puis ce que l'on tape | accord dans une boîte native, une fois par lancement ; la page ne désigne ni programme ni argument ; shell lancé par son chemin absolu, sans les variables d'Avash ni descripteur hérité ; le shell livré sous Windows ne lit aucun fichier de démarrage et n'écrit pas d'historique ([terminal local](../SECURITY.md#le-terminal-local--un-shell-du-poste-choisi-dans-la-liste-du-cœur)) |
| Avash, vers le disque et les autres comptes | état, clés, journaux | fichiers en 0600 dans un dossier en 0700, créations exclusives, écritures atomiques ; journal des sessions chiffré (AES-256-GCM) et chaîné |
| Sources, vers les binaires publiés | code et dépendances | versions épinglées et auditées ; construction sans secret ; signature dans un job séparé soumis à approbation ; attestations de provenance vérifiables ([chaîne d'approvisionnement](../SECURITY.md#chaîne-dapprovisionnement)) |

## 3. Principes de conception appliqués

- **Refus par défaut.** Une clé d'hôte changée bloque la connexion. NLA est
  exigé en RDP. Le VNC en clair, la sécurité RDP standard et les suites TLS
  héritées sont refusés, sauf accord explicite donné pour un serveur précis.
- **Moindre privilège.** La page n'accède qu'aux commandes déclarées ; le
  processus de bureau distant ne détient pas le trousseau ; les jobs de CI
  lisent seulement, et seul le job de publication écrit.
- **Médiation complète.** L'empreinte du serveur est revérifiée à chaque
  connexion ; chaque prêt d'agent SSH, réception de fichiers, VNC en clair ou
  sécurité RDP standard passe par une décision prise côté natif.
- **Séparation des privilèges.** La publication exige une approbation ; la clé
  de signature des mises à jour n'est lue que par la commande qui signe.
- **Économie de mécanisme.** La cryptographie vient de bibliothèques éprouvées
  (russh, rustls, RustCrypto). Deux exceptions, imposées par d'anciens
  protocoles : le RC4 de la sécurité RDP standard, refusée par défaut, et le DES
  de l'authentification VNC classique, dans la copie portée de `vnc-rs`.
- **Conception ouverte.** Le code est public ; aucune protection ne repose sur
  le secret de sa conception.
- **Acceptabilité.** Chaque boîte de consentement dit ce qui circule, ce que le
  serveur pourra faire, et recommande la voie sûre.

## 4. Faiblesses courantes et parades

| Faiblesse | Parade | Vérification |
|---|---|---|
| Corruption mémoire (CWE-787, CWE-125) | code en Rust ; décodeurs des bureaux distants isolés dans un processus séparé | cibles de fuzzing compilées à chaque pull request, jouées sur `main` et avant chaque publication |
| Injection de commande ou de directive (CWE-78, CWE-77) | le parseur de `~/.ssh/config` refuse toute injection ; aucun transfert ne passe un chemin par le shell de la cible ; la copie directe d'un hôte à l'autre lance `scp` chez la source et « Aller ici dans le terminal » y tape un `cd`, chemins cités et sans caractère de contrôle | tests unitaires et fuzzing |
| Programme cherché au mauvais endroit (CWE-426, CWE-427) | le processus de bureau distant et les shells du terminal local sont lancés par leur chemin absolu, jamais cherchés dans `PATH` ni dans le dossier courant ; le shell livré sous Windows retire de son `PATH` les entrées vides ou relatives | tests unitaires ; essais sur le binaire du shell, rejoués sous Windows sur le binaire optimisé |
| Traversée de chemin (CWE-22) | noms de fichiers distants revalidés composant par composant ; écritures relatives à un descripteur ouvert | tests unitaires |
| Consommation de ressources sans limite (CWE-400, CWE-770) | tailles, nombres et durées bornés pour tout ce qui vient du réseau | tests unitaires et fuzzing |
| Usurpation du serveur (CWE-295) | épinglage SSH, RDP et VNC, refus au changement | tests unitaires et suite bout en bout |
| Exposition de secrets (CWE-200, CWE-214, CWE-532) | trousseau du système, entrée standard, journal chiffré, masquage des secrets affichés | tests unitaires ; gitleaks sur tout l'historique |
| Course entre contrôle et usage (CWE-367) | créations exclusives, descripteurs ouverts une fois, écritures atomiques | tests unitaires |
| Script injecté dans l'interface (CWE-79) | politique de contenu stricte ; seul le code embarqué s'exécute | CodeQL, tests du front |
| Abaissement de protocole (CWE-757) | aucun repli silencieux ; mode dégradé sur accord explicite seulement | tests unitaires et de conformité |
| Dépendance vulnérable (CWE-1395) | cargo-audit, cargo-deny, npm audit ; mises à jour proposées par Dependabot | CI à chaque pull request et à chaque publication |

## 5. Vérification continue

Chaque pull request passe par la porte `./check.sh` et la CI : Clippy au
niveau pédant, CodeQL et Semgrep (Rust et TypeScript), compilation des cibles de fuzzing, suites bout
en bout sur Linux, Windows et macOS, serveurs de conformité, recherche de
secrets. Le détail est dans [docs/qualite.md](qualite.md).

## 6. Limites

Les limites du modèle sont listées dans
[SECURITY.md](../SECURITY.md#modèle-de-menace), section « Hors du modèle ».
Aucune revue indépendante de chaque dépendance n'est faite.
