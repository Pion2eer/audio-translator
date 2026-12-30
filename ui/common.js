// Shared by both windows: calls into the app, its events, languages of the interface.
const tauri = window.__TAURI__;
/** Android shows the same pages in a WebView; `Native` is its side of the bridge. */
export const android = !tauri;
let calls = 0;
const waiting = new Map(), listeners = [];
if (android) {
  window.__reply = (id, ok, v) => { waiting.get(id)?.[ok ? 0 : 1](v); waiting.delete(id); };
  window.__event = e => { for (const f of listeners) f(e); };
  document.documentElement.classList.add('android');
}
export const call = android
  ? (method, args) => new Promise((yes, no) => { waiting.set(++calls, [yes, no]); window.Native.call(calls, method, JSON.stringify(args ?? null)); })
  : (method, args) => tauri.core.invoke('call', { method, args: args ?? null });
export const onCore = f => { if (android) listeners.push(f); else tauri.event.listen('core', e => f(e.payload)); };

export const ui = { ru: true };
export const T = (ru, en) => (ui.ru ? ru : en);
export function setUiLanguage(setting, locale) {
  const l = setting === 'system' ? locale : setting;
  ui.ru = /^(ru|uk|be|kk)/i.test(l || 'ru');
  document.documentElement.lang = ui.ru ? 'ru' : 'en';
}

window.addEventListener('error', e => call('ui_error', { text: `${e.message} ${e.filename}:${e.lineno}` }).catch(() => {}));
window.addEventListener('unhandledrejection', e => call('ui_error', { text: `promise: ${e.reason}` }).catch(() => {}));

const rgba = (hex, pct) => `rgba(${[1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16)).join(',')},${pct / 100})`;

/** Puts the subtitle look into CSS variables on `el`: the real window and the preview use the same rules. */
export function applyLook(el, o) {
  const s = el.style;
  s.setProperty('--bg', rgba(o.background, o.background_opacity));
  s.setProperty('--other-color', rgba(o.other_color, o.translation.opacity));
  s.setProperty('--radius', `${o.radius}px`);
  s.setProperty('--align', o.align);
  for (const [k, t] of [['o', o.original], ['t', o.translation]]) {
    s.setProperty(`--${k}-font`, `"${t.font}", "Segoe UI", system-ui, sans-serif`);
    s.setProperty(`--${k}-size`, `${t.size}px`);
    s.setProperty(`--${k}-weight`, t.bold ? 700 : 400);
    s.setProperty(`--${k}-color`, rgba(t.color, t.opacity));
    s.setProperty(`--${k}-stroke`, t.outline ? `${t.outline * 2}px ${rgba(t.outline_color, t.opacity)}` : '0 transparent');
    s.setProperty(`--${k}-shadow`, t.shadow ? `0 2px 5px ${rgba('#000000', t.opacity * 0.8)}` : 'none');
  }
}

const WORDS = /[\u0E00-\u0EFF\u1000-\u109F\u1780-\u17FF\u3040-\u30FF\u3400-\u9FFF]|[^\s\u0E00-\u0EFF\u1000-\u109F\u1780-\u17FF\u3040-\u30FF\u3400-\u9FFF]+\s*|\s+/gu;
const bare = w => w.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
const shared = (a, b) => { let n = 0; while (n < a.length && n < b.length && bare(a[n]) === bare(b[n])) n++; return n; };

/**
 * Text that can be read while it is still being guessed. The engine rewrites an unfinished phrase several times a
 * second; here a word appears once two versions in a row agree on it, and then stays until the phrase is final.
 */
export class Steady {
  words = []; last = []; raw = ''; text = ''; astray = 0;
  feed(text, final) {
    if (final) { this.text = text; return text; }
    if (!text || text === this.raw) return this.text;
    this.raw = text;
    const now = text.match(WORDS) ?? [], sure = shared(this.last, now), kept = shared(this.words, now);
    this.last = now;
    if (kept === this.words.length) {
      this.astray = 0;
      // the last word was shown without its full stop: a comma may follow it now
      if (sure > kept) this.words = [...this.words.slice(0, -1), ...now.slice(Math.max(0, kept - 1), sure)];
    } else if (sure >= this.words.length + 3 || (++this.astray >= 6 && sure > this.words.length / 2)) {
      // the sentence has clearly turned out differently: change it once instead of standing still
      this.words = now.slice(0, sure);
      this.astray = 0;
    }
    this.text = this.words.join('').replace(/[\s.,;:!?…]+$/u, '');
    return this.text;
  }
}

/** Puts text into an element; the words that are new fade in, the rest stays untouched. */
export function write(e, text) {
  const was = e.textContent;
  if (was === text) return false;
  let n = 0;
  while (n < was.length && n < text.length && was[n] === text[n]) n++;
  while (n > 0 && n < text.length && /\S/.test(text[n - 1])) n--; // whole words
  const fresh = document.createElement('span');
  fresh.className = 'fresh';
  fresh.textContent = text.slice(n);
  e.replaceChildren(text.slice(0, n), fresh);
  return true;
}

/** The lines of one phrase for a "what to show" setting: [text, isTranslation]. */
export function linesOf(c, show) {
  const same = c.src === c.tgt || (c.done && !c.translation);
  if (show === 'recognize' || same) return [[c.text, show !== 'recognize']];
  if (show === 'translate') return c.translation ? [[c.translation, true]] : [];
  return c.translation ? [[c.text, false], [c.translation, true]] : [[c.text, false]];
}
