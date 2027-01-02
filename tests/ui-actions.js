// Essaie les gestes de l'interface avec un faux Tauri qui garde un état (sons,
// onglets, réglages) : volume du menu, sélection, barre « En cours », raccourci
// repris, recherche dans les réglages, onglets, liens en nombre, sons des potes,
// « Quoi de neuf » après une mise à jour, tri des sons jamais joués, vérification
// à la fin de l'assistant, liste des raccourcis de la fenêtre, premier lancement
// (VB-Cable repéré seul, test du micro), invitation au salon, recherche à
// plusieurs mots, délai mesuré, jeu en administrateur, son relancé après une veille,
// avancement d'une mise à jour, téléphone sur un Wi-Fi public, partage d'une appli
// (Spotify) dans Discord.
// Lancement : node tests/ui-actions.js  (CAPTURES=dossier pour les images)
const http = require('http');
const fs = require('fs');
const path = require('path');
const assert = require('assert');
const { chromium } = require('playwright');
const UI = path.join(__dirname, '..', 'ui');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' };
const SHOTS = process.env.CAPTURES;
// SEULS=texte : ne lance que les essais dont le nom contient ce texte.
const ONLY = process.env.SEULS;

// Exécuté dans la page : l'appli côté Rust, en miniature.
function fakeApp() {
  const sound = (id, name, more) => ({ id, name, path: `${id}.mp3`, hotkey: null, volume: 1, color: '#4dabf7', start_ms: 0, end_ms: null, category: null, emoji: null, favorite: false, looping: false, plays: 0, analysis: { duration_ms: 4000 }, fx: { speed: 1, pitch: 0, reverse: false, tone: 'normal', echo: 0, fade_in_ms: 0, fade_out_ms: 0 }, ...more });
  const app = {
    rev: 1, calls: [], trash: [], listeners: {}, links: 0,
    config: {
      sounds: [
        sound('a', 'Bruh', { category: 'Memes', hotkey: 'F5', color: '#ff6b6b' }),
        sound('b', 'Airhorn', { category: 'Memes', color: '#ffa94d', favorite: true }),
        sound('c', 'Rire de fou', { category: 'Memes', color: '#ffd43b' }),
        sound('d', 'Victoire', { category: 'Jeux', color: '#69db7c' }),
        sound('e', 'Musique calme', { category: 'Musique', color: '#da77f2', analysis: { duration_ms: 95000 } }),
        sound('f', 'Applaudissements', { color: '#748ffc' }),
      ],
      categories: ['Memes', 'Jeux', 'Musique'],
      tab_styles: { Jeux: { emoji: '🎮', color: '#69db7c' }, Musique: { emoji: null, color: '#da77f2' } },
      settings: { room_code: 'ABCD', setup_done: true, mic_enabled: true, stop_hotkey: 'Pause', mute_hotkey: 'F9', app_share_hotkey: 'Ctrl+Alt+KeyM', app_share_volume: 0.6, app_share_duck_voice: true, master_volume: 0.8, monitor_volume: 0.6, mic_volume: 1, gate_threshold: 0.6, loudness_target: -28, normalize: true, room_blocked: [], subscriptions: [], published: [], friend_volumes: [{ id: 'z', name: 'Tom', volume: 0.5 }] },
    },
    played: [
      { id: 'p1', from: 'Max', title: 'Klaxon italien', at: Date.now() / 1000 - 240, have: false, available: true },
      { id: 'p2', from: 'Léa', title: 'Bruh', at: Date.now() / 1000 - 3000, have: true, available: true },
      { id: 'p3', from: 'Max', title: 'Vieux gag', at: Date.now() / 1000 - 5 * 86400, have: false, available: false },
    ],
  };
  window.app = app;
  // Fenêtre « Quoi de neuf » déjà vue, sauf dans l'essai qui la teste.
  if (!localStorage.getItem('soundboard.seenVersion')) localStorage.setItem('soundboard.seenVersion', '3.8.0');
  app.emit = (name, payload) => (app.listeners[name] ?? []).forEach((f) => f({ payload }));
  app.find = (id) => app.config.sounds.find((s) => s.id === id);
  const snap = () => ({ config: JSON.parse(JSON.stringify(app.config)), rev: ++app.rev, devices: { outputs: ['CABLE Input'], inputs: [], default_input: app.cableDefault ? 'CABLE Output (VB-Audio Virtual Cable)' : 'Micro USB', vb_cable: app.noCable ? null : 'CABLE Input' }, warnings: [], missing: [], mic_muted: false, version: '3.8.0' });
  app.snapshot = snap;
  const free = (hk, keep) => app.config.sounds.forEach((s) => { if (s.id !== keep && s.hotkey === hk) s.hotkey = null; });
  const add = (id, name) => { app.config.sounds.push(sound(id, name)); return id; };
  const cmds = {
    room_status: () => ({ on: true, connected: true, members: [{ id: 'm', name: 'Max', gift: true }, { id: 'l', name: 'Léa', gift: true }], target: null }),
    whats_new: () => 'Télécharge ci-dessous.\n\nNouveautés de la 3.8.0 :\n- Appli Android : installe « Soundboard.apk » (ci-dessous).\n- Deux\n- Trois\n- Quatre\n- Cinq\n- Six\n\nNouveautés de la 3.7.0 :\n- Vieux\n',
    run_diagnostics: () => [
      { status: 'ok', title: 'VB-Cable est installé', detail: '' },
      { status: 'ok', title: 'Casque', detail: '48000 Hz' },
      { status: app.micBroken ? 'error' : 'ok', title: app.micBroken ? 'Micro introuvable' : 'Micro', detail: '', action: app.micBroken ? 'settings:mic' : null },
      { status: 'warn', title: "Discord n'est pas lancé", detail: 'Lance Discord pour tester.' },
      { status: 'info', title: 'Dans Discord (Paramètres → Voix et vidéo)', detail: 'Périphérique : CABLE Output.' },
      ...(app.cable44 ? [{ status: 'info', title: 'Le câble tourne à 44100 Hz', detail: '', action: 'cable48' }] : []),
      { status: 'info', title: 'Tester comme tes potes', detail: '', action: 'listen' },
      { status: 'info', title: "Délai jusqu'à Discord", detail: 'Mesure le temps…', action: 'measure' },
      ...(app.elevatedGame ? [{ status: 'warn', title: 'Raccourcis bloqués dans un jeu', detail: '« Jeu.exe » tourne en administrateur.', action: 'admin' }] : []),
    ],
    get_phone_info: () => ({ url: 'http://192.168.1.20:8787/?t=abc', qr_svg: '<svg></svg>', public_network: !!app.publicWifi }),
    measure_delay: () => ({ median_ms: 38, min_ms: 31, max_ms: 47, verdict: 'Très rapide : le son arrive dans Discord presque aussitôt.' }),
    magic_status: () => ({ state: 'off', text: '', unknown: [] }),
    setup_discord: () => { app.cableDefault = true; app.config.settings.discord_undo = { default_capture: 'micro-usb', ducking: null }; return snap(); },
    install_vb_cable: () => { if (app.vbFails) throw 'installation annulée'; if (app.cableNow) app.noCable = false; return null; },
    restart_windows: () => null,
    take_setup_resume: () => !!sessionStorage.getItem('reprise'),
    load_display: () => ({ text: sessionStorage.getItem('fichier'), broken: !!sessionStorage.getItem('fichierAbime') }),
    save_display: ({ text }) => { sessionStorage.setItem('fichier', text); return null; },
    save_background: ({ id, data }) => { (app.backgrounds ??= {})[id] = data; return null; },
    load_background: ({ id }) => { if (!app.backgrounds?.[id]) throw 'introuvable'; return app.backgrounds[id]; },
    export_display: (a) => { app.exported = a; return true; },
    import_display: () => app.toImport ?? null,
    set_cable_48k: () => { app.cable44 = false; return null; },
    test_chime: () => null,
    undo_discord: () => { app.cableDefault = false; app.config.settings.discord_undo = null; return snap(); },
    pending_gifts: () => [], clip_dnd: () => false, clip_recents: () => [], clip_from_paste: ({ ext, data }) => ({ path: '/e/colle.' + ext, kind: 'image', size: data.length, title: '', has_audio: false, cut: false }), clip_from_file: ({ path }) => ({ path, kind: 'image', size: 10, title: '', has_audio: false, cut: false }), check_update: () => (app.updateReady ? { version: '4.0.0', url: 'https://example.invalid' } : null), install_update: () => new Promise((r) => { app.finishUpdate = r; }), zip_kind: () => null,
    clip_waveform: () => Array.from({ length: 400 }, (_, i) => 0.25 + 0.7 * Math.abs(Math.sin(i * 0.9) * Math.cos(i * 0.07))),
    edit_sounds: ({ patches }) => {
      for (const { id, ...p } of patches) {
        const s = app.find(id);
        if (p.name?.trim() === '') delete p.name;
        Object.assign(s, p);
        for (const k of ['emoji', 'category']) if (s[k] === '') s[k] = null;
      }
      return snap();
    },
    update_sound: ({ sound: s, takeHotkey }) => {
      if (takeHotkey) { free(s.hotkey, s.id); for (const k in app.config.settings) if (app.config.settings[k] === s.hotkey) app.config.settings[k] = null; }
      Object.assign(app.find(s.id), s);
      return snap();
    },
    update_settings: ({ settings, takeHotkeys }) => { Object.assign(app.config.settings, settings); takeHotkeys.forEach((h) => free(h)); return snap(); },
    remove_sounds: ({ ids }) => { app.trash = app.config.sounds.map((s, i) => [s, i]).filter(([s]) => ids.includes(s.id)); app.config.sounds = app.config.sounds.filter((s) => !ids.includes(s.id)); return snap(); },
    restore_sound: () => { for (const [s, i] of app.trash) app.config.sounds.splice(i, 0, s); return snap(); },
    set_category: ({ ids, category }) => { ids.forEach((id) => (app.find(id).category = category || null)); return snap(); },
    set_tabs: ({ names }) => { app.config.categories = names; return snap(); },
    set_tab_style: ({ name, emoji, color }) => { app.config.tab_styles[name] = { emoji, color }; return snap(); },
    rename_tab: ({ old, new: to }) => {
      app.config.sounds.forEach((s) => { if (s.category === old) s.category = to; });
      app.config.categories = app.config.categories.map((c) => (c === old ? to : c)).filter(Boolean);
      if (app.config.tab_styles[old] && to) app.config.tab_styles[to] ??= app.config.tab_styles[old];
      delete app.config.tab_styles[old];
      return snap();
    },
    set_friend_volume: ({ id, name, volume }) => { const v = app.config.settings.friend_volumes.filter((f) => f.id !== id); app.config.settings.friend_volumes = volume === 1 ? v : [...v, { id, name, volume }]; return snap(); },
    add_sounds: ({ paths }) => { paths.forEach((p) => add('f' + ++app.links, p.replace(/\..*/, ''))); return snap(); },
    add_online: ({ name }) => { add('o' + ++app.links, name); return snap(); },
    search_online: () => [{ name: 'Vine boom', url: 'u1' }, { name: 'Sad trombone', url: 'u2' }],
    add_from_url: async ({ url }) => {
      app.now = (app.now ?? 0) + 1; app.most = Math.max(app.most ?? 0, app.now);
      await new Promise((r) => setTimeout(r, url.includes('lent') ? 4000 : 150));
      app.now--;
      if (url.includes('casse')) throw 'ce lien ne mène pas à un fichier audio';
      add('u' + ++app.links, url.replace(/.*\/|\..*/g, ''));
      return snap();
    },
    add_from_youtube: async () => { await new Promise((r) => setTimeout(r, 150)); return { id: add('y' + ++app.links, 'Vidéo'), snapshot: snap() }; },
    room_history: () => app.played,
    add_played: ({ id }) => { const p = app.played.find((x) => x.id === id); p.have = true; return { id: add('s' + ++app.links, p.title), snapshot: snap() }; },
    get_waveform: () => Array(200).fill(0.5),
    export_pack: ({ ids }) => ids.length,
    app_share_status: () => app.share ?? { active: false, state: 'off', app: null, exe: null, message: null, level: 0 },
    app_share_apps: () => {
      if (app.oldWindows) throw "Ton Windows est trop ancien pour capter le son d'une seule appli : il faut Windows 10 version 2004 ou plus récent, ou Windows 11. Tout le reste de la soundboard marche normalement.";
      return [
        { pid: 22900, exe: 'Spotify.exe', name: 'Spotify', level: 0.5, playing: true },
        { pid: 12276, exe: 'brave.exe', name: 'Brave', level: 0.05, playing: true },
        { pid: 9001, exe: 'vlc.exe', name: 'VLC', level: 0, playing: false },
      ];
    },
    app_share_start: ({ exe }) => { app.share = { active: true, state: 'live', app: exe.replace('.exe', ''), exe, message: null, level: 0 }; app.config.settings.app_share_notice_seen = true; return app.share; },
    app_share_stop: () => { app.share = null; return null; },
    app_share_tune: ({ tune }) => { for (const [k, v] of Object.entries(tune)) app.config.settings[k === 'volume' ? 'app_share_volume' : 'app_share_' + k] = v; return null; },
    app_share_meter: () => null,
    suggest_images: ({ name }) => ['Bruh GIF', 'Bruh Reaction', 'Speaker'].map((title, i) => {
      const src = 'data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="60" height="60"><rect width="60" height="60" fill="${['#ff6b6b', '#4dabf7', '#69db7c'][i]}"/></svg>`);
      return { title: `${title} (${name})`, still: src, anim: src, big: src };
    }),
    set_sound_image: ({ id, anim, still }) => { Object.assign(app.find(id), { image: anim, image_still: still, image_origin: 'chosen' }); return snap(); },
    redo_images_count: () => ({ auto: 1, unknown: 2 }),
    redo_auto_images: ({ unknown }) => (unknown ? { done: 2, cleared: 1 } : { done: 1, cleared: 0 }),
  };
  app.cmds = cmds;
  window.__TAURI__ = {
    core: { invoke: async (c, args) => { app.calls.push([c, args]); return cmds[c] ? cmds[c](args ?? {}) : snap(); }, convertFileSrc: (x) => app.media?.[x] ?? x },
    event: { listen: async (name, f) => { (app.listeners[name] ??= []).push(f); return () => {}; } },
    app: { getVersion: async () => '3.8.0' }, window: { getCurrentWindow: () => ({}) }, webviewWindow: {},
  };
}

