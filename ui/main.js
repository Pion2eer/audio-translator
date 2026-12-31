import { call, onCore, android, T, setUiLanguage, applyLook, linesOf, Steady, write } from './common.js';
import { Orb, moodName } from './orb.js';

let S;            // the last snapshot, kept up to date by events
let page = 'live';
let langs = [];   // languages with their download state
let needs = null; // models missing while automatic download is off
const script = new Map(); // phrases on the live page

/** Words that differ between a computer and a phone. */
const SOUND = () => android ? T('Звук устройства', 'Device sound') : T('Звук компьютера', 'Computer sound');
const HERE = () => android ? T('на этом устройстве', 'on this device') : T('на этом компьютере', 'on this computer');

// ---- small helpers ----
const main = document.getElementById('main'), nav = document.getElementById('nav');
/** h('div.row', {onclick}, child, ...) */
function h(sel, props, ...kids) {
  const [tag, ...cls] = sel.split('.');
  const e = document.createElement(tag);
  if (cls.length) e.className = cls.join(' ');
  for (const [k, v] of Object.entries(props ?? {})) k in e ? (e[k] = v) : e.setAttribute(k, v);
  e.append(...kids.flat().filter(x => x != null && x !== false));
  return e;
}
const PATHS = {
  live: 'M2 5v6M5.5 3v10M9 6v4M12.5 2v12M16 6v4', subs: 'M2 3h14v10H7l-3 3v-3H2zM5 7h6M5 10h8',
  langs: 'M9 2v9M5.5 7.5L9 11l3.5-3.5M3 12v3h12v-3', hist: 'M9 5v4l3 2M2.5 9a6.5 6.5 0 1 0 2-4.7M2.5 2.5V5h2.6',
  set: 'M2 5h8M14 5h2M2 13h2M8 13h8M12 3v4M6 11v4', swap: 'M3 6h12l-3-3M15 12H3l3 3', play: 'M5 3l10 6-10 6z', stop: 'M4 4h10v10H4z', pause: 'M6 3v12M12 3v12', bin: 'M3 5h12M7 5V3h4v2M5 5l1 11h6l1-11', plus: 'M9 3v12M3 9h12',
};
function icon(name) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 18 18'); s.setAttribute('class', 'i'); s.setAttribute('aria-hidden', 'true');
  const p = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  p.setAttribute('d', PATHS[name]); s.append(p);
  return s;
}
const btn = (text, onclick, cls = '', ic) => h('button.b' + cls, { onclick, type: 'button' }, ic && icon(ic), text);
let toastTimer;
function toast(text) {
  const t = document.getElementById('toast');
  t.textContent = text; t.classList.add('on');
  clearTimeout(toastTimer); toastTimer = setTimeout(() => t.classList.remove('on'), 3500);
}
const fail = e => toast(T('Не получилось: ', 'That failed: ') + e);
const mb = n => n >= 1e9 ? `${(n / 1e9).toFixed(1)} ${T('ГБ', 'GB')}` : `${Math.round(n / 1e6)} ${T('МБ', 'MB')}`;
const langName = l => T(l.ru, l.en);
const nameOf = code => { const l = langs.find(x => x.code === code); return l ? langName(l) : code; };

// ---- settings: controls bound to a path such as "overlay.radius" ----
const get = path => path.split('.').reduce((o, k) => o[k], S.settings);
let patching = 0;
async function put(path, value) {
  const patch = path.split('.').reduceRight((v, k) => ({ [k]: v }), value);
  patching++;
  try { S.settings = await call('patch', patch); } catch (e) { fail(e); } finally { patching--; }
}
const row = (what, note, ...ctl) => h('div.row', null, h('div.what', null, what, note && h('small', null, note)), ...ctl);
/** Controls carry `sync`, called when the settings change elsewhere (tray, hotkey, profile). */
function sync(e, f) { e.dataset.sync = ''; e.sync = f; f(); return e; }
function toggle(path, label, note) {
  const c = h('input.sw', { type: 'checkbox', ariaLabel: label, onchange: () => put(path, c.checked) });
  return row(label, note, sync(c, () => { c.checked = get(path); }));
}
function seg(path, options, label) {
  const e = h('div.seg', { role: 'group', ariaLabel: label ?? '' }, options.map(([v, text]) => h('button', { type: 'button', value: v, onclick: () => put(path, typeof get(path) === 'boolean' ? v === 'true' : v) }, text)));
  return sync(e, () => { for (const b of e.children) b.ariaPressed = String(String(get(path)) === b.value); });
}
function range(path, label, min, max, unit = '', note) {
  const out = h('output');
  const show = v => { out.textContent = `${v}${unit}`; };
  const c = h('input', { type: 'range', min, max, ariaLabel: label, oninput: () => { show(c.value); put(path, +c.value); } });
  return row(label, note, sync(c, () => { if (document.activeElement !== c) c.value = get(path); show(get(path)); }), out);
}
function select(path, options, label) {
  const c = h('select', { ariaLabel: label, onchange: () => put(path, c.value) });
  return sync(c, () => { c.replaceChildren(...options()); c.value = get(path); if (c.selectedIndex < 0) { c.prepend(h('option', { value: get(path) }, get(path))); c.selectedIndex = 0; } });
}
function colour(path, label) {
  const c = h('input', { type: 'color', ariaLabel: label, oninput: () => put(path, c.value) });
  return sync(c, () => { c.value = get(path); });
}
function install() {
  S.updating = 0;
  updates();
  call('install_update').catch(e => { S.updating = null; updates(); fail(e); });
}
/** What there is to say about updates, wherever it is said. */
function updates() { refreshLive(); main.querySelector('#update')?.replaceWith(updateRow()); }
/** Looks for a new version and installs it, with the same button in the same place. */
let looked = null;
function updateRow() {
  const has = S.update, busy = S.updating != null;
  const e = has ? row(T(`Вышла версия ${has}`, `Version ${has} is out`), busy ? T(`Загружаю: ${S.updating}%`, `Downloading: ${S.updating}%`) : T('Программа обновится и откроется снова. Настройки и история останутся', 'The app updates and opens again. Settings and history stay'), !busy && btn(T('Обновить', 'Update'), install, '.main'))
    : row(T(`Установлена версия ${S.version}`, `Version ${S.version} is installed`), looked, btn(T('Проверить обновления', 'Check for updates'), async e => {
      const b = e.currentTarget;
      b.disabled = true;
      try { S.update = await call('check_update'); looked = T('Это последняя версия', 'This is the latest version'); } catch { looked = T('Не удалось проверить: сервер обновлений недоступен', 'Could not check: the update server is out of reach'); }
      updates();
    }));
  e.id = 'update';
  e.ariaLive = 'polite';
  return e;
}
function langSelect(path, label, spoken) {
  return select(path, () => {
    const fit = langs.filter(l => !spoken || l.speech).sort((a, b) => langName(a).localeCompare(langName(b)));
    const opt = l => h('option', { value: l.code }, l.native === langName(l) ? l.native : `${langName(l)} (${l.native})`);
    const here = fit.filter(l => l.state === 'ready' || l.state === 'partial' || l.state === 'update');
    return [spoken && h('option', { value: 'auto' }, T('Автоматически', 'Automatic')),
      here.length && h('optgroup', { label: T('Загружены', 'Downloaded') }, here.map(opt)),
      h('optgroup', { label: T('Все языки', 'All languages') }, fit.filter(l => !here.includes(l)).map(opt))].filter(Boolean);
  }, label);
}
function syncAll() { for (const e of main.querySelectorAll('[data-sync]')) e.sync(); }

