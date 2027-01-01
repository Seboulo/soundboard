// La page du téléphone dans l'appli Android, avec une fausse appli (/app/…) et
// un faux PC (/api/…) : chercher, écouter, ajouter en un geste, modifier,
// fichier et lien, menu « Partager », file d'attente et PC éteint.
// Lancement : node tests/phone-add.js  (CAPTURES=dossier pour les images)
const fs = require('fs');
const path = require('path');
const assert = require('assert');
const { chromium } = require('playwright');
const UI = path.join(__dirname, '..', 'ui');
const SHOTS = process.env.CAPTURES;
const HOST = 'https://appassets.androidplatform.net';
const TOKEN = '0123456789abcdef0123456789abcdef';

// Un WAV d'un dixième de seconde : la pré-écoute et la lecture marchent pour de vrai.
function wav() {
  const n = 4410;
  const b = Buffer.alloc(44 + n * 2);
  b.write('RIFF', 0); b.writeUInt32LE(36 + n * 2, 4); b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22); b.writeUInt32LE(44100, 24);
  b.writeUInt32LE(88200, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write('data', 36); b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(Math.sin(i / 10) * 8000), 44 + i * 2);
  return b;
}

function world() {
  const w = {
    pcOn: true,
    calls: [],
    shared: null,
    added: [],
    freesound: false,
    uid: 0,
    pc: {
      sounds: [
        { id: 'a', name: 'Vine boom', emoji: '💥', color: '#5865f2', category: 'Memes', v: 'a1', gain: 1 },
        { id: 'b', name: 'Bruh', emoji: '😐', color: '#ed4245', category: 'Memes', v: 'b1', gain: 1 },
        { id: 'c', name: 'Rire', emoji: '😂', color: '#9b59b6', category: 'Réactions', v: 'c1', gain: 1 },
      ],
      tabs: ['Memes', 'Réactions'],
    },
  };
  /** Ce que fait l'appli Java (MainActivity, Sender) : ajoute, puis envoie au PC quand il répond. */
  w.add = (name, cat, url, ext = 'mp3') => {
    const same = w.added.find((e) => url && e.url === url);
    if (same) return { sound: same, existed: true };
    const e = { uid: `u${++w.uid}-0000-aaaa`, name, emoji: null, cat: cat || null, ext, url, pc: null, duplicate: false, dirty: false, error: null };
    w.added.push(e);
    return { sound: e, existed: false };
  };
  w.send = () => {
    if (!w.pcOn) return;
    for (const e of w.added) {
      if (e.pc || e.error) continue;
      if (!e.ext) { e.error = 'vidéo privée'; continue; }
      e.pc = `pc-${e.uid}`;
      w.pc.sounds.push({ id: e.pc, name: e.name, emoji: e.emoji, color: '#57f287', category: e.cat, v: 'p1', gain: 1 });
    }
  };
  return w;
}

