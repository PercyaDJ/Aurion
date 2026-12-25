// End-to-end test of the Aurion web interface in a real browser.
//
//   cargo build && cd tests/e2e && npm install && npm test
//
// Starts `aurion serve` on a temporary config + fake USB drive, then drives
// every page with Chromium: no JavaScript error, settings saved and
// persisted, presets, gallery (lightbox, sessions, deletion), diagnostics.
import { chromium } from 'playwright-core';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../..');
const binary = process.env.AURION_BIN || path.join(repo, 'target/debug/aurion');
const port = 18000 + Math.floor(Math.random() * 1000);
const base = `http://127.0.0.1:${port}`;

// ─── Fixture: config dir + fake USB drive with one night ────
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'aurion-e2e-'));
const capture = path.join(work, 'capture');
const configDir = path.join(work, 'config');
fs.mkdirSync(path.join(capture, 'sessions/2026-03-05_21-30'), { recursive: true });
fs.mkdirSync(path.join(capture, 'thumbs'), { recursive: true });
fs.mkdirSync(configDir, { recursive: true });
const cfg = JSON.parse(fs.readFileSync(path.join(repo, 'config/default.json'), 'utf8'));
cfg.storage.mount_point = capture;
cfg.web.port = port;
fs.writeFileSync(path.join(configDir, 'aurion.json'), JSON.stringify(cfg, null, 2));
const ev = (n, score) => JSON.stringify({
  timestamp: `2026-03-05T2${n + 1}:31:00`, phase: 'Run', capture_mode: 'SAFE', exposure_us: 5000000, iso: 800,
  format: 'Jpg', roi_excluded_percent: 35, aurora_score: score, aurora_detected: score > 1, aurora_color: 'green',
  consecutive_hits: 0, moon_mask_active: false, frame_number: n,
});
fs.writeFileSync(path.join(capture, 'sessions/2026-03-05_21-30/event.jsonl'), ev(0, 1.1) + '\n' + ev(1, 4.2) + '\n');
// End of that night: darks reminder at its average settings
const darkReminder = {
  night: '2026-03-05_21-30', ended_epoch_ms: Date.UTC(2026, 2, 6, 5, 0), frames: 2, iso: 1600, shutter_us: 6000000,
  iso_min: 800, iso_max: 1600, shutter_min_us: 4000000, shutter_max_us: 8000000, temp_c: 41.3,
};
fs.writeFileSync(path.join(configDir, 'dark_reminder.json'), JSON.stringify(darkReminder));

// The same night, with a key that came loose
fs.writeFileSync(path.join(configDir, 'night_report.json'), JSON.stringify({
  night: '2026-03-05_21-30', stop: 'time_up', photos: 412, auroras: 37, remounts: 1, save_failures: 2,
  timed_photos: 2, capture_ms_sum: 28200, exposure_ms_sum: 20000,
}));

// ─── Server ─────────────────────────────────────────────────
const server = spawn(binary, ['--config-dir', configDir, 'serve', '--port', String(port)], {
  stdio: ['ignore', 'pipe', 'pipe'],
  env: { ...process.env, RUST_LOG: 'warn' },
});
let serverLog = '';
server.stdout.on('data', d => { serverLog += d; });
server.stderr.on('data', d => { serverLog += d; });

async function waitForServer() {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(base + '/api/status')).ok) return; } catch (_) { /* not yet */ }
    await new Promise(r => setTimeout(r, 100));
  }
  throw new Error('server did not start:\n' + serverLog);
}

// ─── Test helpers ───────────────────────────────────────────
let failures = 0;
async function step(name, fn) {
  try { await fn(); console.log('  ok  ' + name); }
  catch (e) { failures++; console.log('  FAIL ' + name + '\n       ' + (e.stack || e).toString().split('\n').slice(0, 3).join('\n       ')); }
}
function assert(cond, msg) { if (!cond) throw new Error(msg); }

const executablePath = process.env.CHROMIUM_PATH
  || ['/opt/pw-browsers/chromium-1194/chrome-linux/chrome', '/opt/pw-browsers/chromium/chrome-linux/chrome']
    .find(p => fs.existsSync(p));