// ---- pages ----
const PAGES = {
  live: () => T('Перевод', 'Translate'), subs: () => T('Субтитры', 'Subtitles'), langs: () => T('Языки', 'Languages'),
  hist: () => T('История', 'History'), set: () => T('Настройки', 'Settings'),
};
function go(p) { page = p; render(); main.scrollTop = 0; edit(); }
/** While its settings are open, the subtitle window stays in view, so it can be moved. */
let editing = false;
function edit() {
  const on = page === 'subs' && !document.hidden;
  if (on !== editing) call('overlay_edit', { on: (editing = on) }).catch(() => {});
}
document.addEventListener('visibilitychange', edit);
function render() {
  nav.replaceChildren(...Object.entries(PAGES).map(([k, name]) => h('button', { type: 'button', title: name(), ariaCurrent: k === page ? 'page' : 'false', onclick: () => go(k) }, icon(k), h('span', null, name()))),
    h('div.foot', null, `Audio Translator ${S.version}`));
  document.title = PAGES[page]();
  main.replaceChildren(...{ live: livePage, subs: subsPage, langs: langsPage, hist: histPage, set: setPage }[page]().filter(Boolean));
  refreshLive();
}

// a video muted in its own player gives Windows nothing to capture: say so instead of showing nothing
let lastSound = Date.now(), silent = false;
setInterval(() => {
  if (!S?.source.capturing) lastSound = Date.now();
  const now = Date.now() - lastSound > 12000;
  if (now !== silent) { silent = now; refreshLive(); }
}, 1000);
/** One canvas for all visits to the page: a browser gives out only so many WebGL contexts. */
const orbView = document.createElement('canvas'), orbWord = document.createElement('span'), orb = new Orb(orbView, 84);
orbView.ariaHidden = 'true';
orb.onmood = m => { orbWord.textContent = moodName(m); };
function livePage() {
  const s = S.settings;
  const devices = () => {
    const mic = get('audio.source') === 'mic', list = mic ? S.devices.mics : S.devices.outputs;
    return [h('option', { value: '' }, T('Устройство по умолчанию', 'Default device')), ...list.map(d => h('option', { value: d.id }, d.name))];
  };
  const device = h('div', { id: 'device' }, select(s.audio.source === 'mic' ? 'audio.mic_device' : 'audio.output_device', devices, T('Устройство', 'Device')));
  device.hidden = android && s.audio.source !== 'mic'; // Android gives the sound of all outputs at once
  return [
    h('div', { id: 'notes' }),
    h('div.route', null,
      h('label', null, T('Говорят на', 'Spoken'), langSelect('source_lang', T('Язык речи', 'Spoken language'), true)),
      h('button.b', { id: 'swap', type: 'button', title: T('Поменять языки местами', 'Swap the languages'), ariaLabel: T('Поменять языки местами', 'Swap the languages'), onclick: () => call('swap').catch(fail) }, icon('swap')),
      h('label', null, T('Переводить на', 'Translate into'), langSelect('target_lang', T('Язык перевода', 'Target language'), false))),
    h('div.line', null,
      seg('audio.source', [['system', SOUND()], ['mic', T('Микрофон', 'Microphone')]], T('Источник звука', 'Sound source')), device,
      !android && h('button.b', { id: 'mute', type: 'button', title: T('Вы не слышите компьютер, а субтитры продолжают идти', 'You don\'t hear the computer, the subtitles go on'), onclick: () => call('mute', { on: !S.muted }).catch(fail) })),
    h('div.live', null,
      h('div.orb', null, orb.works && orbView, orbWord),
      h('button.b.main', { id: 'go', type: 'button', onclick: () => call(S.running ? 'stop' : 'start').catch(fail) }),
      h('button.b', { id: 'pause', type: 'button', onclick: () => call('pause', { on: !S.paused }).catch(fail) }),
      h('div.lamps', null,
        h('div.lamp', { id: 'l-sound' }, h('span'), h('div.level', { ariaHidden: 'true' }, h('i', { id: 'level' }))),
        h('div.lamp', { id: 'l-rec' }, T('Распознавание', 'Recognition')), h('div.lamp', { id: 'l-tr' }, T('Перевод', 'Translation')))),
    h('div', { id: 'script', ariaLabel: T('Распознанные фразы', 'Recognized phrases') }),
    h('h2', null, T('Как переводить', 'How to translate')),
    h('div.rows', null,
      row(T('Когда показывать перевод', 'When to show the translation'), T('Быстрый режим дописывает перевод по ходу речи, точный ждёт конца фразы', 'Fast mode writes along as people speak, accurate mode waits for the end of the phrase'), seg('fast', [['true', T('Быстро', 'Fast')], ['false', T('Точно', 'Accurate')]])),
      showRow(), layoutRow(),
      toggle('two_way', T('Двусторонний перевод', 'Two-way conversation'), T('Речь на каждом из двух языков переводится на другой, у собеседников разный цвет. Нужно выбрать язык речи, с автоматическим определением не работает', 'Speech in either language is translated into the other, each side in its own colour. Needs a chosen spoken language, not automatic detection')),
      toggle('hide_target', T('Не показывать речь на языке перевода', 'Hide speech already in the target language'), T('Такие фразы сохраняются только в истории. В двустороннем переводе видны обе стороны', 'Such phrases go to the history only. A two-way conversation shows both sides')),
      toggle('speakers', T('Различать голоса цветом', 'A colour for each voice'), T('Каждый голос на плашке получает свой цвет, когда фраза закончена. Фразы короче 2 секунд остаются обычного цвета. Иногда ошибается. В первый раз загрузится модель, 27 МБ', 'Each voice gets its own colour in the subtitles once its phrase is over. Phrases under 2 seconds keep the usual colour. It makes mistakes at times. A 27 MB model is downloaded the first time')),
      toggle('speak', T('Озвучивать перевод', 'Read translations aloud'), S.voices.includes(s.target_lang.split('-')[0]) ? T('Голосом, установленным в системе', 'With a voice installed in the system') : android ? T('Для этого языка нет голоса, работающего без интернета. Его можно добавить в настройках Android, раздел «Синтез речи»', 'No offline voice for this language. Add one in Android settings, Text-to-speech') : T('Для этого языка в Windows нет голоса. Его можно добавить в Параметрах Windows, раздел «Время и язык»', 'Windows has no voice for this language. Add one in Windows Settings, Time & language')),
      toggle('overlay.visible', T('Показывать окно субтитров', 'Show the subtitle window'))),
  ];
}

