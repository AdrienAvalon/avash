# Gouvernance

> **In English, in short.** Avash has a single project lead, who makes the
> final decision after public discussion in issues and pull requests. The roles,
> the decision rules and the current continuity limits are described below.

## Modèle

Avash est un projet à responsable unique. Le responsable tranche, après
discussion publique dans les issues et les pull requests. Quand des exigences
s'opposent, l'ordre est celui de la [feuille de route](docs/feuille-de-route.md) :
sûreté, puis justesse, puis vitesse.

## Rôles

| Rôle | Qui | Responsabilités |
|---|---|---|
| Responsable | le propriétaire du dépôt GitHub | accepter ou refuser les pull requests ; publier les versions, les rendre publiques après l'essai et approuver l'environnement `release` ; traiter les signalements de vulnérabilité ([SECURITY.md](SECURITY.md)) ; gérer les accès et les secrets de publication ; tenir la feuille de route |
| Contributeur | toute personne qui propose une pull request | suivre [CONTRIBUTING.md](CONTRIBUTING.md) (porte `./check.sh`, test vu échouer, règles de sécurité) et le [code de conduite](CODE_OF_CONDUCT.md) |
| Utilisateur | toute personne qui utilise Avash | signaler bogues et idées dans les issues, les vulnérabilités en privé |

## Accès aux ressources sensibles

| Ressource | Qui y a accès |
|---|---|
| Administration du dépôt GitHub | le responsable, seul |
| Environnement `release` (approbation, clé de signature des mises à jour) | le responsable, seul |
| Avis de sécurité privés | le responsable, seul |

Un accès s'accorde au niveau le plus bas qui suffit, et seulement à une
personne dont les contributions ont déjà été acceptées.

## Décisions

- Un changement entre dans `main` quand la CI est verte sur les trois
  plateformes et que le responsable l'accepte.
- Un changement qui affaiblit une garantie de [SECURITY.md](SECURITY.md) se
  discute dans sa pull request, et la raison s'écrit dans SECURITY.md.
- Un désaccord se discute dans l'issue ou la pull request ; le responsable
  tranche et dit pourquoi.

## Devenir responsable

Une personne dont les contributions sont régulières et acceptées peut se voir
proposer les droits d'écriture, puis de publication. Ce document est alors mis
à jour.

## Continuité

À ce jour, une seule personne détient les droits d'administration du dépôt et
la clé de signature des mises à jour. Si elle cessait de maintenir le projet,
la licence AGPL permettrait à quiconque de le poursuivre sous un autre nom,
mais les installations existantes ne recevraient plus de mise à jour
automatique. Confier ces accès à une seconde personne est un objectif de la
[feuille de route](docs/feuille-de-route.md).
