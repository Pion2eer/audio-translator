import { call, onCore, android, T, setUiLanguage, applyLook, linesOf, Steady } from './common.js';
import { Orb } from './orb.js';

const $ = id => document.getElementById(id);
const box = $('box'), list = $('captions'), hint = $('hint'), dot = $('dot'), orb = new Orb($('orb'), 60);
let s, locale = 'ru', paused = false, state = 'stopped', source = {};
/** id -> { c: caption, o, t: its steady texts, said: its spans by kind, born, doneAt } in the order they were said */
const phrases = new Map();
/** One rolling text for each part of the window; see `layout`. */
let panes = [], shape = '';
let lastWord = 0, lastSound = 0, folded = false;
/** The background folds into the sphere after this long (ms) without sound. */
const FOLD = 10000;
/** A pause this long (ms) starts a new line; shorter ones don't break the text. */
const LONG_PAUSE = 2000;
const EASE = 'cubic-bezier(.3, 0, .2, 1)';
let muted = false, leaving = false, emptySent = null, editing = false, ball = 0;
/** id -> the number of its voice, also for phrases not on the screen yet */
const voices = new Map();

function apply(settings) {
  s = settings;
  setUiLanguage(s.ui_language, locale);
  applyLook(box, s.overlay);
  box.classList.toggle('autohide', s.overlay.auto_hide);
  box.classList.toggle('free', !s.overlay.locked);
  list.classList.toggle('scroll', !s.overlay.auto_scroll);
  const titles = { pause: T('Пауза', 'Pause'), source: T('Сменить источник звука', 'Switch the sound source'), swap: T('Поменять языки местами', 'Swap the languages'), open: T('Настройки', 'Settings'), lock: T('Закрепить и пропускать клики', 'Lock and let clicks through'), hide: T('Скрыть субтитры', 'Hide subtitles'), original: s.show === 'translate' ? T('Показать оригинал', 'Show the original') : T('Скрыть оригинал', 'Hide the original') };
  for (const b of document.querySelectorAll('#bar button')) if (titles[b.dataset.act]) b.title = b.ariaLabel = titles[b.dataset.act];
  orb.event({ type: 'settings', settings });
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
      return { kinds: k, el, roll, shift: 0, blocks: [], last: null };
    });
    for (const p of phrases.values()) { p.said = {}; p.placed = new Set(); }
    list.replaceChildren(...panes.map(p => p.el));
  }
  for (const pane of panes) for (const e of pane.roll.querySelectorAll('p')) e.style.minHeight = '';
  const lineOf = k => o[k === 'o' ? 'original' : 'translation'].size * 1.28;
  ball = o.orb && orb.works ? Math.max(24, Math.min(o.orb_size, innerHeight - 8)) : 0;
  if (ball) orb.resize(ball);
  box.classList.toggle('ball', ball > 0);
  document.body.style.setProperty('--ball', `${ball}px`);
  box.style.paddingLeft = ball ? `${ball + 12}px` : '';
  if (ball && o.align === 'center') box.style.paddingRight = `${ball + 12}px`; else box.style.paddingRight = '';
  let room = box.clientHeight - 16, lines = o.max_lines;
  for (const pane of panes) {
    const line = Math.max(...pane.kinds.map(lineOf));
    let n = Math.min(lines, Math.max(1, Math.floor(room / line)));
    // the original gets a third, the translation is what people read
    if (panes.length > 1 && pane === panes[0]) n = Math.max(1, Math.round(Math.min(o.max_lines, Math.floor(room / lineOf('t'))) / 3));
    pane.size = n * line; pane.line = line;
    pane.el.style.maxHeight = `${pane.size}px`;
    pane.el.style.overflowY = o.auto_scroll ? 'hidden' : 'auto';
    room -= pane.size + 5; lines = Math.max(1, lines - n);
  }
  drawAll();
  for (const p of phrases.values()) age(p);
  fit();
}