/** Everything on the live page that changes by itself. */
function refreshLive() {
  if (page !== 'live') return;
  orbWord.textContent = moodName(orb.mood);
  const $ = id => document.getElementById(id);
  const src = S.source, run = S.running, bad = (run || android) && src.problem;
  $('go').replaceChildren(icon(run ? 'stop' : 'play'), run ? T('Остановить', 'Stop') : T('Начать перевод', 'Start translating'));
  $('pause').hidden = !run;
  $('pause').replaceChildren(icon(S.paused ? 'play' : 'pause'), S.paused ? T('Продолжить', 'Resume') : T('Пауза', 'Pause'));
  if ($('mute')) {
    $('mute').hidden = S.settings.audio.source === 'mic' && !S.muted;
    $('mute').textContent = S.muted ? T('Включить звук', 'Sound on') : T('Выключить звук', 'Sound off');
  }
  $('swap').disabled = S.settings.source_lang === 'auto' || !langs.find(l => l.code === S.settings.target_lang.split('-')[0])?.speech;
  const kind = (src.kind || S.settings.audio.source) === 'mic' ? T('Микрофон', 'Microphone') : SOUND();
  const lamp = (id, cls, text) => { $(id).className = 'lamp ' + cls; if (text) $(id).firstChild.textContent = text; };
  lamp('l-sound', bad ? 'bad' : src.capturing ? 'on' : '', src.capturing ? kind : T('Звук не записывается', 'Not listening'));
  $('l-sound').title = src.device || '';
  const busy = run && !S.paused;
  lamp('l-rec', !busy ? '' : S.state === 'loading' ? 'busy' : 'on');
  lamp('l-tr', busy && S.settings.show !== 'recognize' && S.state !== 'loading' ? 'on' : '');
  if (!src.capturing) $('level').style.width = 0;

  const notes = [], d = S.downloads, mic = src.kind === 'mic';
  if (S.update) notes.push(h('div.note', null, h('span', null, T(`Вышла версия ${S.update}`, `Version ${S.update} is out`), S.updating != null ? ` · ${S.updating}%` : ''), S.updating == null && btn(T('Обновить и перезапустить', 'Update and restart'), install, '.main')));
  if (d.error) notes.push(h('div.note.bad', null, h('span', null, { network: T('Модели не загрузились: нет связи с сервером. Проверьте интернет.', 'The models did not download: the server is out of reach. Check your internet connection.'), disk: T('Модели не сохранились: проверьте свободное место на диске.', 'The models could not be saved: check the free disk space.') }[d.error] ?? T('Загруженный файл повреждён.', 'The downloaded file is damaged.')), btn(T('Загрузить снова', 'Download again'), () => call('retry_downloads').catch(fail))));
  else if (d.queue.length) notes.push(downloadNote(d));
  if (S.overlay_denied && S.settings.overlay.visible) notes.push(h('div.note.warn', null, h('span', null, T('Чтобы субтитры были видны поверх других приложений, разрешите это в настройках Android.', 'To show subtitles over other apps, allow it in Android settings.')), btn(T('Разрешить', 'Allow'), () => call('allow_overlay'))));
  if (needs) notes.push(h('div.note.warn', null, h('span', null, needs.lang === 'auto' ? T('Для перевода нужно загрузить модели', 'Models have to be downloaded first') : T(`Нужны модели: ${nameOf(needs.lang)}`, `Models needed: ${nameOf(needs.lang)}`)), btn(T('Загрузить', 'Download'), () => { call('download_files', { files: needs.files }); needs = null; refreshLive(); })));
  if (bad) {
    const why = { no_device: mic ? T('Микрофон не найден. Подключите его или выберите другой источник.', 'No microphone found. Connect one or choose another source.') : T('Устройство вывода звука не найдено.', 'No sound output found.'), blocked: T('Приложение, которое сейчас звучит, запрещает захват своего звука. Можно слушать его через микрофон, если звук идёт из динамика.', 'The app that is playing forbids capturing its sound. The microphone can hear it if it plays through the speaker.'), ended: T('Захват звука остановлен системой. Нажмите «Начать перевод» ещё раз.', 'The system ended the sound capture. Press Start translating again.'), denied: android ? mic ? T('Нет доступа к микрофону. Разрешите его в настройках приложения.', 'No access to the microphone. Allow it in the app settings.') : T('Без разрешения на запись звук устройства недоступен.', 'Without the permission to record, device sound is not available.') : T('Windows не даёт доступ к микрофону. Разрешите его в Параметрах, раздел «Конфиденциальность и защита».', 'Windows blocks the microphone. Allow it in Settings, Privacy & security.'), busy: T('Устройство занято другой программой.', 'Another program has the device to itself.') }[src.problem] ?? T('Не удаётся получить звук.', 'The sound can\'t be captured.');
    notes.push(h('div.note.bad', null, h('span', null, why), !mic && btn(T('Слушать через микрофон', 'Listen with the microphone'), async () => { await put('audio.source', 'mic'); if (android && !S.running) call('start').catch(fail); })));
  }
  if (S.muted && !mic) notes.push(h('div.note', null, h('span', null, T('Звук компьютера выключен, субтитры продолжают идти. В самом видео звук должен быть включён.', 'The computer\'s sound is off, the subtitles go on. Keep the sound on in the video itself.'))));
  else if (silent && src.capturing && !mic) notes.push(h('div.note', null, h('span', null, android ? T('Звука нет. Если он выключен в самом видео, включите его.', 'Nothing is playing. If the video itself is muted, turn its sound on.') : T('Звука нет. Если он выключен в самом видео, включите его там, а здесь нажмите «Выключить звук»: субтитры пойдут в тишине.', 'Nothing is playing. If the video itself is muted, turn its sound on there and press Sound off here: the subtitles will go on in silence.'))));
  if (S.settings.two_way && S.settings.source_lang === 'auto') notes.push(h('div.note.warn', null, h('span', null, T('Двусторонний перевод включён, но не работает с автоматическим определением. Выберите в поле «Говорят на» язык собеседника.', 'Two-way conversation is on but does not work with automatic detection. Choose the other person\'s language under Spoken.'))));
  if (run && !S.settings.overlay.visible) notes.push(h('div.note', null, h('span', null, T('Окно субтитров скрыто.', 'The subtitle window is hidden.')), btn(T('Показать субтитры', 'Show subtitles'), () => put('overlay.visible', true))));
  if (src.fallback) notes.push(h('div.note.warn', null, h('span', null, T('Захватить звук не удалось, поэтому слушаю через микрофон. В наушниках это не сработает: микрофон должен слышать динамики.', 'The sound can\'t be captured, so the microphone listens instead. This won\'t work with headphones: the microphone has to hear the speakers.'))));
  $('notes').replaceChildren(...notes);
  drawScript();
}
function downloadNote(d) {
  const state = d.waiting_wifi ? T('Загрузка ждёт сети без оплаты трафика', 'Waiting for an unmetered network') : d.paused ? T('Загрузка приостановлена', 'Download paused') : T('Загружаются модели', 'Downloading models');
  return h('div.note', null, h('span', null, `${state}: ${mb(d.done_bytes)} ${T('из', 'of')} ${mb(d.total_bytes)}`, h('progress', { max: d.total_bytes || 1, value: d.done_bytes })),
    btn(d.paused ? T('Продолжить', 'Resume') : T('Пауза', 'Pause'), () => call('pause_downloads', { on: !d.paused })), btn(T('Отменить', 'Cancel'), () => call('cancel_downloads')));
}
function phrase(c, side, show = 'both') {
  const lines = linesOf(c, show);
  const [o, t] = lines.length > 1 ? [lines[0][0], lines[1][0]] : show === 'both' && lines[0] && !lines[0][1] ? [lines[0][0], ''] : [null, lines[0]?.[0] ?? ''];
  return h('article' + (c.done === false ? '.open' : '') + (show === 'both' && o && S.settings.overlay.layout === 'columns' ? '.cols' : '') + (c.other ? '.other' : ''), null, h('p.t', { dir: 'auto' }, t), o && h('p.o', { dir: 'auto' }, o), side);
}
let follow = true;
function drawScript() {
  const box = document.getElementById('script');
  if (!box) return;
  if (!script.size) {
    return box.replaceChildren(h('p.empty', null, S.running
      ? S.settings.audio.source === 'mic' ? T('Говорите, фразы появятся здесь.', 'Speak, and the phrases will appear here.') : T('Включите видео, фильм или звонок, фразы появятся здесь.', 'Play a video, a film or a call, and the phrases will appear here.')
      : T(`Выберите языки и нажмите «Начать перевод». Звук обрабатывается только ${HERE()}.`, `Choose the languages and press Start translating. Sound is processed ${HERE()} only.`)));
  }
  // the newest phrase is at the bottom and nothing above it moves; scrolled up by hand, the list stays where it is
  if (!box.onscroll) {
    let top = 0;
    follow = true;
    box.onscroll = () => { follow = box.scrollHeight - box.scrollTop - box.clientHeight < 30 || (follow && box.scrollTop >= top); top = box.scrollTop; };
  }
  const look = `${S.settings.show} ${S.settings.overlay.layout}`;
  if (box.dataset.look !== look || box.querySelector('.empty')) { box.replaceChildren(); box.dataset.look = look; }
  const old = new Map([...box.children].map(e => [e.dataset.id, e]));
  for (const [id, c] of script) {
    const text = { ...c, text: c.o.text, translation: c.t.text }, key = JSON.stringify([c.done, text.text, text.translation]);
    const was = old.get(String(id));
    old.delete(String(id));
    if (was?.dataset.key === key) continue;
    const e = phrase(text, h('aside', null, `${c.src} → ${c.tgt}`), S.settings.show);
    e.dataset.id = id; e.dataset.key = key;
    if (was) {
      // the old words stay as they are, the new ones fade in
      for (const p of e.querySelectorAll('p')) { const q = was.querySelector(p.className === 't' ? '.t' : '.o'), text = p.textContent; if (q) { p.textContent = q.textContent; write(p, text); } }
      was.replaceWith(e);
    } else box.append(e);
  }
  for (const e of old.values()) e.remove();
  if (follow) box.scrollTo({ top: box.scrollHeight, behavior: 'smooth' });
}

