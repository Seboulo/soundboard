// Vérifie le prototype React (ui-react/) sans l'appli : il est chargé dans
// Chromium avec un faux moteur Tauri. Avant : cd ui-react && npm ci && npm run build.
// Lancement : node tests/react-proto.js [capture.png]
const http = require('http');
const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');

const DIST = path.join(__dirname, '..', 'ui-react', 'dist');
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css' };

(async () => {
  const server = http.createServer((req, res) => {
    let file = path.join(DIST, decodeURIComponent(req.url.split('?')[0]));
    if (file === DIST + '/') file = path.join(DIST, 'index.html');
    if (!file.startsWith(DIST) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'Content-Type': TYPES[path.extname(file)] || 'application/octet-stream' });
    fs.createReadStream(file).pipe(res);
  }).listen(8766);

  const b = await chromium.launch();
  const p = await b.newPage({ viewport: { width: 820, height: 520 }, deviceScaleFactor: 2 });
  const errs = [];
  p.on('pageerror', (e) => errs.push(String(e)));
  await p.addInitScript(() => {
    const snap = {
      config: {
        sounds: [
          { id: 'a', name: 'Air horn', hotkey: 'Numpad1', volume: 1, color: '', emoji: '📯', analysis: { duration_ms: 2400 }, path: 'a.mp3' },
          { id: 'b', name: 'Applaudissements', hotkey: null, volume: 1, color: '', emoji: '👏', analysis: { duration_ms: 5200 }, path: 'b.mp3' },
        ],
        settings: { monitor_device: null, virtual_device: 'CABLE Input (VB-Audio Virtual Cable)', mic_enabled: true },
      },
      devices: { outputs: ['Casque (USB)', 'Haut-parleurs (Realtek)', 'CABLE Input (VB-Audio Virtual Cable)'], inputs: [], default_output: 'Casque (USB)', default_input: null, vb_cable: 'CABLE Input (VB-Audio Virtual Cable)' },
      warnings: [], version: '3.11.0', missing: [], rev: 1,
    };
    const cbs = new Map(); const listeners = {}; let n = 1;
    window.__calls = [];
    window.__emit = (event, payload) => (listeners[event] || []).forEach((id) => cbs.get(id)?.({ event, payload, id: 0 }));
    window.__TAURI_INTERNALS__ = {
      transformCallback: (cb) => { const id = n++; cbs.set(id, cb); return id; },
      unregisterCallback: (id) => cbs.delete(id),
      invoke: async (cmd, args) => {
        if (cmd === 'plugin:event|listen') { (listeners[args.event] ||= []).push(args.handler); return n++; }
        if (cmd === 'plugin:event|unlisten') return;
        window.__calls.push([cmd, args]);
        if (cmd === 'get_state' || cmd === 'refresh_devices' || cmd === 'pick_sounds') return snap;
        if (cmd === 'update_sound') { const i = snap.config.sounds.findIndex((s) => s.id === args.sound.id); snap.config.sounds[i] = args.sound; return snap; }
        if (cmd === 'update_settings') { snap.config.settings = args.settings; return snap; }
        if (cmd === 'play_sound') { setTimeout(() => window.__emit('playing', [{ id: args.id, elapsed_ms: 900, duration_ms: 2400, looping: false }]), 10); return 'Started'; }
        return null;
      },
    };
  });

  let bad = 0;
  const check = (ok, what) => { if (!ok) { bad++; console.log('ÉCHEC :', what); } else console.log('ok :', what); };
  const calls = () => p.evaluate(() => window.__calls);

  await p.goto('http://localhost:8766/');
  await p.waitForSelector('.pad');
  check((await p.locator('.pad-main').count()) === 2, 'deux sons + un emplacement vide');
  check((await p.locator('.pad-empty').count()) === 1, 'emplacement « Choisir un son »');
  check((await p.locator('.pad-key').first().textContent()) === 'Pavé 1', 'raccourci affiché lisiblement');

  await p.locator('.pad-main').first().click();
  await p.waitForSelector('.pad.playing');
  check((await calls()).some(([c, a]) => c === 'play_sound' && a.id === 'a'), 'clic = play_sound');
  check((await p.locator('.now').textContent()).includes('Air horn'), 'barre du bas : son en cours');

  // Raccourci : Q seul refusé, Ctrl+Q accepté.
  await p.locator('.pad-key').nth(1).click();
  await p.keyboard.press('KeyQ');
  check(await p.locator('.error').isVisible(), 'touche d\'écriture seule refusée');
  await p.keyboard.press('Control+KeyQ');
  await p.waitForTimeout(50);
  const up = (await calls()).find(([c]) => c === 'update_sound');
  check(up && up[1].sound.hotkey === 'Ctrl+KeyQ' && up[1].takeHotkey === true && up[1].sound.path === 'b.mp3', 'Ctrl+Q enregistré, son renvoyé intact');
  check((await p.locator('.pad-key').nth(1).textContent()) === 'Ctrl + Q', 'nouveau raccourci affiché');

  // Sortie audio.
  await p.locator('.outputs select').first().selectOption('Haut-parleurs (Realtek)');
  await p.waitForTimeout(50);
  const st = (await calls()).find(([c]) => c === 'update_settings');
  check(st && st[1].settings.monitor_device === 'Haut-parleurs (Realtek)' && st[1].settings.mic_enabled === true, 'sortie casque changée, autres réglages gardés');

  if (process.argv[2]) {
    await p.locator('.outputs select').first().selectOption('');
    await p.waitForTimeout(100);
    await p.evaluate(() => window.__emit('playing', [{ id: 'a', elapsed_ms: 900, duration_ms: 2400, looping: false }]));
    await p.waitForTimeout(150);
    await p.screenshot({ path: process.argv[2] });
  }
  check(errs.length === 0, 'aucune erreur JS ' + errs.join(' | '));
  await b.close(); server.close();
  process.exit(bad ? 1 : 0);
})();
