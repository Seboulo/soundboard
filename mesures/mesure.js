// Mesure la vraie appli sous Windows (WebView2 compris), pilotée par le port
// de débogage de WebView2. Usage : node mesure.js soundboard.exe sortie.json
const { chromium } = require('playwright-core');
const { spawn, execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');
const [exe, out] = process.argv.slice(2).map((p) => path.resolve(p));
const DATA = path.join(process.env.APPDATA, 'com.sebastien.soundboard');
const SOUNDS = path.join(DATA, 'sounds');
const PORT = 9333;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log(new Date().toISOString().slice(11, 19), ...a);
const result = { exe, machine: `${os.cpus()[0].model}, ${os.cpus().length} coeurs, ${Math.round(os.totalmem() / 2 ** 30)} Go`, points: {} };
const ps = (cmd) => execFileSync('powershell', ['-NoProfile', '-Command', cmd], { encoding: 'utf8', maxBuffer: 1 << 26 });

// Tous les processus de l'appli et ceux de son WebView2.
function procs() {
  const all = JSON.parse(ps("Get-CimInstance Win32_Process | Select ProcessId,ParentProcessId,Name,KernelModeTime,UserModeTime,PrivatePageCount,WorkingSetSize | ConvertTo-Json -Compress"));
  const mine = new Set(all.filter((p) => p.Name.toLowerCase() === 'soundboard.exe').map((p) => p.ProcessId));
  for (let more = true; more; ) {
    more = false;
    for (const p of all) if (!mine.has(p.ProcessId) && mine.has(p.ParentProcessId) && /webview2/i.test(p.Name)) { mine.add(p.ProcessId); more = true; }
  }
  return all.filter((p) => mine.has(p.ProcessId));
}
const mo = (n) => Math.round(n / 1048576 * 10) / 10;
function memory() {
  const list = procs();
  const sum = (l) => mo(l.reduce((a, p) => a + Number(p.PrivatePageCount), 0));
  const app = list.filter((p) => !/webview2/i.test(p.Name));
  return { total_mo: sum(list), moteur_mo: sum(app), webview_mo: sum(list.filter((p) => /webview2/i.test(p.Name))), processus: list.length };
}
// Part de tout le processeur, comme dans le Gestionnaire des tâches.
async function cpu(seconds) {
  const t0 = process.hrtime.bigint(), a = new Map(procs().map((p) => [p.ProcessId, p]));
  await sleep(seconds * 1000);
  const t1 = process.hrtime.bigint(), b = procs();
  const pct = (filter) => {
    let used = 0;
    for (const p of b.filter(filter)) { const q = a.get(p.ProcessId); used += Number(p.KernelModeTime) + Number(p.UserModeTime) - (q ? Number(q.KernelModeTime) + Number(q.UserModeTime) : 0); }
    return Math.round(used * 100 / (Number(t1 - t0) / 1e9 * 1e9 * os.cpus().length) * 100 * 100) / 100;
  };
  return { total_pct: pct(() => true), moteur_pct: pct((p) => !/webview2/i.test(p.Name)), webview_pct: pct((p) => /webview2/i.test(p.Name)) };
}
async function point(name, seconds) {
  const c = seconds ? await cpu(seconds) : null;
  result.points[name] = { ...memory(), ...(c ?? {}) };
  log(name, JSON.stringify(result.points[name]));
  fs.writeFileSync(out, JSON.stringify(result, null, 1));
}

const env = { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` };
const start = () => spawn(exe, [], { env, detached: true, stdio: 'ignore' }).unref();
let browser, page;
async function connect() {
  for (let i = 0; i < 120; i++) {
    try {
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`);
      page = browser.contexts().flatMap((c) => c.pages()).find((p) => !/clip\.html/.test(p.url()));
      if (page) { await page.waitForSelector('#grid', { state: 'attached', timeout: 20000 }); return; }
    } catch (e) { if (i % 20 === 19) log('attente', String(e).slice(0, 200)); }
    await sleep(500);
  }
  diagnose();
  throw new Error("la fenêtre ne s'est pas ouverte");
}
// La fenêtre ne répond pas : de quoi comprendre pourquoi.
function diagnose() {
  const show = (title, f) => { try { log('---', title + '\n' + f()); } catch (e) { log('---', title, String(e).slice(0, 500)); } };
  show('processus', () => ps("Get-CimInstance Win32_Process | ? { $_.Name -match 'soundboard|webview2' } | % { \"$($_.ProcessId) $($_.Name) $($_.CommandLine)\".Substring(0, [Math]::Min(700, \"$($_.ProcessId) $($_.Name) $($_.CommandLine)\".Length)) }"));
  show('port', () => ps(`Get-NetTCPConnection -LocalPort ${PORT} -ErrorAction SilentlyContinue | Out-String; try { (Invoke-WebRequest http://127.0.0.1:${PORT}/json -UseBasicParsing -TimeoutSec 5).Content } catch { "$_" }`));
  show('journal', () => fs.readFileSync(path.join(DATA, 'journal.log'), 'utf8').slice(-3000));
  show('plantages', () => ps("Get-WinEvent -FilterHashtable @{LogName='Application'; Level=2} -MaxEvents 4 -ErrorAction SilentlyContinue | % { $_.Message }"));
  show('capture', () => ps(`Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i = New-Object System.Drawing.Bitmap $b.Width, $b.Height; $g = [System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0, 0, 0, 0, $i.Size); $i.Save('${out.replace(/\.json$/, '.png')}')`));
}
const invoke = (cmd, args) => page.evaluate(([c, a]) => window.__TAURI__.core.invoke(c, a), [cmd, args ?? {}]);
const kill = () => { try { execFileSync('taskkill', ['/F', '/IM', 'soundboard.exe', '/T'], { stdio: 'ignore' }); } catch { /* déjà fermée */ } };
const hide = () => ps("Get-Process soundboard | % { $_.CloseMainWindow() } | Out-Null");
async function js() {
  const s = await page.context().newCDPSession(page);
  await s.send('HeapProfiler.enable'); await s.send('HeapProfiler.collectGarbage');
  await s.send('Performance.enable');
  const m = Object.fromEntries((await s.send('Performance.getMetrics')).metrics.map((x) => [x.name, x.value]));
  await s.detach();
  return { elements: m.Nodes, ecouteurs: m.JSEventListeners, memoire_js_mo: mo(m.JSHeapUsedSize) };
}