const showRow = () => row(T('Что показывать', 'What to show'), null, seg('show', [['translate', T('Только перевод', 'Translation only')], ['both', T('Оригинал и перевод', 'Both')], ['recognize', T('Только оригинал', 'Original only')]]));
const layoutRow = () => row(T('Где показывать оригинал', 'Where the original goes'), null, seg('overlay.layout', [['stacked', T('Над переводом', 'Above')], ['columns', T('Слева, в два столбца', 'Left, in two columns')]]));
const SAMPLE = () => ({ src: 'en', tgt: 'ru', done: true, text: 'We should leave before the storm starts.', translation: 'Нам лучше уехать до начала бури.' });
function subsPage() {
  const box = h('div.box.captions');
  const draw = () => {
    applyLook(box, S.settings.overlay);
    box.replaceChildren(h('div.phrase' + (S.settings.show === 'both' && S.settings.overlay.layout === 'columns' ? '.pair' : ''), null, linesOf(SAMPLE(), S.settings.show).map(([x, t]) => h('p.' + (t ? 't' : 'o'), null, x))));
  };
  const fonts = () => (android ? ['sans-serif', 'sans-serif-condensed', 'sans-serif-medium', 'serif', 'monospace', 'casual', 'cursive'] : ['Segoe UI', 'Arial', 'Verdana', 'Tahoma', 'Calibri', 'Trebuchet MS', 'Georgia', 'Times New Roman', 'Cambria', 'Consolas', 'Comic Sans MS']).map(f => h('option', null, f));
  const style = (k, title) => h('div', null, h('h2', null, title), h('div.rows', null,
    row(T('Шрифт', 'Font'), null, select(`overlay.${k}.font`, fonts, T('Шрифт', 'Font'))),
    range(`overlay.${k}.size`, T('Размер', 'Size'), 10, 72),
    row(T('Цвет', 'Colour'), null, colour(`overlay.${k}.color`, T('Цвет', 'Colour'))),
    range(`overlay.${k}.opacity`, T('Непрозрачность текста', 'Text opacity'), 10, 100, '%'),
    toggle(`overlay.${k}.bold`, T('Жирный', 'Bold')),
    range(`overlay.${k}.outline`, T('Обводка', 'Outline'), 0, 8),
    row(T('Цвет обводки', 'Outline colour'), null, colour(`overlay.${k}.outline_color`, T('Цвет обводки', 'Outline colour'))),
    toggle(`overlay.${k}.shadow`, T('Тень', 'Shadow'))));
  return [
    h('h1', null, PAGES.subs()),
    h('div', { id: 'preview' }, sync(box, draw)),
    h('div.line', null, h('span', null, T('Готовые виды:', 'Presets:')), ...S.profiles.map(p => btn(profileName(p), () => call('apply_profile', { name: p }).catch(fail)))),
    h('h2', null, T('Окно', 'Window')),
    h('div.rows', null,
      toggle('overlay.visible', T('Показывать окно', 'Show the window')),
      showRow(), layoutRow(),
      toggle('overlay.orb', T('Показывать сферу', 'Show the sphere'), T('Каждая частота звука двигает своё место: низкие внизу, высокие вверху. Бирюзовая: слушает, розово-фиолетовая: переводит, янтарная: пауза, красная: нет звука, серая: выключено. ' + (android ? 'За неё можно перетащить окно, касание ставит перевод на паузу, удержание начинает диктовку' : 'За неё можно перетащить окно, щелчок включает и выключает перевод, удержание начинает диктовку'), 'Every frequency moves its own place: low ones below, high ones above. Teal: listening, pink and violet: translating, amber: paused, red: no sound, grey: off. ' + (android ? 'Drag the window by it; a tap pauses the translation, holding it dictates' : 'Drag the window by it; a click starts and stops the translation, holding it dictates'))),
      range('overlay.orb_size', T('Размер сферы', 'Size of the sphere'), 24, 160),
      row(T('Цвет второго собеседника', 'Colour of the other speaker'), T('Для двустороннего перевода: тот, кто говорит на языке перевода', 'Two-way conversation: the one who speaks the target language'), colour('overlay.other_color', T('Цвет второго собеседника', 'Colour of the other speaker'))),
      row(T('Цвет фона', 'Background'), null, colour('overlay.background', T('Цвет фона', 'Background'))),
      range('overlay.background_opacity', T('Непрозрачность фона', 'Background opacity'), 0, 100, '%'),
      range('overlay.radius', T('Скругление углов', 'Corner radius'), 0, 40),
      row(T('Выравнивание', 'Alignment'), null, seg('overlay.align', [['left', T('Слева', 'Left')], ['center', T('По центру', 'Centre')], ['right', T('Справа', 'Right')]])),
      row(T('Положение и размер', 'Position and size'), android ? T('Перетащите окно пальцем, потяните за правый нижний угол, чтобы изменить размер. Для книжной и альбомной ориентации положение своё', 'Drag the window with a finger, pull its lower right corner to resize it. Portrait and landscape have their own positions') : T('Перетащите окно мышью, потяните за край, чтобы изменить размер. Работает на любом мониторе', 'Drag the window with the mouse, pull an edge to resize it. Works on any monitor'), btn(T('Вернуть вниз по центру', 'Back to the bottom centre'), () => call('overlay_center'))),
      toggle('overlay.locked', T('Закрепить положение', 'Lock the position')),
      toggle('overlay.click_through', android ? T('Пропускать касания сквозь окно', 'Let touches through') : T('Пропускать клики сквозь окно', 'Let clicks through'), android ? T('Вернуть управление можно здесь или кнопкой в уведомлении. Android делает такое окно чуть прозрачнее', 'Undo it here or with the button in the notification. Android makes such a window slightly transparent') : T(`Вернуть управление можно здесь, в меню у часов или клавишами ${S.settings.hotkeys.lock}`, `Undo it here, in the menu by the clock or with ${S.settings.hotkeys.lock}`))),
    h('h2', null, T('Фразы', 'Phrases')),
    h('div.rows', null,
      range('overlay.max_lines', T('Строк на экране, не больше', 'Lines on screen, at most'), 1, 12),
      range('overlay.hold_seconds', T('Сколько держать фразу', 'How long a phrase stays'), 0, 60, T(' с', ' s'), T('Потом она постепенно становится прозрачной за такое же время. 0: не убирать', 'Then it slowly turns transparent, taking as long again. 0: keep it')),
      toggle('overlay.auto_scroll', T('Прокручивать к новым фразам', 'Scroll to new phrases')),
      toggle('overlay.auto_hide', T('Прятать окно, когда никто не говорит', 'Hide the window when nobody speaks'), T('После 10 секунд тишины подложка сворачивается в сферу, а с началом перевода разворачивается', 'After 10 seconds of silence the background folds into the sphere and unfolds when translation starts'))),
    h('div.two', null, style('translation', T('Текст перевода', 'Translation text')), style('original', T('Текст оригинала', 'Original text'))),
  ];
}
const profileName = p => ({ films: T('Фильмы', 'Films'), games: T('Игры', 'Games'), talk: T('Общение', 'Conversation') }[p] ?? p);

