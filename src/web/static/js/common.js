// ─── Aurion : fonctions communes à toutes les pages ────────

// fetch() qui lève une erreur lisible si le serveur répond une erreur.
async function apiFetch(url, options = {}) {
    const res = await fetch(url, options);
    if (!res.ok) {
        let msg = '';
        try { msg = await res.text(); } catch (_) { /* ignore */ }
        throw new Error(msg || ('Erreur ' + res.status));
    }
    return res;
}

// Échappe un texte avant insertion dans du HTML.
function aurionEscape(text) {
    const div = document.createElement('div');
    div.textContent = String(text);
    return div.innerHTML;
}

// Synchronisation automatique de l'heure depuis le téléphone.
// Le Raspberry Pi n'a ni horloge sauvegardée ni internet sur son hotspot :
// sans cela, la plage horaire de capture serait fausse. Le serveur ignore
// les petits écarts et ne touche jamais l'horloge pendant une capture.
async function aurionSyncClock() {
    try {
        let timezone = null;
        try { timezone = Intl.DateTimeFormat().resolvedOptions().timeZone || null; } catch (_) { }
        const res = await fetch('/api/system/time', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ epoch_ms: Date.now(), timezone, auto: true }),
        });
        if (!res.ok) return;
        const data = await res.json();
        if (data.changed && typeof showToast === 'function') showToast("Heure synchronisée avec le téléphone", 'success');
        // The clock is now confirmed (changed or already right): refresh checks
        document.dispatchEvent(new Event('aurion-clock'));
    } catch (_) { /* hors ligne : on réessaiera au prochain chargement */ }
}
// Every page load: the Pi may have rebooted since (no saved clock on a Pi 4).
// Small drifts are ignored by the server, never during a night.
aurionSyncClock();

// ─── Menu commun et mode expert ────────────────────────────
// Le menu est généré ici, une seule fois pour toutes les pages.
// Mode simple : l'essentiel pour poser Aurion et récupérer ses photos.
// Mode expert : réglages fins, presets, stockage, diagnostics.
const AURION_MENU = [
    { href: '/index.html', icon: '🌌', label: 'Accueil' },
    { href: '/gallery.html', icon: '📸', label: 'Photos' },
    { href: '/preview.html', icon: '📷', label: 'Cadrage (aperçu)' },
    { href: '/settings.html', icon: '⚙️', label: 'Réglages photo' },
    { href: '/settings_advanced.html', icon: '🔧', label: 'Réglages experts', expert: true },
    { href: '/presets.html', icon: '💾', label: 'Presets', expert: true },
    { href: '/storage.html', icon: '💿', label: 'Stockage', expert: true },
    { href: '/diagnostics.html', icon: '📋', label: 'Diagnostics et mise à jour' },
];

function aurionIsExpert() {
    try { return localStorage.getItem('aurionExpert') === '1'; } catch (_) { return false; }
}

function aurionSetExpert(on) {
    try { localStorage.setItem('aurionExpert', on ? '1' : '0'); } catch (_) { }
    document.documentElement.classList.toggle('expert', on);
    aurionBuildMenu();
}

function aurionBuildMenu() {
    const menu = document.getElementById('sideMenu');
    if (!menu) return;
    const expert = aurionIsExpert();
    const here = location.pathname === '/' ? '/index.html' : location.pathname;
    menu.innerHTML = '';
    for (const item of AURION_MENU) {
        if (item.expert && !expert && here !== item.href) continue;
        const a = document.createElement('a');
        a.href = item.href;
        if (item.href === here) a.className = 'active';
        const icon = document.createElement('span');
        icon.className = 'menu-icon';
        icon.textContent = item.icon;
        a.append(icon, ' ' + item.label);
        menu.appendChild(a);
    }
    const label = document.createElement('label');
    label.className = 'menu-expert';
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.id = 'expertToggle';
    box.checked = expert;
    box.addEventListener('change', () => aurionSetExpert(box.checked));
    label.append(box, ' Mode expert');
    menu.appendChild(label);
}

