// L'éditeur du téléphone dans l'appli Android, avec un faux PC : couper un son,
// enlever un passage, volume, effets, annuler/refaire, zoom à deux doigts, et
// le passage d'une vidéo avant de l'envoyer.
// Lancement : node tests/phone-edit.js  (CAPTURES=dossier pour les images)
const fs = require('fs');
const path = require('path');
const assert = require('assert');
const { chromium } = require('playwright');
const UI = path.join(__dirname, '..', 'ui');
const SHOTS = process.env.CAPTURES;
const HOST = 'https://appassets.androidplatform.net';
const TOKEN = '0123456789abcdef0123456789abcdef';

function wav(seconds) {
  const n = Math.round(8000 * seconds);
  const b = Buffer.alloc(44 + n * 2);
  b.write('RIFF', 0); b.writeUInt32LE(36 + n * 2, 4); b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22); b.writeUInt32LE(8000, 24);
  b.writeUInt32LE(16000, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write('data', 36); b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(Math.sin(i / 5) * 6000), 44 + i * 2);
  return b;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function eventually(check, what, ms = 5000) {
  const end = Date.now() + ms;
  for (;;) {
    if (await check()) return;
    if (Date.now() > end) throw new Error(`jamais vu : ${what}`);
    await sleep(60);
  }
}