(async () => {
  kill();
  fs.rmSync(DATA, { recursive: true, force: true });
  fs.mkdirSync(SOUNDS, { recursive: true });
  const fix = path.resolve('sons');
  const sounds = [];
  for (let i = 0; i < 300; i++) {
    const src = ['court.mp3', 'moyen.ogg', 'aigu.wav', 'voix.m4a'][i % 4];
    const p = path.join(SOUNDS, `s${i}${path.extname(src)}`);
    fs.copyFileSync(path.join(fix, src), p);
    sounds.push({ id: `s${i}`, name: `Son ${i}`, path: p, hotkey: i < 12 ? `Ctrl+Alt+F${i + 1}` : null, volume: 1, color: '#4dabf7', category: `Onglet ${i % 6}` });
  }
  const special = (id, src, more) => { const p = path.join(SOUNDS, id + path.extname(src)); fs.copyFileSync(path.join(fix, src), p); sounds.push({ id, name: id, path: p, hotkey: null, volume: 1, color: '#ff6b6b', ...more }); };
  special('sinus', 'sinus.wav');
  special('fond', 'longue.mp3', { looping: true, background: true });
  special('effets', 'trois.mp3', { fx: { speed: 1, pitch: 3, reverse: false, tone: 'normal', echo: 0.5, fade_in_ms: 0, fade_out_ms: 0 } });
  const names = JSON.parse(ps("ConvertTo-Json -Compress @(Get-CimInstance Win32_PnPEntity -Filter \"PNPClass='AudioEndpoint'\" | % Name)") || '[]');
  log('périphériques', names);
  const has = (s) => names.find((n) => n.includes(s));
  result.peripheriques = names;
  const mic = has('Hi-Fi Cable Output');
  const settings = { setup_done: true, close_to_tray: true, launch_at_startup: false, virtual_device: (has('CABLE Input') ?? has('Speakers (VB-Audio Virtual')) ?? null, monitor_device: (has('Hi-Fi Cable Input') ?? has('Speakers (VB-Audio Hi-Fi')) ?? null, mic_device: mic ?? null, mic_enabled: !!mic };
  fs.writeFileSync(path.join(DATA, 'config.json'), JSON.stringify({ sounds, settings, categories: [0, 1, 2, 3, 4, 5].map((i) => `Onglet ${i}`) }));

  log('premier lancement : analyse des sons');
  start(); await connect();
  for (let i = 0; i < 240; i++) {
    const s = await invoke('get_state');
    if (s.config.sounds.every((x) => x.analysis)) { result.avertissements = s.warnings; result.appareils = s.devices; break; }
    await sleep(1000);
  }
  log('appareils vus par l\'appli', JSON.stringify(result.appareils), JSON.stringify(result.avertissements));
  await sleep(8000);
  await browser.close().catch(() => {}); kill(); await sleep(3000);
  // Les vrais noms, tels que l'appli les voit.
  const d = JSON.stringify(result.appareils ?? {}).match(/"[^"]*\((?:VB-Audio|High)[^"]*"/g)?.map((x) => x.slice(1, -1)) ?? [];
  const out2 = (result.appareils?.outputs ?? []).map((x) => x.name ?? x), in2 = (result.appareils?.inputs ?? []).map((x) => x.name ?? x);
  settings.virtual_device = out2.find((n) => /Virtual Cable/.test(n) && !/16 ?Ch/i.test(n)) ?? null;
  settings.monitor_device = out2.find((n) => /Hi-Fi/.test(n)) ?? null;
  settings.mic_device = in2.find((n) => /Hi-Fi/.test(n)) ?? null;
  const cfgPath = path.join(DATA, 'config.json'), cfg = JSON.parse(fs.readFileSync(cfgPath, 'utf8'));
  Object.assign(cfg.settings, settings, { mic_enabled: !!settings.mic_device });
  fs.writeFileSync(cfgPath, JSON.stringify(cfg));
  log('réglé sur', JSON.stringify(settings), d.length);

  const t0 = Date.now(); start(); await connect();
  await page.waitForFunction(() => document.querySelectorAll('#grid .pad').length >= 300, null, { timeout: 60000 });
  result.ouverture_ms = Date.now() - t0;
  await sleep(5000);
  for (const sel of ['dialog[open] .close', 'dialog[open] [value=cancel]']) { const el = page.locator(sel).first(); if (await el.isVisible().catch(() => false)) await el.click().catch(() => {}); }
  await page.evaluate(() => document.querySelectorAll('dialog[open]').forEach((d) => d.close()));
  await point('demarrage');
  await sleep(25000);
  result.js_debut = await js();
  await point('repos fenetre ouverte', 20);
  if (mic) { await invoke('set_mic_muted', { muted: true }); await sleep(3000); await point('repos micro coupe', 20); await invoke('set_mic_muted', { muted: false }); }
  hide(); await sleep(15000); await point('fenetre cachee', 30);
  start(); await sleep(4000);

  const ping = async () => { const t = Date.now(); await invoke('app_share_status'); return Date.now() - t; };
  for (let i = 0; i < 8; i++) await invoke('play_sound', { id: `s${i * 4 + 1}` });
  await sleep(1000); await point('8 sons en meme temps', 15);
  result.en_cours_8 = await page.evaluate(() => document.querySelectorAll('#grid .pad.playing').length);
  await invoke('stop_all'); await sleep(1000);

  // Le son pur sort du câble : toute coupure s'y voit.
  if (settings.virtual_device) {
    if (mic) await invoke('set_mic_muted', { muted: true });
    const rec = path.resolve(path.dirname(out), path.basename(out, '.json') + '.wav');
    const ff = spawn('ffmpeg', ['-y', '-hide_banner', '-f', 'dshow', '-i', `audio=${has('CABLE Output (VB-Audio Virtual')}`, '-t', '30', '-ac', '1', '-c:a', 'pcm_f32le', rec], { stdio: ['ignore', 'ignore', 'pipe'] });
    let err = ''; ff.stderr.on('data', (d) => (err += d));
    await sleep(2000); await invoke('play_sound', { id: 'sinus' });
    for (let i = 0; i < 20; i++) { await sleep(1000); await page.evaluate((n) => { const s = document.querySelector('#search'); s.value = n % 2 ? 'son' : ''; s.dispatchEvent(new Event('input')); }, i); }
    await new Promise((r) => { ff.on('close', r); setTimeout(r, 20000); });
    result.enregistrement = fs.existsSync(rec) ? analyse(rec) : err.slice(-400);
    log('coupures', JSON.stringify(result.enregistrement));
    await invoke('stop_all');
    if (mic) await invoke('set_mic_muted', { muted: false });
  }

  // Effets d'un son de 3 min : combien de temps le moteur ne répond plus.
  const p = invoke('play_sound', { id: 'effets' }); await sleep(20);
  result.moteur_bloque_effets_ms = await ping(); await p; await invoke('stop_all');
  log('moteur bloqué', result.moteur_bloque_effets_ms);

  await sleep(3000); await point('avant musique de fond');
  await invoke('play_sound', { id: 'fond' }); await sleep(90000);
  await point('musique de fond 90 s', 10); await invoke('stop_all'); await sleep(3000); await point('apres musique de fond');

  for (let i = 1; i <= 500; i++) {
    await invoke('play_sound', { id: `s${(i * 7) % 300}` }); await sleep(25);
    if (i % 10 === 0) await invoke('stop_all');
    if (i % 100 === 0) { await invoke('stop_all'); await sleep(2000); await point(`apres ${i} lectures`); }
  }
  for (let i = 1; i <= 200; i++) {
    if (i % 4 === 0) { await invoke('clip_try', { place: 'haut-droite', size: 'normale' }).catch((e) => log('clip_try', String(e))); await sleep(400); await invoke('clip_close', {}).catch(() => {}); }
    else if (i % 4 === 1) await page.evaluate(() => document.querySelector('#btn-settings').click());
    else if (i % 4 === 2) await page.evaluate((n) => { const pad = document.querySelectorAll('#grid .pad')[n]; pad.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 200, clientY: 200 })); }, i);
    else if (i % 40 === 3) { hide(); await sleep(400); start(); await sleep(600); }
    else await page.evaluate(() => document.querySelector('#btn-stats')?.click());
    await sleep(120);
    await page.evaluate(() => { document.querySelectorAll('dialog[open]').forEach((d) => d.close()); document.body.click(); });
    if (i % 50 === 0) { await sleep(2000); await point(`apres ${i} ouvertures`); }
  }
  result.js_fin = await js();
  await sleep(45000);
  await point('repos a la fin', 20);
  result.diagnostic = await invoke('run_diagnostics').catch(String);
  result.rapport = await invoke('diagnostic_report').catch(String);
  await browser.close().catch(() => {});
  fs.writeFileSync(out, JSON.stringify(result, null, 1));
  kill();
})().catch((e) => { result.erreur = String(e.stack ?? e); log(result.erreur); fs.writeFileSync(out, JSON.stringify(result, null, 1)); kill(); process.exitCode = 1; });

// Un sinus prédit son échantillon suivant : x[n+1] = 2cos(w)x[n] - x[n-1].
// Un saut, un trou ou un clic casse cette égalité.
function analyse(file) {
  const b = fs.readFileSync(file); const at = b.indexOf('data') + 8;
  const rate = b.readUInt32LE(24); const x = new Float32Array(b.buffer.slice(b.byteOffset + at, b.byteOffset + at + Math.floor((b.length - at) / 4) * 4));
  let max = 0; for (const v of x) max = Math.max(max, Math.abs(v));
  const loud = max * 0.1; let first = x.findIndex((v) => Math.abs(v) > loud), last = x.length - 1; while (last > 0 && Math.abs(x[last]) <= loud) last--;
  first += rate / 2 | 0; last -= rate / 2 | 0;
  const k = 2 * Math.cos(2 * Math.PI * 440 / rate); let hits = 0, prev = -rate;
  for (let i = first + 1; i < last; i++) if (Math.abs(x[i + 1] - k * x[i] + x[i - 1]) > max * 0.02 && i - prev > rate / 50) { hits++; prev = i; }
  return { secondes: Math.round((last - first) / rate * 10) / 10, niveau_max: Math.round(max * 1000) / 1000, coupures: hits };
}