function toggleMenu() {
    document.getElementById('sideMenu').classList.toggle('open');
    document.getElementById('menuOverlay').classList.toggle('visible');
}

// Rafraîchissement périodique suspendu quand l'écran est éteint ou l'onglet
// caché : moins de requêtes, donc moins de réveils du Pi et du téléphone.
function aurionPoll(fn, ms) {
    setInterval(() => { if (!document.hidden) fn(); }, ms);
    document.addEventListener('visibilitychange', () => { if (!document.hidden) fn(); });
}

if (aurionIsExpert()) document.documentElement.classList.add('expert');
document.addEventListener('DOMContentLoaded', aurionBuildMenu);

// « Préparer la clé » : efface la clé USB et la formate en exFAT (après
// confirmation, avec le modèle et la taille de la clé pour éviter l'erreur).
async function aurionPrepareUsbKey(onDone) {
    try {
        const info = await (await apiFetch('/api/storage/usb')).json();
        const keys = info.devices || [];
        if (keys.length === 0) { showToast('Aucune clé USB détectée : branchez-la puis réessayez', 'error'); return; }
        if (keys.length > 1) { showToast('Branchez une seule clé USB pendant la préparation', 'error'); return; }
        const k = keys[0];
        const size = (k.size_bytes / 1e9).toFixed(0);
        if (!confirm(`Préparer la clé ${k.model || k.name} (${size} Go) ?\n\nTOUT son contenu sera effacé, puis elle sera formatée pour Aurion (exFAT). Cela prend moins d'une minute.`)) return;
        showToast('Préparation de la clé…', 'success');
        await apiFetch('/api/storage/format', {
            method: 'POST', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ device: k.name, confirm: 'EFFACER' }),
        });
        showToast('Clé prête', 'success');
        if (onDone) onDone();
    } catch (e) {
        showToast(e.message, 'error');
    }
}