(async () => {
  const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] });
  const page = await browser.newPage({ viewport: { width: 390, height: 800 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true });
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));

  // 45 s de mire (ffmpeg testsrc2), toute petite. VIDEO=fichier.webm pour de plus belles captures.
  const video = fs.readFileSync(process.env.VIDEO || path.join(__dirname, 'passage.webm'));
  const PEAKS = Array.from({ length: 600 }, (_, i) => Math.round(Math.abs(Math.sin(i / 23) * Math.cos(i / 7)) * 80 + 8) / 100);
  const pc = {
    old: false, badVideo: false, sent: null, previews: [], saved: null, links: [],
    sounds: [
      { id: 'a', name: 'Vine boom', emoji: '💥', color: '#5865f2', category: 'Memes', v: 'a1', gain: 1 },
      { id: 'b', name: 'Bruh', emoji: '😐', color: '#ed4245', category: 'Memes', v: 'b1', gain: 1 },
    ],
  };
  // THEME=light : toutes les captures en Jour.
  if (process.env.THEME) await page.addInitScript((t) => { if (!localStorage.getItem('theme')) localStorage.setItem('theme', t); }, process.env.THEME);
  await page.addInitScript(() => { window.Appli = { fullScreen() {}, findPc() {}, pcHere() {}, done() {}, checkUpdate() {}, update() {} }; });
  await page.route(`${HOST}/**`, async (route) => {
    const url = new URL(route.request().url());
    const q = Object.fromEntries(url.searchParams);
    const json = (body, status = 200) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
    const none = () => route.fulfill({ status: 404, contentType: 'text/plain', body: 'introuvable' });
    switch (url.pathname) {
      case '/': return route.fulfill({ status: 200, contentType: 'text/html', body: fs.readFileSync(path.join(UI, 'phone.html')) });
      case '/font.woff2': return route.fulfill({ status: 200, contentType: 'font/woff2', body: fs.readFileSync(path.join(UI, 'fonts/SchibstedGrotesk-latin.woff2')) });
      case '/emoji.js': return route.fulfill({ status: 200, contentType: 'text/javascript', body: fs.readFileSync(path.join(UI, 'emoji.js')) });
      case '/app/added': return json({ sounds: pc.added || [], sending: null, oldPc: false, freesound: false });
      case '/app/shared': return json({ kind: 'none' });
      case '/api/state': return json({ version: '4.2.0', sounds: pc.sounds, tabs: ['Memes'], playing: [], ...pc.live, stop_previous: false, clips: [], in_room: true, room: { members: [{ id: 'm1', name: 'Kevin' }], target: null } });
      case '/api/sound': case '/app/file': return route.fulfill({ status: 200, contentType: 'application/octet-stream', body: wav(0.2) });
      case '/api/sound/info':
        if (pc.old) return none();
        return json({ duration_ms: 10000, start_ms: 0, end_ms: null, cuts: [], volume: 1, fx: { speed: 1, pitch: 0, reverse: false, tone: 'normal', echo: 0, fade_in_ms: 0, fade_out_ms: 0 }, gain: 0.8, peaks: PEAKS, ...pc.saved });
      case '/api/sound/preview':
        pc.previews.push(JSON.parse(q.set));
        return route.fulfill({ status: 200, contentType: 'audio/wav', body: wav(3) });
      case '/api/sound/edit':
        pc.edit = q;
        if (q.set) {
          pc.saved = JSON.parse(q.set);
          pc.saved.fx.speed = Math.fround(pc.saved.fx.speed); // comme le PC (f32)
        }
        return json({ ok: true });
      case '/api/clip/link':
        pc.links.push(q);
        return json({ path: 'C:\\envoi\\v.webm', kind: 'video', title: 'Un chat', size: 1, has_audio: false, cut: !!pc.cut });
      case '/api/clip/media': return pc.badVideo ? none() : route.fulfill({ status: 200, contentType: 'application/octet-stream', body: video });
      case '/api/clip/send': pc.sent = q; return json({ ok: true });
      default: return none();
    }
  });
  const shot = async (name) => { if (SHOTS) { await sleep(500); await page.screenshot({ path: path.join(SHOTS, `${name}.png`) }); } };
  const text = (sel) => page.textContent(sel);
  let n = 0;
  const step = async (name, fn) => {
    n++;
    try {
      await fn();
      console.log(`ok ${n} - ${name}`);
    } catch (e) {
      console.log(`échec ${n} - ${name}\n${e.stack}`);
      process.exitCode = 1;
    }
  };
  // De vrais doigts, un ou deux.
  const cdp = await page.context().newCDPSession(page);
  const touch = (type, ...points) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: points.map(([x, y], id) => ({ x, y, id })) });
  const box = (sel) => page.locator(sel).boundingBox();
  async function drag(sel, a, b) {
    const r = await box(sel);
    const y = r.y + r.height / 2;
    const at = (f) => r.x + 20 + f * (r.width - 40); // 20 px de marge de chaque côté
    await touch('touchStart', [at(a), y]);
    for (let i = 1; i <= 8; i++) await touch('touchMove', [at(a + ((b - a) * i) / 8), y]);
    await touch('touchEnd');
  }
  async function pinch(sel, mid, from, to) {
    const r = await box(sel);
    const y = r.y + r.height / 2;
    const x = r.x + mid * r.width;
    await touch('touchStart', [x - from, y], [x + from, y]);
    for (let i = 1; i <= 8; i++) { const d = from + ((to - from) * i) / 8; await touch('touchMove', [x - d, y], [x + d, y]); }
    await touch('touchEnd');
  }
  const draft = () => page.evaluate('draftOf()');
  const near = (v, want, by, what) => assert.ok(Math.abs(v - want) <= by, `${what} : ${v}, attendu ${want}`);
  const openSound = async (id) => {
    await page.click(`.pad[data-id=${id}]`, { button: 'right' });
    await eventually(() => page.isVisible('#wave'), 'onde');
    await sleep(350); // la fiche finit de monter
  };

  await page.goto(`${HOST}/?app=4.2.0&t=${TOKEN}`);
  await page.waitForSelector('.pad');

  await step('appui long : l\'onde du son est là, rien n\'est à annuler', async () => {
    await openSound('a');
    assert.match(await text('#cut-info'), /0:00,00 → 0:10,00 · dure 10,0 s/);
    assert.strictEqual(await page.isDisabled('#undo'), true);
  });

  await step('les deux poignées se glissent au doigt', async () => {
    await drag('#wave', 0, 0.2);
    await drag('#wave', 1, 0.8);
    const d = await draft();
    near(d.start_ms, 2000, 60, 'début');
    near(d.end_ms, 8000, 60, 'fin');
  });

  await step('enlever un passage, puis le remettre', async () => {
    await page.click('#cut-add');
    let d = await draft();
    assert.strictEqual(d.cuts.length, 1);
    assert.ok(d.cuts[0].from_ms > d.start_ms && d.cuts[0].to_ms < d.end_ms);
    const to = d.cuts[0].to_ms;
    await drag('#wave', to / 10000, 0.7);
    d = await draft();
    near(d.cuts[0].to_ms, 7000, 60, 'fin du passage enlevé');
    await shot('telephone-editeur-couper');
    await page.click('#cut-back');
    assert.strictEqual((await draft()).cuts.length, 0);
  });

  await step('annuler et refaire', async () => {
    await page.click('#undo');
    assert.strictEqual((await draft()).cuts.length, 1);
    for (let i = 0; i < 4; i++) await page.click('#undo');
    assert.deepStrictEqual([(await draft()).start_ms, (await draft()).end_ms], [0, null]);
    assert.strictEqual(await page.isDisabled('#undo'), true);
    for (let i = 0; i < 4; i++) await page.click('#redo');
    assert.strictEqual((await draft()).cuts.length, 1);
  });

  await step('zoom à deux doigts, puis toucher pour écouter de là', async () => {
    await pinch('#wave', 0.5, 30, 120);
    const [a, b] = await page.evaluate('wave.view');
    near(b - a, 2500, 400, 'partie visible');
    const before = (await draft()).start_ms;
    await pinch('#wave', 0.5, 140, 20);
    assert.deepStrictEqual(await page.evaluate('wave.view'), [0, 10000]);
    assert.strictEqual((await draft()).start_ms, before, 'le zoom ne déplace rien');
    await page.evaluate('wave.cuts = []; editDone()');
    const r = await box('#wave');
    await page.touchscreen.tap(r.x + 20 + 0.5 * (r.width - 40), r.y + r.height / 2);
    await eventually(() => pc.previews.length === 1, 'écoute demandée au PC');
    near(pc.previews[0].start_ms, 5000, 60, 'écoute à partir du doigt');
    await eventually(async () => /Arrêter/.test(await text('#listen')), 'écoute en cours');
    await eventually(() => page.evaluate('wave.head > 5100'), 'le curseur avance');
    await page.click('#listen');
    assert.match(await text('#listen'), /Écouter/);
  });

  await step('volume et effets : un appui s\'entend tout de suite', async () => {
    await page.click('#edit-panes [data-pane2=fx]');
    await page.locator('#vol').fill('150');
    await page.click('#fx .tab:has-text("Écureuil")');
    await page.click('#fx .tab:has-text("À l\'envers")');
    await eventually(() => pc.previews.length === 3, 'effets écoutés');
    const p = pc.previews.at(-1);
    assert.deepStrictEqual([p.volume, p.fx.pitch, p.fx.speed, p.fx.reverse], [1.5, 7, 1.15, true]);
    await shot('telephone-editeur-effets');
    await page.click('#fx .tab:has-text("À l\'envers")');
    assert.strictEqual((await draft()).fx.reverse, false);
  });

  await step('à côté de la fiche : une découpe n\'est pas perdue d\'un appui', async () => {
    await page.touchscreen.tap(200, 20);
    await eventually(() => page.isVisible('#error'), 'prévenu');
    assert.strictEqual(await page.isVisible('#edit-sheet'), true);
  });

  await step('« Enregistrer » range tout sur le PC', async () => {
    await page.click('#edit-ok');
    await eventually(() => page.evaluate(() => document.getElementById('edit-sheet').hidden), 'fiche fermée');
    assert.strictEqual(pc.edit.name, 'Vine boom');
    near(pc.saved.start_ms, 2000, 60, 'début');
    near(pc.saved.end_ms, 8000, 60, 'fin');
    assert.deepStrictEqual([pc.saved.volume, pc.saved.fx.pitch], [1.5, 7]);
    await openSound('a');
    near((await draft()).start_ms, 2000, 60, 'retrouvé');
    await page.click('#edit-panes [data-pane2=fx]');
    assert.match(await text('#fx .active'), /Écureuil/, 'effet reconnu');
    await page.click('#edit-cancel');
  });

  await step('seulement le nom changé : la découpe du PC n\'est pas touchée', async () => {
    await openSound('b');
    await page.click('#edit-panes [data-pane2=name]');
    await page.fill('#edit-name', 'Bruuuh');
    await page.click('#edit-ok');
    await eventually(() => pc.edit.name === 'Bruuuh', 'renommé');
    assert.strictEqual(pc.edit.set, undefined);
  });

  await step('soundboard du PC trop ancienne : le nom se change, et on dit pourquoi', async () => {
    pc.old = true;
    await page.click('.pad[data-id=b]', { button: 'right' });
    await eventually(async () => /Mets à jour/.test(await text('#edit-foot')), 'explication');
    assert.strictEqual(await page.isVisible('#edit-name'), true);
    assert.strictEqual(await page.isVisible('#edit-panes'), false);
    await page.click('#edit-cancel');
  });

  const fetchVideo = async (url) => {
    await page.fill('#link', url);
    await page.click('#get-link');
  };
  await step('vidéo : le passage se choisit sur la barre, avec l\'image', async () => {
    await page.click('#clip');
    await fetchVideo('https://youtu.be/abc?t=5');
    await eventually(() => page.isVisible('#film'), 'barre de temps', 10000);
    await sleep(350);
    assert.match(await text('#film-info'), /0:05,0 → 0:35,0 · dure 30,0 s \(30 s au plus\)/);
    const total = await page.evaluate('film.total');
    near(total, 45000, 1500, 'durée');
    await drag('#film', 35000 / total, 15000 / total);
    near(await page.evaluate('film.end'), 15000, 300, 'fin');
    await drag('#film', 10000 / total, 20000 / total); // tout le passage glisse
    near(await page.evaluate('film.start'), 15000, 400, 'passage déplacé');
    near(await page.evaluate('film.end - film.start'), 10000, 300, 'même durée');
    await eventually(() => page.evaluate('Math.abs(cv.currentTime * 1000 - film.start) < 100'), 'image du début');
    await eventually(() => page.evaluate('film.frames.list.length >= 3'), 'petites images', 15000);
    await page.fill('#ctitle', 'quand kevin rate son tir');
    await page.evaluate(() => (document.getElementById('sheet').scrollTop = 0));
    await shot('telephone-editeur-video');
    await page.click('#film-play');
    await eventually(() => page.evaluate('film.head > film.start + 200'), 'le passage joue');
    await page.click('#film-play');
    await pinch('#film', 0.5, 30, 120);
    assert.ok((await page.evaluate('film.view[1] - film.view[0]')) < total / 2, 'zoom');
    await page.click('#csend');
    await eventually(() => pc.sent, 'envoyée');
    near(Number(pc.sent.start), 15, 0.5, 'début envoyé');
    near(Number(pc.sent.end), 25, 0.5, 'fin envoyée');
    await eventually(() => page.evaluate('!cv.hasAttribute("src")'), 'vidéo libérée');
  });

  await step('vidéo longue : reprendre à un autre moment', async () => {
    pc.cut = true;
    await page.click('#clip');
    await fetchVideo('https://youtu.be/abc?t=1m5s');
    await eventually(() => page.isVisible('#recut'), 'vidéo longue', 10000);
    assert.strictEqual(pc.links.at(-1).start, '65');
    assert.strictEqual(await page.inputValue('#recut-at'), '1:05');
    assert.match(await text('#film-info'), /^0:00,0/);
    await page.fill('#recut-at', '2:30');
    await page.click('#recut-go');
    await eventually(() => pc.links.at(-1).start === '150', 'autre moment');
    await eventually(async () => (await page.isVisible('#recut')) && (await page.inputValue('#recut-at')) === '2:30', 'nouveau morceau', 10000);
    await page.click('#other');
    assert.strictEqual(await page.isVisible('#link'), true);
  });

  await step('vidéo pas montrable : la case en secondes est toujours là', async () => {
    pc.cut = false;
    pc.badVideo = true;
    await fetchVideo('https://youtu.be/abc?t=7');
    await eventually(() => page.isVisible('#cstart'), 'case en secondes');
    await page.click('#csend');
    await eventually(() => pc.sent.start === '7', 'envoyée');
    assert.strictEqual(pc.sent.end, undefined);
  });

  await step('barre du bas : ce qui joue sur le PC et son temps restant', async () => {
    await page.evaluate('openPanel(null)');
    await page.click('[data-where=pc]');
    assert.strictEqual(await page.isVisible('#now'), false);
    pc.sounds[0].ms = 9000;
    pc.live = { playing: ['a'], now: [{ id: 'a', at: 2000, ms: 9000, loop: false }] };
    await eventually(() => page.isVisible('#now'), 'barre');
    assert.strictEqual(await text('#now-name'), 'Vine boom');
    await eventually(async () => /^−[67],\d$/.test(await text('#now-left')), 'temps restant');
    assert.match(await text('.pad.playing .time'), /^−[67],\d$/);
    // Soundboard du PC plus ancienne : elle ne donne pas l'avancée.
    pc.live = { playing: ['b'] };
    await eventually(async () => (await text('#now-name')) === 'Bruh' && (await text('#now-left')) === '', 'sans temps');
    pc.live = null;
    await eventually(async () => !(await page.isVisible('#now')), 'plus rien ne joue');
    assert.strictEqual(await text('.pad[data-id=a] .time'), '0:09');
  });

  await step('Nuit d\'office, Jour si on le choisit, et c\'est retenu', async () => {
    const shown = () => page.evaluate(() => document.documentElement.dataset.theme);
    assert.strictEqual(await shown(), process.env.THEME || 'dark');
    await page.click('#status');
    await page.click('[data-theme-is=light]');
    assert.strictEqual(await shown(), 'light');
    await page.reload();
    await page.waitForSelector('.pad');
    assert.strictEqual(await shown(), 'light');
  });

  await step('aucune erreur dans la page', async () => assert.deepStrictEqual(errors, []));
  await browser.close();
})();
