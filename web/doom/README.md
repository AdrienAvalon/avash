# Moteur et données embarqués

Deux fichiers produits, suivis par git, que la compilation d'Avash ne
reconstruit pas :

| Fichier | Origine | Licence |
|---|---|---|
| `moteur.js` | [doomgeneric](https://github.com/ozkl/doomgeneric) (commit `e257a09`), source de Doom publiée par id Software, plus `scripts/doom/plateforme.c` | GPL-2.0-or-later, texte dans [LICENCE-moteur-GPL-2.txt](LICENCE-moteur-GPL-2.txt) |
| `doom.wad` | [Freedoom](https://freedoom.github.io/) 0.13.0, phase 1, allégé (premier épisode, sons et musiques vidés) | BSD-3-Clause, texte dans [LICENCE-freedoom-BSD.txt](LICENCE-freedoom-BSD.txt), auteurs dans [CREDITS-freedoom.txt](CREDITS-freedoom.txt) |

Aucune donnée du jeu d'origine n'est embarquée : Freedoom est un jeu de
données libre, écrit pour ce moteur.

## Reconstruire

    scripts/doom/construire.sh

Le script épingle le commit du moteur et l'empreinte SHA-256 de l'archive
Freedoom, applique la plate-forme d'Avash et l'allègement des données, puis
réécrit ce dossier. Deux passages donnent les mêmes octets. Besoins :
emscripten, git, curl, unzip, python3.

## Pourquoi du JavaScript et pas du WebAssembly

La politique de sécurité de la page (`script-src 'self'`) refuse la
compilation de WebAssembly, et on ne l'assouplit pas pour cela : le moteur est
traduit en JavaScript pur (`-sWASM=0`, sans `eval` ni `new Function`). Il
tourne dans un worker, sans accès à la page ni au cœur d'Avash, sans réseau et
sans fichiers : son disque est en mémoire et disparaît avec l'onglet.
