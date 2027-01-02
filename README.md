# Soundboard

Une soundboard pour Windows qui envoie tes sons dans Discord (et dans n'importe quelle app vocale) avec des raccourcis clavier.

L'app joue chaque son à deux endroits en même temps : dans ton casque, pour que tu l'entendes, et dans un micro virtuel gratuit ([VB-Audio Virtual Cable](https://vb-audio.com/Cable/)) que Discord utilise comme micro. Ta vraie voix est mélangée avec les sons, donc tes amis entendent les deux.

![La fenêtre de la soundboard : tes sons en tuiles, rangés par onglet](docs/fenetre.png)

## Installation

1. Télécharge l'installeur sur la [page de téléchargement](https://seboulo.github.io/soundboard/) (ou `Soundboard_x.y.z_x64-setup.exe` sur la [page Releases](https://github.com/Seboulo/soundboard/releases/latest)) et lance-le. Sur Android, la page Releases propose `Soundboard.apk` (voir « Téléphone » plus bas).
   Windows peut afficher « Windows a protégé votre ordinateur » (l'app n'est pas signée) : clique sur **Informations complémentaires** puis **Exécuter quand même**.
2. Au premier lancement, l'assistant te guide :
   - « Tout préparer » installe VB-Cable (de VB-Audio Software, donationware) et règle ton micro pour Discord ; s'il faut redémarrer, l'app se rouvre toute seule et finit ;
   - choix de ton casque et de ton micro ;
   - réglage de Discord ;
   - une vérification à la fin, qui dit ce qui reste à régler.

### Réglages Discord

Dans **Paramètres utilisateur → Voix et vidéo** :

- **Périphérique d'entrée** : `CABLE Output (VB-Audio Virtual Cable)`
- **Suppression du bruit (Krisp)** et **annulation de l'écho** : désactivées, sinon une partie des sons est filtrée
- En **Détection de la voix** : décoche « Déterminer automatiquement la sensibilité » et mets le curseur presque à gauche

Les bruits de clavier, de souris et de fond sont filtrés par l'app elle-même, sur ton micro uniquement (réglages « Réduire les bruits de ton micro » et « Couper ton micro quand tu ne parles pas »).

## Utilisation

- **Ajouter des sons** : glisse des fichiers MP3, WAV, OGG, FLAC ou M4A dans la fenêtre, ou clique sur « Ajouter des sons ». Les fichiers sont copiés dans le dossier de l'app.
- **Chercher en ligne** : bouton « En ligne » (globe) pour trouver des sons sur **MyInstants** (mèmes, répliques) ou **Freesound** (bruitages, ambiances), les écouter et les ajouter en un clic. Freesound demande une clé gratuite à coller dans les réglages ([demande de clé](https://freesound.org/apiv2/apply)).
- **Jouer / arrêter** : clic sur une tuile ou son raccourci global (marche même quand Discord ou un jeu est au premier plan). Re-cliquer (ou re-appuyer) arrête le son. Une barre montre la progression. Le volume des écoutes de la recherche en ligne se règle dans sa fenêtre.
- **Menu d'un son** : clic droit sur une tuile (ou « ⋯ » au survol) pour régler son volume en direct, le mettre en favori, le partager à un pote, lui donner un raccourci, le ranger dans un onglet ou le supprimer.
- **Modifier** : ✎ au survol d'une tuile (ou « Modifier… » dans son menu) ouvre sa fiche : nom, emoji, raccourci, couleur, effets et **découpe** (glisse les poignées sur la forme d'onde pour couper le début et la fin, « ✂ Enlever un passage » pour retirer un morceau au milieu). « Enregistrer » garde tes changements, « Annuler » les oublie.
- **Plusieurs sons d'un coup** : Ctrl + clic pour en sélectionner plusieurs, puis favori, couleur, volume, export ou suppression en une fois.
- **Onglets** : « + Onglet » à la suite des onglets, puis range-y tes sons (« Ranger dans… » dans le menu du son, ou champ « Onglet » de sa fiche). Clic droit sur un onglet pour changer son nom, son emoji et sa couleur, ou le supprimer. Réglages → Général peut les ranger dans une barre à gauche.
- **Boucle** : coche « Jouer en boucle » sur un son (musique d'ambiance…) ; re-clique pour l'arrêter.
- **🎲 Au hasard** : joue un son au hasard de l'onglet affiché (un raccourci peut aussi être réglé).
- **Packs** : « 📦 Exporter » enregistre les sons de l'onglet (ou tous) dans un .zip à envoyer à tes potes ; « 📥 Importer un pack » les ajoute chez eux, sans doublons.
- **Affichage** : réglages → Affichage : six thèmes, couleur, image de fond, taille du texte, forme des cartes et disposition. Plusieurs affichages enregistrés, à changer en un clic.
- **Favoris** : ☆ au survol d'une tuile pour l'épingler en haut.
- **Récents**, **Les plus joués**, **Favoris**, **Avec raccourci** : les premiers onglets.
- **Taille** : curseur en haut à droite de la grille pour agrandir ou réduire les tuiles ; le bouton liste à côté de la grille les affiche en lignes.
- **Statistiques** : bouton graphique en haut. Il montre tes sons les plus joués et ceux que tu n'as jamais joués ; « Faire le tri » te laisse en cocher plusieurs et les supprimer d'un coup (avec « Annuler » juste après).
- **Ajouter par lien** : copie un lien YouTube, Instagram (reel), TikTok, X, Spotify ou un lien direct vers un son (.mp3, .wav…) puis Ctrl+V dans la fenêtre, ou colle-le dans « En ligne ». Une barre montre l'avancement, ✕ annule. Pour les vidéos, l'app télécharge [yt-dlp](https://github.com/yt-dlp/yt-dlp) la première fois (empreinte vérifiée). Respecte les droits des auteurs des vidéos.
- **Ne jamais être coupé** : option d'un son (musique de fond) pour qu'il continue quand un autre démarre.
- **🖼️ Images de memes** : chaque son reçoit un emoji choisi d'après son nom. Avec une clé GIPHY gratuite (réglages → Général), il reçoit aussi un GIF trouvé avec son nom (s'il lui ressemble vraiment) : fixe sur le pad, animé pendant le son. Un son ajouté par lien prend l'image de la vidéo. « Écouter les paroles des sons » (éteint au départ, 190 Mo) aide quand le nom ne suffit pas. Dans la fiche du son, « Chercher un GIF » en choisit un autre, ou « Image du PC… » ; clic droit → « Changer d'image… » en propose neuf d'un coup.
- **📱 Téléphone** : coche l'option dans les réglages, enregistre et scanne le QR code (téléphone sur le même Wi-Fi). En haut de la page, choisis où jouer les sons : sur le PC (Discord) ou sur le haut-parleur du téléphone. Sur Android, cette page propose aussi l'appli (`android/`), qui garde les sons dans le téléphone et les joue même sans le PC. Un appui long sur un son l'y découpe et règle son volume et ses effets. L'onglet « Extraits » y ajoute « Mes extraits » et les derniers envoyés ou reçus, à regarder en plein écran. Dans un salon, l'avion en papier envoie une photo ou une vidéo du téléphone à un pote. Autorise l'app sur les « réseaux privés » quand Windows le demande.
- **Réorganiser** : glisse une tuile sur une autre (ordre « Mon ordre »).
- **Tout arrêter** : bouton « Stop » ou touche **Pause** par défaut.
- **⏪ Rejouer les 30 dernières secondes** : « ⋯ » ou un raccourci (réglages → Raccourcis) crée un son de ce qui vient de se dire : ta voix, tes sons et la voix de tes potes dans Discord (Windows 10 de mai 2020 ou plus récent). Rien n'est enregistré sur le disque tant que tu ne le demandes pas.
- **🎙️ Enregistrer au micro** : « ⋯ » → enregistre ta voix (une minute au plus), puis découpe-la.
- **🗣️ Texte → voix** : « ⋯ » → une voix de Windows lit ta phrase, tout de suite dans Discord ou en pad.
- **🔗 Packs partagés par lien** : ouvre un onglet puis « ⋯ » → « Partager cet onglet par lien » : l'app range le pack dans ton OneDrive, Dropbox ou Google Drive et le tient à jour. Partage ce fichier (« Tout le monde ayant le lien ») ; tes potes font « ⋯ » → « Suivre le pack d'un pote » et reçoivent tes nouveaux sons tout seuls.
- **👥 Salon entre potes** : réglages → Potes, même code pour tout le monde. « Copier l'invitation » donne un message avec le lien de l'appli et le code : ton pote l'installe, colle le message dans l'appli (Ctrl + V) et rejoint le salon. Le bouton « 👥 » en haut choisit chez qui tes sons sont joués : chez un pote, ils partent dans Discord par son micro.
- **🎬 Extrait sur l'écran d'un pote** : « ⋯ » → « Envoyer un extrait » (ou depuis « 👥 ») : une image, un GIF ou une vidéo (fichier, lien YouTube/TikTok… ou GIF GIPHY ; 14 Mo, 30 s au plus, avec des passages à enlever au milieu si tu veux), avec un de tes sons si tu veux, s'affiche sur l'écran du pote, à la place et à la taille qu'il a choisies, sans le sortir de son jeu. Chacun choisit dans Réglages → Potes : me demander, afficher direct ou refuser. « Tout arrêter » ferme l'extrait. Ne se voit pas par-dessus un jeu en plein écran exclusif (plein écran fenêtré : oui).
- **Baisser les sons quand un pote parle** (réglages → Sons, désactivé par défaut) : tes sons se font discrets le temps qu'il parle.

![Le menu d'un son, au clic droit sur une tuile](docs/menu-d-un-son.png)

Dans les réglages :

- **Couper ton micro** : bouton « 🎙 Micro » en haut ou raccourci dédié ; les sons passent toujours.
- **Indicateur du micro** : montre ton niveau et la détection de voix pour régler le seuil.
- **Effet sur ta voix** : robot, aiguë, grave ou écho.
- **Égaliser le volume** (activé par défaut) : les sons trop forts ou trop faibles sont ramenés à un niveau commun.
- **Lancer au démarrage de Windows** : l'app démarre discrètement près de l'horloge.
- **Fermer la fenêtre garde l'app près de l'horloge** : les raccourcis restent actifs. Clic sur l'icône pour rouvrir, clic droit → « Quitter » pour fermer vraiment.

Pour mettre à jour : un bandeau apparaît quand une nouvelle version sort. Clique sur « Mettre à jour », l'app télécharge la version et redémarre toute seule (sons et réglages conservés). Au redémarrage, une petite fenêtre « Quoi de neuf » montre ce qui a changé ; tu la retrouves dans Réglages → Général.

Astuce raccourcis : le pavé numérique ou F13–F24 évitent les conflits avec les jeux. Les raccourcis de la fenêtre (Ctrl+F, Ctrl+O, F2…) sont listés dans Réglages → Raccourcis.

Config et sons sont stockés dans `%APPDATA%\com.sebastien.soundboard\`.

## Désinstallation

**Paramètres Windows → Applications → Applications installées → Soundboard → Désinstaller.** Pour effacer aussi tes sons et réglages, supprime ensuite le dossier `%APPDATA%\com.sebastien.soundboard\`.

*Uninstall: Windows Settings → Apps → Installed apps → Soundboard → Uninstall. To also remove sounds and settings, delete `%APPDATA%\com.sebastien.soundboard\`.*

## Développement

Prérequis : [Rust](https://rustup.rs), Node.js 22, et sous Windows les outils de build C++ de Visual Studio.

```sh
npm install
npm run dev     # lance l'app en mode développement
npm run build   # crée l'installeur dans src-tauri/target/release/bundle/nsis/
```

Structure :

- `src-tauri/src/audio.rs` : moteur audio (casque + câble virtuel + mixage du micro), dans un thread dédié
- `src-tauri/src/lib.rs` : commandes appelées par l'interface, raccourcis globaux, assistant
- `src-tauri/src/config.rs` : sauvegarde de la config (JSON)
- `src-tauri/src/analysis.rs` : durée, niveau et forme d'onde des sons
- `src-tauri/src/online.rs` : recherche et téléchargement sur myinstants.com
- `ui/` : interface (HTML/CSS/JS sans framework)

### Publier une version

Le workflow `.github/workflows/release.yml` compile l'installeur Windows à chaque push. Pour publier une release téléchargeable, monte la version dans `tauri.conf.json`, `Cargo.toml` et `package.json`, puis :

```sh
git commit -m "Version x.y.z [release]"
git push origin main
```

(Pousser un tag `vX.Y.Z` marche aussi.)

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

Team roles:

- Committers and reviewers: [Seboulo](https://github.com/Seboulo)
- Approvers: [Seboulo](https://github.com/Seboulo)

Every release is built by GitHub Actions from this repository, and each signing request is approved manually.

## Privacy policy

This program does not collect or send personal data. It only contacts the services listed below.

At startup, the app asks the GitHub API for the latest release number, to show a notice when an update exists. Nothing about the user is sent.

Only when the user acts:

- Searching MyInstants or Freesound: the search words are sent to those sites.
- Adding a sound from a YouTube link: yt-dlp is downloaded from its official GitHub releases on first use, then contacts YouTube.
- Phone control, when enabled: a page served on the local network only, protected by a secret code.
- Friends room, when a room code is set: short messages (a random app id, the chosen nickname, which sound to play) and, when a friend lacks a sound, the sound file itself go through the public relay ntfy.sh, on a channel named after a hash of the code. ntfy.sh keeps attachments for 3 hours at most.
- Following a friend's pack: the app downloads the link the user pasted (every 2 hours and at startup).
- "Replay the last 30 seconds" and auto ducking listen to Discord's audio output in memory only; nothing is written to disk unless the user asks for a replay.

No account, analytics or telemetry. Settings and sounds stay on the user's computer.

## License

[MIT](LICENSE)
