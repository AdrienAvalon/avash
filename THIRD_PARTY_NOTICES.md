# Composants tiers

Avash est distribué sous licence [AGPL-3.0-or-later](LICENSE). Les composants
tiers dont une copie figure dans ce dépôt gardent leur propre licence ; ce
fichier les recense et renvoie à leurs textes. Les avis de licence de toutes
les dépendances livrées (crates.io et npm, ainsi que les composants
ci-dessous) sont réunis dans [THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES),
généré par `scripts/avis-licences.py` et installé avec chaque binaire et
chaque paquet. La licence de chaque fichier du dépôt est aussi déclarée, au
format [REUSE](https://reuse.software), dans [REUSE.toml](REUSE.toml), avec
les textes des licences dans [LICENSES/](LICENSES).

| Composant | Emplacement | Licence | Textes et attributions |
|---|---|---|---|
| IronRDP (`ironrdp-connector`, `ironrdp-dvc`, `ironrdp-graphics`, `ironrdp-pdu`, `ironrdp-rdpdr`, `ironrdp-session`, `ironrdp-svc`), copies modifiées | `rdp-sidecar/vendor/` | MIT ou Apache-2.0 | `LICENSE-MIT` et `LICENSE-APACHE` de chaque paquet ; modifications décrites dans [rdp-sidecar/vendor/README.md](rdp-sidecar/vendor/README.md) |
| vnc-rs, copie modifiée | `rdp-sidecar/vendor/vnc-rs/` | MIT ou Apache-2.0 | [LICENSE-MIT](rdp-sidecar/vendor/vnc-rs/LICENSE-MIT), [LICENSE-APACHE](rdp-sidecar/vendor/vnc-rs/LICENSE-APACHE) |
| ironrdp-server, copie modifiée | `test-rdp-server/vendor/` | MIT ou Apache-2.0 | [LICENSE-MIT](test-rdp-server/vendor/ironrdp-server/LICENSE-MIT), [LICENSE-APACHE](test-rdp-server/vendor/ironrdp-server/LICENSE-APACHE) ; modifications décrites dans [test-rdp-server/vendor/README.md](test-rdp-server/vendor/README.md) |
| MesloLGS Nerd Font Mono (Nerd Fonts 3.5.1), sous-ensembles WOFF2, et jeux de glyphes associés | `web/public/fonts/` | Apache-2.0, et licences des jeux de glyphes (MIT, SIL OFL 1.1, Unlicense, Font Awesome Free) | [web/public/fonts/THIRD-PARTY-NOTICES.md](web/public/fonts/THIRD-PARTY-NOTICES.md) |
| Space Grotesk | `web/public/fonts/space-grotesk-600.woff2` | SIL OFL 1.1 | [SPACE-GROTESK-OFL.txt](web/public/fonts/licenses/SPACE-GROTESK-OFL.txt) |
| doomgeneric, version compilée en JavaScript | `web/doom/moteur.js` | GPL-2.0-or-later | [LICENCE-moteur-GPL-2.txt](web/doom/LICENCE-moteur-GPL-2.txt) ; sources et provenance dans [web/doom/README.md](web/doom/README.md) |
| Freedoom | `web/doom/doom.wad` | BSD-3-Clause | [LICENCE-freedoom-BSD.txt](web/doom/LICENCE-freedoom-BSD.txt), [CREDITS-freedoom.txt](web/doom/CREDITS-freedoom.txt) |