/** Words, each to be an element of its own: they fade in, slide and scroll away one by one. */
const split = text => text.match(/[\u3040-\u30FF\u3400-\u9FFF][^\p{L}\p{N}\s]*|[^\s\u3040-\u30FF\u3400-\u9FFF]+|\s+/gu)?.filter(w => w.trim()) ?? [];
const JOINED = /[\u3040-\u30FF\u3400-\u9FFF]/;
const RTL = /[\u0590-\u08FF\uFB1D-\uFEFC]/;

/** Leaves a picture of a word where it stood, which fades away: nothing on screen goes at once. */
function ghost(e, [x, y], opacity) {
  const p = e.closest('p'), roll = e.closest('.roll'), r = roll.getBoundingClientRect(), g = document.createElement('div'), q = document.createElement('p');
  g.className = 'ghost' + (p.parentNode.classList.contains('other') ? ' other' : '');
  g.ariaHidden = 'true';
  g.style.left = `${x - r.left}px`; g.style.top = `${y - r.top}px`;
  q.className = p.classList.contains('t') ? 't' : 'o';
  q.textContent = e.textContent;
  if (e.parentNode.dataset.voice) q.dataset.voice = e.parentNode.dataset.voice;
  g.append(q); roll.append(g);
  g.animate([{ opacity }, { opacity: 0 }], { duration: 500, easing: 'ease-in-out', fill: 'forwards' }).onfinish = () => g.remove();
}

/** The words two texts share, in order: pairs of places in the old and the new one. */
function shared(old, now) {
  const t = Array.from({ length: old.length + 1 }, () => new Uint16Array(now.length + 1)), out = [];
  for (let i = old.length - 1; i >= 0; i--) for (let j = now.length - 1; j >= 0; j--) t[i][j] = old[i] === now[j] ? t[i + 1][j + 1] + 1 : Math.max(t[i + 1][j], t[i][j + 1]);
  for (let i = 0, j = 0; i < old.length && j < now.length;) {
    if (old[i] === now[j]) out.push([i++, j++]);
    else if (t[i + 1][j] >= t[i][j + 1]) i++; else j++;
  }
  return out;
}

const appear = (e, delay = 0) => e.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 600, delay, easing: 'ease-out', fill: 'backwards' });

/** Puts text into a span. Words that stay are not touched: they slide to their new place; the others fade in and out. */
function write(span, text) {
  const now = split(text).slice(span.cut ?? 0), old = span.words ??= [];
  let n = 0;
  while (n < now.length && n < old.length && now[n] === old[n].w) n++;
  if (n === now.length && n === old.length) return false;
  const all = [...span.parentNode.querySelectorAll('i')], at = n < old.length ? all.indexOf(old[n].e) : all.findIndex(e => e.parentNode !== span && span.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING);
  const place = e => { const r = e.getBoundingClientRect(); return [r.left, r.top]; };
  const before = at < 0 ? [] : all.slice(at).map(e => [e, place(e), getComputedStyle(e).opacity * getComputedStyle(e.parentNode).opacity]);
  const keep = new Map(shared(old.slice(n).map(x => x.w), now.slice(n)).map(([i, j]) => [j + n, old[i + n]])), kept = new Set(keep.values());
  const gone = new Set(old.slice(n).filter(x => !kept.has(x)).map(x => x.e));
  for (const [e, xy, o] of before) if (gone.has(e)) ghost(e, xy, o);
  for (const x of old.slice(n)) if (gone.has(x.e)) { x.e.remove(); x.gap.remove(); }
  let next = null;
  const tail = [];
  for (let j = now.length - 1; j >= n; j--) {
    let x = keep.get(j);
    if (!x) {
      x = { w: now[j], e: document.createElement('i'), gap: document.createTextNode(JOINED.test(now[j]) ? '' : ' ') };
      x.e.textContent = x.w;
      span.insertBefore(x.e, next); span.insertBefore(x.gap, next);
      appear(x.e, gone.size ? 150 : 0);
    }
    next = x.e;
    tail.unshift(x);
  }
  span.words = [...old.slice(0, n), ...tail];
  for (const [e, xy, o] of before) {
    if (!e.isConnected) continue;
    for (const a of e.getAnimations()) if (a.id === 'slide') a.cancel();
    const [x2, y2] = place(e), dx = xy[0] - x2;
    if (Math.abs(xy[1] - y2) > 4) { ghost(e, xy, o); appear(e, 150); }
    else if (Math.abs(dx) > 1) e.animate([{ transform: `translateX(${dx}px)` }, { transform: 'none' }], { id: 'slide', duration: 500 + Math.abs(dx), easing: EASE });
  }
  return true;
}

