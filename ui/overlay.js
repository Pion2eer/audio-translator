import { call, onCore, android, T, setUiLanguage, applyLook, linesOf, Steady, write } from './common.js';

const $ = id => document.getElementById(id);
const box = $('box'), list = $('captions'), hint = $('hint'), dot = $('dot');
let s, locale = 'ru', paused = false, state = 'stopped', source = {};
/** id -> { c: caption, o, t: its steady texts } in the order they were said */
const phrases = new Map();
/** One rolling text for each part of the window; see `layout`. */
let panes = [], shape = '';
let lastWord = 0;
let muted = false, leaving = false, emptySent = null, editing = false;

function apply(settings) {
  s = settings;
  setUiLanguage(s.ui_language, locale);
  applyLook(box, s.overlay);
  box.classList.toggle('autohide', s.overlay.auto_hide);
  box.classList.toggle('free', !s.overlay.locked);
  list.classList.toggle('scroll', !s.overlay.auto_scroll);
  const titles = { pause: T('Пауза', 'Pause'), source: T('Сменить источник звука', 'Switch the sound source'), swap: T('Поменять языки местами', 'Swap the languages'), open: T('Настройки', 'Settings'), lock: T('Закрепить и пропускать клики', 'Lock and let clicks through'), hide: T('Скрыть субтитры', 'Hide subtitles'), original: s.show === 'translate' ? T('Показать оригинал', 'Show the original') : T('Скрыть оригинал', 'Hide the original') };
  for (const b of document.querySelectorAll('#bar button')) if (titles[b.dataset.act]) b.title = b.ariaLabel = titles[b.dataset.act];
  layout();
  status();
}

/**
 * Stacked: the original and the translation roll in panes of their own, so one growing by a line doesn't push the other.
 * Columns: one pane where every phrase is a row, original on the left.
 */
function layout() {
  const o = s.overlay, both = s.show === 'both', want = `${s.show} ${o.layout} ${o.auto_scroll}`;
  if (want !== shape) {
    shape = want;
    const kinds = !both ? [['o', 't']] : o.layout === 'columns' ? [['o', 't']] : [['o'], ['t']];
    panes = kinds.map(k => {
      const el = document.createElement('div'), roll = document.createElement('div');
      el.className = 'pane'; roll.className = 'roll'; el.append(roll);
      return { kinds: k, el, roll, shift: 0, rows: new Map() };
    });
    list.replaceChildren(...panes.map(p => p.el));
  }
  for (const pane of panes) for (const e of pane.roll.querySelectorAll('p')) e.style.minHeight = '';
  const lineOf = k => o[k === 'o' ? 'original' : 'translation'].size * 1.28;
  let room = box.clientHeight - 16, lines = o.max_lines;
  for (const pane of panes) {
    const line = Math.max(...pane.kinds.map(lineOf));
    let n = Math.min(lines, Math.max(1, Math.floor(room / line)));
    // the original gets a third, the translation is what people read
    if (panes.length > 1 && pane === panes[0]) n = Math.max(1, Math.round(Math.min(o.max_lines, Math.floor(room / lineOf('t'))) / 3));
    pane.size = n * line;
    pane.el.style.maxHeight = `${pane.size}px`;
    pane.el.style.overflowY = o.auto_scroll ? 'hidden' : 'auto';
    room -= pane.size + 5; lines = Math.max(1, lines - n);
  }
  for (const p of phrases.values()) draw(p);
  fit();
}

function draw(p) {
  // [text, isTranslation]; both parts pass through a filter that only adds words until the phrase is final
  const c = { ...p.c, text: p.o.text, translation: p.t.text };
  for (const [text, isT] of linesOf(c, s.show)) {
    const kind = isT ? 't' : 'o', pane = panes.find(x => x.kinds.includes(kind));
    if (!pane || (!text && !pane.rows.has(p.c.id))) continue;
    let row = pane.rows.get(p.c.id);
    if (!row) {
      row = document.createElement('div');
      row.className = 'phrase' + (s.show === 'both' && pane.kinds.length > 1 ? ' pair' : '');
      row.classList.toggle('other', !!p.c.other);
      pane.rows.set(p.c.id, row);
      pane.roll.append(row);
    }
    let e = row.querySelector('.' + kind);
    if (!e) { e = document.createElement('p'); e.className = kind; e.dir = 'auto'; row.append(e); }
    if (!write(e, text)) continue;
    // a line once taken is kept while the phrase grows; if the final text is shorter, the gap closes slowly
    const kept = parseFloat(e.style.minHeight) || 0;
    e.style.minHeight = '';
    const own = e.offsetHeight;
    e.style.minHeight = `${Math.max(kept, own)}px`;
    if (kept > own && p.c.done) { e.offsetHeight; e.style.minHeight = `${own}px`; }
  }
}

/** Rolls each pane up just enough to show its last line; it never rolls back. */
function fit() {
  let shown = false;
  for (const pane of panes) {
    shown ||= pane.rows.size > 0;
    if (!s.overlay.auto_scroll) continue;
    pane.shift = Math.max(pane.shift, pane.roll.offsetHeight - pane.size);
    pane.roll.style.transform = `translateY(${-pane.shift}px)`;
    pane.el.classList.toggle('moved', pane.shift > 0);
  }
  const empty = !shown && !editing && !leaving;
  box.classList.toggle('empty', empty);
  if (empty !== emptySent) { emptySent = empty; call('overlay_empty', { on: empty }); }
  hint.hidden = shown;
}