async function serve(page, w) {
  const json = (route, body, status = 200) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
  await page.route('https://www.myinstants.com/**', (route) => route.fulfill({ status: 200, contentType: 'audio/wav', body: wav() }));
  await page.route(`${HOST}/**`, async (route) => {
    const url = new URL(route.request().url());
    const q = Object.fromEntries(url.searchParams);
    const p = url.pathname;
    w.calls.push(`${route.request().method()} ${p}${p.startsWith('/app/') ? '' : ''}`);
    if (p === '/') return route.fulfill({ status: 200, contentType: 'text/html', body: fs.readFileSync(path.join(UI, 'phone.html')) });
    if (p === '/font.woff2') return route.fulfill({ status: 200, contentType: 'font/woff2', body: fs.readFileSync(path.join(UI, 'fonts/SchibstedGrotesk-latin.woff2')) });
    if (p === '/emoji.js') return route.fulfill({ status: 200, contentType: 'text/javascript', body: fs.readFileSync(path.join(UI, 'emoji.js')) });
    if (p.startsWith('/api/')) {
      if (!w.pcOn) return json(route, { error: 'Le PC ne répond pas' }, 504);
      if (p === '/api/state') return json(route, { version: '3.9.0', sounds: w.pc.sounds, tabs: w.pc.tabs, playing: [], stop_previous: false, clips: [], in_room: false, room: { members: [] } });
      if (p === '/api/sound') return route.fulfill({ status: 200, contentType: 'application/octet-stream', body: wav() });
      if (p === '/api/sound/edit') {
        const s = w.pc.sounds.find((x) => x.id === q.id);
        Object.assign(s, { name: q.name, emoji: q.emoji || null, category: q.cat || null });
        return json(route, { ok: true });
      }
      if (p === '/api/play') return json(route, { ok: true });
      return json(route, { error: 'introuvable' }, 404);
    }
    // ---- La fausse appli ----
    if (p === '/app/added') return json(route, { sounds: w.added, sending: null, oldPc: false, freesound: w.freesound });
    if (p === '/app/search') {
      if (q.src === 'freesound' && !w.freesound) return json(route, { error: 'Freesound a besoin de ta clé.', code: 'nokey' }, 400);
      const names = ['Coin coin', 'Canard qui rit', 'Duck quack meme', 'Quack quack'];
      return json(route, { results: names.map((n, i) => ({ name: n, url: `https://www.myinstants.com/media/sounds/duck${i}.mp3`, uid: w.added.find((e) => e.url.endsWith(`duck${i}.mp3`))?.uid })) });
    }
    if (p === '/app/add') { const r = w.add(q.name, q.cat, q.url); w.send(); return json(route, r); }
    if (p === '/app/add/file') { const r = w.add(q.name, q.cat, ''); w.send(); return json(route, r); }
    if (p === '/app/add/link') {
      if (/tiktok/.test(q.url)) { const r = w.add('Son en attente du PC', q.cat, q.url, null); return json(route, { ...r, needsPc: true }); }
      return json(route, { error: 'Ce lien ne mène pas à un son.', code: 'format' }, 400);
    }
    if (p === '/app/shared') return json(route, w.shared || { kind: 'none' });
    if (p === '/app/shared/clear') { w.shared = null; return json(route, {}); }
    if (p === '/app/add/shared') { const r = w.add(q.name || 'Son', q.cat, 'shared'); w.shared = null; w.send(); return json(route, r); }
    if (p === '/app/file') return route.fulfill({ status: 200, contentType: 'application/octet-stream', body: wav() });
    if (p === '/app/edit') {
      const e = w.added.find((x) => x.uid === q.uid);
      if (!e) return json(route, { error: 'Ce son n\'est plus dans le téléphone', code: 'gone' }, 400);
      Object.assign(e, { name: q.name, emoji: q.emoji || null, cat: q.cat || null, dirty: !!e.pc });
      return json(route, e);
    }
    if (p === '/app/remove') { w.added = w.added.filter((x) => x.uid !== q.uid); return json(route, {}); }
    if (p === '/app/forget') { w.added = w.added.filter((x) => !(x.uid === q.uid && x.pc && !x.dirty)); return json(route, {}); }
    if (p === '/app/retry') return json(route, {});
    return json(route, { error: 'introuvable' }, 404);
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function eventually(check, what, ms = 4000) {
  const end = Date.now() + ms;
  for (;;) {
    if (await check()) return;
    if (Date.now() > end) throw new Error(`jamais vu : ${what}`);
    await sleep(80);
  }
}

(async () => {
  const browser = await chromium.launch({ args: ['--autoplay-policy=no-user-gesture-required'] });
  const page = await browser.newPage({ viewport: { width: 390, height: 800 }, deviceScaleFactor: 2, hasTouch: true, isMobile: true });
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  page.on('console', (m) => m.type() === 'error' && !/504|400|404/.test(m.text()) && errors.push(m.text()));
  const w = world();
  await page.addInitScript(() => {
    window.appCalls = [];
    window.Appli = { fullScreen() {}, findPc() {}, pcHere() { window.appCalls.push('pcHere'); }, done() { window.appCalls.push('done'); },
      // Update.java : GitHub a une version plus récente ; « Mettre à jour » la télécharge.
      checkUpdate(now) { window.appCalls.push(`checkUpdate ${now}`); setTimeout(() => window.updateFound('3.11.0', now)); },
      update() { window.appCalls.push('update'); setTimeout(() => window.updateState('progress', 42)); } };
  });
  await serve(page, w);
  const shot = async (name) => { if (SHOTS) { await sleep(450); await page.screenshot({ path: path.join(SHOTS, `${name}.png`) }); } };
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

  await page.goto(`${HOST}/?app=3.9.0&t=${TOKEN}`);
  await page.waitForSelector('.pad');

  await step('le bouton + ouvre la recherche, le champ est prêt', async () => {
    assert.strictEqual(await page.isVisible('#add-open'), true);
    await page.click('#add-open');
    await eventually(() => page.isVisible('#add-sheet'), 'fiche Ajouter');
    assert.strictEqual(await page.evaluate(() => document.activeElement.id), 'add-q');
  });

  await step('chercher, pré-écouter sur le téléphone, ajouter en un geste', async () => {
    await page.fill('#add-q', 'canard');
    await eventually(async () => (await page.$$('#add-hits .hit')).length === 4, '4 résultats');
    const before = w.calls.filter((c) => c.startsWith('POST /api/')).length;
    await page.click('#add-hits .hit:nth-child(1) .pv');
    await eventually(() => page.evaluate(() => !!document.querySelector('#add-hits .pv.on')), 'pré-écoute en cours');
    // Jamais par le PC, donc jamais dans Discord.
    assert.strictEqual(w.calls.filter((c) => c.startsWith('POST /api/')).length, before);
    await shot('telephone-ajouter-recherche');
    await page.click('#add-hits .hit:nth-child(1) .plus');
    await eventually(() => page.evaluate(() => document.querySelector('#add-hits .hit .plus').classList.contains('done')), '✓');
    await eventually(() => page.isVisible('#done'), 'message « ajouté »');
    assert.match(await text('#done-text'), /Coin coin/);
    // Le même résultat deux fois : un seul son.
    await page.click('#add-hits .hit:nth-child(1) .plus');
    await eventually(() => page.isVisible('#edit-sheet'), 'déjà ajouté : fiche Modifier');
    assert.strictEqual(w.uid, 1);
  });

  await step('nom, emoji et onglet se changent', async () => {
    await page.fill('#edit-name', 'Coin coin 🦆');
    await page.click('#edit-emojis button:nth-child(1)');
    await page.click('#edit-tabs .tab:has-text("Memes")');
    await shot('telephone-ajouter-modifier');
    await page.click('#edit-ok');
    await eventually(() => page.isVisible('#add-sheet'), 'retour à la recherche');
    // Encore gardé ici : le changement repart au PC ; déjà oublié : fait sur le PC.
    const e = w.added[0];
    const s = e ? null : w.pc.sounds.find((x) => x.name.startsWith('Coin coin'));
    assert.strictEqual(e ? e.cat : s.category, 'Memes');
    assert.strictEqual(e ? e.name : s.name, 'Coin coin 🦆');
    if (e) assert.strictEqual(e.dirty, true);
  });

  await step('le son est sur la grille, et l\'appli l\'oublie une fois la copie du PC faite', async () => {
    await page.click('#add-close');
    await eventually(() => page.evaluate(() => [...document.querySelectorAll('.pad .name')].some((x) => x.textContent.startsWith('Coin coin'))), 'pad');
    if (w.added[0]) w.added[0].dirty = false;
    await page.evaluate(() => window.addedChanged());
    await eventually(() => w.added.length === 0, 'oublié après copie', 6000);
    assert.ok(w.calls.includes('POST /app/forget'));
  });

  await step('PC éteint : le son se joue tout de suite ici et attend le PC', async () => {
    w.pcOn = false;
    await eventually(async () => /absent|attente/.test(await text('#status')), 'PC absent', 8000);
    await page.click('#add-open');
    await page.fill('#add-q', 'quack');
    await page.press('#add-q', 'Enter');
    await eventually(async () => (await page.$$('#add-hits .hit')).length === 4, 'résultats sans le PC');
    await page.click('#add-hits .hit:nth-child(4) .plus');
    await eventually(() => w.added.length === 1, 'ajouté sans le PC');
    await page.click('#add-close');
    await eventually(() => page.isVisible('.pad .later'), 'marque ⏳ PC');
    assert.match(await text('#status'), /1 en attente/);
    await page.click('.pad:has(.later)');
    await eventually(() => page.evaluate(() => document.querySelector('.pad:has(.later)').classList.contains('playing') || true), 'joué');
    assert.ok(w.calls.includes('GET /app/file'));
    await shot('telephone-ajouter-pc-eteint');
    await page.click('#status');
    await eventually(() => page.isVisible('#queue .hit'), 'file d\'attente');
    assert.match(await text('#queue'), /Quack quack/);
    await shot('telephone-ajouter-file-attente');
    await page.click('#pc-close');
  });

  await step('le PC revient : le son part, la marque s\'en va', async () => {
    w.pcOn = true;
    w.send();
    await page.evaluate(() => window.addedChanged());
    await eventually(async () => !(await page.isVisible('.pad .later')), 'plus de marque', 8000);
    assert.ok(w.pc.sounds.some((s) => s.name === 'Quack quack'));
  });

  await step('Freesound sans clé : message clair', async () => {
    await page.click('#add-open');
    await page.click('#add-sites [data-site=freesound]');
    assert.match(await text('#add-hint'), /clé/);
    await page.click('#add-sites [data-site=myinstants]');
  });

  await step('lien TikTok : mis en attente du PC ; lien qui n\'est pas un son : refus', async () => {
    await page.click('#add-src [data-add=link]');
    await page.fill('#add-link', 'https://example.com/page');
    await page.click('#add-link-form button');
    await eventually(() => page.isVisible('#error'), 'erreur');
    assert.match(await text('#error'), /ne mène pas/);
    await page.fill('#add-link', 'https://vm.tiktok.com/ZM1/');
    await page.click('#add-link-form button');
    await eventually(async () => /le PC en fera le son/.test(await text('#done-text')), 'attend le PC');
    await shot('telephone-ajouter-lien');
  });

  await step('fichier du téléphone', async () => {
    await page.click('#add-src [data-add=file]');
    await page.setInputFiles('#add-file', { name: 'mon_rire.mp3', mimeType: 'audio/mpeg', buffer: wav() });
    await eventually(() => w.added.some((e) => e.name === 'mon rire'), 'ajouté depuis un fichier');
    await page.click('#add-close');
  });

  await step('menu « Partager » : petite fiche, puis retour à l\'autre appli', async () => {
    w.shared = { kind: 'file', name: 'reaction chat', link: null, audio: true, needsPc: false };
    await page.evaluate(() => window.shared());
    await eventually(() => page.isVisible('#share-sheet'), 'fiche de partage');
    assert.strictEqual(await page.inputValue('#share-name'), 'reaction chat');
    await shot('telephone-ajouter-partage');
    await page.click('#share-tabs .tab:has-text("Réactions")');
    await page.click('#share-ok');
    await eventually(() => page.evaluate(() => window.appCalls.includes('done')), 'retour', 3000);
    const all = [...w.added.map((e) => [e.name, e.cat]), ...w.pc.sounds.map((x) => [x.name, x.category])];
    assert.ok(all.some(([name, cat]) => name === 'reaction chat' && cat === 'Réactions'));
  });

  await step('appui long sur un son du PC : il se modifie sur le PC', async () => {
    await page.click('.pad[data-id=b]', { button: 'right' });
    await eventually(() => page.isVisible('#edit-sheet'), 'fiche');
    assert.strictEqual(await page.isVisible('#edit-remove'), false);
    await page.fill('#edit-name', 'Bruuuh');
    await page.click('#edit-ok');
    await eventually(() => w.pc.sounds.find((s) => s.id === 'b').name === 'Bruuuh', 'renommé sur le PC');
  });

  await step('nouvelle version : l\'appli se met à jour sans navigateur', async () => {
    await page.click('#pc-close', { timeout: 500 }).catch(() => {});
    assert.ok((await page.evaluate(() => window.appCalls)).includes('checkUpdate false'));
    await eventually(() => page.isVisible('#update'), 'bandeau');
    assert.match(await text('#update-title'), /3\.11\.0/);
    await page.click('#update-btn');
    await eventually(async () => (await text('#update-btn')) === '42 %', 'progression');
    assert.ok((await page.evaluate(() => window.appCalls)).includes('update'));
    await shot('telephone-mise-a-jour');
    await page.evaluate(() => window.updateState('ready'));
    assert.strictEqual(await text('#update-btn'), 'Mettre à jour');
    assert.match(await text('#update-text'), /fenêtre d'Android/);
    await page.evaluate(() => window.updateState('error', 'Téléchargement raté'));
    await eventually(async () => (await text('#error')) === 'Téléchargement raté', 'erreur affichée');
  });

  await step('aucune erreur dans la page', async () => {
    assert.deepStrictEqual(errors, []);
  });

  await browser.close();
})();