(async () => {
  const server = http.createServer((req, res) => {
    const file = path.join(UI, decodeURIComponent(req.url.split('?')[0]));
    if (!file.startsWith(UI) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'Content-Type': TYPES[path.extname(file)] || 'application/octet-stream' });
    fs.createReadStream(file).pipe(res);
  });
  await new Promise((r) => server.listen(0, r));
  const browser = await chromium.launch();
  let bad = 0;
  // Six pages à la fois : toutes ensemble, une machine lente n'arrive plus à les ouvrir à temps.
  let free = 6;
  const waiting = [];
  const turn = () => (free > 0 ? free-- : new Promise((go) => waiting.push(go)));
  const next = () => (waiting.length ? waiting.shift()() : free++);
  // Chaque essai a sa page : un échec n'entraîne pas les suivants.
  const test = async (name, run) => {
    if (ONLY && !name.includes(ONLY)) return;
    await turn();
    const p = await browser.newPage({ viewport: { width: 1100, height: 720 }, deviceScaleFactor: SHOTS ? 2 : 1 });
    p.setDefaultTimeout(4000);
    const errs = [];
    p.on('pageerror', (e) => errs.push(e.message));
    try {
      await p.addInitScript(fakeApp);
      await p.goto(`http://localhost:${server.address().port}/index.html`);
      await p.waitForSelector('#grid .pad');
      const t = {
        p,
        sound: (id) => p.evaluate((i) => window.app.find(i), id),
        config: () => p.evaluate(() => window.app.config),
        calls: (c) => p.evaluate((n) => window.app.calls.filter((x) => x[0] === n).map((x) => x[1]), c),
        toast: () => p.textContent('#toast'),
        shot: (file) => SHOTS && p.screenshot({ path: path.join(SHOTS, file + '.png') }),
        slide: (sel, v) => p.$eval(sel, (el, value) => { el.value = value; el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true })); }, v),
      };
      await run(t);
      assert.deepStrictEqual(errs, [], 'erreurs dans la page');
      console.log(`✓ ${name}`);
    } catch (e) {
      bad++;
      console.log(`✗ ${name}\n  ${String(e.stack || e).split('\n').slice(0, 6).join('\n  ')}${errs.length ? `\n  page : ${errs.join(' | ')}` : ''}`);
      if (SHOTS) await p.screenshot({ path: path.join(SHOTS, 'echec.png') }).catch(() => {});
    }
    await p.close();
    next();
  };
  const pad = (id) => `#grid .pad[data-id="${id}"]`;
  // Les actions rangées dans les menus « Ajouter » (en haut) et « Plus » (en bas).
  const viaAdd = async (p, label) => { await p.click('#btn-add-menu'); await p.click(`#ctx-menu >> text=${label}`); };
  const viaMore = async (p, label) => { await p.click('#btn-dock-more'); await p.click(`#ctx-menu >> text=${label}`); };
  const eventually = async (f, what) => {
    for (let i = 0; i < 40; i++) { if (await f()) return; await new Promise((r) => setTimeout(r, 50)); }
    assert.fail(what);
  };

  await Promise.all([
    test('1. volume dans le menu du clic droit', async ({ p, sound, slide, shot }) => {
      await p.click(pad('a'), { button: 'right' });
      assert.strictEqual(await p.isVisible('#dlg-sound'), false, 'le clic droit ouvre le menu, pas la fiche');
      await slide('.ctx-volume input', 1.4);
      await eventually(async () => (await sound('a')).volume === 1.4, 'volume enregistré');
      assert.match(await p.textContent('.ctx-volume b'), /140 % · amplifié/);
      await shot('menu-volume');
      await p.click('#ctx-menu >> text=Modifier…');
      assert.strictEqual(await p.isVisible('#dlg-sound'), true);
    }),
    test('2. plusieurs sons : favori, couleur, volume, export, suppression annulable', async ({ p, config, sound, calls, slide, shot }) => {
      const order = async () => (await config()).sounds.map((s) => s.id).join('');
      for (const id of ['a', 'c', 'd']) await p.click(pad(id), { modifiers: ['Control'] });
      await shot('selection');
      await p.click('[data-sel="fav"]');
      await eventually(async () => (await sound('d')).favorite, 'favori');
      await p.click('[data-sel="color"]');
      await p.click('.ctx-swatches [data-color="#38d9a9"]');
      await eventually(async () => (await sound('c')).color === '#38d9a9', 'couleur');
      await p.click('[data-sel="volume"]');
      await slide('.ctx-volume input', 0.5);
      await eventually(async () => (await sound('a')).volume === 0.5, 'volume');
      assert.strictEqual((await sound('b')).volume, 1, 'les autres ne bougent pas');
      await p.keyboard.press('Escape');
      await p.click('[data-sel="export"]');
      assert.deepStrictEqual((await calls('export_pack'))[0].ids, ['a', 'c', 'd']);
      await p.click('[data-sel="delete"]');
      await p.click('#dlg-ask button[value=delete]');
      await eventually(async () => (await order()) === 'bef', 'supprimés');
      await p.click('#toast button');
      await eventually(async () => (await order()) === 'abcdef', 'revenus à leur place');
    }),
    test('3 octies. un glisser interrompu remet le pad normal et ne range rien', async ({ p }) => {
      const op = await p.evaluate(() => {
        const pad = document.querySelector('#grid .pad');
        const ev = (t, x, y, on) => on.dispatchEvent(new PointerEvent(t, { bubbles: true, button: 0, clientX: x, clientY: y }));
        const r = pad.getBoundingClientRect();
        ev('pointerdown', r.x + 20, r.y + 20, pad);
        ev('pointermove', r.x + 120, r.y + 20, window);
        const during = pad.style.opacity;
        ev('pointercancel', r.x + 120, r.y + 20, window);
        ev('pointermove', r.x + 160, r.y + 20, window);
        return [during, pad.style.opacity];
      });
      assert.deepStrictEqual(op, ['0.5', '']);
    }),
    test('3 septies. fenêtre cachée : rien n\'est redessiné, tout est à jour au retour', async ({ p }) => {
      const play = (ms) => p.evaluate((n) => window.app.emit('playing', [{ id: 'a', elapsed_ms: n, duration_ms: 4000, looping: false }]), ms);
      const hide = (on) => p.evaluate((h) => { Object.defineProperty(document, 'hidden', { configurable: true, get: () => h }); document.dispatchEvent(new Event('visibilitychange')); }, on);
      const progress = () => p.$eval('#grid .pad[data-id="a"]', (el) => el.style.getPropertyValue('--progress'));
      await play(1000);
      assert.strictEqual(await progress(), '0.25');
      await hide(true);
      await play(2000);
      assert.strictEqual(await progress(), '0.25', 'rien ne bouge fenêtre cachée');
      await hide(false);
      assert.strictEqual(await progress(), '0.5', 'à jour dès le retour');
    }),
    test('3 sexies. l\'image du son dans la zone de lecture', async ({ p, shot }) => {
      const svg = "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><rect width="80" height="80" fill="#ff6b6b"/><circle cx="40" cy="40" r="22" fill="#fff"/></svg>');
      await p.evaluate((img) => { Object.assign(window.app.find('a'), { image: img, image_still: img }); window.app.emit('snapshot', window.app.snapshot()); }, svg);
      await p.evaluate(() => window.app.emit('playing', [{ id: 'a', elapsed_ms: 600, duration_ms: 4000, looping: false }]));
      await p.waitForSelector('#dock-now .dock-badge.has-image img');
      await shot('lecture-avec-image');
      // La fenêtre s'ouvre en 960 px : l'image y reste visible.
      await p.setViewportSize({ width: 960, height: 680 });
      assert.strictEqual(await p.isVisible('#dock-now .dock-badge img'), true, 'image visible en 960 px');
      await p.setViewportSize({ width: 1100, height: 720 });
      // Un son sans image garde son emoji.
      await p.evaluate(() => window.app.emit('playing', [{ id: 'c', elapsed_ms: 600, duration_ms: 4000, looping: false }]));
      await p.waitForSelector('#dock-now .dock-badge:not(.has-image)');
      assert.strictEqual(await p.textContent('#dock-now .dock-badge'), '😂');
      await p.evaluate(() => window.app.emit('playing', []));
      await p.waitForSelector('#dock-now.idle .dock-badge:not(.has-image)');
    }),
    test('3 septies. changer d\'image en un clic, refaire les images automatiques', async ({ p, sound, calls, shot }) => {
      await p.evaluate(() => { window.app.config.settings.giphy_key = 'k'; window.app.emit('snapshot', window.app.snapshot()); });
      await p.click(pad('a'), { button: 'right' });
      await p.click('#ctx-menu >> text=Choisir une image…');
      await p.waitForSelector('#ctx-menu .ctx-images button img');
      assert.strictEqual(await p.$$eval('#ctx-menu .ctx-images button', (b) => b.length), 3);
      assert.deepStrictEqual((await calls('suggest_images'))[0], { id: 'a', name: 'Bruh' });
      await shot('changer-image');
      await p.click('#ctx-menu .ctx-images button >> nth=1');
      await eventually(async () => (await sound('a')).image_origin === 'chosen', 'image choisie');
      assert.strictEqual(await p.isVisible('#ctx-menu'), false, 'le menu se referme');
      // Réglages : les images d'avant la version demandent la permission.
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('[data-action="redo-images"]');
      assert.match(await p.textContent('#dlg-ask'), /2 images GIPHY datent d'avant/);
      await shot('refaire-images');
      await p.click('#dlg-ask >> text=Seulement l\'automatique');
      await eventually(async () => (await calls('redo_auto_images')).length === 1, 'refaites');
      assert.deepStrictEqual((await calls('redo_auto_images'))[0], { unknown: false });
      await eventually(async () => /1 image refaite/.test(await p.textContent('#toast')), 'annoncé');
      assert.strictEqual((await calls('update_settings')).length, 0, 'écoute éteinte : rien à garder');
      // Un son sans GIF ressemblant reprend son emoji : c'est dit. L'écoute
      // des paroles cochée à l'instant compte sans passer par « Enregistrer ».
      assert.strictEqual(await p.isChecked('[name=listen_for_images]'), false);
      await p.click('label:has([name=listen_for_images])');
      await p.$eval('[name=listen_for_images]', (e) => e.closest('.set-card').scrollIntoView({ block: 'center' }));
      await shot('ecouter-les-paroles');
      await p.click('[data-action="redo-images"]');
      await p.click('#dlg-ask >> text=Refaire les 3');
      await eventually(async () => /2 images refaites, 1 son sans GIF ressemblant/.test(await p.textContent('#toast')), 'emoji annoncé');
      assert.strictEqual((await calls('update_settings'))[0].settings.listen_for_images, true);
    }),
    test('2 bis. tout sélectionner', async ({ p }) => {
      await p.click('#btn-more');
      await p.click('#btn-select');
      await p.click('#selection-all');
      assert.match(await p.textContent('#selection-count'), /6 sons/);
      assert.strictEqual(await p.isVisible('#selection-all'), false);
      await p.click('#selection-cancel');
      assert.strictEqual(await p.isVisible('#selection-bar'), false);
    }),
    test('3. barre « En cours »', async ({ p, calls, shot }) => {
      const play = (list) => p.evaluate((l) => window.app.emit('playing', l), list);
      assert.match(await p.textContent('#dock-now'), /Rien ne joue/);
      await play([{ id: 'a', elapsed_ms: 100, duration_ms: 4000, looping: false }]);
      assert.strictEqual(await p.isVisible('#now-bar'), false, 'pas de clignotement au départ');
      // La barre du bas montre tout de suite ce qui joue et le temps restant ; la tuile aussi.
      assert.match(await p.textContent('#dock-now .dock-name'), /^Bruh$/);
      assert.strictEqual(await p.textContent('#dock-now .dock-time'), '−3,9');
      assert.strictEqual(await p.textContent(`${pad('a')} .left`), '−3,9');
      assert.match(await p.textContent('#dock-now .dock-sub'), /Joué dans Discord/);
      await play([{ id: 'a', elapsed_ms: 700, duration_ms: 900, looping: false }, { id: '__preview', elapsed_ms: 900, duration_ms: 9000, looping: false }]);
      assert.strictEqual(await p.isVisible('#now-bar'), false, 'ni son très court, ni pré-écoute');
      await p.evaluate(() => window.app.emit('room-played', ['Max', 'Klaxon', 'salon-1']));
      await play([{ id: 'e', elapsed_ms: 12000, duration_ms: 95000, looping: false }, { id: 'b', elapsed_ms: 10, duration_ms: 4000, looping: true }, { id: 'salon-1', elapsed_ms: 900, duration_ms: null, looping: false }]);
      const chips = await p.$$eval('.now-chip', (l) => l.map((c) => c.textContent));
      assert.strictEqual(chips.length, 3);
      assert.ok(await p.isVisible('#now-bar'), 'plusieurs sons : un ✕ par son');
      assert.match(await p.textContent('#dock-now .dock-name'), /^Airhorn$/, 'le dernier lancé');
      assert.match(await p.textContent('#dock-now .dock-sub'), /Et 2 autres sons/);
      assert.match(chips[0], /Musique calme1:23/);
      assert.match(chips[1], /Airhornen boucle/);
      assert.match(chips[2], /Klaxon \(Max\)/);
      await p.click('.tab:has-text("Jeux")');
      await shot('en-cours');
      await p.click('.now-chip:has-text("Airhorn") button');
      assert.deepStrictEqual(await calls('stop_sound'), [{ id: 'b' }]);
      await play([{ id: 'e', elapsed_ms: 13000, duration_ms: 95000, looping: false }]);
      assert.strictEqual(await p.isVisible('#now-bar'), false, 'un seul son : la barre du bas suffit');
      assert.strictEqual(await p.textContent('#dock-now .dock-time'), '−1:22');
      await play([]);
      assert.strictEqual(await p.isVisible('#now-bar'), false);
      assert.match(await p.textContent('#dock-now'), /Rien ne joue/);
    }),
    test('3 bis. Signal : menu Ajouter, actions dans la recherche, volume du bas, thème', async ({ p, calls, slide }) => {
      // « Ajouter » ouvre un menu ; « Un lien » mène au champ du lien.
      await viaAdd(p, 'Un lien');
      await p.waitForSelector('#dlg-online[open]');
      assert.ok(await p.$eval('#link-form textarea', (e) => e === document.activeElement), 'le champ du lien est prêt');
      await p.click('#dlg-online [data-action="close"]');
      // La barre de recherche trouve aussi les actions ; Entrée lance la première s'il n'y a pas de son.
      await p.fill('#search', 'stati');
      assert.match(await p.textContent('#search-actions'), /Statistiques/);
      assert.ok(await p.$eval('#search-empty', (e) => !e.hidden && e.classList.contains('quiet')), '« aucun son » reste là, en discret, avec la recherche en ligne');
      await p.press('#search', 'Enter');
      await p.waitForSelector('#dlg-stats[open]');
      await p.keyboard.press('Escape');
      assert.strictEqual(await p.inputValue('#search'), '');
      await p.fill('#search', 'bruh');
      assert.ok(!(await p.isVisible('#search-actions')), 'un nom de son ne propose pas d\'action');
      await p.fill('#search', '');
      // Volume dans Discord : appliqué à chaud, sans passer par les réglages.
      await slide('#dock-volume', 0.5);
      assert.deepStrictEqual(await calls('set_discord_volume'), [{ volume: 0.5 }]);
      assert.strictEqual(await p.textContent('#dock-volume-value'), '50 %');
      assert.strictEqual((await calls('update_settings')).length, 0);
      // Thème : Nuit par défaut, changé tout de suite dans Réglages > Affichage.
      assert.strictEqual(await p.evaluate(() => document.documentElement.dataset.theme), 'dark');
      await p.click('#btn-settings');
      await p.click('.set-nav [data-action=display-page]');
      await p.click('[data-theme-is=jour]');
      assert.strictEqual(await p.evaluate(() => document.documentElement.dataset.theme), 'light');
      assert.strictEqual(await p.evaluate(() => JSON.parse(localStorage.getItem('soundboard.affichage')).views[0].d.theme), 'jour');
    }),
    test('3 ter. le logo ramène à l\'accueil ; Envoyer se referme par son bouton ou par Échap', async ({ p }) => {
      const home = () => p.evaluate(() => ({
        tab: document.querySelector('#tabs .tab.active')?.textContent.trim() ?? '',
        search: document.querySelector('#search').value,
        send: !document.querySelector('#dlg-clip').hidden,
        grid: document.querySelectorAll('#grid .pad').length,
      }));
      const start = await home();
      assert.match(start.tab, /^Tous/);
      // Un autre onglet et une recherche : le logo remet tout à zéro.
      await p.click('#tabs .tab:has-text("Favoris")');
      await p.fill('#search', 'bru');
      await p.click('#btn-home');
      assert.deepStrictEqual(await home(), start);
      // « Partager cet onglet par lien » n'est proposé que dans un onglet à toi.
      await p.click('#btn-more');
      assert.ok(!(await p.isVisible('#btn-publish')), 'pas sur « Tous »');
      await p.keyboard.press('Escape');
      await p.click('#tabs .tab:has-text("Memes")');
      await p.click('#btn-more');
      assert.ok(await p.isVisible('#btn-publish'), 'dans « Memes » oui');
      await p.keyboard.press('Escape');
      await p.click('#btn-home');
      // Depuis « Envoyer » aussi.
      await p.click('#tab-send');
      assert.ok((await home()).send);
      await p.click('#btn-home');
      assert.deepStrictEqual(await home(), start);
      // Le bouton « Envoyer » ouvre puis referme.
      await p.click('#tab-send');
      await p.click('#tab-send');
      assert.deepStrictEqual(await home(), start);
      // Échap : vide d'abord le champ où on tape, puis ramène aux sons.
      await p.click('#tab-send');
      await p.fill('.send-q input', 'chat');
      await p.keyboard.press('Escape');
      assert.ok((await home()).send, 'le premier Échap ne ferme pas');
      await p.fill('.send-q input', '');
      await p.keyboard.press('Escape');
      assert.deepStrictEqual(await home(), start);
    }),
    test('3 quater. Envoyer est une page à part : une seule recherche, un seul bouton jaune, retour aux sons', async ({ p }) => {
      await p.click('#tab-send');
      // « Ajouter » perd son jaune (la couleur glisse).
      await p.waitForFunction(() => getComputedStyle(document.querySelector('#btn-add-menu')).backgroundColor !== getComputedStyle(document.querySelector('#dlg-clip [data-action="send"]')).backgroundColor);
      const look = () => p.evaluate(() => {
        const seen = (sel) => { const e = document.querySelector(sel); return !!e && e.getClientRects().length > 0; };
        const bg = (sel) => getComputedStyle(document.querySelector(sel)).backgroundColor;
        return {
          tabs: seen('.sg-tabs'), sounds: seen('#search'), clips: seen('.send-q input'), grid: seen('#grid'),
          title: document.querySelector('#send-title').textContent,
          home: seen('#dlg-clip [data-action="home"]'), back: seen('#dlg-clip [data-action="back"]'),
          addIsYellow: bg('#btn-add-menu') === bg('#dlg-clip [data-action="send"]'),
          focus: document.activeElement === document.querySelector('.send-q input'),
        };
      });
      assert.deepStrictEqual(await look(), { tabs: false, sounds: false, clips: true, grid: false, title: 'Qu\'est-ce que tu envoies ?', home: true, back: false, addIsYellow: false, focus: true });
      // La barre d'envoi reste au-dessus de la barre du bas, sans la recouvrir.
      assert.ok(await p.evaluate(() => document.querySelector('.send-bar').getBoundingClientRect().bottom <= document.querySelector('#dock').getBoundingClientRect().top + 1));
      // « À qui ? » : un bouton par choix, et rien de grisé tant que rien n'est choisi.
      assert.ok(!(await p.isVisible('#dlg-clip [data-action="send"]')), 'pas de bouton Envoyer grisé avant d\'avoir choisi');
      assert.match(await p.textContent('.send-chip.on'), /^Tout le salon/);
      await p.click('.send-chip:has-text("Le salon et moi")');
      assert.strictEqual(await p.$eval('#dlg-clip select[name=to]', (e) => e.value), '*moi');
      assert.strictEqual(await p.textContent('#dlg-clip [data-action="send"]'), 'Envoyer au salon et à moi');
      assert.strictEqual(await p.$$eval('.send-chip.on', (l) => l.length), 1);
      await p.click('#dlg-clip [data-action="home"]');
      // « Ajouter » reprend son jaune (la couleur glisse).
      await p.waitForFunction(() => getComputedStyle(document.querySelector('#btn-add-menu')).backgroundColor === getComputedStyle(document.querySelector('#dlg-clip [data-action="send"]')).backgroundColor);
      const after = await look();
      assert.deepStrictEqual([after.tabs, after.sounds, after.clips, after.grid, after.addIsYellow], [true, true, false, true, true]);
    }),
    test('3 quinquies. Envoyer : une capture collée ou un fichier glissé est prêt à envoyer', async ({ p, calls, toast }) => {
      const ready = () => p.waitForSelector('.send-view[data-now="adjust"]:not([hidden])');
      // Du texte copié de Word ou d'Excel arrive avec une image : il reste du texte.
      await p.evaluate(() => {
        const d = new DataTransfer();
        d.items.add('bonjour', 'text/plain');
        d.items.add(new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 0, 0])], 'image.png', { type: 'image/png' }));
        document.querySelector('#search').dispatchEvent(new ClipboardEvent('paste', { clipboardData: d, bubbles: true, cancelable: true }));
      });
      await p.waitForTimeout(150);
      assert.strictEqual((await calls('clip_from_paste')).length, 0, 'le texte ne part pas vers Envoyer');
      // Ctrl+V d'une capture d'écran, depuis les sons, le curseur dans la recherche.
      await p.click('#search');
      await p.evaluate(() => {
        const d = new DataTransfer();
        d.items.add(new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 0, 0])], 'capture.png', { type: 'image/png' }));
        document.querySelector('#search').dispatchEvent(new ClipboardEvent('paste', { clipboardData: d, bubbles: true, cancelable: true }));
      });
      await ready();
      const pasted = await calls('clip_from_paste');
      assert.strictEqual(pasted.length, 1);
      assert.strictEqual(pasted[0].ext, 'png');
      assert.deepStrictEqual(pasted[0].data.slice(0, 4), [137, 80, 78, 71]);
      assert.strictEqual(await p.textContent('#send-title'), 'Vérifie, puis envoie');
      assert.ok(await p.isVisible('#dlg-clip [data-action="send"]'));
      // Un fichier glissé sur la page Envoyer remplace l'extrait ; un son n'y a pas sa place.
      await p.click('#dlg-clip [data-action="back"]');
      await p.evaluate(() => window.app.emit('tauri://drag-drop', { paths: ['C:\\img\\meme.gif'] }));
      await ready();
      assert.deepStrictEqual(await calls('clip_from_file'), [{ path: 'C:\\img\\meme.gif' }]);
      await p.evaluate(() => window.app.emit('tauri://drag-drop', { paths: ['C:\\sons\\rire.mp3'] }));
      assert.match(await toast(), /glisse une image, un GIF ou une vidéo/);
      assert.strictEqual((await calls('add_sounds')).length, 0);
      // Depuis les sons : une image glissée mène à Envoyer, un son s'ajoute comme avant.
      await p.click('#btn-home');
      await p.evaluate(() => window.app.emit('tauri://drag-drop', { paths: ['C:\\img\\capture.png'] }));
      await ready();
      assert.strictEqual((await calls('clip_from_file')).length, 2);
      await p.click('#btn-home');
      await p.evaluate(() => window.app.emit('tauri://drag-drop', { paths: ['C:\\sons\\rire.mp3'] }));
      await p.waitForFunction(() => window.app.calls.some(([c]) => c === 'add_sounds'));
    }),
    test('3 sexies. Envoyer : enlever un passage au milieu d\'une vidéo', async ({ p, calls, toast, shot }) => {
      const webm = fs.readFileSync(path.join(__dirname, 'fixtures', 'extrait.webm')).toString('base64');
      await p.evaluate((data) => { window.app.media = { '/e/v.webm': `data:video/webm;base64,${data}` }; }, webm);
      // Sans coupe (facultatif) : tout part comme avant.
      const open = (cuts) => p.evaluate((c) => { openClipDialog(); showClipMedia({ path: '/e/v.webm', kind: 'video' }, 0, c); }, cuts);
      const ready = () => p.waitForFunction(() => tl.dur > 11 && !document.querySelector('video.clip-preview').seeking);
      const label = () => p.textContent('[data-trim-label]');
      const chips = () => p.$$eval('.tl-cuts button', (l) => l.map((b) => b.textContent));
      const last = async (c) => (await calls(c)).pop();
      const send = async () => { await p.click('#dlg-clip [data-action="send"]'); await p.waitForFunction(() => !document.querySelector('#dlg-clip [data-action="send"]').disabled); return last('send_clip'); };
      await open();
      await ready();
      await p.evaluate(() => { document.querySelector('#dlg-clip select[name=to]').value = '*moi'; });
      assert.match(await label(), /\(12,0 s\)/);
      assert.deepStrictEqual((await send()).cuts, []);
      // Le bouton pose un passage enlevé au milieu ; ses bords se glissent.
      await p.click('[data-action="clip-cut"]');
      assert.deepStrictEqual(await chips(), ['✂ 0:04,8 à 0:07,2  ✕']);
      assert.match(await label(), /\(9,6 s gardées\)/);
      const box = await p.$eval('.clip-range', (e) => { e.scrollIntoView({ block: 'center' }); const r = e.getBoundingClientRect(); return { left: r.left, y: r.top + 60 }; });
      const x = async (t) => box.left + (await p.evaluate((v) => tlX(v), t));
      const drag = async (a, b) => { await p.mouse.move(await x(a), box.y); await p.mouse.down(); await p.mouse.move(await x(b), box.y, { steps: 5 }); await p.mouse.up(); };
      await drag(7.2, 9);
      assert.deepStrictEqual(await chips(), ['✂ 0:04,8 à 0:09,0  ✕']);
      await drag(6, 5.2);
      assert.deepStrictEqual(await chips(), ['✂ 0:04,0 à 0:08,2  ✕']);
      await shot('video-passage-enleve');
      const cuts = [{ from_ms: 4000, to_ms: 8200 }];
      assert.deepStrictEqual((await send()).cuts, cuts);
      await p.click('#dlg-clip [data-action="preview"]');
      assert.deepStrictEqual((await last('clip_preview')).cuts, cuts);
      // À la lecture, l'image saute le passage enlevé et le son le reçoit aussi.
      await p.evaluate(() => { tlSeek(3.7); window.seen = []; const v = document.querySelector('video.clip-preview'); const log = () => { if (!v.seeking) window.seen.push(v.currentTime); requestAnimationFrame(log); }; log(); });
      await p.waitForFunction(() => !document.querySelector('video.clip-preview').seeking);
      await p.click('[data-action="tl-play"]');
      await p.waitForFunction(() => document.querySelector('video.clip-preview').currentTime > 8.4);
      await p.click('[data-action="tl-play"]');
      const wrong = await p.evaluate(() => window.seen.filter((t) => t > 4.2 && t < 8.1));
      assert.deepStrictEqual(wrong, [], 'le passage enlevé ne se voit pas');
      assert.deepStrictEqual((await last('clip_listen')).cuts, cuts);
      // Tout enlever : refusé. Un clic sur la pastille remet le passage.
      await drag(4, 0);
      await drag(8.2, 12);
      assert.match(await toast(), /au moins une demi-seconde/);
      assert.deepStrictEqual(await chips(), ['✂ 0:00,0 à 0:08,2  ✕']);
      await p.click('.tl-cuts button');
      assert.match(await label(), /\(12,0 s\)/);
      assert.ok(!(await p.isVisible('.tl-cuts')));
      // Repris de l'historique : les passages enlevés reviennent ; une autre vidéo repart sans.
      await open(cuts);
      assert.strictEqual((await chips()).length, 1);
      await open();
      assert.strictEqual((await chips()).length, 0);
    }),
    test('4. raccourci repris depuis la tuile, la fiche et les réglages', async ({ p, sound, config, shot }) => {
      // Depuis le menu : F5 est à « Bruh ».
      await p.click(pad('b'), { button: 'right' });
      await p.click('#ctx-menu >> text=Choisir un raccourci');
      await p.keyboard.press('F5');
      await shot('raccourci-repris');
      await p.click('#dlg-ask >> text=Le donner à ce son');
      await eventually(async () => (await sound('b')).hotkey === 'F5', 'donné');
      assert.strictEqual((await sound('a')).hotkey, null);
      // Depuis la fiche : F9 coupe le micro.
      await p.click(pad('c'), { button: 'right' });
      await p.click('#ctx-menu >> text=Modifier…');
      await p.focus('#dlg-sound [name=hotkey]');
      await p.keyboard.press('F9');
      await p.click('#dlg-sound .hotkey-msg button');
      assert.match(await p.textContent('#dlg-sound .hotkey-msg'), /Couper le micro.*n'aura plus/);
      await p.click('#dlg-sound button[value=save]');
      await eventually(async () => (await sound('c')).hotkey === 'F9', 'enregistré');
      assert.strictEqual((await config()).settings.mute_hotkey, null);
      // Depuis les réglages : F5 revient à « Son au hasard ».
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=keys]');
      await p.focus('[name=random_hotkey]');
      await p.keyboard.press('F5');
      await p.click('#dlg-settings .hotkey-msg button');
      await p.click('#dlg-settings button[value=save]');
      await eventually(async () => (await config()).settings.random_hotkey === 'F5', 'réglage enregistré');
      assert.strictEqual((await sound('b')).hotkey, null);
    }),
    test('4 bis. raccourci en double sans le reprendre : rien n’est retiré', async ({ p, sound }) => {
      await p.click(pad('b'), { button: 'right' });
      await p.click('#ctx-menu >> text=Choisir un raccourci');
      await p.keyboard.press('F5');
      await p.click('#dlg-ask >> text=Annuler');
      assert.strictEqual((await sound('a')).hotkey, 'F5');
      assert.strictEqual((await sound('b')).hotkey, null);
    }),
    test('5. chercher un réglage', async ({ p, calls, shot }) => {
      await p.click('#btn-settings');
      await p.fill('#set-search', 'bip');
      assert.match(await p.textContent('#set-results button'), /Bip de censure.*Raccourcis/);
      await p.fill('#set-search', 'casque');
      await shot('reglages-recherche');
      await p.keyboard.press('Enter');
      assert.strictEqual(await p.isVisible('#dlg-settings'), true, 'Entrée n’enregistre pas');
      assert.strictEqual((await calls('update_settings')).length, 0);
      assert.strictEqual(await p.isVisible('[name=monitor_device]'), true);
      // Un réglage avancé caché est montré.
      await p.fill('#set-search', 'VOIX LOINTAINES');
      await p.click('#set-results button');
      assert.strictEqual(await p.isVisible('[name=far_voices]'), true);
      await p.fill('#set-search', 'zzz');
      assert.match(await p.textContent('#set-results'), /Aucun réglage/);
      await p.keyboard.press('Escape');
      assert.strictEqual(await p.inputValue('#set-search'), '');
      assert.strictEqual(await p.isVisible('#dlg-settings'), true, 'Échap vide d’abord la recherche');
    }),
    test('5 bis. réglages : l’aide et la liste des fonctions', async ({ p, calls }) => {
      await p.click('#btn-settings');
      // Aide : une question se déplie, son bouton mène au réglage.
      await p.click('.set-nav [data-tab=help]');
      assert.strictEqual(await p.isVisible('[name=monitor_device]'), false);
      const q = p.locator('.help-q', { hasText: 'n’entendent plus ma voix' }).or(p.locator('.help-q', { hasText: "n'entendent plus ma voix" }));
      assert.strictEqual(await q.locator('.help-a').isVisible(), false);
      await q.locator('summary').click();
      await q.locator('button').click();
      assert.strictEqual(await p.isVisible('[name=mic_enabled]'), true, 'le réglage du micro est montré');
      assert.match(await p.textContent('.set-nav .on'), /Micro/);
      // Fonctions : tout est listé, le champ filtre, un bouton ouvre le bon endroit.
      await p.click('.set-nav [data-tab=features]');
      const rows = p.locator('[data-pane=features] .set-row');
      assert.ok((await rows.count()) > 40, 'la liste des fonctions est là');
      await p.fill('#feat-filter', 'surprise');
      assert.strictEqual(await rows.locator('visible=true').count(), 1);
      assert.strictEqual(await p.isVisible('[data-pane=features] h3:has-text("Téléphone")'), false);
      await p.keyboard.press('Enter');
      assert.strictEqual(await p.isVisible('#dlg-settings'), true, 'Entrée n’enregistre pas');
      await p.fill('#feat-filter', 'zzz');
      assert.strictEqual(await p.isVisible('[data-pane=features] .hint'), true);
      await p.fill('#feat-filter', 'surprise');
      await rows.locator('visible=true').locator('button').click();
      assert.strictEqual(await p.isVisible('#dlg-settings'), false, 'les réglages se ferment');
      assert.strictEqual(await p.isVisible('#dlg-surprise'), true, 'le mode Surprise s’ouvre');
      assert.strictEqual((await calls('update_settings')).length, 0, 'rien n’est enregistré');
      await p.keyboard.press('Escape');
      // La recherche des réglages trouve aussi les fonctions.
      await p.click('#btn-settings');
      await p.fill('#set-search', 'programmes');
      assert.match(await p.textContent('#set-results'), /Sons programmés.*Fonctions/);
    }),
    test('6. emoji et couleur d’un onglet', async ({ p, config, shot }) => {
      await shot('onglets-avant');
      await p.click('.tab:has-text("Memes")', { button: 'right' });
      await p.click('#ctx-menu >> text=Modifier « Memes »');
      await p.click('#tab-emoji-picks button:has-text("😂")');
      await p.click('#tab-swatches [data-color="#ffa94d"]');
      await p.fill('[name=tab_name]', 'Mèmes');
      await shot('onglet-modifier');
      await p.click('#dlg-tab button[value=save]');
      await eventually(async () => (await config()).tab_styles['Mèmes']?.emoji === '😂', 'habillage gardé');
      assert.strictEqual((await config()).tab_styles['Mèmes'].color, '#ffa94d');
      await p.waitForSelector('.tab:has-text("Mèmes") .tab-badge:has-text("😂")');
      await p.waitForTimeout(100);
      await shot('onglets');
      await p.setViewportSize({ width: 700, height: 640 });
      await shot('onglets-petite-fenetre');
    }),
    test('7. plusieurs liens d’un coup', async ({ p, config, shot }) => {
      await p.evaluate(() => {
        const d = new DataTransfer();
        d.setData('text', 'https://x.fr/un.mp3\nhttps://x.fr/casse.mp3 https://www.youtube.com/watch?v=1\nhttps://x.fr/un.mp3');
        document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: d, bubbles: true }));
      });
      await p.waitForFunction(() => /2 sur 3/.test(document.querySelector('.import-label').textContent));
      await p.waitForSelector('#dlg-added[open]');
      assert.match(await p.textContent('#dlg-added h2'), /2 sons ajoutés/);
      assert.match(await p.textContent('#added-errors'), /casse\.mp3 : ce lien/);
      assert.strictEqual(await p.isVisible('#import-bar'), false);
      assert.strictEqual(await p.evaluate(() => window.app.most), 1, 'l’un après l’autre');
      await p.click('.added-row:first-child .added-emoji');
      await shot('sons-ajoutes');
      await p.click('.added-row .emoji-picks:not([hidden]) button:has-text("🔥")');
      await p.fill('.added-row:first-child .added-name', 'Premier');
      await p.selectOption('#added-tab', 'Jeux');
      await p.click('#dlg-added button[value=save]');
      await eventually(async () => (await config()).sounds.filter((s) => s.category === 'Jeux').length === 3, 'rangés');
      const s = (await config()).sounds.find((x) => x.name === 'Premier');
      assert.strictEqual(s.emoji, '🔥');
    }),
    test('7 bis. ✕ garde ce qui est arrivé et arrête la suite', async ({ p, config }) => {
      await viaAdd(p, 'Chercher en ligne');
      await p.fill('#link-form textarea', 'https://x.fr/un.mp3 https://x.fr/lent.mp3 https://x.fr/trois.mp3');
      await p.click('#link-form button');
      await p.waitForFunction(() => /2 sur 3/.test(document.querySelector('.import-label').textContent));
      // Le lien lent dure 4 s : de quoi cliquer sur ✕ même quand la machine des
      // essais est chargée (1,5 s ne suffisait pas toujours).
      await p.click('.import-cancel');
      await p.waitForSelector('#dlg-added[open]');
      assert.match(await p.textContent('#dlg-added h2'), /Son ajouté/);
      await p.waitForTimeout(4500);
      assert.strictEqual((await config()).sounds.some((s) => s.name === 'trois'), false);
    }),
    test('8. onglet choisi dans la fenêtre « En ligne », et nouvel onglet', async ({ p, config, shot }) => {
      await viaAdd(p, 'Chercher en ligne');
      await p.fill('#online-form [name=q]', 'boom');
      await p.click('#online-form button');
      await p.selectOption('#online-tab', { label: '＋ Nouvel onglet…' });
      await p.fill('[name=tab_name]', 'Bruitages');
      await p.click('#dlg-tab button[value=save]');
      await p.waitForFunction(() => document.querySelector('#online-tab').value === 'Bruitages');
      await p.click('#online-results .row:first-child button:has-text("+ Ajouter")');
      await eventually(async () => (await config()).sounds.some((s) => s.name === 'Vine boom' && s.category === 'Bruitages'), 'rangé');
      await shot('en-ligne-onglet');
      await p.click('#online-results .row:first-child button[title^="Changer"]');
      assert.strictEqual(await p.inputValue('.added-name'), 'Vine boom');
      assert.strictEqual(await p.inputValue('#added-tab'), 'Bruitages');
    }),
    test('8 bis. fichiers glissés, onglet ouvert, et rien ne remplace une fiche ouverte', async ({ p, config, toast }) => {
      await p.click('.tab:has-text("Jeux")');
      await p.evaluate(() => window.app.emit('tauri://drag-drop', { paths: ['pouet.mp3', 'tada.wav'] }));
      await p.waitForSelector('#dlg-added[open]');
      assert.strictEqual(await p.inputValue('#added-tab'), 'Jeux');
      await p.click('#dlg-added [data-action=cancel]');
      assert.strictEqual((await config()).sounds.filter((s) => s.category === 'Jeux').length, 3, '« Plus tard » garde les sons');
      await p.click(pad('d') + ' .edit:not(.more)', { force: true });
      await p.fill('#dlg-sound [name=sound_name]', 'En train de changer');
      await p.evaluate(() => window.app.emit('tauri://drag-drop', { paths: ['zut.mp3'] }));
      await eventually(async () => /1 son ajouté/.test(await toast()), 'annoncé');
      assert.strictEqual(await p.inputValue('#dlg-sound [name=sound_name]'), 'En train de changer');
      assert.strictEqual(await p.isVisible('#dlg-added'), false);
    }),
    test('9. sons joués chez moi', async ({ p, config, shot }) => {
      await p.click('#room-pill');
      await p.click('#room-menu >> text=Sons joués chez moi');
      await p.waitForSelector('.played-list .link-item');
      assert.match(await p.textContent('.played-list'), /Klaxon italien.*Max · il y a 4 min.*Déjà chez toi.*Plus disponible/);
      await shot('sons-joues');
      await p.click('.played-list >> text=Ajouter chez moi');
      await eventually(async () => (await config()).sounds.some((s) => s.name === 'Klaxon italien'), 'ajouté');
      await p.waitForFunction(() => document.querySelectorAll('.played-note').length === 3);
    }),
    test('11. recherche : tuiles reprises, rien ne reste coincé', async ({ p, calls }) => {
      const search = (q) => p.fill('#search', q);
      const first = await p.$('#grid .pad[data-id="b"]');
      await p.evaluate(() => window.app.emit('playing', [{ id: 'b', elapsed_ms: 1000, duration_ms: 4000, looping: false }]));
      await search('bruh');
      assert.deepStrictEqual(await p.$$eval('#grid .pad', (l) => l.map((x) => x.dataset.id)), ['a']);
      // Airhorn s'arrête pendant qu'elle est cachée par la recherche.
      await p.evaluate(() => window.app.emit('playing', []));
      await search('');
      assert.strictEqual(await p.evaluate((el) => el.isConnected, first), true, 'même tuile, pas refaite');
      assert.strictEqual(await p.$eval('#grid .pad[data-id="b"]', (el) => el.classList.contains('playing')), false, 'plus en lecture');
      assert.strictEqual(await p.$$eval('#grid .pad.first-hit', (l) => l.length), 0);
      await p.click('#grid .pad[data-id="d"]');
      assert.deepStrictEqual((await calls('play_sound')).at(-1), { id: 'd' });
      // Nouvel état (renommage) : la tuile est refaite avec le nouveau nom.
      await p.evaluate(() => { window.app.find('d').name = 'Défaite'; window.app.emit('snapshot', window.app.snapshot()); });
      assert.match(await p.textContent('#grid .pad[data-id="d"]'), /Défaite/);
    }),
    test('10. volume par pote', async ({ p, config, slide, shot }) => {
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=friends]');
      assert.match(await p.textContent('#block-list'), /Max.*Léa.*Tom.*Hors ligne/);
      await slide('#block-list .friend-row:has-text("Max") input', 0.4);
      await eventually(async () => (await config()).settings.friend_volumes.some((f) => f.id === 'm' && f.volume === 0.4), 'enregistré');
      await p.$eval('#block-list', (el) => el.scrollIntoView({ block: 'center' }));
      await shot('volume-potes');
      await slide('#block-list .friend-row:has-text("Tom") input', 1);
      await eventually(async () => (await config()).settings.friend_volumes.length === 1, '100 % : retiré de la liste');
    }),
    test('12. « Quoi de neuf » une fois après une mise à jour', async ({ p, shot }) => {
      assert.strictEqual(await p.isVisible('#dlg-news'), false, 'pas sans mise à jour');
      await p.evaluate(() => localStorage.setItem('soundboard.seenVersion', '3.7.0'));
      await p.reload();
      await p.waitForSelector('#dlg-news[open]');
      assert.match(await p.textContent('#dlg-news h2'), /3\.8\.0/);
      const items = () => p.$$eval('#dlg-news li', (l) => l.map((x) => x.textContent));
      assert.deepStrictEqual(await items(), ['Appli Android : installe « Soundboard.apk ».', 'Deux', 'Trois', 'Quatre']);
      await shot('quoi-de-neuf');
      await p.click('#dlg-news >> text=Voir les 2 autres');
      assert.strictEqual((await items()).length, 6);
      await p.click('#dlg-news >> text=C\'est noté');
      await p.reload();
      await p.waitForSelector('#grid .pad');
      await p.waitForTimeout(300);
      assert.strictEqual(await p.isVisible('#dlg-news'), false, 'une seule fois');
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.$eval('#update-status', (el) => el.scrollIntoView({ block: 'center' }));
      await shot('quoi-de-neuf-reglages');
      await p.click('#dlg-settings [data-action="news"]');
      await p.waitForSelector('#dlg-news[open]');
      assert.match(await p.textContent('#dlg-news .ask-text'), /de ta version/);
    }),
    test('13. faire le tri des sons jamais joués, puis Annuler', async ({ p, config, shot }) => {
      await p.evaluate(() => { window.app.find('a').plays = 4; window.app.emit('snapshot', window.app.snapshot()); });
      await viaMore(p, 'Statistiques');
      const chips = () => p.$$eval('#stats-never .chip', (l) => l.map((x) => x.textContent));
      assert.strictEqual((await chips()).length, 5);
      await p.click('#dlg-stats >> text=Faire le tri');
      await p.click('#stats-never .chip >> text=Airhorn');
      await p.click('#stats-never .chip >> text=Victoire');
      assert.strictEqual(await p.textContent('#dlg-stats [data-action="tidy-delete"]'), 'Supprimer 2 sons');
      await shot('faire-le-tri');
      await p.click('#dlg-stats [data-action="tidy-delete"]');
      await p.click('#dlg-ask button.danger');
      await p.waitForFunction(() => window.app.config.sounds.length === 4);
      assert.deepStrictEqual((await config()).sounds.map((s) => s.id), ['a', 'c', 'e', 'f']);
      assert.match(await p.textContent('#stats-tidy-msg'), /2 sons supprimés/);
      assert.strictEqual((await chips()).length, 3);
      await p.click('#stats-tidy-msg >> text=Annuler');
      await p.waitForFunction(() => window.app.config.sounds.length === 6);
      assert.strictEqual((await chips()).length, 5);
      assert.strictEqual(await p.isVisible('#stats-tidy'), false);
      // Tout cocher / décocher.
      await p.click('#dlg-stats >> text=Faire le tri');
      await p.click('#dlg-stats >> text=Tout cocher');
      assert.strictEqual(await p.textContent('#dlg-stats [data-action="tidy-delete"]'), 'Supprimer 5 sons');
      await p.click('#dlg-stats >> text=Tout décocher');
      assert.strictEqual(await p.isDisabled('#dlg-stats [data-action="tidy-delete"]'), true);
    }),
    test('sons en double d\'un pack ouvert deux fois : enlevés', async ({ p, config, toast, shot }) => {
      await p.click('#btn-dock-more');
      assert.strictEqual(await p.isVisible('#ctx-menu >> text=Enlever les sons en double'), false, 'rien à enlever : pas de ligne');
      await p.keyboard.press('Escape');
      await p.evaluate(() => {
        const a = window.app;
        a.config.sounds.forEach((s) => { s.pack_key = 'k-' + s.id; });
        // Le même pack rouvert : mêmes fichiers, sans raccourci (déjà pris).
        for (const id of ['a', 'b']) a.config.sounds.push({ ...JSON.parse(JSON.stringify(a.find(id))), id: id + '2', hotkey: null });
        a.find('b2').plays = 3;
        a.emit('snapshot', a.snapshot());
      });
      await p.click('#btn-dock-more');
      assert.match(await p.textContent('#ctx-menu'), /2 sons en trop/);
      await shot('sons-en-double');
      await p.click('#ctx-menu >> text=Enlever les sons en double');
      await p.click('#dlg-ask button.danger');
      await p.waitForFunction(() => window.app.config.sounds.length === 6);
      // Le son au raccourci reste ; sinon le plus joué.
      assert.deepStrictEqual((await config()).sounds.map((s) => s.id), ['a', 'c', 'd', 'e', 'f', 'b2']);
      assert.match(await toast(), /2 sons en double enlevés/);
    }),
    test('14. fin de l\'assistant : vérification avec le Diagnostic', async ({ p, config, calls, shot }) => {
      await p.evaluate(() => { window.app.micBroken = true; });
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('#dlg-settings [data-action="wizard"]');
      await p.click('#dlg-wizard [data-step="1"] [data-next]');
      await p.click('#dlg-wizard [data-step="2"] [data-next]');
      await p.click('#dlg-wizard [data-action="verify"]');
      await p.waitForSelector('#dlg-wizard [data-step="4"]:not([hidden]) .check');
      assert.strictEqual((await config()).settings.setup_done, true, 'choix enregistrés avant la vérification');
      assert.match(await p.textContent('#dlg-wizard [data-verdict]'), /2 points à régler/);
      const rows = () => p.$$eval('#dlg-wizard [data-checks] .check b', (l) => l.map((x) => x.textContent));
      // Les problèmes, puis les points qui vont bien en une ligne ; ni l'info déjà dite à l'étape 3, ni « Écouter ».
      assert.deepStrictEqual(await rows(), ['Micro introuvable', "Discord n'est pas lancé", '2 points vérifiés']);
      await shot('assistant-verification');
      await p.evaluate(() => { window.app.micBroken = false; });
      await p.click('#dlg-wizard [data-action="verify-again"]');
      await p.waitForFunction(() => document.querySelector('#dlg-wizard [data-checks] .check b')?.textContent === "Discord n'est pas lancé");
      assert.deepStrictEqual(await rows(), ["Discord n'est pas lancé", '3 points vérifiés']);
      assert.strictEqual((await calls('run_diagnostics')).length, 2);
      // « Régler » ferme l'assistant et ouvre le bon réglage.
      await p.evaluate(() => { window.app.micBroken = true; });
      await p.click('#dlg-wizard [data-action="verify-again"]');
      await p.waitForFunction(() => document.querySelector('#dlg-wizard [data-checks] .check button'));
      await p.click('#dlg-wizard [data-checks] .check button');
      await p.waitForSelector('#dlg-settings[open]');
      assert.strictEqual(await p.isVisible('#dlg-wizard'), false);
      assert.strictEqual(await p.isVisible('#dlg-settings [data-pane="mic"]'), true);
    }),
    test('15. raccourcis de la fenêtre dans Réglages > Raccourcis', async ({ p, shot }) => {
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=keys]');
      const names = await p.$$eval('.window-keys .set-row b', (l) => l.map((x) => x.textContent));
      assert.ok(names.includes('Chercher un son') && names.includes('Modifier le son choisi'), names.join(', '));
      await p.$eval('.window-keys', (el) => el.scrollIntoView({ block: 'center' }));
      await shot('raccourcis-fenetre');
      // On les retrouve avec la recherche des réglages.
      await p.fill('#set-search', 'onglet suivant');
      assert.match(await p.textContent('#set-results'), /Onglet suivant/);
    }),
    test('18. recherche : plusieurs mots, meilleur résultat en premier, Entrée le joue', async ({ p, calls, shot }) => {
      await p.evaluate(() => {
        const base = window.app.find('f');
        const more = [['g', 'Cri de chèvre', 'Memes'], ['h', 'La chèvre qui crie', null], ['i', 'Écrire au tableau', null], ['j', 'Ouragan', 'Cris']];
        for (const [id, name, category] of more) window.app.config.sounds.push({ ...JSON.parse(JSON.stringify(base)), id, name, category, path: `${id}.mp3` });
        window.app.config.categories.push('Cris');
        window.app.emit('snapshot', window.app.snapshot());
      });
      const shown = () => p.$$eval('#grid .pad[data-id]', (els) => els.map((e) => e.dataset.id).join(''));
      for (const q of ['chevre cri', 'cri chevre', 'CHÈV']) {
        await p.fill('#search', q);
        assert.strictEqual(await shown(), 'gh', `« ${q} »`);
      }
      // Le nom qui commence par la recherche d'abord, puis un mot du nom, puis
      // le milieu d'un mot, puis l'onglet seulement.
      await p.fill('#search', 'cri');
      assert.strictEqual(await shown(), 'ghij');
      assert.strictEqual(await p.getAttribute('#grid .pad.first-hit', 'data-id'), 'g');
      assert.strictEqual(await p.isVisible('#grid .group-head'), false, 'une seule liste pendant la recherche');
      await shot('recherche-plusieurs-mots');
      await p.press('#search', 'Enter');
      assert.deepStrictEqual((await calls('play_sound')).map((c) => c.id), ['g']);
      // À égalité, le plus joué d'abord.
      await p.evaluate(() => { window.app.find('h').plays = 9; window.app.emit('snapshot', window.app.snapshot()); });
      await p.fill('#search', 'chevre');
      assert.strictEqual(await shown(), 'hg');
      // Sans recherche, l'ordre et les groupes reviennent.
      await p.fill('#search', '');
      assert.strictEqual(await p.isVisible('#grid .group-head'), true);
      // 600 sons : chaque frappe s'affiche vite.
      const ms = await p.evaluate(() => {
        const base = window.app.find('f');
        for (let i = 0; i < 600; i++) window.app.config.sounds.push({ ...JSON.parse(JSON.stringify(base)), id: `n${i}`, name: `Son numéro ${i} cri`, path: `n${i}.mp3` });
        window.app.emit('snapshot', window.app.snapshot());
        const search = document.querySelector('#search');
        const times = [];
        for (const q of ['s', 'so', 'son', 'son 1', 'son 12', 'son 12 cri']) {
          const t = performance.now();
          search.value = q;
          search.dispatchEvent(new Event('input'));
          times.push(performance.now() - t);
        }
        // Médiane : une pause du ramasse-miettes ou une machine de test
        // chargée (les essais tournent en parallèle) ne fausse pas la mesure.
        const sorted = times.slice(1).sort((a, b) => a - b);
        return sorted[Math.floor(sorted.length / 2)];
      });
      console.log(`  (600 sons : ${ms.toFixed(1)} ms par frappe, médiane)`);
      assert.ok(ms < 50, `${ms} ms`);
    }),
    test('19. diagnostic : mesurer le délai, jeu en administrateur', async ({ p, calls, shot }) => {
      await p.evaluate(() => { window.app.elevatedGame = true; });
      await p.click('#cable-status');
      const row = '#diag-list .check:has(b:text("Délai jusqu\'à Discord"))';
      await p.click(`${row} button`);
      await eventually(async () => /38 ms \(de 31 à 47 ms\)\. Très rapide/.test(await p.textContent(`${row} small`)), 'résultat affiché');
      assert.strictEqual(await p.textContent(`${row} button`), 'Refaire');
      await shot('diagnostic-delai');
      await p.click('#diag-list .check:has(b:text("Raccourcis bloqués")) button');
      await eventually(async () => (await calls('relaunch_as_admin')).length === 1, 'relance demandée');
      // Le bandeau propose la même chose.
      await p.evaluate(() => { const s = window.app.snapshot(); s.warnings = ['Jeu : « Jeu.exe » tourne en administrateur : Windows y bloque tes raccourcis.']; window.app.emit('snapshot', s); });
      assert.strictEqual(await p.textContent('#warnings .warning button:not(.ghost)'), 'Relancer en administrateur');
      // Son relancé tout seul après une veille.
      await p.evaluate(() => window.app.emit('audio-restarted', 'câble'));
      assert.match(await p.textContent('#toast'), /Son relancé : Windows avait coupé le câble/);
    }),
    test('20. mise à jour : avancement du téléchargement', async ({ p }) => {
      await p.evaluate(() => { window.app.updateReady = true; });
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('[data-action="check-update"]');
      await eventually(async () => /4\.0\.0 disponible/.test(await p.textContent('#update-status')), 'version trouvée');
      await p.click('[data-action="check-update"]');
      await p.evaluate(() => window.app.emit('update-progress', { percent: 42, done: 4e6 }));
      assert.match(await p.textContent('#update-status'), /Téléchargement de la version 4\.0\.0 : 42 %/);
      await p.evaluate(() => window.app.emit('update-progress', { percent: null, done: 5.5e6 }));
      assert.match(await p.textContent('#update-status'), /5\.5 Mo/);
      await p.evaluate(() => window.app.emit('update-progress', { percent: 100, done: 1e7 }));
      assert.match(await p.textContent('#update-status'), /Installation de la version 4\.0\.0/);
      await p.evaluate(() => window.app.finishUpdate());
    }),
    test('21. téléphone sur un Wi-Fi public : mise en garde', async ({ p, shot }) => {
      await p.evaluate(() => { window.app.publicWifi = true; window.app.config.settings.phone_enabled = true; window.app.config.settings.phone_token = 'abc'; window.app.emit('snapshot', window.app.snapshot()); });
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=remote]');
      await eventually(async () => p.isVisible('#phone-qr'), 'QR code affiché');
      assert.strictEqual(await p.isVisible('#phone-public'), true);
      await shot('telephone-wifi-public');
    }),
    test('16. assistant : VB-Cable repéré tout seul, test du micro', async ({ p, calls }) => {
      await p.evaluate(() => { window.app.noCable = true; });
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('#dlg-settings [data-action="wizard"]');
      assert.match(await p.textContent('#dlg-wizard [data-cable]'), /pas encore détecté/);
      await p.evaluate(() => { window.app.noCable = false; });
      await p.waitForFunction(() => /est installé/.test(document.querySelector('#dlg-wizard [data-cable]').textContent), null, { timeout: 6000 });
      await p.click('#dlg-wizard [data-step="1"] [data-next]');
      assert.deepStrictEqual((await calls('set_meter')).at(-1), { on: true });
      assert.match(await p.textContent('#dlg-wizard [data-wizard-meter] [data-state]'), /Parle/);
      await p.evaluate(() => window.app.emit('mic-level', { level: 0.4, voice: 0.3, open: true }));
      assert.match(await p.textContent('#dlg-wizard [data-wizard-meter] [data-state]'), /Ton micro marche/);
      await p.keyboard.press('Escape');
      // L'évènement « close » arrive juste après la fermeture : on l'attend.
      await p.waitForFunction(() => window.app.calls.filter((c) => c[0] === 'set_meter').at(-1)[1].on === false);
      assert.strictEqual(await p.evaluate(() => document.querySelector('#dlg-wizard').open), false, 'barre arrêtée en fermant');
    }),
    test('16 bis. assistant : « Tout préparer » installe, propose de redémarrer, puis règle Discord', async ({ p, calls, shot }) => {
      const wiz = (sel) => '#dlg-wizard ' + sel;
      const says = (re) => p.waitForFunction((r) => new RegExp(r).test(document.querySelector('#dlg-wizard [data-cable]').textContent), re, { timeout: 9000 });
      await p.evaluate(() => { window.app.noCable = true; window.app.vbFails = true; });
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('#dlg-settings [data-action="wizard"]');
      assert.strictEqual(await p.isVisible(wiz('[data-step="1"] ol')), false, 'marche à suivre manuelle repliée');
      await shot('tout-preparer-1');
      // « Non » à Windows : rien n'est annoncé installé, on peut recommencer.
      await p.click(wiz('[data-action="prepare"]'));
      await says('pas encore détecté');
      assert.strictEqual(await p.isVisible(wiz('[data-action="restart"]')), false);
      await p.evaluate(() => { window.app.vbFails = false; });
      await p.click(wiz('[data-action="prepare"]'));
      await says('Installation terminée, il faut redémarrer');
      assert.deepStrictEqual((await calls('install_vb_cable')).map((a) => a.silent), [true, true]);
      assert.strictEqual(await p.isVisible(wiz('[data-action="prepare"]')), false);
      assert.strictEqual((await calls('restart_windows')).length, 0, 'jamais sans un clic');
      await shot('tout-preparer-2-redemarrer');
      await p.click(wiz('[data-action="restart"]'));
      assert.strictEqual((await calls('restart_windows')).length, 1);
      await p.click(wiz('[data-action="vb-window"]'));
      assert.strictEqual((await calls('install_vb_cable')).at(-1).silent, false, 'fenêtre officielle en secours');
      // Le câble arrive sans redémarrer : la suite se fait toute seule.
      await p.evaluate(() => { window.app.noCable = false; });
      await p.waitForSelector(wiz('[data-prepared].ok'), { timeout: 6000 });
      assert.strictEqual((await calls('setup_discord')).length, 1);
    }),
    test('16 quinquies. « Tout préparer » reprend tout seul après le redémarrage', async ({ p, calls, shot }) => {
      await p.evaluate(() => sessionStorage.setItem('reprise', '1'));
      await p.reload();
      await p.waitForSelector('#dlg-wizard [data-prepared].ok');
      assert.strictEqual(await p.isVisible('#dlg-wizard [data-step="2"]'), true);
      assert.strictEqual((await calls('setup_discord')).length, 1);
      assert.strictEqual((await calls('install_vb_cable')).length, 0);
      await shot('tout-preparer-3-reprise');
      await p.click('#dlg-wizard [data-step="2"] [data-next]');
      assert.match(await p.textContent('#dlg-wizard [data-discord]'), /^✓/);
    }),
    test('16 ter. assistant : « Régler pour moi » règle le micro de Windows pour Discord', async ({ p, calls, shot }) => {
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('#dlg-settings [data-action="wizard"]');
      await p.click('#dlg-wizard [data-step="1"] [data-next]');
      await p.click('#dlg-wizard [data-step="2"] [data-next]');
      assert.match(await p.textContent('#dlg-wizard [data-discord]'), /micro par défaut de Windows/);
      await shot('discord-regler-pour-moi');
      await p.click('#dlg-wizard [data-action="discord-setup"]');
      await p.waitForFunction(() => /^✓/.test(document.querySelector('#dlg-wizard [data-discord]').textContent));
      assert.strictEqual((await calls('open_discord_voice')).length, 1, 'Discord ouvert sur Voix et vidéo');
      assert.strictEqual(await p.isVisible('#dlg-wizard [data-action="discord-setup"]'), false);
      await shot('discord-regle');
      await p.click('#dlg-wizard [data-action="discord-undo"]');
      await p.waitForFunction(() => !document.querySelector('#dlg-wizard [data-action="discord-setup"]').hidden);
      assert.strictEqual((await calls('undo_discord')).length, 1);
      assert.strictEqual(await p.isVisible('#dlg-wizard [data-action="discord-undo"]'), false);
    }),
    test('16 quater. assistant : câble en 48000 Hz en un clic, bip test', async ({ p, calls, shot, toast }) => {
      await p.evaluate(() => { window.app.cable44 = true; });
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.click('#dlg-settings [data-action="wizard"]');
      await p.click('#dlg-wizard [data-step="1"] [data-next]');
      await p.click('#dlg-wizard [data-step="2"] [data-next]');
      await p.click('#dlg-wizard [data-action="verify"]');
      await p.waitForSelector('#dlg-wizard [data-checks] .check >> text=44100 Hz');
      await shot('cable-48k-et-bip');
      await p.click('#dlg-wizard [data-checks] .check:has-text("44100 Hz") button');
      await p.waitForFunction(() => ![...document.querySelectorAll('#dlg-wizard [data-checks] .check')].some((r) => /44100/.test(r.textContent)));
      assert.strictEqual((await calls('set_cable_48k')).length, 1);
      assert.match(await toast(), /48000 Hz/);
      await p.click('#dlg-wizard [data-action="test-chime"]');
      await p.waitForFunction(() => /Bip envoyé/.test(document.querySelector('#dlg-wizard [data-chime-msg]').textContent));
      assert.strictEqual((await calls('test_chime')).length, 1);
    }),
    test('17. invitation au salon : copiée avec le lien, collée pour rejoindre', async ({ p, config, shot }) => {
      const text = await p.evaluate(() => invitation('WXYZ-2345-6789'));
      assert.match(text, /seboulo\.github\.io\/soundboard/);
      assert.strictEqual(await p.evaluate((t) => invitedCode(t), text), 'WXYZ-2345-6789');
      await p.evaluate((t) => {
        const dt = new DataTransfer();
        dt.setData('text/plain', t);
        document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true }));
      }, text);
      await p.waitForSelector('#dlg-ask[open]');
      assert.match(await p.textContent('#dlg-ask'), /WXYZ-2345-6789/);
      await p.click('#dlg-ask button.primary');
      await p.waitForFunction(() => window.app.config.settings.room_code === 'WXYZ-2345-6789');
      assert.strictEqual((await config()).sounds.length, 6, 'pas pris pour un lien de son');
      // Collée dans le champ du code : seul le code reste.
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=friends]');
      await p.fill('#dlg-settings [name=room_code]', '');
      await p.focus('#dlg-settings [name=room_code]');
      await p.evaluate((t) => {
        const dt = new DataTransfer();
        dt.setData('text/plain', t.replace('WXYZ', 'QQQQ'));
        document.querySelector('#dlg-settings [name=room_code]').dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
      }, text);
      assert.strictEqual(await p.inputValue('#dlg-settings [name=room_code]'), 'QQQQ-2345-6789');
      await shot('invitation');
    }),
    test('23. une nouvelle photo de l\'état garde les tuiles qui n\'ont pas changé', async ({ p }) => {
      // Tuile au clavier : une photo arrivée entre-temps (salon, raccourci…)
      // refaisait toute la grille et faisait perdre la place.
      await p.focus('#grid .pad[data-id="c"]');
      await p.evaluate(() => { window.kept = document.querySelector('#grid .pad[data-id="c"]'); window.app.emit('snapshot', window.app.snapshot()); });
      assert.equal(await p.evaluate(() => document.activeElement === window.kept && window.kept.isConnected), true, 'tuile gardée, toujours au clavier');
      // Un son qui change a bien sa tuile refaite, les autres restent.
      await p.evaluate(() => { window.app.find('a').favorite = true; window.app.find('a').name = 'Bruh 2'; window.app.emit('snapshot', window.app.snapshot()); });
      assert.equal(await p.textContent('#grid .pad[data-id="a"] .name'), 'Bruh 2');
      assert.equal(await p.evaluate(() => document.querySelector('#grid .pad[data-id="a"] .fav').classList.contains('on')), true, 'favori affiché');
      assert.equal(await p.evaluate(() => document.activeElement === window.kept), true, 'les autres tuiles ne bougent pas');
      // Fichier disparu : la tuile le dit, puis redevient normale.
      await p.evaluate(() => window.app.emit('snapshot', { ...window.app.snapshot(), missing: ['c'] }));
      assert.equal(await p.evaluate(() => document.querySelector('#grid .pad[data-id="c"]').classList.contains('missing')), true, 'fichier manquant signalé');
      await p.evaluate(() => window.app.emit('snapshot', window.app.snapshot()));
      assert.equal(await p.evaluate(() => document.querySelector('#grid .pad[data-id="c"]').classList.contains('missing')), false, 'fichier revenu');
      // Un son qui joue garde sa tuile « en cours » quand une photo arrive.
      await p.evaluate(() => { window.app.emit('playing', [{ id: 'd', elapsed_ms: 400, duration_ms: 3000, looping: false }]); window.app.emit('snapshot', window.app.snapshot()); });
      assert.equal(await p.evaluate(() => document.querySelector('#grid .pad[data-id="d"]').classList.contains('playing')), true, 'toujours en cours');
      // Un son supprimé disparaît.
      await p.evaluate(() => { window.app.config.sounds = window.app.config.sounds.filter((x) => x.id !== 'f'); window.app.emit('snapshot', window.app.snapshot()); });
      assert.equal(await p.$('#grid .pad[data-id="f"]'), null);
    }),
    test('24. Signal : rien ne se chevauche, de la fenêtre étroite à la large, tout allumé ou non', async ({ p, shot }) => {
      // Renvoie ce qui déborde de la fenêtre ou passe sur un voisin.
      const problems = () => p.evaluate(() => {
        const seen = (e) => { const r = e.getBoundingClientRect(); const cs = getComputedStyle(e); return r.width > 1 && r.height > 1 && cs.visibility !== 'hidden' && cs.display !== 'none'; };
        const name = (e) => e.id || e.className || e.tagName;
        const els = [...document.querySelectorAll('.sg-top .brand, .sg-top .search-box, .sg-actions > button, .sg-tabs .tab, .sg-tools > *, #dock-now, #btn-stop, .dock-states .pill, #share-stop, #mic-toggle, .dock-vol, #cable-status, #btn-dock-more')].filter(seen);
        const out = [];
        const rects = els.map((e) => e.getBoundingClientRect());
        rects.forEach((r, i) => {
          if (r.left < -0.5 || r.right > innerWidth + 0.5) out.push(`${name(els[i])} sort de la fenêtre`);
          for (let j = i + 1; j < rects.length; j++) {
            const q = rects[j];
            if (Math.min(r.right, q.right) - Math.max(r.left, q.left) > 1 && Math.min(r.bottom, q.bottom) - Math.max(r.top, q.top) > 1) out.push(`${name(els[i])} sur ${name(els[j])}`);
          }
        });
        // Sur chaque tuile, le raccourci et la durée restent dans la tuile.
        for (const pad of document.querySelectorAll('#grid .pad')) {
          const box = pad.getBoundingClientRect();
          for (const part of pad.querySelectorAll('.key, .dur, .left')) {
            const r = part.getBoundingClientRect();
            if (seen(part) && (r.right > box.right - 4 || r.left < box.left)) out.push(`${part.className} dépasse de la tuile ${pad.dataset.id}`);
          }
        }
        const playing = document.querySelector('#dock-now:not(.idle) .dock-name');
        if (playing && playing.getBoundingClientRect().width < 60) out.push('nom du son en cours illisible');
        return out;
      });
      const dockHeight = () => p.$eval('#dock', (d) => d.offsetHeight);
      const ready = (ok) => p.evaluate((on) => { window.app.config.settings.virtual_device = on ? 'CABLE Input' : null; window.app.emit('snapshot', window.app.snapshot()); }, ok);
      const widths = [1280, 1100, 960, 800, 640];
      // Au calme : Discord prêt, puis « Discord n'entend rien ».
      for (const ok of [true, false]) {
        await ready(ok);
        for (const w of widths) {
          await p.setViewportSize({ width: w, height: 680 });
          assert.deepStrictEqual(await problems(), [], `au calme, ${ok ? 'prêt' : 'à réparer'}, ${w} px`);
          // Taille d'origine de la fenêtre et plus large : la barre du bas tient sur une ligne.
          if (w >= 960) assert.ok((await dockHeight()) <= 80, `barre du bas sur une ligne à ${w} px`);
        }
      }
      await shot('signal-960-calme');
      // Tout allumé : un son au long nom, partage en direct, Surprise, son programmé, salon, ne pas déranger.
      await p.setViewportSize({ width: 1280, height: 680 });
      await p.click('#btn-dock-more');
      await p.click('#ctx-menu >> text=Partager une appli');
      await p.waitForSelector('.share-app');
      await p.click('.share-go');
      await p.waitForSelector('#share-pill.live');
      await p.keyboard.press('Escape');
      await p.evaluate(() => {
        window.app.find('e').name = 'Musique calme pour les longues soirées entre potes';
        window.app.find('a').hotkey = 'Ctrl+Shift+KeyK';
        window.app.find('d').hotkey = 'Ctrl+Alt+Shift+F12';
        window.app.config.settings.scheduled = [{ id: 'x', sound_id: 'a', at_ms: Date.now() + 3600e3 }];
        window.app.emit('snapshot', { ...window.app.snapshot(), surprise_on: true });
        document.querySelector('#dnd-toggle').classList.add('on');
        window.app.emit('playing', [{ id: 'e', elapsed_ms: 12000, duration_ms: 95000, looping: false }]);
      });
      for (const w of widths) {
        await p.setViewportSize({ width: w, height: 680 });
        assert.deepStrictEqual(await problems(), [], `tout allumé, ${w} px`);
        assert.ok((await dockHeight()) <= 130, `barre du bas : deux lignes au plus à ${w} px`);
        // ✕ du partage : toujours cliquable (il passait sous le micro).
        assert.equal(await p.$eval('#share-stop', (e) => { const r = e.getBoundingClientRect(); const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2); return e.contains(hit); }), true, `✕ du partage cliquable à ${w} px`);
        await shot(`signal-${w}-tout`);
      }
    }),
    test('25. onglets dans une barre à gauche, en option', async ({ p, shot, toast }) => {
      const layout = () => p.evaluate(() => {
        const r = (q) => document.querySelector(q).getBoundingClientRect();
        const tabs = [...document.querySelectorAll('.sg-tabs .tab')].map((t) => t.getBoundingClientRect());
        return { list: r('.sg-tablist'), main: r('main'), dock: r('#dock'), top: r('.sg-top'), tabs, sep: getComputedStyle(document.querySelector('.tab-sep')).display, title: getComputedStyle(document.querySelector('.view-title')).display };
      });
      // D'office : les onglets en ligne, en haut.
      let l = await layout();
      assert.ok(l.tabs[1].top === l.tabs[0].top, 'en haut : sur une ligne');
      assert.equal(l.sep, 'none');
      // ⋯ › « Onglets à gauche ».
      await p.click('#btn-more');
      await p.click('#btn-side-tabs');
      assert.match(await toast(), /Onglets à gauche/);
      for (const w of [1280, 960, 800]) {
        await p.setViewportSize({ width: w, height: 680 });
        l = await layout();
        assert.ok(l.list.left === 0 && l.list.width >= 170, `colonne à gauche à ${w} px`);
        assert.ok(l.tabs[1].top > l.tabs[0].top && l.tabs[1].left === l.tabs[0].left, `onglets l'un sous l'autre à ${w} px`);
        assert.ok(l.main.left >= l.list.right - 0.5, `les sons à droite de la colonne à ${w} px`);
        assert.ok(l.list.top >= l.top.bottom - 0.5 && l.list.bottom <= l.dock.top + 0.5, `entre la barre du haut et le dock à ${w} px`);
        assert.equal(l.sep, 'block', '« Mes onglets » au-dessus de tes onglets');
        assert.equal(l.title, 'flex', 'le titre de l\'onglet ouvert reste affiché');
        if (w === 960) await shot('onglets-a-gauche');
      }
      // Le bord droit se glisse : plus large, plus étroit, limité, gardé ; double-clic = taille d'origine.
      const listW = async () => (await layout()).list.width;
      const drag = async (x) => {
        const g = await p.$eval('#side-resize', (e) => { const r = e.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; });
        await p.mouse.move(g.x, g.y); await p.mouse.down(); await p.mouse.move(x, g.y, { steps: 4 }); await p.mouse.up();
      };
      await drag(320);
      assert.ok(Math.abs((await listW()) - 320) <= 2, 'barre élargie à 320 px');
      assert.ok((await layout()).main.left >= 319, 'les sons suivent');
      await drag(60);
      assert.ok(Math.abs((await listW()) - 150) <= 2, 'pas plus étroite que 150 px');
      await drag(900);
      assert.ok((await listW()) <= 385, 'pas plus large que 380 px');
      await drag(260);
      assert.equal(await p.evaluate(() => JSON.parse(localStorage.getItem('soundboard.affichage')).views[0].d.side), 260, 'largeur gardée');
      await p.focus('#side-resize'); await p.keyboard.press('ArrowRight');
      assert.ok(Math.abs((await listW()) - 280) <= 2, 'flèche droite : +20 px');
      await p.dblclick('#side-resize');
      assert.ok(Math.abs((await listW()) - 220) <= 2, 'double-clic : taille d\'origine');
      // Fenêtre très étroite : retour en ligne pour laisser la place aux sons.
      await p.setViewportSize({ width: 600, height: 680 });
      l = await layout();
      assert.ok(l.main.left < 50, 'fenêtre étroite : pas de colonne');
      await p.setViewportSize({ width: 960, height: 680 });
      // Un clic dans la colonne ouvre l'onglet.
      await p.click('.sg-tablist .tab[data-cat="Jeux"]');
      assert.match(await p.textContent('#view-title'), /Jeux/);
      // Le réglage reflète le choix ; décoché, les onglets reviennent en haut.
      await p.click('#btn-settings');
      await p.click('.set-nav [data-action=display-page]');
      assert.ok(await p.isChecked('#display-panel [data-k=pos][value=gauche]'));
      await p.check('#display-panel [data-k=pos][value=haut]');
      await p.keyboard.press('Escape');
      assert.ok(!(await p.isVisible('#display-panel')), 'Échap ferme la page');
      l = await layout();
      assert.ok(l.tabs[1].top === l.tabs[0].top, 'remis en haut');
      assert.match(await p.textContent('#side-tabs-lbl'), /Onglets à gauche/);
    }),
    test('26. page Affichage : voir, annuler, enregistrer, exporter, retrouver', async ({ p, calls, config, toast, shot }) => {
      const css = (q, k) => p.$eval(q, (e, key) => getComputedStyle(e).getPropertyValue(key), k);
      const D = (k) => p.evaluate((key) => Display.d[key], k);
      const panel = (q) => `#display-panel ${q}`;
      const open = async () => { await p.click('#btn-settings'); await p.click('.set-nav [data-action=display-page]'); };
      // Une liste changée puis « Affichage » : le réglage n'est pas perdu.
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=general]');
      await p.setChecked('[name=close_to_tray]', true);
      await p.click('.set-nav [data-action=display-page]');
      await eventually(async () => (await config()).settings.close_to_tray === true, 'le réglage changé juste avant est gardé');
      // Chaque thème change vraiment le fond, tout de suite.
      const seen = new Set();
      for (const t of ['nuit', 'noir', 'abysse', 'moka', 'jour', 'contraste']) { await p.click(panel(`[data-theme-is=${t}]`)); seen.add(await css('body', 'background-color')); }
      assert.ok(seen.size >= 5, 'des fonds vraiment différents');
      await p.check(panel('[data-k=clair][value=true]'), { force: true });
      assert.equal(await p.evaluate(() => document.documentElement.dataset.theme), 'light');
      // Une couleur illisible sur ce fond est corrigée pour les textes.
      await p.click(panel('[data-theme-is=jour]'));
      await p.click(panel('[data-accent="#e9e9e6"]'));
      assert.match(await p.textContent(panel('[data-note]')), /Corrigée/);
      assert.ok(await p.evaluate(() => Display.contrast(Display.accentColors().ink, '#ffffff') >= 4.5));
      // Annuler, Rétablir, au clavier aussi.
      await p.click(panel('[data-act=undo]'));
      assert.equal(await D('accent'), '');
      await p.keyboard.press('Control+y');
      assert.equal(await D('accent'), '#e9e9e6');
      await p.click(panel('[data-act=reset]'));
      assert.equal(await D('theme'), 'nuit');
      assert.match(await toast(), /affichage d'origine/);
      await p.click('#toast button');
      assert.equal(await D('theme'), 'jour', 'le retour à l\'origine s\'annule');
      await p.click(panel('[data-act=reset]'));
      // Tout arrêter, Micro et Réglages restent cliquables pendant les réglages.
      for (const q of ['#btn-stop', '#mic-toggle', '#btn-settings']) assert.ok(await p.$eval(q, (e) => { const r = e.getBoundingClientRect(); return e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)); }), q);
      await p.evaluate(() => window.app.emit('playing', [{ id: 'a', elapsed_ms: 100, duration_ms: 4000, looping: false }]));
      await p.focus(panel('[data-k=dens][value=normal]'));
      await p.keyboard.press('Escape');
      assert.equal((await calls('stop_all')).length, 1, 'Échap arrête les sons, même dans la page');
      assert.ok(await p.isVisible('#display-panel'));
      await p.evaluate(() => window.app.emit('playing', []));
      // Ce qu'on cache disparaît, les fonctions restent trouvables.
      await p.click(panel('[data-act=more]'));
      await p.click(panel('summary:has-text("Disposition")'));
      for (const k of ['b_envoyer', 'b_ajouter', 't_top', 'vol', 'salon', 'count']) await p.click(panel(`[data-k=${k}]`));
      for (const q of ['#tab-send', '#btn-add-menu', '.dock-vol']) assert.ok(!(await p.isVisible(q)), q);
      assert.ok(!(await p.$$eval('#tabs .tab', (l) => l.map((t) => t.getAttribute('aria-label')))).includes('Les plus joués'));
      await p.click(panel('[data-k=b_ligne]'));
      assert.ok(await p.isVisible('#top-online'));
      await p.fill('#search', 'envoyer');
      assert.match(await p.textContent('#search-actions'), /Envoyer un extrait/);
      await p.fill('#search', '');
      // Cartes : emoji au lieu de l'image, onglet affiché.
      await p.click(panel('summary:has-text("Forme et infos")'));
      await p.click(panel('[data-k=tab]'));
      assert.equal(await p.textContent(`${pad('a')} .meta`), 'Memes');
      assert.ok(await p.isVisible(`${pad('a')} .meta`));
      // Un onglet a sa vue et son tri à lui ; les autres gardent ceux de l'affichage.
      await p.click(panel('summary:has-text("Mes onglets")'));
      await p.click(panel('.dp-pick[data-name=Jeux]'));
      await p.selectOption(panel('select[data-own=view]'), 'list');
      assert.ok(await p.$eval('#grid', (g) => g.classList.contains('list')));
      await p.click('.sg-tabs .tab[data-cat=Memes]');
      assert.ok(!(await p.$eval('#grid', (g) => g.classList.contains('list'))));
      // Ordre et couleur des onglets : changés et annulés comme le reste.
      await p.click(panel('[data-tab-act=down][data-name=Memes]'));
      await eventually(async () => (await config()).categories[0] === 'Jeux', 'Memes descend');
      await p.click(panel('.dp-pick[data-name=Memes]'));
      await p.click(panel('[data-tab-act=color][data-name="#4dabf7"]'));
      await eventually(async () => (await config()).tab_styles.Memes?.color === '#4dabf7', 'couleur');
      await p.click(panel('[data-act=undo]'));
      await p.click(panel('[data-act=undo]'));
      await eventually(async () => { const c = await config(); return c.categories[0] === 'Memes' && !c.tab_styles.Memes?.color; }, 'annulés');
      await shot('affichage-page');
      // Onglet renommé : sa vue le suit.
      await p.evaluate(() => openTabDialog('rename', 'Jeux'));
      await p.fill('#dlg-tab [name=tab_name]', 'Parties');
      await p.click('#dlg-tab button[value=save]');
      await eventually(() => p.evaluate(() => Display.tabOwn('Parties', 'view') === 'list' && !Display.tabOwn('Jeux', 'view')), 'vue gardée');
      // Nouvel affichage, puis un clic en haut pour revenir ; aussi par la recherche.
      await p.click(panel('[data-act=new]'));
      await p.fill(panel('.dp-ask input'), 'Soirée');
      await p.keyboard.press('Enter');
      await p.click(panel('[data-theme-is=moka]'));
      assert.equal(await p.evaluate(() => Display.views.map((v) => v.n + ':' + v.d.theme).join()), 'Normal:nuit,Jeu:noir,Rangement:nuit,Soirée:moka');
      assert.ok(await p.isVisible('#views-select'), 'plus de trois affichages : une liste');
      await p.click(panel('[data-act=close]'));
      await p.fill('#search', 'affichage jeu');
      await p.click('#search-actions button');
      assert.equal(await D('theme'), 'noir');
      // Exporter puis importer : pareil. Un fichier abîmé ne change rien.
      await p.selectOption('#views-select', { label: 'Soirée' });
      await open();
      await p.click(panel('[data-act=export]'));
      await eventually(() => p.evaluate(() => !!window.app.exported), 'exporté');
      for (const bad of ['{oups', '{"version":1}', 'null']) {
        await p.evaluate((t) => { window.app.toImport = t; }, bad);
        await p.click(panel('[data-act=import]'));
        await eventually(async () => /abîmé/.test(await toast()), 'refusé');
        assert.equal(await p.evaluate(() => Display.views.length), 4);
      }
      await p.evaluate(() => { const o = JSON.parse(window.app.exported.text); o.reglages.size = 9999; o.reglages.pirate = '<img>'; window.app.toImport = JSON.stringify(o); });
      await p.click(panel('[data-act=import]'));
      await eventually(() => p.evaluate(() => Display.views.length === 5), 'importé');
      assert.deepStrictEqual(await p.evaluate(() => [Display.d.theme, Display.d.size, 'pirate' in Display.d]), ['moka', 140, false]);
      // Un réglage se retrouve depuis « Chercher un réglage ».
      await p.click('#btn-settings');
      await p.fill('#set-search', 'arrondi');
      await p.click('#set-results button');
      assert.ok(await p.isVisible(panel('[data-k=rad]')));
      // Au redémarrage, tout est là, même si seul le fichier reste.
      await eventually(() => p.evaluate(() => JSON.parse(sessionStorage.getItem('fichier')).views.length === 5), 'écrit dans le fichier');
      await p.evaluate(() => localStorage.removeItem('soundboard.affichage'));
      await p.reload();
      await p.waitForSelector('#grid .pad');
      await eventually(async () => (await D('theme')) === 'moka', 'relu du fichier');
    }),
    test('27. image de fond réduite ; préférences abîmées ou anciennes', async ({ p, toast, shot }) => {
      const boot = async (ls, file, broken) => {
        // L'écriture du fichier attend un peu : elle ne doit pas tomber après le ménage.
        await p.waitForTimeout(400);
        await p.evaluate(([l, f, b]) => {
          for (const k of Object.keys(localStorage)) if (!k.includes('seenVersion')) localStorage.removeItem(k);
          sessionStorage.clear();
          for (const k in l) localStorage.setItem(k, l[k]);
          if (f != null) sessionStorage.setItem('fichier', f);
          if (b) sessionStorage.setItem('fichierAbime', '1');
        }, [ls, file, broken]);
        await p.reload();
        await p.waitForSelector('#grid .pad');
        await p.waitForTimeout(100);
        return p.evaluate(() => Display.d);
      };
      // Une grande photo : réduite à 1920 px, floutée et assombrie une fois pour toutes.
      await p.evaluate(() => openDisplay('back'));
      await p.check('#display-panel [data-k=back][value=image]', { force: true });
      const big = await p.evaluate(async () => { const c = document.createElement('canvas'); c.width = 5000; c.height = 3000; const g = c.getContext('2d'); g.fillStyle = '#3a7'; g.fillRect(0, 0, 5000, 3000); const b = await new Promise((r) => c.toBlob(r, 'image/png')); return [...new Uint8Array(await b.arrayBuffer())]; });
      await p.setInputFiles('#display-panel input[type=file]', { name: 'photo.png', mimeType: 'image/png', buffer: Buffer.from(big) });
      await eventually(async () => /1920 × 1152/.test(await p.textContent('#display-panel [data-info]')), 'réduite');
      await eventually(() => p.evaluate(() => getComputedStyle(document.body, '::before').backgroundImage.startsWith('url("data:image/jpeg')), 'affichée');
      // Et vraiment visible : un coin vide de la page n'est plus de la couleur du thème.
      const corner = async () => (await p.screenshot({ clip: { x: 4, y: 560, width: 8, height: 8 } })).toString('base64');
      const withImage = await corner();
      await p.evaluate(() => Display.set('back', 'degrade'));
      const withGradient = await corner();
      await p.evaluate(() => Display.set('back', 'uni'));
      const plain = await corner();
      assert.ok(withImage !== plain && withGradient !== plain && withImage !== withGradient, 'image et dégradé visibles');
      await p.evaluate(() => Display.set('back', 'image'));
      await shot('affichage-image');
      await p.setInputFiles('#display-panel input[type=file]', { name: 'x.png', mimeType: 'image/png', buffer: Buffer.from('pas une image') });
      await eventually(async () => /illisible/.test(await toast()), 'fichier qui n\'est pas une image');
      // Anciens réglages repris au premier lancement.
      let d = await boot({ 'soundboard.theme': 'light', 'soundboard.view': 'list', 'soundboard.sort': 'name', 'soundboard.padSize': '180', 'soundboard.display': '{"zoom":"1.25","reduceMotion":true,"sideTabs":true,"sideTabsW":260}' });
      assert.deepStrictEqual([d.theme, d.view, d.sort, d.size, d.zoom, d.motion, d.pos, d.side], ['jour', 'list', 'name', 180, '1.25', 'reduced', 'gauche', 260]);
      d = await boot({ 'soundboard.theme': 'auto', 'soundboard.display': '{"contrast":true}' });
      assert.deepStrictEqual([d.theme, d.follow], ['contraste', true]);
      // Abîmé : l'affichage d'origine, sans plantage, et on le dit.
      for (const bad of ['{oups', 'null', '[]', '{"views":[]}', '{"views":"x"}']) {
        d = await boot({ 'soundboard.affichage': bad });
        assert.equal(JSON.stringify(d), await p.evaluate(() => JSON.stringify(Display.BASE)), bad);
        assert.match(await toast(), /abîmé/);
      }
      d = await boot({}, null, true);
      assert.match(await toast(), /abîmé/);
      // Une seule valeur folle : elle seule revient à l'origine.
      d = await boot({}, JSON.stringify({ at: 5, cur: 9, views: [{ n: 7, d: { theme: 'moka', size: -4, accent: 'url(x)', dur: 'oui' } }, null], tabs: { Memes: { view: 'zzz', sort: 'name' } } }));
      assert.deepStrictEqual([d.theme, d.size, d.accent, d.dur], ['moka', 140, '', true]);
    }),
    test('22. partager une appli : liste, rappel, en direct, volume, ✕, Windows ancien', async ({ p, calls, slide, toast, shot }) => {
      // Au repos, « Partager une appli » est dans le menu « Plus » ; en direct, la pastille rouge est en bas.
      assert.ok(!(await p.isVisible('#share-pill')));
      await viaMore(p, 'Partager une appli');
      await p.waitForSelector('.share-app');
      const list = await p.textContent('#share-pop');
      assert.match(list, /Spotify[\s\S]*Brave[\s\S]*VLC/, 'les applis, la plus forte d\'abord');
      assert.match(list, /usage personnel/, 'rappel à la première activation');
      assert.match(await p.textContent('.share-app.on'), /Spotify/, 'celle qui joue est choisie d\'office');
      await shot('partage-appli-liste');
      await p.click('.share-go');
      await p.waitForSelector('#share-pill.live');
      assert.ok(await p.isVisible('#share-pill'), 'en direct : visible en bas');
      assert.deepStrictEqual(await calls('app_share_start'), [{ exe: 'Spotify.exe', pid: 22900 }]);
      assert.match(await p.textContent('#share-pill'), /En direct · Spotify/);
      assert.ok(await p.isVisible('#share-stop'), '✕ pour couper');
      assert.match(await toast(), /Spotify part maintenant/);
      await slide('#share-volume', 35);
      await eventually(() => p.evaluate(() => window.app.config.settings.app_share_volume === 0.35), 'volume gardé');
      assert.match(await p.textContent('.share-vol'), /35 %/);
      await p.evaluate(() => window.app.emit('app-share', { ...window.app.share, level: 0.5 }));
      assert.notStrictEqual(await p.$eval('#share-level', (e) => e.style.width), '0%', 'niveau en direct');
      // Le curseur monte jusqu'à 200 % ; le niveau automatique est coché d'office et se coupe.
      await slide('#share-volume', 150);
      await eventually(() => p.evaluate(() => window.app.config.settings.app_share_volume === 1.5), 'volume au-dessus de 100 %');
      assert.match(await p.textContent('.share-vol'), /150 %/);
      assert.ok(await p.isChecked('#share-auto-level'), 'niveau automatique d\'office');
      await p.uncheck('#share-auto-level');
      await eventually(() => p.evaluate(() => window.app.config.settings.app_share_auto_level === false), 'niveau automatique coupé');
      await p.uncheck('#share-duck-voice');
      await eventually(() => p.evaluate(() => window.app.config.settings.app_share_duck_voice === false), 'baisse coupée');
      assert.match(await p.textContent('.share-hint kbd'), /Ctrl \+ Alt \+ M/);
      // La barre du bas a pu passer sur deux lignes : « Arrêter le partage » reste au-dessus d'elle.
      assert.ok(await p.evaluate(() => document.querySelector('#share-pop .share-go').getBoundingClientRect().bottom <= document.querySelector('#dock').getBoundingClientRect().top), 'le panneau du partage ne passe pas sous la barre du bas');
      await shot('partage-appli-direct');
      // Spotify fermé : la pastille attend, sans couper le partage.
      await p.evaluate(() => window.app.emit('app-share', { ...window.app.share, state: 'waiting', message: 'En attente de Spotify' }));
      assert.ok(await p.$eval('#share-pill', (e) => e.classList.contains('wait')));
      assert.match(await p.textContent('#share-pill'), /En attente de Spotify/);
      await p.evaluate(() => window.app.emit('app-share', { ...window.app.share, state: 'live' }));
      await p.click('#share-stop');
      assert.strictEqual((await calls('app_share_stop')).length, 1);
      assert.match(await p.textContent('#share-pill'), /^Partager une appli$/);
      assert.ok(!(await p.isVisible('#share-stop')));
      assert.ok(!(await p.isVisible('#share-pop')));
      // Deuxième fois : plus de rappel. Windows trop ancien : message clair.
      await viaMore(p, 'Partager une appli');
      await p.waitForSelector('.share-app');
      assert.doesNotMatch(await p.textContent('#share-pop'), /usage personnel/);
      await p.keyboard.press('Escape');
      assert.ok(!(await p.isVisible('#share-pop')));
      await p.evaluate(() => { window.app.oldWindows = true; });
      await viaMore(p, 'Partager une appli');
      await p.waitForSelector('.share-error');
      assert.match(await p.textContent('.share-error'), /trop ancien/);
      assert.ok(await p.$eval('.share-go', (b) => b.disabled));
      await shot('partage-appli-windows-ancien');
      // Le raccourci se règle avec les autres.
      await p.keyboard.press('Escape');
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=keys]');
      assert.strictEqual(await p.$eval('#dlg-settings [name=app_share_hotkey]', (i) => i.dataset.hotkey), 'Ctrl+Alt+KeyM');
    }),
    test('Recherche en ligne : site muet, réessai, page répétée', async ({ p }) => {
      await p.evaluate(() => {
        window.mode = 'mute';
        window.app.cmds.search_online = () => {
          if (window.mode === 'mute') return new Promise((ok) => { window.lateAnswer = ok; });
          if (window.mode === 'down') return Promise.reject('MyInstants met trop de temps à répondre.');
          return [{ name: 'Vine boom', url: 'u1' }];
        };
      });
      await viaAdd(p, 'Chercher en ligne');
      await p.fill('#online-form [name=q]', 'boom');
      await p.click('#online-form button');
      await p.waitForSelector('.online-wait');
      // Une deuxième recherche remplace la première, dont la réponse tardive est ignorée.
      await p.evaluate(() => { window.mode = 'down'; });
      await p.click('#online-form button');
      await p.waitForSelector('.online-wait button');
      await p.evaluate(() => window.lateAnswer([{ name: 'Trop tard', url: 'u9' }]));
      assert.match(await p.textContent('#online-results'), /^MyInstants met trop de temps à répondre\. Réessayer$/);
      await p.evaluate(() => { window.mode = 'ok'; });
      await p.click('.online-wait button');
      await p.waitForSelector('#online-results .row');
      // Le site redonne la même page : pas de doublon, et la liste s'arrête.
      await p.click('#online-more');
      await p.waitForSelector('#online-more', { state: 'hidden' });
      await p.waitForSelector('.online-wait', { state: 'detached' });
      assert.strictEqual(await p.locator('#online-results .row').count(), 1);
    }),
    test('Mot magique : réglage, mot du son, mot inconnu, son lancé', async ({ p, sound, config, toast, shot }) => {
      await p.click('#btn-settings');
      await p.click('.set-nav [data-tab=mic]');
      await p.check('[name=magic_words]');
      await p.evaluate(() => window.app.emit('magic-status', { state: 'on', text: "J'écoute ton micro : 1 mot magique.", unknown: ['blablouf'] }));
      assert.match(await p.textContent('#magic-status'), /1 mot magique.*« blablouf »/);
      await p.$eval('#magic-status', (el) => el.scrollIntoView({ block: 'center' }));
      await shot('mot-magique-reglage');
      await p.click('#dlg-settings button[value=save]');
      await eventually(async () => (await config()).settings.magic_words === true, 'réglage enregistré');
      await p.evaluate(() => window.app.emit('snapshot', window.app.snapshot()));
      await p.click(pad('b'), { button: 'right' });
      await p.click('#ctx-menu >> text=Modifier…');
      await p.fill('#dlg-sound [name=magic_word]', 'Blablouf');
      assert.match(await p.textContent('#magic-word-hint'), /ne connaît pas « blablouf »/);
      await p.evaluate(() => { window.app.find('a').magic_word = "C'est l’heure"; window.app.emit('snapshot', window.app.snapshot()); });
      await p.fill('#dlg-sound [name=magic_word]', "c'est L'heure !");
      assert.match(await p.textContent('#magic-word-hint'), /« Bruh » a déjà ce mot magique/);
      await p.fill('#dlg-sound [name=magic_word]', '  Klaxon ');
      assert.match(await p.textContent('#magic-word-hint'), /ne dis jamais/);
      await p.$eval('#dlg-sound [name=magic_word]', (el) => el.scrollIntoView({ block: 'center' }));
      await shot('mot-magique-son');
      await p.click('#dlg-sound button[value=save]');
      await eventually(async () => (await sound('b')).magic_word === 'Klaxon', 'mot enregistré');
      await p.evaluate(() => window.app.emit('magic-heard', { word: 'Klaxon', name: 'Airhorn' }));
      assert.match(await toast(), /🪄 « Klaxon » : Airhorn/);
    }),
  ]);
  await browser.close();
  server.close();
  if (bad) { console.error(`${bad} essai(s) en échec`); process.exit(1); }
  console.log('Gestes OK');
})();