/** Takes out phrases that have rolled out of sight, without moving the rest. */
function prune() {
  for (const pane of panes) {
    let gone = 0;
    for (const [id, row] of pane.rows) {
      if (s.overlay.auto_scroll ? gone + row.offsetHeight > pane.shift - 200 : pane.rows.size <= 60) break;
      gone += row.offsetHeight;
      pane.rows.delete(id); row.remove();
    }
    if (!gone || !s.overlay.auto_scroll) continue;
    pane.shift -= gone;
    pane.roll.style.transition = 'none';
    pane.roll.style.transform = `translateY(${-pane.shift}px)`;
    pane.roll.offsetHeight; // applies the jump before the transition is back
    pane.roll.style.transition = '';
  }
  for (const id of phrases.keys()) if (!panes.some(x => x.rows.has(id)) && phrases.get(id).c.done) phrases.delete(id);
}

/** After a pause everything fades out together; speech that starts meanwhile cancels it. */
let fading = null;
function fade() {
  if (fading) return;
  list.classList.add('gone');
  fading = setTimeout(clear, 750);
}
function stay() {
  clearTimeout(fading);
  fading = null;
  list.classList.remove('gone');
}

function clear() {
  stay();
  phrases.clear();
  for (const pane of panes) { pane.rows.clear(); pane.roll.replaceChildren(); pane.shift = 0; }
  fit();
}

function caption(c) {
  if (leaving) return;
  if (fading) stay();
  let p = phrases.get(c.id);
  if (!p) phrases.set(c.id, p = { o: new Steady(), t: new Steady() });
  p.c = c;
  p.o.feed(c.text, c.text_final);
  if (c.translation || c.done) p.t.feed(c.translation, c.done);
  lastWord = Date.now();
  draw(p);
  fit();
}

function status() {
  const m = document.querySelector('[data-act=mute]');
  m.hidden = android;
  m.classList.toggle('off', muted);
  m.title = m.ariaLabel = muted ? T('Включить звук', 'Turn the sound on') : T('Выключить звук, субтитры останутся', 'Turn the sound off, keep the subtitles');
  const problem = source.problem && state !== 'stopped';
  dot.className = state === 'stopped' ? '' : paused ? 'paused' : problem ? 'problem' : 'on';
  const key = s?.hotkeys?.overlay;
  hint.textContent = leaving ? android ? T('Субтитры скрыты. Вернуть их можно в приложении', 'Subtitles are hidden. Show them again in the app') : T(`Субтитры скрыты. Вернуть: ${key ? key + ' или ' : ''}значок у часов`, `Subtitles are hidden. To get them back: ${key ? key + ' or ' : ''}the icon by the clock`)
    : editing ? T('Здесь будут субтитры. Окно можно передвинуть и растянуть', 'Subtitles will appear here. Move or resize the window')
    : state === 'stopped' ? T('Перевод выключен', 'Translation is off')
    : paused ? T('Пауза', 'Paused')
    : problem ? T('Нет звука: откройте настройки', 'No sound: open the settings')
    : state === 'loading' ? T('Загружаются модели…', 'Loading models…') : T('Слушаю…', 'Listening…');
}

setInterval(() => {
  if (!s || !phrases.size) return;
  // the text goes all at once, after a pause in the speech: never while someone is reading along
  const open = [...phrases.values()].some(p => !p.c.done), hold = s.overlay.hold_seconds, quiet = (Date.now() - lastWord) / 1000;
  if (state === 'stopped' ? quiet > Math.min(hold || 4, 4) : hold && quiet > hold + (open ? 20 : 0)) fade();
  else prune();
}, 500);

onCore(e => {
  switch (e.type) {
    case 'settings': return apply(e.settings);
    case 'caption': return e.hidden ? undefined : caption(e);
    case 'drop': for (const x of panes) { x.rows.get(e.id)?.remove(); x.rows.delete(e.id); } phrases.delete(e.id); return panes.some(x => x.rows.size) ? fit() : clear();
    case 'muted': muted = e.on; return status();
    case 'edit': editing = e.on; status(); return fit();
    case 'source': source = e.source; return status();
    case 'state':
      state = e.state; paused = state === 'paused';
      if (state === 'stopped') lastWord = Date.now();
      return status();
  }
});

document.addEventListener('mousedown', e => {
  if (!android && e.button === 0 && !e.target.closest('button') && s && !s.overlay.locked) window.__TAURI__.window.getCurrentWindow().startDragging();
});
// a finger can't hover: a tap shows the buttons for a while
let barTimer;
box.addEventListener('click', () => {
  if (!android) return;
  box.classList.add('tapped');
  clearTimeout(barTimer);
  barTimer = setTimeout(() => box.classList.remove('tapped'), 4000);
});
$('bar').addEventListener('click', e => {
  const a = e.target.closest('button')?.dataset.act;
  if (a === 'pause') call('pause', { on: !paused });
  if (a === 'mute') call('mute', { on: !muted });
  if (a === 'original') call('patch', { show: s.show === 'translate' ? 'both' : 'translate' });
  if (a === 'open') call('show_main');
  if (a === 'swap') call('swap');
  if (a === 'source') call('patch', { audio: { source: s.audio.source === 'mic' ? 'system' : 'mic' } });
  if (a === 'lock') call('patch', { overlay: { locked: true, click_through: true } });
  if (a === 'hide' && !leaving) {
    // says how to get the window back before it goes
    leaving = true;
    clear();
    setTimeout(() => { leaving = false; status(); fit(); call('patch', { overlay: { visible: false } }); }, 4500);
    status(); fit();
  }
});
addEventListener('resize', () => s && layout());
addEventListener('contextmenu', e => e.preventDefault());

const snap = await call('snapshot');
locale = snap.system_locale; state = snap.paused ? 'paused' : snap.state; paused = snap.paused; source = snap.source; muted = !!snap.muted;
apply(snap.settings);