let langQuery = '', langFilter = 'all';
function langsPage() {
  const list = h('div.rows', { id: 'langs' });
  const q = h('input', { type: 'search', placeholder: T('Найти язык', 'Find a language'), value: langQuery, ariaLabel: T('Найти язык', 'Find a language'), oninput: () => { langQuery = q.value; drawLangs(); } });
  const f = h('div.seg', null, [['all', T('Все', 'All')], ['here', T('Загруженные', 'Downloaded')]].map(([v, text]) => h('button', { type: 'button', ariaPressed: String(v === langFilter), onclick: e => { langFilter = v; for (const b of f.children) b.ariaPressed = String(b === e.currentTarget); drawLangs(); } }, text)));
  setTimeout(drawLangs);
  return [
    h('h1', null, PAGES.langs()),
    h('div', { id: 'dl' }),
    h('p.soft', null, T('Нужные модели загружаются сами, когда вы выбираете язык. Здесь их можно загрузить заранее, чтобы работать без интернета.', 'The models you need download by themselves when you choose a language. Download them here in advance to work offline.')),
    h('div.line', null, q, f, h('span.soft', { id: 'disk' })),
    h('div', { style: 'height:12px' }), list,
    h('h2', null, T('Загрузка и хранение', 'Downloads and storage')),
    h('div.rows', null,
      toggle('auto_download', T('Загружать модели автоматически', 'Download models automatically')),
      toggle('unmetered_only', android ? T('Загружать только по Wi-Fi', 'Download over Wi-Fi only') : T('Не загружать через лимитное подключение', 'Not over metered connections'), android ? T('И по другим сетям без оплаты трафика', 'And over other unmetered networks') : T('Подключение считается лимитным, если так указано в Windows', 'As set for the connection in Windows')),
      row(T('Проверить файлы', 'Check the files'), T('Находит повреждённые модели и удаляет их', 'Finds damaged models and removes them'), btn(T('Проверить', 'Check'), async e => {
        const b = e.currentTarget; b.disabled = true; b.textContent = T('Проверяю…', 'Checking…');
        try { const bad = await call('verify_models'); toast(bad.length ? T(`Повреждено и удалено файлов: ${bad.length}`, `Damaged files removed: ${bad.length}`) : T('Все модели в порядке', 'All models are fine')); } catch (x) { fail(x); }
        b.disabled = false; b.textContent = T('Проверить', 'Check');
      }))),
  ];
}
async function reloadLangs() {
  const r = await call('languages');
  langs = r.languages; S.disk = r.disk;
  if (page === 'langs') drawLangs();
  if (page === 'live') { syncAll(); refreshLive(); }
}
function drawLangs() {
  const box = document.getElementById('langs');
  if (!box) return;
  const d = S.downloads;
  document.getElementById('dl').replaceChildren(...(d.queue.length ? [downloadNote(d)] : []));
  document.getElementById('disk').textContent = T(`Занято на диске: ${mb(S.disk)}`, `On disk: ${mb(S.disk)}`);
  const q = langQuery.trim().toLowerCase();
  const show = langs.filter(l => l.code === l.base && (langFilter === 'all' || l.state !== 'none') && (!q || `${l.ru} ${l.en} ${l.native} ${l.code}`.toLowerCase().includes(q)))
    .sort((a, b) => (a.state === 'none') - (b.state === 'none') || langName(a).localeCompare(langName(b)));
  box.replaceChildren(...show.map(l => {
    const acts = [];
    if (l.state === 'loading') acts.push(h('progress', { max: l.size, value: l.done }));
    if (l.state === 'none' || l.state === 'partial' || l.state === 'update') acts.push(btn(l.state === 'update' ? T('Обновить', 'Update') : l.state === 'partial' ? T('Догрузить', 'Complete') : T('Загрузить', 'Download'), () => call('download_language', { code: l.code })));
    if (l.state !== 'none' && l.state !== 'loading') acts.push(h('button.b.quiet', { type: 'button', title: T('Удалить', 'Remove'), ariaLabel: `${T('Удалить', 'Remove')}: ${langName(l)}`, onclick: () => call('remove_language', { code: l.code }).then(reloadLangs) }, icon('bin')));
    const tag = { ready: T('загружен', 'downloaded'), partial: T('загружен частично', 'partly downloaded'), update: T('есть обновление', 'update available') }[l.state] ?? mb(l.size);
    return h('div.row.lang', null, h('div.what', null, h('b', null, langName(l)), l.native !== langName(l) ? ` ${l.native}` : '', !l.speech && h('small', null, T('Только перевод, без распознавания речи', 'Translation only, no speech recognition'))), h('span.tag' + (l.state === 'ready' ? '.ok' : ''), null, tag), ...acts);
  }), ...(show.length ? [] : [h('p.empty', null, q ? T('Такого языка нет в списке.', 'No such language in the list.') : T('Пока не загружен ни один язык.', 'No language is downloaded yet.'))]));
}