let browser;
try {
  await waitForServer();
  browser = await chromium.launch(executablePath ? { executablePath } : {});

  // Real JPEG fixtures produced by the browser's own encoder
  const maker = await browser.newPage();
  const b64 = await maker.evaluate(() => {
    const c = document.createElement('canvas'); c.width = 64; c.height = 48;
    const g = c.getContext('2d'); g.fillStyle = '#1e8c3c'; g.fillRect(0, 0, 64, 48);
    return c.toDataURL('image/jpeg', 0.9).split(',')[1];
  });
  await maker.close();
  const jpeg = Buffer.from(b64, 'base64');
  // Layout 1.7: one folder per night (JPG, RAW, thumbs)
  const nightDir = path.join(capture, 'sessions/2026-03-05_21-30');
  for (const d of ['JPG', 'RAW', 'thumbs']) fs.mkdirSync(path.join(nightDir, d), { recursive: true });
  for (const f of ['aurora_20260305_213100_00000.jpg', 'aurora_20260305_223100_00001_AURORA.jpg']) {
    fs.writeFileSync(path.join(nightDir, 'JPG', f), jpeg);
    fs.writeFileSync(path.join(nightDir, 'thumbs', f), jpeg);
  }
  fs.writeFileSync(path.join(nightDir, 'RAW', 'aurora_20260305_223100_00001_AURORA.dng'), Buffer.from('DNG'));
  const context = await browser.newContext({ viewport: { width: 390, height: 844 } }); // phone
  const page = await context.newPage();
  const jsErrors = [];
  page.on('pageerror', e => jsErrors.push(e.message));
  page.on('console', m => { if (m.type() === 'error' && !/Failed to load resource/.test(m.text())) jsErrors.push(m.text()); });
  page.on('dialog', d => d.accept());

  const pages = ['index', 'preview', 'settings', 'settings_advanced', 'presets', 'storage', 'gallery', 'diagnostics'];
  for (const p of pages) {
    await step(`page ${p}.html sans erreur JavaScript`, async () => {
      jsErrors.length = 0;
      const res = await page.goto(`${base}/${p}.html`);
      assert(res.ok(), 'HTTP ' + res.status());
      await page.waitForLoadState('networkidle');
      assert(jsErrors.length === 0, jsErrors.join(' | '));
    });
  }

  await step('accueil : vérifications avant la nuit', async () => {
    await page.goto(base + '/index.html');
    await page.waitForFunction(() => document.getElementById('phaseBadge').textContent === 'ARM');
    await page.waitForSelector('#checks [data-check=usb]');
    assert(await page.locator('#checks [data-check=camera].ok').count() === 1, 'camera ok');
    assert(await page.locator('#checks [data-check=password].warn').count() === 1, 'default password warning');
    assert(!(await page.locator('#startNightBtn').isDisabled()), 'night can be started');
    assert((await page.textContent('#capacityLine')).includes('Place sur la clé'), 'capacity shown');
  });

  await step('accueil : rappel des darks aux réglages de la nuit, puis ignoré', async () => {
    await page.goto(base + '/index.html');
    await page.waitForSelector('#darkReminder:not([hidden])');
    const stats = await page.textContent('#darkStats');
    assert(stats.includes('1600') && stats.includes('6,0 s') && stats.includes('41 °C'), stats);
    assert((await page.textContent('#darkNight')).includes('05/03'), 'night date');
    assert((await page.textContent('#darkNote')).includes('variables'), 'varying exposure explained');
    // The button asks for darks at the settings of the night
    const [req] = await Promise.all([
      page.waitForRequest(r => r.url().endsWith('/api/darks') && r.method() === 'POST'),
      page.click('#darkReminderBtn'),
    ]);
    const body = JSON.parse(req.postData());
    assert(body.iso === 1600 && body.shutter_us === 6000000 && body.count === 10, req.postData());
    // No camera on the test machine: the series stops with an error, the reminder stays
    await page.waitForFunction(() => document.getElementById('darkReminderStatus').textContent.includes('interrompus'));
    assert(fs.existsSync(path.join(configDir, 'dark_reminder.json')), 'reminder kept after a failed series');
    await page.click('#darkDismissBtn');
    await page.waitForSelector('#darkReminder[hidden]', { state: 'attached' });
    assert(!fs.existsSync(path.join(configDir, 'dark_reminder.json')), 'reminder removed');
    await page.reload();
    await page.waitForLoadState('networkidle');
    assert(await page.locator('#darkReminder').isHidden(), 'still hidden after reload');
  });

  await step('accueil : la série de darks des aurores suit la première', async () => {
    // Simulated answers: no camera on the test machine
    let shots = 0;
    const posts = [];
    await page.route('**/api/darks/reminder', route => route.fulfill({ json: shots < 2
      ? { ...darkReminder, shutter_us: 9000000, for_aurora: false, aurora: { iso: 1600, shutter_us: 4000000, frames: 40 } }
      : { ...darkReminder, shutter_us: 4000000, for_aurora: true } }));
    await page.route('**/api/darks', route => {
      if (route.request().method() === 'POST') {
        posts.push(JSON.parse(route.request().postData()).shutter_us);
        return route.fulfill({ json: {} });
      }
      if (posts.length) shots++;
      const last = posts[posts.length - 1] || 1;
      return route.fulfill({ json: { done: 10, total: 10, iso: 1600, shutter_us: last, running: shots === 1, error: null, master: { state: 'done' } } });
    });
    await page.goto(base + '/index.html');
    await page.waitForFunction(() => document.getElementById('darkNote').textContent.includes('Une deuxième série suivra seule'));
    await page.click('#darkReminderBtn');
    await page.waitForFunction(() => document.getElementById('darkNote').textContent.includes('gardez le bouchon'), null, { timeout: 15000 });
    await page.waitForTimeout(500);
    assert(posts.length === 2 && posts[0] === 9000000 && posts[1] === 4000000, JSON.stringify(posts));
    await page.unroute('**/api/darks');
    await page.unroute('**/api/darks/reminder');
  });

  await step('accueil : bilan de la nuit, puis vu', async () => {
    await page.goto(base + '/index.html');
    await page.waitForSelector('#nightReport:not([hidden])');
    const text = await page.textContent('#nightReport');
    for (const part of ['À vérifier', '412 photos', '37 avec aurore', 'Clé USB perdue puis retrouvée', '2 photos prises', '14,1 s, dont 10 s']) {
      assert(text.includes(part), `"${part}" missing: ${text}`);
    }
    await page.click('#reportDismissBtn');
    await page.waitForSelector('#nightReport[hidden]', { state: 'attached' });
    await page.reload();
    await page.waitForLoadState('networkidle');
    assert(await page.locator('#nightReport').isHidden(), 'still hidden after reload');
  });

  await step('accueil : résumé de la dernière nuit et lien RAW', async () => {
    await page.goto(base + '/index.html');
    await page.waitForSelector('#lastNight:not([hidden])');
    const href = await page.getAttribute('#lastAll', 'href');
    assert(href === '/api/gallery/sessions/2026-03-05_21-30/download', href);
    assert((await page.getAttribute('#lastRaw', 'href')).endsWith('?only=raw'), 'raw link');
  });

  await step('accueil : menu simple puis mode expert', async () => {
    await page.goto(base + '/index.html');
    await page.evaluate(() => { try { localStorage.removeItem('aurionExpert'); } catch (_) { } });
    await page.reload();
    await page.click('.burger-btn');
    assert(await page.locator('#sideMenu a[href="/presets.html"]').count() === 0, 'presets hidden in simple mode');
    await page.check('#expertToggle');
    assert(await page.locator('#sideMenu a[href="/presets.html"]').count() === 1, 'presets shown in expert mode');
    await page.goto(base + '/gallery.html');
    assert(await page.locator('#sideMenu a[href="/presets.html"]').count() === 1, 'expert mode remembered');
  });

  await step('ancien dashboard redirigé vers l\'accueil', async () => {
    await page.goto(base + '/dashboard.html');
    await page.waitForURL(/index\.html$/);
  });

  await step('accueil : mot de passe personnel au premier démarrage', async () => {
    await page.goto(base + '/index.html');
    await page.waitForSelector('#onboarding:not([hidden])');
    await page.fill('#newWifiPassword', 'court');
    await page.click('#onboarding .btn-primary');
    await page.waitForSelector('.toast.error');
    assert(JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8')).network.password === 'aurora2024', 'short password refused');
    await page.click('#skipPasswordBtn');
    assert(await page.locator('#onboarding').isHidden(), 'later hides the banner');
  });

  await step('accueil : QR code du Wi-Fi après le nouveau mot de passe, affiché sur demande', async () => {
    await page.goto(base + '/index.html');
    await page.evaluate(() => sessionStorage.removeItem('aurionSkipOnboarding'));
    await page.reload();
    await page.waitForSelector('#onboarding:not([hidden])');
    let qrRequest = null;
    page.on('request', r => { if (r.url().endsWith('/api/network/wifi-qr')) qrRequest = r.postDataJSON(); });
    await page.fill('#newWifiPassword', 'MonMotDePasse2026');
    await page.click('#onboarding .btn-primary');
    await page.waitForSelector('#wifiQrDone:not([hidden])');
    assert(qrRequest && qrRequest.password === 'MonMotDePasse2026', 'QR made from the typed password: ' + JSON.stringify(qrRequest));
    assert(await page.locator('#wifiQrPanel [data-qr]').isHidden(), 'QR hidden until asked');
    await page.click('#wifiQrPanel [data-qr-toggle]');
    await page.waitForFunction(() => { const i = document.querySelector('#wifiQrPanel img'); return i && i.complete && i.naturalWidth > 100; });
    assert(await page.locator('#wifiQrPanel [data-qr]').isVisible(), 'QR shown on demand');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.network.password === 'MonMotDePasse2026', 'password saved');
  });

  await step('accueil : mot de passe unique et étiquette à imprimer', async () => {
    const file = path.join(configDir, 'aurion.json');
    // Same page, factory password again
    await page.evaluate(() => { document.getElementById('onboarding').hidden = false; });
    await page.click('#uniquePasswordBtn');
    const first = await page.inputValue('#newWifiPassword');
    await page.click('#uniquePasswordBtn');
    const pw = await page.inputValue('#newWifiPassword');
    assert(/^[a-hjkmnp-z2-9]{4}(-[a-hjkmnp-z2-9]{4}){2}$/.test(pw) && pw !== first, `${first} ${pw}`);
    await page.click('#onboarding .btn-primary');
    await page.waitForFunction(p => document.querySelector('#wifiQrPanel [data-password]')?.textContent === p, pw);
    const [download] = await Promise.all([page.waitForEvent('download'), page.click('#wifiQrPanel [data-label]')]);
    assert(download.suggestedFilename() === 'etiquette-aurion.png', download.suggestedFilename());
    const png = fs.readFileSync(await download.path());
    assert(png.length > 5000 && png.readUInt32BE(16) === 1000 && png.readUInt32BE(20) === 460, 'label size');
    if (process.env.AURION_LABEL_OUT) fs.writeFileSync(process.env.AURION_LABEL_OUT, png);
    const saved = JSON.parse(fs.readFileSync(file, 'utf8'));
    assert(saved.network.password === pw, 'unique password saved');
    // The other steps expect the previous one
    await page.evaluate(async () => {
      const cfg = await (await apiFetch('/api/config')).json();
      cfg.network.password = 'MonMotDePasse2026';
      await apiFetch('/api/config', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(cfg) });
    });
  });

  await step('réglages : économie de batterie enregistrée et relue', async () => {
    const read = () => JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    await page.goto(base + '/settings.html');
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#watchAgain') === '45' && await page.inputValue('#idleOff') === '60', 'defaults');
    await page.selectOption('#watchAgain', '0');
    await page.selectOption('#idleOff', '180');
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
    assert(read().detection.watch_again_minutes === 0 && read().power.idle_off_minutes === 180, 'saved');
    await page.reload();
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#watchAgain') === '0' && await page.inputValue('#idleOff') === '180', 'read back');
  });

  await step('réglages rapides : sauvegarde et persistance', async () => {
    await page.goto(base + '/settings.html');
    await page.waitForLoadState('networkidle');
    await page.locator('#isoMax').evaluate(el => { el.value = '1600'; el.dispatchEvent(new Event('input')); });
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.exposure.iso_max === 1600, 'iso_max on disk = ' + saved.exposure.iso_max);
    assert(saved.network.password === 'MonMotDePasse2026', 'password must be kept');
  });

  await step('réglages : lieu choisi une fois, nuit du crépuscule à l\'aube, ciel du soir sur l\'accueil', async () => {
    await page.goto(base + '/index.html');
    await page.waitForSelector('#checks [data-check=sky].warn');
    assert(await page.locator('#choosePlaceBtn').count() === 1, 'choose place button');
    await page.goto(base + '/settings.html#lieu');
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#placeSelect') === '', 'no place by default');
    // Custom coordinates, checked before saving
    await page.selectOption('#placeSelect', 'custom');
    await page.fill('#placeLat', '95');
    await page.fill('#placeLon', '10');
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.error');
    await page.selectOption('#placeSelect', { label: 'Tromsø (Norvège)' });
    await page.check('#autoTwilight');
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.location && saved.location.name === 'Tromsø (Norvège)' && saved.location.latitude === 69.65
      && saved.location.longitude === 18.96, JSON.stringify(saved.location));
    assert(saved.time_range.auto_twilight === true, 'auto twilight saved');
    await page.reload();
    await page.waitForLoadState('networkidle');
    assert(await page.locator('#placeSelect option:checked').textContent() === 'Tromsø (Norvège)', 'place shown again');
    assert(await page.isChecked('#autoTwilight'), 'auto twilight shown again');
    await page.goto(base + '/index.html');
    await page.waitForSelector('#checks [data-check=sky].ok');
    const sky = await page.textContent('#checks [data-check=sky]');
    assert(sky.includes('Ce soir') && sky.includes('Tromsø') && sky.includes('crépuscule à l\'aube'), sky);
  });

  await step('réglages avancés : sauvegarde sans retaper le mot de passe (non-régression)', async () => {
    await page.goto(base + '/settings_advanced.html');
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#wifiPassword') === '', 'password field must be empty');
    await page.evaluate(() => saveAdvanced());
    await page.waitForSelector('.toast.success');
  });

  await step('réglages avancés : mot de passe trop court refusé', async () => {
    await page.goto(base + '/settings_advanced.html');
    await page.waitForLoadState('networkidle');
    await page.fill('#wifiPassword', 'court');
    await page.evaluate(() => saveAdvanced());
    await page.waitForSelector('.toast.error');
  });

  await step('réglages avancés : nouveau mot de passe enregistré', async () => {
    await page.goto(base + '/settings_advanced.html');
    await page.waitForLoadState('networkidle');
    await page.fill('#wifiPassword', 'NouveauMotDePasse2026');
    await page.evaluate(() => saveAdvanced());
    await page.waitForSelector('.toast.success');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.network.password === 'NouveauMotDePasse2026', 'password not saved');
    // QR code of the new network, on demand
    await page.waitForSelector('#wifiQrPanel:not([hidden])');
    assert(await page.locator('#wifiQrPanel [data-qr]').isHidden(), 'QR hidden until asked');
    await page.click('#wifiQrPanel [data-qr-toggle]');
    await page.waitForFunction(() => { const i = document.querySelector('#wifiQrPanel img'); return i && i.complete && i.naturalWidth > 100; });
  });

  await step('réglages photo : objectif choisi dans la liste, règle NPF', async () => {
    await page.goto(base + '/settings.html');
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#lensFocal') === '2.7', 'focal of the default config');
    assert(await page.inputValue('#lensAperture') === '', 'aperture not given yet');
    assert((await page.textContent('#npfHint')).includes('50 s'), await page.textContent('#npfHint'));
    await page.selectOption('#lensFocal', '6');
    await page.selectOption('#lensAperture', '1.2');
    await page.selectOption('#shutterMaxInput', '30');
    const hint = await page.textContent('#npfHint');
    assert(hint.includes('15 s') && hint.includes('la dépasse'), hint);
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.capture.focal_length_mm === 6 && saved.capture.aperture === 1.2, JSON.stringify(saved.capture));
    const status = await (await fetch(base + '/api/status')).json();
    assert(status.warnings.some(w => w.includes('règle NPF')), JSON.stringify(status.warnings));
    // Back to the tested lens for the next steps
    await page.reload();
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#lensFocal') === '6' && await page.inputValue('#lensAperture') === '1.2', 'lens shown again');
    await page.selectOption('#lensFocal', '2.7');
    await page.selectOption('#lensAperture', '2.5');
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
  });

  await step('réglages photo : priorité aurore cochée par défaut, format des réglages inchangé', async () => {
    await page.goto(base + '/settings.html');
    await page.waitForLoadState('networkidle');
    assert(await page.isChecked('#auroraPriority'), 'on by default');
    assert((await page.textContent('#auroraPriorityHint')).includes('4 s pour une aurore forte'), await page.textContent('#auroraPriorityHint'));
    assert(!(await page.isChecked('#nauticalStart')), 'nautical start off by default');
    await page.uncheck('#auroraPriority');
    await page.check('#nauticalStart');
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
    let saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.exposure.aurora_priority === false && saved.time_range.nautical_start === true,
      JSON.stringify([saved.exposure, saved.time_range]));
    await page.reload();
    await page.waitForLoadState('networkidle');
    assert(!(await page.isChecked('#auroraPriority')) && await page.isChecked('#nauticalStart'), 'shown again');
    await page.check('#auroraPriority');
    await page.uncheck('#nauticalStart');
    await page.evaluate(() => saveSettings());
    await page.waitForSelector('.toast.success');
    // Default values are not written: same file format as before 1.20.0
    saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(!('aurora_priority' in saved.exposure) && !('nautical_start' in saved.time_range),
      JSON.stringify([saved.exposure, saved.time_range]));
  });

  await step('réglages photo : balance des blancs, verrou d\'exposition, empilement', async () => {
    await page.goto(base + '/settings_advanced.html');
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#awbMode') === 'daylight', 'daylight by default');
    await page.selectOption('#awbMode', 'cloudy');
    await page.check('#lockInRun');
    await page.fill('#stackFrames', '4');
    await page.evaluate(() => saveAdvanced());
    await page.waitForSelector('.toast.success');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.capture.awb === 'cloudy' && saved.exposure.lock_in_run === true && saved.capture.denoise.stack_frames === 4,
      JSON.stringify([saved.capture.awb, saved.exposure.lock_in_run, saved.capture.denoise]));
  });

  await step('réglages photo : priorité aurore sans effet avec le verrou, expliqué', async () => {
    await page.goto(base + '/settings.html');
    await page.waitForLoadState('networkidle');
    const hint = await page.textContent('#auroraPriorityHint');
    assert(hint.includes('Exposition verrouillée') && hint.includes('sans effet'), hint);
  });

  await step('preview : darks refusés sans preview préalable', async () => {
    await page.goto(base + '/preview.html');
    await page.waitForLoadState('networkidle');
    await page.evaluate(() => captureDarks());
    await page.waitForSelector('.toast.error');
  });

  await step('preview : progression puis résultat du master dark', async () => {
    // Simulated answers of GET /api/darks: no camera on the test machine
    let answer = {
      done: 10, total: 10, iso: 800, shutter_us: 5000000, running: true, error: null, temp_c: 33, temp_source: 'capteur',
      master: { state: 'running', rows_done: 1520, rows_total: 3040 },
    };
    await page.route('**/api/darks', route => route.request().method() === 'GET'
      ? route.fulfill({ contentType: 'application/json', body: JSON.stringify(answer) })
      : route.continue());
    await page.goto(base + '/preview.html');
    await page.waitForFunction(() => document.getElementById('darkStatus').textContent.includes('master dark : 50 %'));
    answer = { ...answer, running: false, master: { state: 'done', rows_done: 3040, rows_total: 3040, hot_pixels: 12,
      fits: 'darks/master/master_dark_ISO800_5.0s_T35.fits' } };
    await page.evaluate(() => pollDarks());
    await page.waitForFunction(() => document.getElementById('darkStatus').textContent.includes('master dark (12 pixels chauds)'));
    await page.unroute('**/api/darks');
  });

  // Real JPEGs of a given size, from the browser's encoder
  const jpegOf = async (w, h, color) => Buffer.from(await maker2.evaluate(([w, h, color]) => {
    const c = document.createElement('canvas'); c.width = w; c.height = h;
    const g = c.getContext('2d'); g.fillStyle = color; g.fillRect(0, 0, w, h);
    return c.toDataURL('image/jpeg', 0.8).split(',')[1];
  }, [w, h, color]), 'base64');
  const maker2 = await browser.newPage();
  const reducedJpeg = await jpegOf(1280, 960, '#103050');
  const fullJpeg = await jpegOf(4056, 3040, '#103050');
  const focusJpeg = await jpegOf(812, 608, '#000010');
  await maker2.close();

  await step('cadrage : aperçu réduit affiché, pleine résolution seulement dans la loupe', async () => {
    let fullRequests = 0;
    await page.route('**/api/preview/capture', route => route.fulfill({
      contentType: 'image/jpeg', body: reducedJpeg,
      headers: { 'x-aurion-iso': '800', 'x-aurion-shutter-us': '5000000', 'x-aurion-full-size': '4056x3040' },
    }));
    await page.route('**/api/preview/full', route => { fullRequests++; route.fulfill({ contentType: 'image/jpeg', body: fullJpeg }); });
    await page.goto(base + '/preview.html');
    await page.waitForLoadState('networkidle');
    await page.click('#captureBtn');
    await page.waitForFunction(() => document.getElementById('resolution').textContent === '4056×3040');
    assert(await page.evaluate(() => document.getElementById('previewImg').naturalWidth) === 1280, 'reduced image displayed');
    assert(fullRequests === 0, 'full picture not sent for display');
    await page.click('#loupeBtn');
    await page.waitForFunction(() => document.getElementById('loupeImg').naturalWidth === 4056);
    assert(fullRequests === 1, 'full picture fetched by the magnifier');
    await page.click('#loupe .btn-primary');
    assert(await page.locator('#loupe').isHidden(), 'magnifier closed');
  });

  await step('cadrage : horizon touché sur l\'aperçu, zone ciel enregistrée', async () => {
    // Same page, preview still displayed (simulated capture above)
    await page.click('#horizonBtn');
    assert(await page.locator('#horizonHint').isVisible(), 'hint shown');
    await page.locator('#previewImg').scrollIntoViewIfNeeded();
    const box = await page.locator('#previewImg').boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height * 0.8);
    await page.waitForSelector('.toast.success');
    let saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.detection.roi_top_percent === 80, 'roi ' + saved.detection.roi_top_percent);
    assert(await page.locator('#roiOverlay').isVisible(), 'excluded zone shown');
    // A touch high in the sky is kept at the 50 % minimum, low at 99 %
    const clamp = await page.evaluate(() => {
      const img = document.getElementById('previewImg');
      const r = img.getBoundingClientRect();
      return [horizonPercent({ clientY: r.top + 2 }, img), horizonPercent({ clientY: r.bottom - 1 }, img)];
    });
    assert(clamp[0] === 50 && clamp[1] === 99, 'clamped ' + clamp);
    // Second touch at 60 %
    await page.click('#horizonBtn');
    await page.locator('#previewImg').scrollIntoViewIfNeeded(); // the page scrolled to the button
    const box2 = await page.locator('#previewImg').boundingBox();
    await page.mouse.click(box2.x + box2.width / 2, box2.y + box2.height * 0.6);
    for (let i = 0; i < 50 && saved.detection.roi_top_percent !== 60; i++) {
      await page.waitForTimeout(100);
      saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    }
    assert(saved.detection.roi_top_percent === 60, 'roi ' + saved.detection.roi_top_percent);
    // Expert setting still there, showing the same value
    await page.goto(base + '/settings_advanced.html');
    await page.waitForLoadState('networkidle');
    assert(await page.inputValue('#roiPercent') === '60', 'expert setting in sync');
    await page.unroute('**/api/preview/capture');
    await page.unroute('**/api/preview/full');
  });

  await step('cadrage : mise au point guidée, chiffre et meilleur jusqu\'ici', async () => {
    // Simulated camera: 4.2 px, 2.1 px, then 3.0 px until the test moves on
    const answers = ['4.20', '2.10', '3.00', ''];
    let shots = 0;
    let last = 2;
    await page.route('**/api/focus/shot', async route => {
      const hfr = answers[Math.min(shots, last)];
      shots++;
      await new Promise(r => setTimeout(r, 50));
      route.fulfill({ contentType: 'image/jpeg', body: focusJpeg,
        headers: { 'x-aurion-hfr': hfr, 'x-aurion-stars': hfr ? '12' : '0' } }).catch(() => {});
    });
    await page.goto(base + '/preview.html');
    await page.waitForLoadState('networkidle');
    await page.click('#focusBtn');
    await page.waitForFunction(() => document.getElementById('focusInfo').textContent.includes('Meilleur jusqu\'ici : 2,1 px'));
    await page.waitForFunction(() => document.getElementById('focusHfr').textContent === '3,0 px');
    const width = await page.evaluate(() => document.getElementById('focusBar').style.width);
    assert(width === '70%', 'bar relative to the best: ' + width);
    last = 3;
    await page.waitForFunction(() => document.getElementById('focusInfo').textContent.includes('Aucune étoile'));
    await page.click('#focusBtn');
    const n = shots;
    await page.waitForTimeout(300);
    assert(shots <= n + 1, 'loop stopped');
    assert(await page.evaluate(() => document.getElementById('focusImg').naturalWidth) === 812, 'crop shown');
    await page.unroute('**/api/focus/shot');
  });

  await step('presets : créer, appliquer, supprimer', async () => {
    await page.goto(base + '/presets.html');
    await page.waitForSelector('.preset-card');
    await page.fill('#newPresetName', 'Test E2E');
    await page.evaluate(() => savePreset());
    await page.waitForSelector('.preset-name:text("Test E2E")');
    await page.locator('.preset-card', { hasText: 'Moonlight' }).locator('button[data-action=apply]').click();
    await page.waitForSelector('#presetStatus:has-text("appliqué")');
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.exposure.iso_max === 800, 'Moonlight preset not applied');
    assert(saved.network.password === 'NouveauMotDePasse2026', 'preset must not reset the password');
    await page.locator('.preset-card', { hasText: 'Test E2E' }).locator('button[data-action=delete]').click();
    await page.waitForFunction(() => ![...document.querySelectorAll('.preset-name')].some(e => e.textContent === 'Test E2E'));
  });

  await step('galerie : images, lightbox, session', async () => {
    await page.goto(base + '/gallery.html');
    await page.waitForSelector('.gallery-item');
    assert(await page.locator('.gallery-item').count() === 3, 'expected 2 JPG + 1 RAW');
    await page.locator('.gallery-item').first().click();
    await page.waitForSelector('#lightbox.active');
    await page.waitForFunction(() => document.getElementById('lightboxImg').naturalWidth > 0);
    await page.evaluate(() => closeLightbox());
    await page.evaluate(() => switchTab ? switchTab('sessions') : null).catch(() => {});
  });

  await step('galerie : étiquetage en un geste, écrit dans labels.csv', async () => {
    await page.goto(base + '/gallery.html');
    await page.waitForSelector('.gallery-item');
    await page.locator('.gallery-item[data-filename="aurora_20260305_213100_00000.jpg"]').click();
    await page.waitForSelector('#lightbox.active');
    await page.click('#lightboxLabels [data-label=nuages]');
    // One tap: saved, then the next image is shown (the RAW of the next frame, by name)
    await page.waitForFunction(() => currentLightboxFile === 'aurora_20260305_223100_00001_AURORA.dng');
    await page.click('#lightboxLabels [data-label=aurore]');
    const csvPath = path.join(nightDir, 'labels.csv');
    await page.waitForFunction(() => document.querySelectorAll('.gallery-item .label-badge').length === 2);
    const csv = fs.readFileSync(csvPath, 'utf8').trim().split('\n');
    assert(csv[0] === 'image;etiquette;date_utc', csv[0]);
    assert(csv[1].startsWith('aurora_20260305_213100_00000.jpg;nuages;20'), csv[1]);
    assert(csv[2].startsWith('aurora_20260305_223100_00001_AURORA.dng;aurore;20'), csv[2]);
    // Still there after a reload, the active label is highlighted
    await page.reload();
    await page.waitForSelector('.gallery-item .label-badge[data-label=aurore]');
    await page.locator('.gallery-item[data-filename="aurora_20260305_223100_00001_AURORA.dng"]').click();
    await page.waitForSelector('#lightboxLabels [data-label=aurore].active');
    // A second tap on the same label removes it
    await page.click('#lightboxLabels [data-label=aurore]');
    await page.waitForFunction(() => !document.querySelector('#lightboxLabels .label-btn.active'));
    assert(!fs.readFileSync(csvPath, 'utf8').includes('00001_AURORA.dng'), 'label removed');
    await page.evaluate(() => closeLightbox());
    // Unknown label refused by the API
    const bad = await fetch(base + '/api/gallery/labels', { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ filename: 'aurora_20260305_213100_00000.jpg', label: 'soleil' }) });
    assert(bad.status === 400, 'status ' + bad.status);
  });

  await step('galerie : onglet meilleures aurores', async () => {
    await page.goto(base + '/gallery.html');
    await page.waitForSelector('.gallery-item');
    await page.click('#tabBest');
    await page.waitForSelector('#bestContent .gallery-item[data-best]');
    const first = await page.locator('#bestContent .item-info').first().textContent();
    assert(first.includes('score 4.20'), 'strongest first: ' + first);
  });

  await step('galerie : réduire le bruit combine les RAW et garde les originaux', async () => {
    // Minimal uncompressed 16-bit DNG: grey sky with noise
    const dng = (w, h, seed) => {
      const tags = [[256, 4, w], [257, 4, h], [258, 3, 16], [259, 3, 1], [262, 3, 32803], [273, 4, 256], [277, 3, 1],
        [278, 4, h], [279, 4, w * h * 2], [33421, 3, 2 | (2 << 16), 2], [33422, 1, 0x02010100, 4], [50714, 3, 256], [50717, 3, 4095]];
      const b = Buffer.alloc(256 + w * h * 2);
      b.write('II*\0', 0, 'latin1'); b.writeUInt32LE(8, 4); b.writeUInt16LE(tags.length, 8);
      tags.forEach(([tag, type, value, count = 1], i) => {
        const at = 10 + i * 12;
        b.writeUInt16LE(tag, at); b.writeUInt16LE(type, at + 2); b.writeUInt32LE(count, at + 4); b.writeUInt32LE(value, at + 8);
      });
      let r = seed;
      for (let i = 0; i < w * h; i++) { r = (r * 1103515245 + 12345) % 2147483648; b.writeUInt16LE(330 + (r >> 16) % 40, 256 + i * 2); }
      return b;
    };
    const night = path.join(capture, 'sessions/2027-03-20_21-00');
    fs.mkdirSync(path.join(night, 'RAW'), { recursive: true });
    let log = '';
    for (let i = 0; i < 3; i++) {
      fs.writeFileSync(path.join(night, 'RAW', `aurora_20270320_2130${i}0_0000${i}_AURORA.dng`), dng(64, 48, i + 1));
      log += JSON.stringify({ ...JSON.parse(ev(i, 9 - i)), timestamp: `2027-03-20T21:30:${i}0` }) + '\n';
    }
    fs.writeFileSync(path.join(night, 'event.jsonl'), log);
    await page.goto(base + '/gallery.html#best');
    await page.waitForSelector('#bestContent .gallery-item[data-best]');
    await page.locator('#bestContent .gallery-item[data-best]').first().click();
    await page.click('#lightboxClean');
    await page.waitForFunction(() => document.getElementById('cleanStatus').textContent.startsWith('Bruit réduit : 1 photo(s) sur 1, bruit divisé par 1,'));
    await page.waitForFunction(() => document.querySelector('#bestContent .item-info').textContent.includes('propre'));
    if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT });
    assert(fs.existsSync(path.join(night, 'PROPRE/aurora_20270320_213000_00000_AURORA_PROPRE3.dng')), 'merged file');
    assert(fs.readdirSync(path.join(night, 'RAW')).length === 3, 'originals kept');
    fs.rmSync(night, { recursive: true });
  });

  await step('galerie : téléchargement RAW / JPG par nuit', async () => {
    await page.goto(base + '/gallery.html#sessions');
    await page.waitForSelector('#paneSessions a[data-dl=raw]');
    const href = await page.getAttribute('#paneSessions a[data-dl=jpg]', 'href');
    const res = await fetch(base + href);
    assert(res.ok && res.headers.get('content-disposition').includes('_JPG.zip'), 'jpg zip ' + res.status);
    await res.arrayBuffer();
  });

  await step('galerie : sessions listées sans suppression (non-régression)', async () => {
    const sessions = await (await fetch(base + '/api/gallery/sessions')).json();
    assert(sessions.length === 1 && sessions[0].image_count === 3 && sessions[0].raw_count === 1, JSON.stringify(sessions));
    assert(fs.existsSync(path.join(capture, 'sessions/2026-03-05_21-30/event.jsonl')), 'session log deleted');
  });

  await step('galerie : suppression d\'une image', async () => {
    await page.goto(base + '/gallery.html');
    await page.waitForSelector('.gallery-item');
    await page.evaluate(() => { toggleSelect('aurora_20260305_213100_00000.jpg'); confirmDelete(); });
    await page.waitForSelector('#deleteModal.active');
    await page.evaluate(() => executeDelete());
    await page.waitForSelector('.toast.success');
    assert(!fs.existsSync(path.join(nightDir, 'JPG/aurora_20260305_213100_00000.jpg')), 'file still present');
    assert(!fs.existsSync(path.join(nightDir, 'thumbs/aurora_20260305_213100_00000.jpg')), 'thumbnail still present');
  });

  await step('stockage : bouton préparer la clé (mode expert)', async () => {
    await page.goto(base + '/storage.html');
    await page.waitForSelector('#prepareKeyBtn');
    assert((await page.textContent('#prepareKeyBtn')).includes('efface'), 'the button says it erases');
  });

  await step('copie sur le SSD : choix du disque, avancement, clé vidée après vérification', async () => {
    const base0 = {
      running: false, result: null, errors: [], nights: [], mounted: false, free_gb: null, filesystem: null, key_disk: 'sda',
      progress: { files_total: 0, files_done: 0, bytes_total: 0, bytes_done: 0, auroras_left: 0 },
      disks: [{ name: 'sda', size_bytes: 128e9, model: 'SanDisk Ultra' }, { name: 'sdb', size_bytes: 2e12, model: 'Portable <SSD>' }],
    };
    let answer = base0;
    const posts = [];
    await page.route('**/api/backup**', async route => {
      const req = route.request();
      if (req.method() === 'GET') return route.fulfill({ json: answer });
      posts.push(req.url().split('/api/')[1] + ' ' + req.postData());
      if (req.url().endsWith('/clear')) return route.fulfill({ json: { nights: 1, kept: [] } });
      return route.fulfill({ status: 200, body: '' });
    });
    await page.goto(base + '/index.html');
    await page.waitForSelector('#backupCard button');
    assert((await page.textContent('#backupCard')).includes('Portable <SSD> (2000 Go)'), 'disk name and size');
    answer = { ...base0, mounted: true, filesystem: 'exfat', running: true,
      progress: { files_total: 200, files_done: 50, bytes_total: 4e9, bytes_done: 1e9, auroras_left: 0 } };
    await page.click('#backupCard button:has-text("Portable")');
    await page.waitForFunction(() => document.getElementById('backupCard').textContent.includes('50 fichiers sur 200'));
    assert(posts[0] === 'backup/disk {"device":"sdb"}', posts[0]);
    assert(await page.locator('#backupCard button:has-text("Vider")').count() === 0, 'no emptying during the copy');
    answer = { ...answer, running: false, result: 'ok',
      nights: [{ name: '2027-03-20_21-00', files: 200, saved: 200, bytes: 4e9, auroras: 12 }] };
    await page.waitForSelector('#backupCard button:has-text("Vider la clé (1 nuit)")', { timeout: 15000 });
    if (process.env.AURION_SHOT) await page.locator('#backupCard').screenshot({ path: process.env.AURION_SHOT });
    await page.click('#backupCard button:has-text("Vider la clé")');
    await page.waitForSelector('.toast.success:has-text("Clé vidée")');
    assert(posts[1] === 'backup/clear {"confirm":"VIDER"}', posts[1]);
    // One file missing: nothing to empty
    answer = { ...answer, result: 'error', errors: ['x : lecture'], nights: [{ ...answer.nights[0], saved: 199 }] };
    await page.goto(base + '/storage.html');
    await page.waitForFunction(() => document.getElementById('backupCard').textContent.includes('1 fichier(s) non copié(s)'));
    assert(await page.locator('#backupCard button:has-text("Vider")').count() === 0, 'incomplete night stays');
    await page.unroute('**/api/backup**');
  });

  await step('diagnostics : version affichée et mise à jour depuis GitHub', async () => {
    await page.goto(base + '/diagnostics.html');
    await page.waitForFunction(() => /^\d+\.\d+\.\d+/.test(document.getElementById('sysVersion').textContent));
    await page.waitForFunction(() => /^\d+\.\d+\.\d+/.test(document.getElementById('currentVersion').textContent));
    assert(await page.locator('#updChannel option[value=dev]').count() === 1, 'dev channel offered');
    assert(await page.locator('#rollbackBtn').isHidden(), 'no previous version yet');
  });

  await step('mise à jour : fenêtre de résultat au retour sur le Wi-Fi Aurion, une seule fois', async () => {
    // As written by a validated update (outcome), with its journal
    const log = '2026-10-01_214502_stable.log';
    fs.mkdirSync(path.join(configDir, 'journaux-maj'), { recursive: true });
    fs.writeFileSync(path.join(configDir, 'journaux-maj', log),
      '21:45:02 INFO Mise à jour demandée\n21:46:10 AVERTISSEMENT Téléchargement coupé, reprise\n21:52:00 OK 1.13.0 validée\n');
    fs.writeFileSync(path.join(configDir, 'update_status.json'), JSON.stringify({
      running: false, at: '01/10 21:52', ok: true, channel: 'stable', message: '1.13.0 validée',
      log, outcome: 'validee', seen: false, from: '1.12.1', to: '1.13.0',
    }));
    await page.goto(base + '/index.html');
    await page.waitForSelector('#aurionUpdateDialog', { timeout: 5000 });
    const text = await page.locator('#aurionUpdateDialog').textContent();
    assert(text.includes('validée') && text.includes('1 avertissement'), text);
    assert(await page.locator('#aurionUpdateDialog a[href*="journal"]').count() === 1, 'journal link');
    await page.click('#aurionUpdateOk');
    await page.goto(base + '/gallery.html');
    await page.waitForTimeout(800);
    assert(await page.locator('#aurionUpdateDialog').count() === 0, 'shown once');
    await page.goto(base + '/diagnostics.html');
    await page.waitForFunction(() => document.querySelector('#updateJournals a') !== null);
  });

  await step('portail captif : redirection vers l\'interface', async () => {
    const res = await fetch(base + '/generate_204', { redirect: 'manual' });
    assert(res.status === 307 && res.headers.get('location').startsWith('http://192.168.4.1:'), 'status ' + res.status);
  });

  await step('vérification d\'Aurion lancée seule à la première visite, rapport téléchargeable', async () => {
    await page.goto(base + '/index.html');
    await page.waitForFunction(() => {
      const b = document.getElementById('selftestBadge');
      return b && !['…', 'À faire', 'En cours…'].includes(b.textContent);
    }, null, { timeout: 30000 });
    assert(fs.existsSync(path.join(configDir, 'selftest.json')), 'result kept on the SD card');
    const res = await page.request.get(base + '/api/report');
    assert(res.ok(), 'report served');
    assert((await res.text()).includes('Dernière vérification'), 'report has the check');
    await page.goto(base + '/diagnostics.html');
    await page.waitForFunction(() => document.getElementById('diagSelftestResult').textContent.includes('Dernière vérification'));
  });

  await step('vérification : pixels chauds comptés seulement bouchon mis', async () => {
    await page.goto(base + '/index.html');
    await page.waitForFunction(() => !document.getElementById('selftestBtn').disabled
      && !['…', 'En cours…'].includes(document.getElementById('selftestBadge').textContent));
    const label = await page.textContent('label:has(#selftestLensCap)');
    assert(label.includes('bouchon') && label.includes('Retirez le bouchon'), label);
    const urls = [];
    page.on('request', r => { if (r.url().includes('/api/selftest') && r.method() === 'POST') urls.push(r.url()); });
    await page.check('#selftestLensCap');
    await page.click('#selftestBtn');
    await page.waitForFunction(() => !document.getElementById('selftestLensCap').checked, null, { timeout: 30000 });
    await page.waitForSelector('.toast.info');
    assert(urls.length === 1 && urls[0].endsWith('/api/selftest?lens_cap=true'), JSON.stringify(urls));
    // Without the box: the step is skipped, the request has no option
    await page.waitForFunction(() => !document.getElementById('selftestBtn').disabled);
    await page.click('#selftestBtn');
    await page.waitForFunction(() => !document.getElementById('selftestBtn').disabled, null, { timeout: 30000 });
    for (let i = 0; i < 50 && urls.length < 2; i++) await new Promise(r => setTimeout(r, 100));
    assert(urls[1].endsWith('/api/selftest'), JSON.stringify(urls));
    const st = await (await fetch(base + '/api/selftest')).json();
    assert(!st.test.steps.some(x => x.id === 'hotpixels' && x.level === 'error'), 'never an error');
  });

  await step('accueil : mode expédition et RAW par défaut', async () => {
    await page.goto(base + '/index.html');
    await page.waitForSelector('#checks [data-check=usb]');
    await page.check('#expeditionToggle');
    await page.waitForSelector('#autoStartCard:not([hidden])');
    await page.waitForSelector('#checks [data-check=expedition]');
    assert((await page.textContent('#autoStartText')).includes('5 minutes'), 'auto-start explained');
    let saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.expedition.enabled === true, 'expedition saved');
    await page.uncheck('#expeditionToggle');
    await page.waitForSelector('#autoStartCard[hidden]', { state: 'attached' });
    saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.expedition.enabled === false, 'expedition off');
    assert(await page.inputValue('#nightFormat') === 'RawDng', 'RAW only by default');
    assert((await page.locator('#nightFormat option').first().textContent()).includes('conseillé'), 'RAW recommended first');
  });

  await step('lancement de la nuit depuis l\'accueil (mode, durée, format)', async () => {
    await page.goto(base + '/index.html');
    await page.waitForFunction(() => !document.getElementById('startNightBtn').disabled);
    await page.check('#modeFilter');
    await page.selectOption('#nightLength', '6');
    await page.selectOption('#nightFormat', 'RawDng');
    await page.click('#startNightBtn');
    await page.waitForSelector('#nightRunning:not([hidden])', { timeout: 8000 });
    const saved = JSON.parse(fs.readFileSync(path.join(configDir, 'aurion.json'), 'utf8'));
    assert(saved.detection.detection_capture_enabled === true && saved.time_range.duration_hours === 6
      && saved.capture.output_format === 'RawDng', JSON.stringify([saved.detection.detection_capture_enabled, saved.time_range, saved.capture.output_format]));
    assert(saved.network.password === 'NouveauMotDePasse2026', 'password kept');
    const st = await (await fetch(base + '/api/status')).json();
    assert(st.phase !== 'ARM', 'phase ' + st.phase);
  });

  await step('nuit en cours : la priorité aurore qui raccourcit la pose est affichée', async () => {
    const text = 'Priorité aurore : pose raccourcie à 6,3 s (ISO 2200) pendant l\'aurore';
    await page.route('**/api/preflight', async route => {
      const res = await route.fetch();
      const body = await res.json();
      await route.fulfill({ response: res, json: { ...body, exposure_program: text } });
    });
    await page.goto(base + '/index.html');
    await page.waitForSelector('#nightRunning:not([hidden])', { timeout: 8000 });
    await page.waitForSelector('#programText:not([hidden])');
    assert(await page.textContent('#programText') === text, await page.textContent('#programText'));
    await page.unroute('**/api/preflight');
    const st = await (await fetch(base + '/api/preflight')).json();
    assert('exposure_program' in st, 'field served by the API');
  });
} finally {
  if (browser) await browser.close();
  server.kill();
  fs.rmSync(work, { recursive: true, force: true });
}

console.log(failures === 0 ? '\nInterface web : tous les tests OK' : `\nInterface web : ${failures} échec(s)`);
process.exit(failures === 0 ? 0 : 1);