/** Gives a phrase its place: right after the one before it or, after a long pause or from someone else, on a new line. */
function put(pane, p) {
  p.placed.add(pane);
  const l = pane.last, gap = l ? p.c.start - l.c.end : 0;
  let b = pane.blocks.at(-1);
  // in columns a very long paragraph would let the two sides drift apart
  if (!b || !l || gap > LONG_PAUSE || gap < -3000 || !!l.c.other !== !!p.c.other || l.c.src !== p.c.src || (pane.kinds.length > 1 && s.show === 'both' && b.textContent.length > 500)) {
    b = document.createElement('div');
    b.className = 'phrase' + (s.show === 'both' && pane.kinds.length > 1 ? ' pair' : '') + (p.c.other ? ' other' : '');
    pane.roll.append(b);
    pane.blocks.push(b);
  }
  pane.last = p;
  for (const k of pane.kinds) {
    let e = b.querySelector('.' + k);
    if (!e) { e = document.createElement('p'); e.className = k; e.dir = 'auto'; b.append(e); }
    p.said[k] = e.appendChild(document.createElement('span'));
    if (voices.has(p.c.id)) p.said[k].dataset.voice = voices.get(p.c.id);
  }
}

/**
 * Draws the phrases in order. One that began before the text ahead of it is final waits a little, since a late
 * correction there would push it along the line.
 */
function drawAll() {
  const now = Date.now(), ps = [...phrases.values()];
  for (const pane of panes) for (const kind of pane.kinds) {
    ps.forEach((p, i) => {
      const before = ps[i - 1];
      if (!p.said[kind] && before && !(kind === 'o' ? before.c.text_final : before.c.done) && now - p.born < 1500) return;
      const line = linesOf({ ...p.c, text: p.o.text, translation: p.t.text }, s.show).find(([, isT]) => (isT ? 't' : 'o') === kind);
      if (!line?.[0]) return;
      for (const q of ps.slice(0, i + 1)) if (!q.placed.has(pane)) put(pane, q);
      const span = p.said[kind], e = span.parentNode;
      if (!e) return; // has rolled away
      e.classList.toggle('rtl', RTL.test(line[0]));
      if (!write(span, line[0])) return;
      if (p.doneAt) age(p);
      settle(e, p.c.done);
    });
  }
}

/** A line once taken is kept while the phrase grows; if the final text is shorter, the gap closes slowly. */
function settle(e, done) {
  const kept = parseFloat(e.style.minHeight) || 0;
  e.style.minHeight = '';
  const own = e.offsetHeight;
  e.style.minHeight = `${Math.max(kept, own)}px`;
  if (kept > own && done) { e.offsetHeight; e.style.minHeight = `${own}px`; }
}

/** How long a finished phrase takes to become fully transparent, after `hold_seconds` in full view (ms). */
const fadeTime = () => Math.max(4, s.overlay.hold_seconds) * 1000;
/** A finished phrase grows more and more transparent by its age. */
function age(p) {
  for (const a of p.ageing ?? []) a.cancel();
  p.ageing = [];
  if (!p.doneAt || !s.overlay.hold_seconds) return;
  const passed = Date.now() - p.doneAt;
  for (const e of Object.values(p.said)) p.ageing.push(e.animate([{ opacity: 1 }, { opacity: 0 }], { delay: s.overlay.hold_seconds * 1000 - passed, duration: fadeTime(), fill: 'both', easing: 'ease-in-out' }));
}