let histQuery = '';
function histPage() {
  const list = h('div.hist');
  const load = async () => {
    const v = await call('history', { query: histQuery });
    list.replaceChildren(...v.map(e => phrase({ ...e, done: true }, h('aside', null, new Date(e.at).toLocaleString(T('ru', 'en'), { dateStyle: 'short', timeStyle: 'short' }), h('br'), btn(T('Копировать', 'Copy'), () => call('copy', { text: [e.text, e.translation].filter(Boolean).join('\n') }).then(() => toast(T('Скопировано', 'Copied'))), '.quiet')))),
      ...(v.length ? [] : [h('p.empty', null, histQuery ? T('Ничего не найдено.', 'Nothing found.') : S.settings.history ? T('Здесь появятся фразы после первого перевода.', 'Phrases will appear here after the first translation.') : T('История выключена.', 'History is off.'))]));
  };
  let wait;
  const q = h('input', { type: 'search', placeholder: T('Искать в тексте и переводе', 'Search text and translation'), value: histQuery, ariaLabel: T('Поиск по истории', 'Search the history'), oninput: () => { histQuery = q.value; clearTimeout(wait); wait = setTimeout(load, 200); } });
  const what = h('select', { ariaLabel: T('Что сохранять в файл', 'What to export') }, h('option', { value: 'both' }, T('оригинал и перевод', 'original and translation')), h('option', { value: 'translation' }, T('только перевод', 'translation only')), h('option', { value: 'original' }, T('только оригинал', 'original only')));
  const exp = format => call('export', { format, what: what.value }).then(ok => ok && toast(T('Файл сохранён', 'File saved'))).catch(fail);
  load();
  return [
    h('h1', null, PAGES.hist()),
    h('div.line', null, q, h('span.soft', null, T('Сохранить', 'Export')), what, btn('TXT', () => exp('txt')), btn('SRT', () => exp('srt'))),
    h('div', { style: 'height:8px' }), list,
    h('h2', null, T('Хранение', 'Storage')),
    h('div.rows', null, toggle('history', T('Сохранять историю', 'Keep a history'), T(`Только текст и только ${HERE()}. Звук не сохраняется никогда`, `Text only, ${HERE()} only. Sound is never stored`)),
      row(T('Удалить всю историю', 'Delete all history'), null, confirmBtn(T('Удалить', 'Delete'), T('Точно удалить?', 'Really delete?'), () => call('clear_history').then(load)))),
  ];
}
/** A button that asks once more by itself instead of opening a dialog. */
function confirmBtn(text, sure, act) {
  let armed;
  const b = btn(text, () => {
    if (!armed) { b.textContent = sure; armed = setTimeout(() => { armed = null; b.textContent = text; }, 4000); return; }
    clearTimeout(armed); armed = null; b.textContent = text; act().catch(fail);
  }, '.danger');
  return b;
}