// ─── Copie des nuits sur le SSD ────────────────────────────
// Carte commune à l'accueil et à la page Stockage. Choisi une fois, le SSD est
// reconnu : le brancher suffit, la copie démarre seule.
async function aurionBackupCard(card, always) {
    let b;
    try { b = await (await fetch('/api/backup')).json(); } catch (_) { return; }
    const others = b.disks.filter(d => d.name !== b.key_disk);
    const offer = !b.mounted && (b.disks.length > 1 || (always && others.length > 0));
    card.hidden = !(always || b.mounted || b.running || offer);
    if (card.hidden) return;
    const go = n => (n / 1e9).toFixed(n < 1e10 ? 1 : 0) + ' Go';
    const left = b.nights.reduce((n, x) => n + x.files - x.saved, 0);
    const nights = b.nights.filter(n => n.name !== 'darks');
    const ready = nights.filter(n => n.saved === n.files).length;
    let badge = ['', ''], text, percent = null;
    if (b.running) {
        const p = b.progress;
        badge = ['En cours', 'badge-warning'];
        percent = p.bytes_total ? Math.floor(p.bytes_done * 100 / p.bytes_total) : 0;
        text = `${p.files_done} fichiers sur ${p.files_total}, ${go(p.bytes_done)} sur ${go(p.bytes_total)}. `
            + (p.auroras_left ? `Aurores d'abord : encore ${p.auroras_left}.` : 'Toutes les aurores sont déjà en sécurité.');
    } else if (b.mounted && b.result === 'ok' && !left) {
        badge = ['Vérifiée', 'badge-ok'];
        text = nights.length
            ? `${nights.length} nuit(s) copiée(s) et relue(s) sur le SSD. Vous pouvez vider la clé, puis retirer le SSD.`
            : 'Tout est sur le SSD, la clé est vide.';
    } else if (b.mounted && b.result === 'full') {
        badge = ['SSD plein', 'badge-danger'];
        text = 'Le SSD est plein : il reste ' + left + ' fichier(s) à copier. Rien n\'a été effacé.';
    } else if (b.mounted && b.result === 'error') {
        badge = ['À vérifier', 'badge-danger'];
        text = `${left || b.errors.length} fichier(s) non copié(s), toujours sur la clé : ${b.errors.slice(0, 2).join(' ; ')}`;
    } else if (b.mounted) {
        text = b.result === 'stopped' ? 'Copie arrêtée : elle reprendra où elle en était.' : 'SSD branché : la copie va démarrer.';
    } else if (offer) {
        text = 'Quel disque reçoit la copie des nuits ? À choisir une seule fois. Rien n\'y est effacé.';
    } else {
        text = 'Au logement, sur secteur, branchez votre SSD : les nuits y sont copiées et relues toutes seules, les plus belles aurores d\'abord.';
    }
    card.replaceChildren();
    const add = (parent, tag, cls, txt) => {
        const e = document.createElement(tag);
        if (cls) e.className = cls;
        if (txt) e.textContent = txt;
        parent.appendChild(e);
        return e;
    };
    const head = add(card, 'div', 'card-header');
    add(head, 'span', 'card-title', 'Copie sur le SSD');
    if (badge[0]) add(head, 'span', 'badge ' + badge[1], badge[0]);
    if (percent !== null) add(add(card, 'div', 'progress-bar'), 'div', 'progress-fill ok').style.width = percent + '%';
    add(card, 'p', 'muted small', text);
    if (b.mounted && /^ntfs/.test(b.filesystem || '')) {
        add(card, 'p', 'muted small', 'Ce SSD est en NTFS : votre PC le lit, un iPad ne le liste pas.');
    }
    const actions = add(card, 'div', 'row-actions wrap');
    const button = (label, cls, url, body, question, done) => {
        const el = add(actions, 'button', 'btn ' + cls, label);
        el.addEventListener('click', async () => {
            if (question && !confirm(question)) return;
            el.disabled = true;
            try {
                const res = await apiFetch(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body || {}) });
                const r = (res.headers.get('content-type') || '').includes('json') ? await res.json() : null;
                showToast(done(r), r && r.kept && r.kept.length ? 'error' : 'success');
            } catch (e) { showToast(e.message, 'error'); }
            aurionBackupCard(card, always);
        });
    };
    if (offer) {
        for (const d of b.disks) {
            const label = `${d.model || d.name} (${go(d.size_bytes)})`;
            button(label + (d.name === b.key_disk ? ', sert de clé' : ''), 'btn-outline', '/api/backup/disk', { device: d.name },
                `Copier les nuits sur ${label} ?\n\nRien n'y est effacé ni formaté. Aurion y crée un dossier « Aurion ».`,
                () => 'SSD reconnu : la copie démarre');
        }
    } else if (b.mounted && !b.running) {
        if (ready) {
            button(`Vider la clé (${ready} nuit${ready > 1 ? 's' : ''})`, 'btn-primary', '/api/backup/clear', { confirm: 'VIDER' },
                `Effacer de la clé ${ready} nuit(s) copiée(s) et vérifiée(s) sur le SSD ?\n\nLes photos restent sur le SSD.`,
                r => r.kept.length ? `Gardé sur la clé : ${r.kept[0]}` : 'Clé vidée, prête pour ce soir');
        }
        if (left || b.result !== 'ok') button('Copier maintenant', 'btn-outline', '/api/backup/start', null, null, () => 'Copie lancée');
    }
    if (b.mounted) button('Retirer le SSD', 'btn-outline', '/api/backup/eject', null, null, () => 'Vous pouvez débrancher le SSD');
}

