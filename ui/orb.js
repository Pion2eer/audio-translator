// The glowing sphere that shows what the app is doing: its shape follows the sound, its colour the state.
import { T } from './common.js';

/** Two colours (r, g, b), how strongly it shines and how lively it is when nothing sounds. */
const LOOKS = {
  off: [[.52, .58, .62], [.26, .32, .36], .12, .15],
  loading: [[.86, .93, 1], [.42, .55, .82], .4, .9],
  listen: [[.25, .92, .82], [.12, .42, .95], .42, .35],
  hear: [[.36, 1, .82], [.08, .5, 1], .7, .6],
  translate: [[1, .5, .84], [.5, .26, 1], .85, .8],
  paused: [[1, .76, .36], [.62, .38, .12], .22, .1],
  problem: [[1, .42, .34], [.68, .06, .12], .6, .5],
};
export const moodName = m => ({
  off: T('Выключено', 'Off'), loading: T('Загружаются модели', 'Loading models'), listen: T('Слушаю, пока тихо', 'Listening, all quiet'),
  hear: T('Слышу звук', 'Hearing sound'), translate: T('Перевожу', 'Translating'), paused: T('Пауза', 'Paused'), problem: T('Нет звука', 'No sound'),
})[m];

const VERT = 'attribute vec2 p; varying vec2 u; void main() { u = p; gl_Position = vec4(p, 0., 1.); }';
const FRAG = `precision highp float;
varying vec2 u; uniform float t, amp, glow, px; uniform vec3 a, b;
float wave(vec3 n) {
  return .5 * sin(n.x * 3.1 + t * 1.3 + 1.6 * sin(n.y * 2.3 - t * .7)) + .32 * sin(n.y * 4.7 - t * 1.9 + 1.3 * sin(n.z * 3.1 + t))
    + .2 * sin(n.z * 6.3 + t * 2.3 + n.x * 4.1);
}
float dist(vec3 p) { float l = length(p); return l - .6 - amp * wave(p / max(l, .001)); }
vec3 shade(vec3 n, vec3 p, out float body) {
  float rim = pow(1. - clamp(n.z, 0., 1.), 2.2);
  vec3 q = p * 2.4 - n * .5; // light bends on its way in, so the inside seems deeper
  float inner = .5 + .5 * sin(q.x * 2.1 + t * .8 + 2. * sin(q.y * 1.7 - t * .5 + sin(q.x * 1.3 + t * .3)));
  vec3 c = mix(b, a, clamp(.42 + .4 * n.y + .5 * (inner - .5), 0., 1.));
  c *= .62 + .5 * inner * (1. - rim);
  c += a * rim * .75 + mix(a, vec3(1.), .5) * .22 * pow(max(dot(n, normalize(vec3(.5, -.7, .35))), 0.), 3.);
  body = mix(.5 + .16 * inner, .96, rim);
  return c;
}
void main() {
  float r = length(u), z = 1., near = 9.; vec3 p = vec3(u, z); bool hit = false;
  if (r < .95) for (int i = 0; i < 36; i++) {
    p = vec3(u, z); float d = dist(p); near = min(near, d);
    if (d < .002) { hit = true; break; }
    z -= max(d * .62, .004); if (z < -.35) break;
  }
  near = max(near, 0.);
  float halo = glow * .62 * exp(-near * 8.) * (1. - smoothstep(.72, .99, r)), body = 0.;
  vec3 c = vec3(0.);
  if (hit) {
    vec2 e = vec2(.012, 0.); float d = dist(p);
    vec3 n = normalize(vec3(dist(p + e.xyy) - d, dist(p + e.yxy) - d, dist(p + e.yyx) - d));
    c = shade(n, p, body) * (.85 + .3 * glow);
    vec3 h = normalize(vec3(-.45, .62, .64) + vec3(0., 0., 1.));
    float spec = .85 * pow(max(dot(n, h), 0.), 60.) + .16 * pow(max(dot(n, h), 0.), 9.);
    c = c * body + spec; body = max(body, spec);
  } else {
    float edge = 1. - smoothstep(0., px * 1.5, near), s;
    c = (a * 1.1 * edge * .9 + mix(b, a, .6) * halo * (1. - edge)); body = max(edge * .9, halo * (1. - edge));
  }
  gl_FragColor = vec4(min(c, vec3(1.)), clamp(max(body, max(c.r, max(c.g, c.b)) * .85), 0., 1.));
}`;

export class Orb {
  state = 'stopped'; source = {}; show = 'both'; mood = 'off'; onmood = null;
  /** Phrases on their way: id -> when it last changed. */
  #open = new Map();
  #until = 0; #heard = 0; #loud = 0; #lastLevel = 0; #size = 0;
  #now = { a: [...LOOKS.off[0]], b: [...LOOKS.off[1]], glow: 0, calm: 0, level: 0, t: Math.random() * 50 };
  #then = 0; #gl = null; #at = {};

