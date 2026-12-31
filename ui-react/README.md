# Prototype React (Tauri 2 + React + TypeScript)

Nouvelle interface de la soundboard, posée sur le **même moteur Rust** (`src-tauri/`).
L'ancienne interface (`ui/`) ne bouge pas et reste celle des versions publiées.

Le prototype a son propre nom (« Soundboard React ») et son propre dossier de
données (`com.sebastien.soundboard.react`) : il ne touche ni aux sons ni aux
réglages de l'appli installée.

Ce qu'il fait : une fenêtre, trois emplacements de son, un raccourci global par
son, le choix des sorties (casque et Discord), « Tout arrêter ».

## Lancer

```sh
npm ci && npm --prefix ui-react ci
npm run react:dev     # fenêtre avec rechargement à chaud
npm run react:build   # installeur dans src-tauri/target/release/bundle/nsis
```

Sans outils sur le PC : l'action GitHub « Prototype React » construit
l'installeur à chaque push (artefact `soundboard-prototype-react`).

## Test sans l'appli

```sh
npm --prefix ui-react run build && node tests/react-proto.js
```

## Fichiers

- `src/engine.ts` : appels typés aux commandes Rust existantes (aucune commande nouvelle).
- `src/hotkey.ts` : format des raccourcis, mêmes règles que `ui/app.js`.
- `src/components/` : `Pad`, `OutputPicker`.
- `../src-tauri/tauri.react.conf.json` : ce qui change par rapport à `tauri.conf.json`.