/** Rolls each pane up just enough to show its last line; back only when what it showed has become shorter by lines. */
function fit() {
  let shown = false;
  for (const pane of panes) {
    shown ||= pane.blocks.length > 0;
    // the upper part grows smoothly, so the lower one glides down
    if (pane !== panes.at(-1)) pane.el.style.height = `${Math.min(pane.roll.offsetHeight, pane.size)}px`;
    if (!s.overlay.auto_scroll) continue;
    const need = Math.max(0, pane.roll.offsetHeight - pane.size);
    if (need > pane.shift || pane.shift - need > pane.line * 1.2) pane.shift = need;
    pane.roll.style.transform = `translateY(${-pane.shift}px)`;
    pane.el.classList.toggle('moved', pane.shift > 0);
  }
  const fold = folds(shown);
  if (fold !== folded) {
    folded = fold;
    box.classList.toggle('folded', fold);
    if (fold && shown) fade();
  }
  const empty = folded || (!shown && !editing && !leaving);
  box.classList.toggle('empty', empty);
  // the sphere (at the upper left, this many pixels of the screen) takes the mouse even when the rest lets it through
  const grip = ball ? Math.ceil((ball + 5) * devicePixelRatio) : 0, sent = `${empty} ${grip}`;
  if (sent !== emptySent) { emptySent = sent; call('overlay_empty', { on: empty, ball: grip }); }
  hint.hidden = shown;
}

/** Whether only the sphere is to be seen: no sound for a while; it unfolds again with the first words. */
function folds(shown) {
  if (!s.overlay.auto_hide || !box.classList.contains('ball') || editing || leaving) return false;
  const now = Date.now();
  if (!shown) return folded || state === 'stopped' || now - lastWord > FOLD;
  // text that is never to go (0) stays
  return s.overlay.hold_seconds > 0 && now - Math.max(lastSound, lastWord) > FOLD;
}

/** Takes out text that has rolled out of sight, whole lines of it, without moving the rest. */
function prune() {
  for (const pane of panes) {
    if (pane.roll.getAnimations().length || pane.roll.querySelector('.ghost')) continue; // not in the middle of a movement
    if (!s.overlay.auto_scroll) {
      while (pane.blocks.length > 60) pane.blocks.shift().remove();
      continue;
    }
    const top = e => e.getBoundingClientRect().top, zero = top(pane.roll), limit = zero + pane.shift - 2 * pane.line;
    // something that stays, to see how far the rest moves up
    const stays = [...pane.roll.querySelectorAll('i')].find(e => top(e) > limit), was = stays && top(stays);
    // counted first, then removed: each one that goes moves the next into its place
    const old = pane.blocks.filter((b, i) => i + 1 < pane.blocks.length && top(pane.blocks[i + 1]) <= limit).length;
    for (const b of pane.blocks.splice(0, old)) b.remove();
    // a long paragraph loses its first lines: the next word begins a line anyway, so the rest keeps its places
    const p = pane.kinds.length === 1 || s.show !== 'both' ? pane.blocks[0]?.querySelector('p') : null;
    if (p) {
      const from = stays ? limit + top(stays) - was : limit; // after the removal above
      const words = [...p.querySelectorAll('i')], n = words.findIndex(e => top(e) > from), out = new Set(n > 0 ? words.slice(0, n) : []);
      if (out.size) {
        for (const q of phrases.values()) for (const span of Object.values(q.said)) {
          if (span.parentNode !== p || !q.c.done || !span.words) continue;
          while (span.words.length && out.has(span.words[0].e)) { const x = span.words.shift(); x.e.remove(); x.gap.remove(); span.cut = (span.cut ?? 0) + 1; }
          if (!span.words.length) span.remove();
        }
        p.style.transition = 'none';
        p.style.minHeight = '';
        p.style.minHeight = `${p.offsetHeight}px`;
        p.offsetHeight;
        p.style.transition = '';
      }
    }
    const gone = stays?.isConnected ? Math.round(was - top(stays)) : 0;
    if (!gone) continue;
    pane.shift = Math.max(0, pane.shift - gone);
    pane.roll.style.transition = 'none';
    pane.roll.style.transform = `translateY(${-pane.shift}px)`;
    pane.roll.offsetHeight; // applies the jump before the transition is back
    pane.roll.style.transition = '';
  }
  for (const [id, p] of phrases) if (p.c.done && p.placed.size && !Object.values(p.said).some(e => e.isConnected)) phrases.delete(id);
}