// ─── Résultat d'une mise à jour ────────────────────────────
// Après une mise à jour, le téléphone se reconnecte au Wi-Fi Aurion : la
// première page ouverte affiche le résultat (validée ou retour arrière), avec
// le nombre d'avertissements et le lien vers le journal. Pendant les minutes
// d'essai, un bandeau l'annonce et la page vérifie toute seule.
let aurionUpdateTimer = null;
async function aurionUpdateResult() {
    let u;
    try { u = await (await fetch('/api/system/update/status')).json(); } catch (_) { return; }
    const last = (u && u.last) || {};
    const banner = document.getElementById('aurionUpdateBanner');
    if (last.outcome === 'essai') {
        if (!banner) {
            const b = document.createElement('div');
            b.id = 'aurionUpdateBanner';
            b.setAttribute('role', 'status');
            b.style.cssText = 'position:fixed;left:0;right:0;bottom:0;z-index:900;padding:0.6rem 1rem;'
                + 'background:var(--bg-card);border-top:1px solid var(--border);color:var(--text-primary);'
                + 'font-size:0.85rem;text-align:center;';
            b.textContent = `Mise à jour vers ${last.to || 'la nouvelle version'} installée : vérification en cours `
                + '(environ 3 minutes), le résultat s\'affichera ici.';
            document.body.appendChild(b);
        }
        if (!aurionUpdateTimer) aurionUpdateTimer = setInterval(aurionUpdateResult, 20000);
        return;
    }
    if (banner) banner.remove();
    if (aurionUpdateTimer) { clearInterval(aurionUpdateTimer); aurionUpdateTimer = null; }
    if ((last.outcome === 'validee' || last.outcome === 'echec') && !last.seen) aurionShowUpdateResult(u);
}

function aurionShowUpdateResult(u) {
    if (document.getElementById('aurionUpdateDialog')) return;
    const last = u.last || {};
    const ok = last.outcome === 'validee';
    const overlay = document.createElement('div');
    overlay.id = 'aurionUpdateDialog';
    overlay.setAttribute('role', 'dialog');
    overlay.setAttribute('aria-modal', 'true');
    overlay.style.cssText = 'position:fixed;inset:0;z-index:1000;display:flex;align-items:center;justify-content:center;'
        + 'padding:1rem;background:rgba(0,0,0,0.6);';
    const counts = [];
    if (u.warnings) counts.push(`${u.warnings} avertissement${u.warnings > 1 ? 's' : ''}`);
    if (u.errors) counts.push(`${u.errors} erreur${u.errors > 1 ? 's' : ''}`);
    const detail = counts.length ? `Journal : ${counts.join(', ')} (non bloquants si la mise à jour est validée).`
        : 'Journal : aucun avertissement ni erreur.';
    const title = ok ? `Mise à jour validée : ${aurionEscape(last.to || u.version || '')}`
        : 'Mise à jour non appliquée';
    const journal = last.log
        ? `<a class="btn btn-outline btn-block" style="margin-top:0.75rem;" href="/api/system/update/journal/${encodeURIComponent(last.log)}" target="_blank" rel="noopener">Voir le journal de mise à jour</a>`
        : '';
    overlay.innerHTML = `<div class="card" style="max-width:26rem;width:100%;margin:0;">
        <div class="card-title" style="margin-bottom:0.5rem;">${ok ? '✅' : '↩️'} ${title}</div>
        <p style="margin:0 0 0.5rem;">${aurionEscape(last.message || '')}</p>
        <p class="muted small" style="margin:0;">${detail}</p>
        ${journal}
        <p class="muted small" style="margin:0.5rem 0 0;">Tous les journaux : Diagnostics, rubrique « Journaux de mise à jour ».</p>
        <button type="button" class="btn btn-primary btn-block" style="margin-top:0.75rem;" id="aurionUpdateOk">OK</button>
    </div>`;
    document.body.appendChild(overlay);
    document.getElementById('aurionUpdateOk').addEventListener('click', async () => {
        overlay.remove();
        try { await fetch('/api/system/update/seen', { method: 'POST' }); } catch (_) { }
    });
}
document.addEventListener('DOMContentLoaded', aurionUpdateResult);

// Wi-Fi QR code made by the camera (core::wifi_qr, no internet needed) for
// the password just typed: the server never sends the stored one back.
// Fetched before the password is saved (the Aurion Wi-Fi restarts a few
// seconds later and this phone is cut off), shown only on demand.
async function aurionWifiQr(password, ssid) {
    const body = { password };
    if (ssid) body.ssid = ssid;
    const res = await apiFetch('/api/network/wifi-qr', {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
    });
    return URL.createObjectURL(await res.blob());
}