  constructor(canvas, size) {
    this.canvas = canvas;
    canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); this.#gl = null; });
    canvas.addEventListener('webglcontextrestored', () => this.#init());
    this.resize(size);
    this.works = this.#init();
    setInterval(() => this.#judge(), 150);
    if (this.works) requestAnimationFrame(x => this.#frame(x));
  }

  resize(size) {
    if (size === this.#size) return;
    this.#size = size;
    this.canvas.style.width = this.canvas.style.height = `${size}px`;
    this.canvas.width = this.canvas.height = Math.round(size * Math.min(devicePixelRatio || 1, 2));
  }

  /** Takes the events of the core as they come. */
  event(e) {
    const now = performance.now();
    if (e.type === 'state') { this.state = e.state; if (e.state !== 'listening') { this.#open.clear(); this.#until = 0; } }
    else if (e.type === 'source') this.source = e.source;
    else if (e.type === 'settings') this.show = e.settings.show;
    else if (e.type === 'drop') this.#open.delete(e.id);
    else if (e.type === 'level') {
      this.#loud = Math.min(1, Math.max(0, (20 * Math.log10(e.rms + 1e-6) + 58) / 46));
      this.#lastLevel = now;
      if (this.#loud > .1) this.#heard = now;
    } else if (e.type === 'caption') {
      if (e.hidden || e.done) { if (this.#open.delete(e.id) && !e.hidden || !e.hidden && e.translation) this.#until = now + 900; }
      else if (e.text) this.#open.set(e.id, now);
    }
  }

  #judge() {
    const now = performance.now();
    for (const [id, at] of this.#open) if (now - at > 6000) this.#open.delete(id);
    const m = this.state === 'stopped' ? 'off' : this.state === 'loading' ? 'loading' : this.state === 'paused' ? 'paused'
      : this.source.problem ? 'problem' : this.show !== 'recognize' && (this.#open.size || now < this.#until) ? 'translate'
      : now - this.#heard < 600 ? 'hear' : 'listen';
    if (m !== this.mood) { this.mood = m; this.onmood?.(m); }
  }

  #init() {
    const gl = this.canvas.getContext('webgl', { alpha: true, premultipliedAlpha: true, antialias: false, depth: false, powerPreference: 'low-power' });
    if (!gl) return false;
    const prog = gl.createProgram();
    for (const [kind, src] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, FRAG]]) {
      const s = gl.createShader(kind);
      gl.shaderSource(s, src); gl.compileShader(s); gl.attachShader(prog, s);
    }
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) { console.error('orb', gl.getProgramInfoLog(prog)); return false; }
    gl.useProgram(prog);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(gl.getAttribLocation(prog, 'p'), 2, gl.FLOAT, false, 0, 0);
    for (const k of ['t', 'amp', 'glow', 'px', 'a', 'b']) this.#at[k] = gl.getUniformLocation(prog, k);
    this.#gl = gl;
    return true;
  }

  #frame(time) {
    requestAnimationFrame(x => this.#frame(x));
    const gl = this.#gl, dt = time - this.#then;
    if (!gl || !this.canvas.isConnected || dt < 30) return; // 30 pictures a second are enough
    this.#then = time;
    const n = this.#now, [a, b, glow, calm] = LOOKS[this.mood], s = Math.min(dt, 100) / 1000;
    const go = (from, to, speed) => from + (to - from) * (1 - Math.exp(-s * speed));
    const quiet = this.mood === 'off' || this.mood === 'paused' || time - this.#lastLevel > 400;
    const loud = quiet ? 0 : this.#loud;
    n.level = go(n.level, loud, loud > n.level ? 14 : 4);
    if (this.mood === 'off' && n.settled > 40) return; // nothing moves while it is off
    n.settled = this.mood === 'off' ? (n.settled ?? 0) + 1 : 0;
    n.a = n.a.map((v, i) => go(v, a[i], 4)); n.b = n.b.map((v, i) => go(v, b[i], 4));
    n.glow = go(n.glow, glow, 4); n.calm = go(n.calm, calm, 3);
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches ? .35 : 1;
    n.t += s * (.5 + n.calm + 2.2 * n.level) * still;
    const pulse = this.mood === 'loading' || this.mood === 'translate' ? .1 * Math.sin(time / 260) : 0;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.uniform1f(this.#at.t, n.t);
    gl.uniform1f(this.#at.amp, .012 + .02 * n.calm + .13 * n.level * still);
    gl.uniform1f(this.#at.glow, n.glow + pulse + .3 * n.level);
    gl.uniform1f(this.#at.px, 2 / this.canvas.width);
    gl.uniform3fv(this.#at.a, n.a); gl.uniform3fv(this.#at.b, n.b);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
}