/** Everything fades out together, when the translation is stopped; speech that starts meanwhile cancels it. */
let fading = null;
function fade() {
  if (fading) return;
  list.classList.add('gone');
  fading = setTimeout(clear, 1600);
}
function stay() {
  clearTimeout(fading);
  fading = null;
  list.classList.remove('gone');
}

function clear() {
  stay();
  phrases.clear();
  for (const pane of panes) { pane.blocks = []; pane.last = null; pane.roll.replaceChildren(); pane.shift = 0; }
  fit();
}

function finish(p) {
  if (p.doneAt) return;
  p.doneAt = Date.now();
  age(p);
}

function caption(c) {
  if (leaving) return;
  if (fading) stay();
  let p = phrases.get(c.id);
  if (!p) phrases.set(c.id, p = { o: new Steady(), t: new Steady(), said: {}, placed: new Set(), born: Date.now(), doneAt: 0 });
  p.c = c;
  p.o.feed(c.text, c.text_final);
  if (c.translation || c.done) p.t.feed(c.translation, c.done);
  lastWord = Date.now();
  drawAll();
  if (c.done) finish(p);
  fit();
}

function speaker({ id, voice }) {
  voices.set(id, voice);
  if (voices.size > 200) voices.delete(voices.keys().next().value);
  for (const e of Object.values(phrases.get(id)?.said ?? {})) e.dataset.voice = voice;
}

function drop(id) {
  const p = phrases.get(id);
  if (!p) return;
  phrases.delete(id);
  for (const e of Object.values(p.said)) e.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 500, fill: 'forwards' }).onfinish = () => { e.remove(); if (!phrases.size) clear(); };
  for (const pane of panes) if (pane.last === p) pane.last = [...phrases.values()].filter(q => q.placed.has(pane)).at(-1) ?? null;
}

function status() {
  const m = document.querySelector('[data-act=mute]');
  m.hidden = android;
  m.classList.toggle('off', muted);
  m.title = m.ariaLabel = muted ? T('Включить звук', 'Turn the sound on') : T('Выключить звук, субтитры останутся', 'Turn the sound off, keep the subtitles');
  const problem = source.problem && state !== 'stopped';
  dot.className = state === 'stopped' ? '' : paused ? 'paused' : problem ? 'problem' : 'on';
  $('orb').classList.toggle('on', !!s?.overlay.orb && orb.works);
  $('orb').ariaLabel = $('orb').title = state === 'stopped' ? T('Включить перевод', 'Start translating') : paused ? T('Продолжить перевод', 'Resume') : android ? T('Приостановить перевод', 'Pause') : T('Выключить перевод', 'Stop translating');
  const key = s?.hotkeys?.overlay;
  hint.textContent = leaving ? android ? T('Субтитры скрыты. Вернуть их можно в приложении', 'Subtitles are hidden. Show them again in the app') : T(`Субтитры скрыты. Вернуть: ${key ? key + ' или ' : ''}значок у часов`, `Subtitles are hidden. To get them back: ${key ? key + ' or ' : ''}the icon by the clock`)
    : editing ? T('Здесь будут субтитры. Окно можно передвинуть и растянуть', 'Subtitles will appear here. Move or resize the window')
    : state === 'stopped' ? T('Перевод выключен', 'Translation is off')
    : paused ? T('Пауза', 'Paused')
    : problem ? T('Нет звука: откройте настройки', 'No sound: open the settings')
    : state === 'loading' ? T('Загружаются модели…', 'Loading models…') : T('Слушаю…', 'Listening…');
}

setInterval(() => {
  if (!s) return;
  if (!phrases.size) return fit();
  const now = Date.now(), hold = s.overlay.hold_seconds, quiet = (now - lastWord) / 1000;
  if (state === 'stopped' && quiet > Math.min(hold || 4, 4)) return fade();
  // a phrase nobody will finish any more ages like the others
  if (hold && quiet > hold + 20) for (const p of phrases.values()) finish(p);
  if (hold && [...phrases.values()].every(p => p.doneAt && now > p.doneAt + hold * 1000 + fadeTime())) return clear();
  drawAll();
  fit();
  prune();
}, 400);

