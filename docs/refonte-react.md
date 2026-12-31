# Refaire l'interface en React + TypeScript

## 1. Avec quoi l'appli actuelle est faite

- **Déjà Tauri 2 avec un moteur Rust** (`src-tauri/`, ~25 000 lignes) : son (rodio/cpal), micro (DeepFilterNet 3, RNNoise, porte, VoiceLeveler, limiteur), raccourcis globaux, VB-Cable, Discord, YouTube/Instagram (yt-dlp), téléphone, salon entre potes, mises à jour.
- **Interface en HTML/CSS/JavaScript sans framework** (`ui/`) : `index.html` + `app.js` (7 100 lignes, un seul fichier) + `style.css`, plus `clip.html/clip.js` (fenêtre des extraits) et `phone.html` (page du téléphone, servie par le Rust).
- L'interface parle au moteur par ~130 commandes Tauri (`invoke`) et une quinzaine d'événements (`playing`, `snapshot`…).

**Ce qu'on réutilise :** tout le moteur Rust tel quel, les 130 commandes, la config et les sons des gens (même format), l'installeur, les mises à jour, l'appli Android et `phone.html`.
**Ce qu'on refait :** seulement `ui/` (et `clip.html`), en React + TypeScript. Ce n'est donc pas une réécriture de l'appli, c'est un changement d'interface.

## 2. Fonctions à garder

- **Sons** : grille, onglets, favoris, récents, recherche, tri, liste/grille, couleurs/emoji/image, boucle, garder en jouant, musique de fond, corbeille, faire le tri, sons introuvables.
- **Éditeur** : onde, découpe, passages enlevés, effets, volume, raccourci, mot magique, son programmé.
- **Ajouter** : fichiers et glisser-déposer, lien (YouTube, Instagram, TikTok, X, Spotify) avec barre et annulation, MyInstants/Freesound, voix de synthèse, enregistrement du micro, packs .zip.
- **Micro et Discord** : chaîne micro complète, calibration, test de voix, couper le micro, effets de voix, VB-Cable (installer, 48 kHz, bip test), « Régler Discord pour moi », mesure du délai.
- **Raccourcis** : par son et actions (tout arrêter, micro, hasard, rejouer 30 s, bip), laisser les touches au jeu.
- **Entre potes** : salon, partager un son, packs partagés, volume par pote, Envoyer un extrait (image, GIF, vidéo), son d'arrivée.
- **Extras** : rejouer 30 s, partage d'une appli, mode surprise, ne pas déranger.
- **Téléphone** : télécommande, appli Android, ajout depuis le téléphone.
- **Appli** : assistant de premier lancement, icône près de l'horloge, lancer avec Windows, mise à jour en un clic, Quoi de neuf, sauvegarde/restauration, rapport de diagnostic, zoom, thème clair/sombre.

## 3. Plan en petites étapes

Chaque étape est une PR qui se teste seule. L'ancienne interface reste celle des versions publiées jusqu'à l'étape 9.

0. **Prototype** (fait) : une fenêtre, trois sons, raccourci global, sortie audio. Appli à part (« Soundboard React »), données à part.
1. **Socle** : types TypeScript de toutes les commandes, état partagé, thème « Signal » (Nuit/Jour), test automatique en CI.
2. **Écran principal** : barre de recherche/actions, onglets, grille et liste, dock du bas (en cours, Tout arrêter, micro, volume).
3. **Fiche d'un son** : onde, découpe, effets, raccourci, Annuler/Enregistrer.
4. **Ajouter** : fichiers, glisser-déposer, liens avec progression, recherche en ligne, voix, enregistrement.
5. **Réglages** : sons, micro, raccourcis, potes et salon, téléphone, général.
6. **Premier lancement et Discord** : assistant, VB-Cable, « Discord n'entend rien · Réparer ».
7. **Envoyer un extrait** et la fenêtre des extraits.
8. **Le reste** : salon, partage d'une appli, rejouer, son programmé, mot magique, surprise, Quoi de neuf.
9. **Bascule** : l'appli normale charge `ui-react/` (même nom, mêmes données : chacun garde ses sons). `ui/` reste dans le dépôt une version de plus en secours, puis on l'enlève.

Le Rust ne change que si une écran en a besoin (par ex. découper `lib.rs`, 4 300 lignes, en modules au passage).