// Mot de passe unique, facile à recopier : 3 groupes de 4 caractères sans
// ceux qui se confondent (0/o, 1/l/i). 31 signes, 12 tirages : 59 bits.
function aurionNewPassword() {
    const signs = 'abcdefghjkmnpqrstuvwxyz23456789';
    const out = [];
    while (out.length < 12) {
        const b = crypto.getRandomValues(new Uint8Array(1))[0];
        if (b < 248) out.push(signs[b % 31]); // 248 = 8 x 31 : aucun signe favorisé
    }
    return [0, 4, 8].map(i => out.slice(i, i + 4).join('')).join('-');
}

// Étiquette à coller sur le boîtier : image faite par le téléphone (rien ne
// sort d'Aurion), à enregistrer puis à imprimer.
async function aurionLabelImage(qrUrl, net) {
    const img = new Image();
    img.src = qrUrl;
    await img.decode();
    const c = document.createElement('canvas');
    c.width = 1000;
    c.height = 460;
    const g = c.getContext('2d');
    g.fillStyle = '#fff';
    g.fillRect(0, 0, c.width, c.height);
    g.imageSmoothingEnabled = false;
    g.drawImage(img, 30, 30, 400, 400);
    g.fillStyle = '#000';
    const line = (text, y, font) => {
        let size = font;
        do { g.font = `${size >= 40 ? 'bold ' : ''}${size}px sans-serif`; size -= 2; } while (g.measureText(text).width > 520 && size > 14);
        g.fillText(text, 460, y);
    };
    line('Aurion', 90, 56);
    line('Wi-Fi : ' + net.ssid, 160, 34);
    line('Mot de passe :', 220, 28);
    line(net.password, 270, 40);
    line('Puis ouvrir :', 340, 28);
    line(location.origin, 385, 34);
    return new Promise((ok, ko) => c.toBlob(b => b ? ok(b) : ko(new Error('image impossible')), 'image/png'));
}

async function aurionSaveLabel(qrUrl, net) {
    try {
        const url = URL.createObjectURL(await aurionLabelImage(qrUrl, net));
        const a = document.createElement('a');
        a.href = url;
        a.download = 'etiquette-aurion.png';
        a.click();
        setTimeout(() => URL.revokeObjectURL(url), 60000);
    } catch (e) {
        showToast('Étiquette impossible : ' + e.message + '. Notez le mot de passe.', 'error');
    }
}

function aurionQrPanel(container, url, net) {
    if (!container || !url) return;
    container.innerHTML = (net ? '<p>Votre mot de passe : <b data-password style="font-size:1.15rem;"></b></p>' +
        '<button class="btn btn-primary btn-block" type="button" data-label style="margin-bottom:0.75rem;">Enregistrer l\'étiquette (image)</button>' +
        '<p class="muted small">À imprimer et à coller dans le boîtier : elle porte le QR code et le mot de passe.</p>' : '') +
        '<p class="muted small">Pour connecter un autre téléphone : il suffit de scanner ce code ' +
        'avec son appareil photo.</p>' +
        '<button class="btn btn-outline" type="button" data-qr-toggle>Afficher le QR code du Wi-Fi</button>' +
        '<div data-qr hidden style="margin-top:0.75rem;text-align:center;">' +
        '<img alt="QR code du Wi-Fi Aurion" style="width:100%;max-width:280px;background:#fff;padding:8px;border-radius:8px;">' +
        '<p class="muted small">Ce code contient le mot de passe : ne le montrez qu\'aux personnes de confiance.</p></div>';
    container.querySelector('img').src = url;
    if (net) {
        container.querySelector('[data-password]').textContent = net.password;
        container.querySelector('[data-label]').onclick = () => aurionSaveLabel(url, net);
    }
    const btn = container.querySelector('[data-qr-toggle]');
    const box = container.querySelector('[data-qr]');
    btn.onclick = () => {
        box.hidden = !box.hidden;
        btn.textContent = box.hidden ? 'Afficher le QR code du Wi-Fi' : 'Masquer le QR code';
    };
    container.hidden = false;
}