onCore(e => {
  orb.event(e);
  if (e.type === 'level' && !e.dictation && e.rms > .002) lastSound = Date.now();
  switch (e.type) {
    case 'settings': return apply(e.settings);
    case 'caption': return e.hidden ? undefined : caption(e);
    case 'drop': return drop(e.id);
    case 'speaker': return speaker(e);
    case 'orb_tap': return toggle();
    case 'orb_hold': return hold();
    case 'orb_release': return release();
    case 'dictation': return dictation(e);
    case 'muted': muted = e.on; return status();
    case 'edit': editing = e.on; status(); return fit();
    case 'source': source = e.source; return status();
    case 'state':
      state = e.state; paused = state === 'paused';
      if (state === 'stopped') { lastWord = Date.now(); voices.clear(); }
      return status();
  }
});

/** The sphere is the switch. On a phone the window goes away with the translation, so there it only pauses. */
let toggled = 0;
function toggle() {
  if (Date.now() - toggled < 600) return; // a double click is one click
  toggled = Date.now();
  if (state === 'stopped') call('start');
  else if (paused || android) call('pause', { on: !paused });
  else call('stop');
}
const drag = () => { if (s && !s.overlay.locked) window.__TAURI__.window.getCurrentWindow().startDragging(); };
document.addEventListener('mousedown', e => {
  if (!android && e.button === 0 && !e.target.closest('button, #orb')) drag();
});
/** Held down: what is said goes into the field the person is typing in, until they let go. */
let held = null, sayTimer, noMic = false;
function hold() { held ??= call('dictate', { on: true }).catch(() => dictation({ state: 'error' })); }
function release() {
  // in this order, however quick the finger is
  held?.then(() => call('dictate', { on: false }));
  held = null;
}
function dictation({ state, text }) {
  if ((state === 'nothing' || state === 'silent') && noMic) return;
  noMic = state === 'no_mic';
  const say = $('say');
  say.textContent = {
    listening: T('Говорите, пока держите сферу', 'Speak while you hold the sphere'),
    thinking: T('Записываю…', 'Writing it down…'),
    text,
    nothing: T('Ничего не расслышал', 'Heard nothing'),
    silent: T('Микрофон не даёт звука. Проверьте, подключён ли он', 'The microphone gives no sound. Check that it is connected'),
    models: T('Загружаю модель для диктовки. Попробуйте ещё раз через минуту', 'Downloading the model for dictation. Try again in a minute'),
    no_mic: T('Микрофон не открывается', 'The microphone can\'t be opened'),
    copied: android ? T('Текст скопирован. Чтобы он вставлялся сам, дайте разрешение: приложение, «Настройки», «Диктовка»', 'The text is copied. To have it typed for you, allow that in the app: Settings, Dictation') : T('Вставить не удалось, текст скопирован', 'Could not type it, the text is copied'),
    no_field: T('Нет активного поля для ввода, текст скопирован', 'No field to type in, the text is copied'),
    error: T('Диктовка не удалась', 'Dictation failed'),
  }[state];
  say.classList.add('on');
  clearTimeout(sayTimer);
  if (state !== 'listening' && state !== 'thinking') sayTimer = setTimeout(() => say.classList.remove('on'), state === 'text' ? 2500 : 5000);
}

// pressed and moved: the window goes along; pressed and let go: the switch; pressed and held: dictation
let press = null, holdTimer;
$('orb').addEventListener('pointerdown', e => {
  if (e.button !== 0) return;
  press = [e.screenX, e.screenY];
  $('orb').setPointerCapture(e.pointerId);
  clearTimeout(holdTimer);
  holdTimer = setTimeout(() => { if (press) { press = null; hold(); } }, 400);
});
$('orb').addEventListener('pointermove', e => {
  if (!press || android || Math.hypot(e.screenX - press[0], e.screenY - press[1]) < 5) return;
  press = null;
  $('orb').releasePointerCapture(e.pointerId);
  drag();
});
$('orb').addEventListener('pointerup', () => { if (press) toggle(); press = null; release(); });
for (const e of ['pointercancel', 'lostpointercapture']) $('orb').addEventListener(e, () => { press = null; release(); });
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
orb.event({ type: 'state', state }); orb.event({ type: 'source', source });
apply(snap.settings);
