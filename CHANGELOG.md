# Journal des modifications

Toutes les modifications notables d'Avash sont consignées dans ce fichier.

Le format s'inspire de [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/),
et le projet suit le [versionnage sémantique](https://semver.org/lang/fr/).

## [Non publié]

## [0.20.0] - 2026-12-08

Avash 0.20.0, gestionnaire de connexions au cœur
en Rust et à l'interface légère (Tauri 2, front TypeScript) pour Linux, Windows
et macOS.

- **SSH** : terminal xterm.js en onglets, `~/.ssh/config` lu et écrit tel quel,
  `ProxyJump` en chaîne, agent, génération et déploiement de clés, barre d'état
  qui affiche la clé d'hôte et les algorithmes réellement négociés.
- **RDP** (IronRDP) : bureaux Windows, xrdp et GNOME Remote Desktop,
  redimensionnement natif, presse-papiers et fichiers dans les deux sens,
  dossier local servi comme lecteur, son du distant ; serveurs sans NLA, aux
  suites TLS anciennes ou en sécurité RDP standard joignables sur accord exprès.
- **VNC** : ZRLE, clavier en keysyms, presse-papiers, VeNCrypt quand le serveur
  l'offre, certificat épinglé au premier contact.
- **SFTP**, **console série** et **tunnels** `-L`, `-R`, `-D` avec leur état.
- **Organisation** : dossiers, étiquettes, recherche, palette de commandes,
  snippets, santé des hôtes, enregistrement asciicast, journal des commandes,
  journal des sessions chiffré et documents générés (procédure, compte rendu,
  audit).
- **Import** des sessions PuTTY et MobaXterm, bureaux RDP compris.
- **Sécurité** : secrets dans le trousseau du système, clés d'hôte vérifiées en
  SSH, RDP et VNC avant tout identifiant, aucune télémétrie, binaires signés
  pour la mise à jour intégrée, attestation de provenance et SBOM.
- **Traçabilité**, deux choix à connaître : le journal des sessions est
  toujours actif et garde les frappes, mots de passe tapés compris (chiffré au
  repos) ; la procédure générée inclut par défaut les mots de passe en clair,
  pour se rejouer telle quelle (case décochable, confirmée à chaque
  génération).

[Non publié]: https://github.com/AdrienAvalon/avash/compare/v0.20.0...HEAD
[0.20.0]: https://github.com/AdrienAvalon/avash/releases/tag/v0.20.0