function setPage() {
  const keyNames = { toggle: T('Начать или остановить', 'Start or stop'), pause: T('Пауза', 'Pause'), overlay: T('Показать или скрыть субтитры', 'Show or hide subtitles'), source: T('Сменить источник звука', 'Switch the sound source'), swap: T('Поменять языки местами', 'Swap the languages'), lock: T('Закрепить окно и пропускать клики', 'Lock the window and let clicks through') };
  const key = k => {
    const b = h('button.b.key', { type: 'button', onclick: () => { b.classList.add('wait'); b.textContent = T('Нажмите клавиши…', 'Press the keys…'); }, onblur: () => { b.classList.remove('wait'); b.sync(); } });
    b.addEventListener('keydown', async e => {
      if (!b.classList.contains('wait')) return;
      e.preventDefault(); e.stopPropagation();
      if (['Control', 'Alt', 'Shift', 'Meta'].includes(e.key)) return;
      const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Super'].filter(Boolean);
      const clear = e.key === 'Backspace' || e.key === 'Delete', main = e.code.replace(/^(Key|Digit)/, '');
      if (e.key !== 'Escape') {
        if (!clear && !mods.length && !/^F\d+$/.test(main)) return toast(T('Добавьте Ctrl, Alt или Shift', 'Add Ctrl, Alt or Shift'));
        await put('hotkeys.' + k, clear ? '' : [...mods, main].join('+'));
      }
      b.blur();
    });
    return row(keyNames[k], null, sync(b, () => { if (b.classList.contains('wait')) return; b.textContent = get('hotkeys.' + k) || T('не назначено', 'none'); const bad = S.bad_hotkeys.includes(k); b.classList.toggle('bad', bad); b.title = bad ? T('Сочетание занято другой программой', 'Another program uses this shortcut') : ''; }));
  };
  const dict = h('div.rows');
  const drawDict = () => {
    const terms = structuredClone(S.settings.dictionary);
    const save = () => put('dictionary', terms.filter(t => t.text.trim()));
    dict.replaceChildren(...terms.map((t, i) => h('div.dict', null,
      h('input', { type: 'text', value: t.text, placeholder: T('Как звучит в речи', 'As it is said'), ariaLabel: T('Слово', 'Term'), onchange: e => { t.text = e.target.value; save(); } }),
      h('input', { type: 'text', value: t.translation, placeholder: T('Перевод (пусто: не переводить)', 'Translation (empty: keep as is)'), ariaLabel: T('Перевод', 'Translation'), onchange: e => { t.translation = e.target.value; save(); } }),
      h('button.b.quiet', { type: 'button', title: T('Удалить', 'Remove'), ariaLabel: T('Удалить', 'Remove'), onclick: async () => { terms.splice(i, 1); await save(); drawDict(); } }, icon('bin')))),
      h('div.row', null, btn(T('Добавить слово', 'Add a term'), () => { S.settings.dictionary.push({ text: '', translation: '' }); drawDict(); dict.querySelector('.dict:last-of-type input')?.focus(); }, '', 'plus')));
  };
  drawDict();
  const name = h('input', { type: 'text', placeholder: T('Название профиля', 'Profile name'), maxLength: 60, ariaLabel: T('Название профиля', 'Profile name') });
  const auto = h('div.rows');
  const drawAuto = () => {
    const chosen = S.settings.auto_langs;
    const add = h('select', { ariaLabel: T('Добавить язык', 'Add a language'), onchange: async () => { await put('auto_langs', [...chosen, add.value]); drawAuto(); } }, h('option', { value: '' }, T('Добавить язык…', 'Add a language…')), langs.filter(l => l.speech && !chosen.includes(l.code)).sort((a, b) => langName(a).localeCompare(langName(b))).map(l => h('option', { value: l.code }, langName(l))));
    auto.replaceChildren(row(T('Выбирать только из этих языков', 'Choose only among these languages'), chosen.length ? T('Чем короче список, тем реже ошибки', 'The shorter the list, the fewer mistakes') : T('Сейчас из всех. Если вы знаете, на каких языках будут говорить, укажите их, ошибок станет меньше', 'All of them now. If you know what will be spoken, list it to avoid mistakes'), ...chosen.map(c => btn(`${nameOf(c)} ×`, async () => { await put('auto_langs', chosen.filter(x => x !== c)); drawAuto(); })), add));
  };
  drawAuto();
  return [
    h('h1', null, PAGES.set()),
    h('div.rows', null,
      row(T('Язык интерфейса', 'Interface language'), null, seg('ui_language', [['system', T('Как в системе', 'System')], ['ru', 'Русский'], ['en', 'English']])),
      row(T('Тема', 'Theme'), null, seg('theme', [['system', T('Как в системе', 'System')], ['light', T('Светлая', 'Light')], ['dark', T('Тёмная', 'Dark')]])),
      toggle('autostart', android ? T('Напоминать после включения', 'Remind after switching on') : T('Запускать вместе с Windows', 'Start with Windows'), android ? T('Android не разрешает слушать сразу после включения, поэтому появится уведомление: одно нажатие, и перевод начнётся', 'Android does not allow listening right after switching on, so a notification appears: one tap starts the translation') : T('Приложение откроется свёрнутым, значок будет у часов', 'The app starts hidden, with its icon by the clock')),
      toggle('listen_on_start', T('Сразу начинать перевод', 'Start translating right away'))),
    h('h2', null, T('Распознавание и перевод', 'Recognition and translation')),
    h('div.rows', null,
      range('sensitivity', T('Чувствительность к речи', 'Sensitivity to speech'), 0, 100, '%', T('Выше: слышит тихую речь. Ниже: меньше реагирует на шум и музыку', 'Higher: hears quiet speech. Lower: reacts less to noise and music')),
      range('context_phrases', T('Учитывать предыдущих фраз', 'Earlier phrases to consider'), 0, 4, '', T('Помогает верно перевести «он», «она» и многозначные слова. 0: выключить', 'Helps with words like "it" and with ambiguous ones. 0: off')),
      row(T('Нагрузка на устройство', 'Load on the device'), T('Экономный режим бережёт батарею и не мешает играм', 'Economy spares the battery and leaves room for games'), seg('performance', [['eco', T('Экономно', 'Economy')], ['balanced', T('Обычно', 'Balanced')], ['max', T('Точнее', 'Best')]])),
      range('unload_minutes', T('Освобождать память после тишины', 'Free memory after silence'), 0, 60, T(' мин', ' min'), T('0: держать модели в памяти всегда', '0: always keep the models in memory')),
      toggle('audio.fallback_to_mic', T('Самому переходить на микрофон', 'Switch to the microphone by itself'), T('Если захватить звук не удаётся. С наушниками не поможет: микрофон должен слышать динамики', 'If the sound can\'t be captured. No help with headphones: the microphone has to hear the speakers'))),
    h('h2', null, T('Автоматическое определение языка', 'Automatic language detection')), auto,
    h('h2', null, T('Словарь', 'Dictionary')), h('p.soft', null, T('Имена, термины и названия: их проще расслышать, и они переводятся так, как вы укажете. Слово подставляется как есть, без склонения.', 'Names and terms: easier to recognize, and translated the way you say. The word is put in as it is, without endings.')), dict,
    h('h2', null, T('Диктовка', 'Dictation')),
    h('p.soft', null, android ? T('Пока идёт перевод или пауза, удерживайте сферу и говорите. Когда отпустите, сказанное появится в поле, где стоит курсор, в любом приложении. Без перевода.', 'While translating or paused, hold the sphere and speak. When you let go, the words appear in the field you are typing in, in any app. Not translated.') : T('Удерживайте сферу левой кнопкой мыши и говорите. Когда отпустите, сказанное появится там, где стоит курсор, в любой программе. Без перевода.', 'Hold the sphere with the left mouse button and speak. When you let go, the words appear where the cursor is, in any program. Not translated.')),
    h('div.rows', null,
      row(T('Язык диктовки', 'Dictation language'), null, select('dictation_lang', () => [h('option', { value: '' }, T(`Как язык перевода (${nameOf(S.settings.target_lang)})`, `Same as the translation (${nameOf(S.settings.target_lang)})`)), ...langs.filter(l => l.speech).sort((a, b) => langName(a).localeCompare(langName(b))).map(l => h('option', { value: l.code }, langName(l)))], T('Язык диктовки', 'Dictation language'))),
      android && row(T('Вставлять текст в другие приложения', 'Type into other apps'), S.can_type ? T('Разрешено', 'Allowed') : T('Откройте настройки, найдите Audio Translator в списке служб или установленных приложений и включите. Если переключатель серый: «О приложении», меню с тремя точками, «Разрешить ограниченные настройки». Без разрешения текст просто копируется', 'Open the settings, find Audio Translator among the services or installed apps and turn it on. If the switch is grey: App info, the three dots, Allow restricted settings. Without this the text is only copied'), !S.can_type && btn(T('Открыть настройки', 'Open settings'), () => call('allow_typing').catch(fail)), !S.can_type && btn(T('О приложении', 'App info'), () => call('app_info').catch(fail)))),
    h('h2', null, T('Озвучивание', 'Reading aloud')),
    h('div.rows', null, toggle('speak', T('Озвучивать перевод', 'Read translations aloud'), T('Собственный голос приложение не распознаёт повторно', 'The app does not recognize its own voice')), row(T('Скорость', 'Speed'), null, select('speak_rate', () => [0.75, 1, 1.25, 1.5, 1.75].map(v => h('option', { value: v }, `×${v}`)), T('Скорость', 'Speed')))),
    h('h2', null, T('Профили', 'Profiles')),
    h('div.rows', null, ...S.profiles.map(p => row(profileName(p), null, btn(T('Применить', 'Apply'), () => call('apply_profile', { name: p }).then(() => toast(T('Профиль применён', 'Profile applied'))).catch(fail)), h('button.b.quiet', { type: 'button', title: T('Удалить', 'Remove'), ariaLabel: `${T('Удалить', 'Remove')}: ${profileName(p)}`, onclick: async () => { await call('delete_profile', { name: p }); S.profiles = S.profiles.filter(x => x !== p); render(); } }, icon('bin')))),
      h('div.row', null, h('div.what', null, name), btn(T('Сохранить текущие настройки', 'Save the current settings'), async () => { const n = name.value.trim(); if (!n) return name.focus(); await call('save_profile', { name: n }); S.profiles = [...new Set([...S.profiles, n])].sort(); render(); toast(T('Профиль сохранён', 'Profile saved')); }))),
    !android && h('h2', null, T('Горячие клавиши', 'Shortcuts')), !android && h('p.soft', null, T('Работают в любой программе. Нажмите на сочетание, чтобы изменить его, Backspace уберёт.', 'They work in every program. Click a shortcut to change it, Backspace removes it.')),
    !android && h('div.rows', null, Object.keys(keyNames).map(key)),
    h('h2', null, T('Обновления и помощь', 'Updates and help')),
    h('div.rows', null,
      toggle('check_updates', T('Проверять обновления автоматически', 'Check for updates automatically'), T('Раз в несколько часов. Обновления берутся с GitHub', 'Every few hours. Updates come from GitHub')),
      updateRow(),
      row(T('Журнал работы', 'Log files'), T('События и ошибки без текста разговоров. Пригодится, если что-то сломалось', 'Events and errors, without what was said. Useful when something breaks'), !android && btn(T('Открыть папку', 'Open folder'), () => call('open_logs').catch(fail)), btn(T('Сохранить одним файлом', 'Save as one file'), () => call('save_logs').then(ok => ok && toast(T('Файл сохранён', 'File saved'))).catch(fail))),
      toggle('verbose_log', T('Подробный журнал', 'Detailed log'))),
    h('h2', null, T('Данные', 'Data')),
    h('div.rows', null,
      row(T('Вернуть настройки по умолчанию', 'Restore the default settings'), T('Профили, история и модели останутся', 'Profiles, history and models stay'), confirmBtn(T('Сбросить', 'Reset'), T('Точно сбросить?', 'Really reset?'), () => call('reset_settings').then(() => render()))),
      row(T('Удалить историю и все модели', 'Delete the history and all models'), T('Модели придётся загружать заново', 'The models will have to be downloaded again'), confirmBtn(T('Удалить всё', 'Delete everything'), T('Точно удалить?', 'Really delete?'), () => call('erase_data').then(reloadLangs)))),
  ];
}

// ---- events ----
function theme() {
  const t = S.settings.theme;
  document.documentElement.dataset.theme = t === 'system' ? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light') : t;
}
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => S && theme());
let lastStatus = 0, statusTimer;
function onDownloads(d) {
  const settled = S.downloads.queue.length !== d.queue.length;
  S.downloads = d;
  if (d.queue.length) needs = null;
  clearTimeout(statusTimer);
  const act = () => { lastStatus = Date.now(); reloadLangs(); };
  if (settled || Date.now() - lastStatus > 700) act(); else statusTimer = setTimeout(act, 400);
}
onCore(e => {
  orb.event(e);
  if (!S) return;
  switch (e.type) {
    case 'settings': {
      const old = S.settings; S.settings = e.settings; theme();
      const relang = old.ui_language !== e.settings.ui_language;
      if (relang) setUiLanguage(e.settings.ui_language, S.system_locale);
      // the device list belongs to the source, and the notes to the voice of the language
      if (relang || (page === 'live' && (old.audio.source !== e.settings.audio.source || old.target_lang !== e.settings.target_lang))) return render();
      syncAll(); refreshLive(); return;
    }
    case 'state': S.state = e.state; S.paused = e.state === 'paused'; S.running = e.state !== 'stopped'; return refreshLive();
    case 'source': S.source = e.source; return refreshLive();
    case 'devices': S.devices = e.devices; return syncAll();
    case 'downloads': return onDownloads(e.status);
    case 'need': if (!S.settings.auto_download) { needs = e; refreshLive(); } return;
    case 'muted': S.muted = e.on; return refreshLive();
    case 'level': { if (e.dictation) return; if (e.rms > 1e-6) lastSound = Date.now(); const l = document.getElementById('level'); if (l) l.style.width = `${Math.min(100, Math.max(0, 100 + 28 * Math.log10(e.rms + 1e-5)))}%`; return; }
    case 'caption': {
      if (e.hidden) return;
      const old = script.get(e.id);
      e.o = old?.o ?? new Steady(); e.t = old?.t ?? new Steady();
      e.o.feed(e.text, e.text_final);
      if (e.translation || e.done) e.t.feed(e.translation, e.done);
      script.set(e.id, e);
      if (script.size > 60) script.delete(script.keys().next().value);
      return drawScript();
    }
    case 'drop': script.delete(e.id); return drawScript();
    case 'skipped': return toast(T('Устройство не успевает: часть речи пропущена. Попробуйте режим «Экономно» в настройках.', 'The device can\'t keep up: some speech was skipped. Try Economy in the settings.'));
    case 'error': return toast(e.code === 'model' ? T('Модель не открывается. Проверьте файлы на странице «Языки».', 'A model can\'t be opened. Check the files on the Languages page.') : T('Сбой распознавания, запускаю заново.', 'Recognition failed, starting it again.'));
    case 'hotkeys': S.bad_hotkeys = e.bad; return syncAll();
    case 'voices': S.voices = e.voices; return page === 'live' ? render() : undefined;
    case 'overlay_permission': S.overlay_denied = e.denied; return refreshLive();
    case 'update': S.update = e.version; return updates();
    case 'update_progress': S.updating = e.percent; return updates();
    case 'typing_permission': S.can_type = e.allowed; return page === 'set' ? render() : undefined;
  }
});
/** Android's back button: false when there is nowhere to go back to. */
window.__back = () => page !== 'live' && (go('live'), true);
addEventListener('contextmenu', e => { if (!e.target.closest('input, article')) e.preventDefault(); });

S = await call('snapshot');
for (const e of [{ type: 'state', state: S.paused ? 'paused' : S.state }, { type: 'source', source: S.source }, { type: 'settings', settings: S.settings }]) orb.event(e);
S.updating = null;
langs = S.languages;
if (S.paused) S.state = 'paused';
setUiLanguage(S.settings.ui_language, S.system_locale);
theme();
render();
