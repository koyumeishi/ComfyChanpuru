let recipe = null;
let currentLibraryId = null;
let currentRecipeLabel = '';
let libraryCache = [];
let recipesCache = [];
let recipeSearchQuery = '';
let currentEntryId = null;
let selectedSavedId = null;
let historyEntries = [];
let detailCache = {};
let flatImages = [];
let lightboxIdx = 0;
let persistTimer = null;
let lastFileParamName = null;
let generating = false;
let batchRunning = false;
let batchStopRequested = false;

function randomSeedValue() {
  try {
    const buf = new Uint32Array(2);
    crypto.getRandomValues(buf);
    return Number(((BigInt(buf[0]) << 32n) | BigInt(buf[1])) % (2n ** 48n));
  } catch (e) {
    return Math.floor(Math.random() * 2 ** 48);
  }
}
function paramByName(name) {
  return ((recipe && recipe.params) || []).find(p => p.name === name) || null;
}
function paramTypeOf(p) { return (p && p.type) || {}; }
// ---------- ユーザー定義ウィジェット (docs/design/10-custom-widgets.md) ----------
// plugin は sidecar JS (`widgets/<id>.js`) が本ページ読み込み時に
// ComfycWidgets.register(id, mount) で登録する。本ページは script を遅延読み込みし、
// mount(el, ctx) の戻り値 { setValue, destroy } を実例ごとに保持する。
// 値は宣言型の recipe レベルの値そのもの (§3.1) で、取り込み前に kind で検証する。
function validWidgetPluginId(id) {
  return typeof id === 'string' && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(id);
}
window.ComfycWidgets = window.ComfycWidgets || {
  _mounts: new Map(),
  register(id, mount) {
    if (!validWidgetPluginId(id)) {
      console.warn('[comfyc-widget] invalid widget id (ignored): ' + id);
      return;
    }
    if (typeof mount !== 'function') {
      console.warn('[comfyc-widget] mount for "' + id + '" is not a function (ignored)');
      return;
    }
    this._mounts.set(id, mount);
  },
  get(id) { return this._mounts.get(id) || null; },
};
const customWidgetScriptPromises = new Map();
const customWidgetInstances = new Map();
function ensureCustomWidgetScript(id) {
  if (!validWidgetPluginId(id)) return Promise.reject(new Error('invalid widget id: ' + id));
  const cached = customWidgetScriptPromises.get(id);
  if (cached) return cached;
  const pr = new Promise((resolve, reject) => {
    const s = document.createElement('script');
    s.src = '/api/generate/widgets/' + encodeURIComponent(id) + '.js';
    s.async = true;
    const timer = setTimeout(() => reject(new Error('widget script load timed out')), 10000);
    s.onload = () => { clearTimeout(timer); resolve(); };
    s.onerror = () => { clearTimeout(timer); reject(new Error('widget script not found')); };
    document.head.appendChild(s);
  });
  customWidgetScriptPromises.set(id, pr);
  return pr;
}
function destroyCustomWidgetInstances() {
  for (const rec of customWidgetInstances.values()) {
    try { if (rec && rec.destroy) rec.destroy(); } catch (e) { /* plugin の後始末失敗は無視する */ }
  }
  customWidgetInstances.clear();
}
function customRangeOk(t, v) {
  if (typeof t.min === 'number' && v < t.min) return false;
  if (typeof t.max === 'number' && (t.max_exclusive ? v >= t.max : v > t.max)) return false;
  return true;
}
function customValueOkForKind(t, kind, v) {
  switch (kind) {
    case 'bool': return typeof v === 'boolean';
    case 'int': case 'seed': return Number.isInteger(v) && customRangeOk(t, v);
    case 'float': return typeof v === 'number' && Number.isFinite(v) && customRangeOk(t, v);
    case 'str': case 'enum': return typeof v === 'string';
    case 'color': return typeof v === 'string' && parseColorString(v) !== null;
    case 'list': {
      if (!Array.isArray(v)) return false;
      const ek = t.element_kind || 'str';
      // list<list<float>> のような入れ子は「数値配列の配列」として受ける (1 階層のみ)。
      if (ek === 'list') {
        return v.every(x => Array.isArray(x) && x.every(y => typeof y === 'number' && Number.isFinite(y)));
      }
      return v.every(x => customValueOkForKind(t, ek === 'dynamicenum' ? 'enum' : ek, x));
    }
    default: return false;
  }
}
function validateCustomWidgetValue(p, v) {
  return customValueOkForKind(paramTypeOf(p), paramTypeOf(p).kind || '', v);
}
// 隠し入力 (id=param-<name>) の現在値を plugin 用の JS 値へ戻す。
function decodeParamValue(p) {
  const el = $('param-' + p.name);
  const t = paramTypeOf(p);
  const kind = (el && el.dataset.kind) || t.kind || '';
  if (!el) return p.default !== undefined ? p.default : null;
  if (kind === 'bool') return !!el.checked;
  if (kind === 'list') {
    const v = collectListValue(el);
    return Array.isArray(v) ? v : [];
  }
  if (kind === 'int' || kind === 'seed') {
    const n = parseInt(el.value, 10);
    return isNaN(n) ? (p.default !== undefined ? p.default : null) : n;
  }
  if (kind === 'float') {
    const n = parseFloat(el.value);
    return isNaN(n) ? (p.default !== undefined ? p.default : null) : n;
  }
  return el.value;
}
function encodeParamValue(p, v) {
  const el = $('param-' + p.name);
  if (!el) return;
  if (el.dataset.kind === 'bool') el.checked = !!v;
  else if (el.dataset.kind === 'list') el.value = JSON.stringify(v);
  else el.value = String(v);
}
function mountCustomWidget(p, hostEl, fallbackEl) {
  const t = paramTypeOf(p);
  const id = t.plugin || '';
  const fail = (msg) => {
    if (!hostEl.isConnected) return;
    hostEl.innerHTML = '';
    const hint = document.createElement('div');
    hint.className = 'paramHint';
    hint.textContent = 'custom widget "' + id + '" unavailable (' + msg + ') — edit the value directly';
    hostEl.appendChild(hint);
  };
  if (!validWidgetPluginId(id)) { fail('invalid plugin id'); return; }
  ensureCustomWidgetScript(id).then(() => {
    if (!hostEl.isConnected) return; // フォームが作り直されていたら捨てる
    const mount = window.ComfycWidgets.get(id);
    if (!mount) { fail('plugin did not register a widget'); return; }
    const rec = { setValue: null, destroy: null, applying: false };
    const ctx = {
      name: p.name,
      descriptor: Object.freeze(JSON.parse(JSON.stringify(t))),
      options: (t && typeof t.options === 'object' && t.options !== null)
        ? JSON.parse(JSON.stringify(t.options)) : {},
      value: decodeParamValue(p),
      onChange(v) {
        if (rec.applying) return; // ホストからの setValue の反響は取り込まない
        if (!validateCustomWidgetValue(p, v)) {
          console.warn('[comfyc-widget] ' + p.name + ': invalid value rejected', v);
          return;
        }
        encodeParamValue(p, v);
        fallbackEl.dispatchEvent(new Event('input', { bubbles: true }));
      },
    };
    let handle = null;
    try { handle = mount(hostEl, ctx); } catch (e) { fail('mount failed: ' + e.message); return; }
    if (handle && typeof handle.setValue === 'function') {
      rec.setValue = (v) => {
        rec.applying = true;
        try { handle.setValue(v); } finally { rec.applying = false; }
      };
    }
    if (handle && typeof handle.destroy === 'function') {
      rec.destroy = () => handle.destroy();
    }
    customWidgetInstances.set(p.name, rec);
    fallbackEl.hidden = true;
  }).catch((e) => fail(e.message));
}
function isCustomWidgetParam(p) { return paramTypeOf(p).widget === 'custom'; }
function firstUsage(p) {
  const paths = (typeof paramPathsList === 'function') ? paramPathsList(p) : [];
  const path = paths.find(x => Array.isArray(x) && x.length >= 3);
  if (!path || !recipe || !recipe.graph) return null;
  const node = recipe.graph[path[0]];
  return { class: (node && node.class_type) || path[0], input: path[2], nodeId: path[0] };
}
// slider を出す範囲 (seed と巨大範囲は除外)。descriptor の min/max/step 由来。
function numericRangeOf(p) {
  const t = paramTypeOf(p);
  if (t.kind === 'seed') return null;
  // `@ui(number)` は範囲があっても slider を出さない (宣言が決定的)
  if (t.widget === 'number') return null;
  const min = typeof t.min === 'number' ? t.min : null;
  const max = typeof t.max === 'number' ? t.max : null;
  if (min === null || max === null || !isFinite(min) || !isFinite(max) || max <= min) return null;
  const span = max - min;
  if (span > 1e6) return null;
  let step = (typeof t.step === 'number' && t.step > 0) ? t.step : (t.kind === 'int' ? 1 : span / 200);
  return { min, max, step };
}
function fmtRangeNum(v) {
  return Number.isInteger(v) ? String(v) : String(Math.round(v * 1000) / 1000);
}
// ---------- color helpers ----------
const CSS_COLOR_NAMES = {
  black: [0,0,0], white: [255,255,255], red: [255,0,0], green: [0,128,0], lime: [0,255,0],
  blue: [0,0,255], yellow: [255,255,0], cyan: [0,255,255], aqua: [0,255,255],
  magenta: [255,0,255], fuchsia: [255,0,255], orange: [255,165,0], purple: [128,0,128],
  pink: [255,192,203], gray: [128,128,128], grey: [128,128,128], silver: [192,192,192],
  brown: [165,42,42], navy: [0,0,128], teal: [0,128,128], maroon: [128,0,0], olive: [128,128,0],
};
function parseColorString(s) {
  if (typeof s !== 'string') return null;
  const v = s.trim().toLowerCase();
  let m = v.match(/^#([0-9a-f]{6})$/);
  if (m) return { r: parseInt(m[1].slice(0,2),16), g: parseInt(m[1].slice(2,4),16), b: parseInt(m[1].slice(4,6),16) };
  m = v.match(/^#([0-9a-f]{3})$/);
  if (m) return { r: parseInt(m[1][0]+m[1][0],16), g: parseInt(m[1][1]+m[1][1],16), b: parseInt(m[1][2]+m[1][2],16) };
  m = v.match(/^#([0-9a-f]{8})$/);
  if (m) return { r: parseInt(m[1].slice(0,2),16), g: parseInt(m[1].slice(2,4),16), b: parseInt(m[1].slice(4,6),16), a: Math.round(parseInt(m[1].slice(6,8),16) / 255 * 100) / 100 };
  m = v.match(/^rgba?\(([^)]+)\)$/);
  if (m) {
    const parts = m[1].split(',').map(x => parseFloat(x));
    if (parts.length < 3 || parts.some(isNaN)) return null;
    const scale255 = parts.slice(0,3).some(x => x > 1);
    const conv = (x) => Math.max(0, Math.min(255, Math.round(scale255 ? x : x * 255)));
    const out = { r: conv(parts[0]), g: conv(parts[1]), b: conv(parts[2]) };
    if (parts.length > 3) out.a = Math.max(0, Math.min(1, scale255 && parts[3] > 1 ? parts[3] / 100 : parts[3]));
    return out;
  }
  if (CSS_COLOR_NAMES[v]) { const c = CSS_COLOR_NAMES[v]; return { r: c[0], g: c[1], b: c[2] }; }
  return null;
}
function hexOf(r, g, b) {
  const h2 = (x) => Math.max(0, Math.min(255, Math.round(x))).toString(16).padStart(2, '0');
  return '#' + h2(r) + h2(g) + h2(b);
}
// ---------- custom color picker v2 ----------
// Oklch の Lightness × Chroma 面 + 色相バー + RGB/HSL/Oklch/CMYK フィールド +
// グラデーション付きスライダー + Alpha。設計参考: https://oklch.com/ (Evil Martians)。
// 値は正規化 hex (#rrggbb / alpha ありは #rrggbbaa) として既存入力へ書き戻す。
function rgbToHsvObj(c) {
  const r = c.r / 255, g = c.g / 255, b = c.b / 255;
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn;
  let h = 0;
  if (d > 0) {
    if (mx === r) h = ((g - b) / d) % 6;
    else if (mx === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return { h, s: mx === 0 ? 0 : d / mx, v: mx };
}
function hsvToRgb(h, s, v) {
  h = ((h % 360) + 360) % 360;
  const c = v * s, x = c * (1 - Math.abs((h / 60) % 2 - 1)), m = v - c;
  let rp = 0, gp = 0, bp = 0;
  if (h < 60) { rp = c; gp = x; }
  else if (h < 120) { rp = x; gp = c; }
  else if (h < 180) { gp = c; bp = x; }
  else if (h < 240) { gp = x; bp = c; }
  else if (h < 300) { rp = x; bp = c; }
  else { rp = c; bp = x; }
  return { r: Math.round((rp + m) * 255), g: Math.round((gp + m) * 255), b: Math.round((bp + m) * 255) };
}
function rgbToHslObj(c) {
  const r = c.r / 255, g = c.g / 255, b = c.b / 255;
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn;
  const l = (mx + mn) / 2;
  let h = 0;
  if (d > 0) {
    if (mx === r) h = ((g - b) / d) % 6;
    else if (mx === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  const s = d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1));
  return { h, s, l };
}
function hslToRgb(h, s, l) {
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const pure = hsvToRgb(h, 1, 1);
  const m = l - c / 2;
  return {
    r: Math.round((pure.r / 255 * c + m) * 255),
    g: Math.round((pure.g / 255 * c + m) * 255),
    b: Math.round((pure.b / 255 * c + m) * 255),
  };
}
function linChannel(x255) {
  const x = x255 / 255;
  return x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
}
function unlinChannel(x) {
  const v = x <= 0.0031308 ? 12.92 * x : 1.055 * Math.pow(x, 1 / 2.4) - 0.055;
  return Math.max(0, Math.min(255, Math.round(v * 255)));
}
function rgbToOklab(c) {
  const r = linChannel(c.r), g = linChannel(c.g), b = linChannel(c.b);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return {
    L: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
    a: 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
    b: 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
  };
}
function oklabToLinear(o) {
  const l_ = o.L + 0.3963377774 * o.a + 0.2158037573 * o.b;
  const m_ = o.L - 0.1055613458 * o.a - 0.0638541728 * o.b;
  const s_ = o.L - 0.0894841775 * o.a - 1.2914855480 * o.b;
  const l = l_ ** 3, m = m_ ** 3, s = s_ ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
  ];
}
function oklabToRgb(o) {
  const [r, g, b] = oklabToLinear(o);
  return { r: unlinChannel(r), g: unlinChannel(g), b: unlinChannel(b) };
}
function rgbToOklch(c) {
  const o = rgbToOklab(c);
  const C = Math.hypot(o.a, o.b);
  let H = C < 0.0001 ? 0 : Math.atan2(o.b, o.a) * 180 / Math.PI;
  if (H < 0) H += 360;
  return { L: o.L, C, H };
}
function oklchToRgb(o) {
  const rad = o.H * Math.PI / 180;
  return oklabToRgb({ L: o.L, a: o.C * Math.cos(rad), b: o.C * Math.sin(rad) });
}
function rgbToCmyk(c) {
  const r = c.r / 255, g = c.g / 255, b = c.b / 255;
  const k = 1 - Math.max(r, g, b);
  if (k >= 1) return { c: 0, m: 0, y: 0, k: 100 };
  return {
    c: (1 - r - k) / (1 - k) * 100,
    m: (1 - g - k) / (1 - k) * 100,
    y: (1 - b - k) / (1 - k) * 100,
    k: k * 100,
  };
}
function cmykToRgb(o) {
  const c = o.c / 100, m = o.m / 100, y = o.y / 100, k = o.k / 100;
  return {
    r: Math.round(255 * (1 - c) * (1 - k)),
    g: Math.round(255 * (1 - m) * (1 - k)),
    b: Math.round(255 * (1 - y) * (1 - k)),
  };
}
function hexWithAlpha(rgb, a) {
  const base = hexOf(rgb.r, rgb.g, rgb.b);
  if (a >= 0.999) return base;
  const aa = Math.max(0, Math.min(255, Math.round(a * 255)));
  return base + aa.toString(16).padStart(2, '0');
}
let colorPopEl = null;
let colorPopState = null;
let colorPlaneCache = { hue: -1, canvas: null };
const COLOR_PLANE = 232;
const COLOR_CHROMA_MAX = 0.37;
function renderColorPlane(hue) {
  const key = Math.round(hue * 2);
  if (colorPlaneCache.hue === key && colorPlaneCache.canvas) return colorPlaneCache.canvas;
  const off = document.createElement('canvas');
  off.width = COLOR_PLANE; off.height = COLOR_PLANE;
  const ctx = off.getContext('2d');
  const img = ctx.createImageData(COLOR_PLANE, COLOR_PLANE);
  const rad = hue * Math.PI / 180;
  const cosH = Math.cos(rad), sinH = Math.sin(rad);
  for (let y = 0; y < COLOR_PLANE; y++) {
    const L = 1 - y / (COLOR_PLANE - 1);
    for (let x = 0; x < COLOR_PLANE; x++) {
      const C = COLOR_CHROMA_MAX * x / (COLOR_PLANE - 1);
      const lin = oklabToLinear({ L, a: C * cosH, b: C * sinH });
      const inGamut = lin.every(v => v >= -0.001 && v <= 1.001);
      let r = unlinChannel(lin[0]), g = unlinChannel(lin[1]), b = unlinChannel(lin[2]);
      if (!inGamut) {
        const gray = Math.round((r + g + b) / 3);
        r = Math.round(r * 0.35 + gray * 0.65);
        g = Math.round(g * 0.35 + gray * 0.65);
        b = Math.round(b * 0.35 + gray * 0.65);
      }
      const i = (y * COLOR_PLANE + x) * 4;
      img.data[i] = r; img.data[i + 1] = g; img.data[i + 2] = b; img.data[i + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  colorPlaneCache = { hue: key, canvas: off };
  return off;
}
function drawColorPlaneAndHue() {
  if (!colorPopState) return;
  const plane = document.getElementById('colorPopPlane');
  const strip = document.getElementById('colorPopHue');
  const oc = rgbToOklch(colorPopState.rgb);
  if (plane) {
    const ctx = plane.getContext('2d');
    ctx.clearRect(0, 0, COLOR_PLANE, COLOR_PLANE);
    ctx.drawImage(renderColorPlane(oc.H), 0, 0);
    const hx = Math.min(COLOR_PLANE - 1, oc.C / COLOR_CHROMA_MAX * (COLOR_PLANE - 1));
    const hy = (1 - Math.max(0, Math.min(1, oc.L))) * (COLOR_PLANE - 1);
    ctx.beginPath(); ctx.arc(hx, hy, 7, 0, Math.PI * 2);
    ctx.fillStyle = '#fff'; ctx.fill();
    ctx.strokeStyle = '#111'; ctx.lineWidth = 2; ctx.stroke();
  }
  if (strip) {
    const ctx = strip.getContext('2d');
    const H0 = strip.height;
    for (let y = 0; y < H0; y++) {
      const hh = 360 - 360 * y / (H0 - 1);
      const c = oklchToRgb({ L: 0.7, C: 0.25, H: hh });
      ctx.fillStyle = hexOf(c.r, c.g, c.b);
      ctx.fillRect(0, y, strip.width, 1);
    }
    const hy = (1 - oc.H / 360) * (H0 - 1);
    ctx.fillStyle = '#fff';
    ctx.fillRect(0, hy - 1.5, strip.width, 3);
  }
}
// ---------- hue wheel + saturation/value triangle (HSV surface) ----------
// 円環で色相、内側の三角で彩度・明度を選ぶ面。Oklch 面とはポップオーバー内の
// 切替ボタンで切り替える (選択は localStorage に記憶)。値は既存の
// applyColorRgb 経由で hex として書き戻されるため、形式 (hex/rgb/...) は不変。
const COLOR_WHEEL_R_OUT = 112;
const COLOR_WHEEL_R_RING = 78;
const COLOR_WHEEL_R_TRI = 68;
const COLOR_WHEEL_SURFACE_KEY = 'comfyc-generate-color-surface';
function storedColorSurface() {
  try { return localStorage.getItem(COLOR_WHEEL_SURFACE_KEY); } catch (e) { return null; }
}
let colorWheelCache = { hue: -1, canvas: null };
function wheelTriPoints() {
  const c = COLOR_PLANE / 2;
  const pt = (deg) => {
    const rad = deg * Math.PI / 180;
    return [c + COLOR_WHEEL_R_TRI * Math.cos(rad), c + COLOR_WHEEL_R_TRI * Math.sin(rad)];
  };
  return { white: pt(-90), black: pt(150), pure: pt(30) };
}
function wheelBarycentric(px, py) {
  const { white: w, black: b, pure: p } = wheelTriPoints();
  const den = (b[1] - p[1]) * (w[0] - p[0]) + (p[0] - b[0]) * (w[1] - p[1]);
  const a = ((b[1] - p[1]) * (px - p[0]) + (p[0] - b[0]) * (py - p[1])) / den;
  const bb = ((p[1] - w[1]) * (px - p[0]) + (w[0] - p[0]) * (py - p[1])) / den;
  const cc = 1 - a - bb;
  return { white: a, black: bb, pure: cc };
}
function wheelSVFromWeights(wts) {
  // 白 (v=1,s=0) / 黒 (v=0) / 純色 (v=1,s=1) の混色として読む: v=a+c, s=c/v。
  let { white: a, black: b, pure: c } = wts;
  a = Math.max(0, a); b = Math.max(0, b); c = Math.max(0, c);
  const sum = a + b + c;
  if (sum <= 0) return { s: 0, v: 0 };
  a /= sum; c /= sum;
  const v = a + c;
  return { s: v > 0 ? c / v : 0, v };
}
function wheelWeightsFromSV(s, v) {
  return { white: v * (1 - s), black: 1 - v, pure: v * s };
}
function renderWheelTriangle(hue) {
  const key = Math.round(hue * 2);
  if (colorWheelCache.hue === key && colorWheelCache.canvas) return colorWheelCache.canvas;
  const off = document.createElement('canvas');
  off.width = COLOR_PLANE; off.height = COLOR_PLANE;
  const ctx = off.getContext('2d');
  const img = ctx.createImageData(COLOR_PLANE, COLOR_PLANE);
  for (let y = 0; y < COLOR_PLANE; y++) {
    for (let x = 0; x < COLOR_PLANE; x++) {
      const w = wheelBarycentric(x + 0.5, y + 0.5);
      if (w.white < -0.001 || w.black < -0.001 || w.pure < -0.001) continue;
      const { s, v } = wheelSVFromWeights(w);
      const rgb = hsvToRgb(hue, s, v);
      const i = (y * COLOR_PLANE + x) * 4;
      img.data[i] = rgb.r; img.data[i + 1] = rgb.g; img.data[i + 2] = rgb.b; img.data[i + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  colorWheelCache = { hue: key, canvas: off };
  return off;
}
function drawColorWheel() {
  if (!colorPopState) return;
  const wheel = document.getElementById('colorPopWheel');
  if (!wheel) return;
  const ctx = wheel.getContext('2d');
  const c = COLOR_PLANE / 2;
  const hsv = rgbToHsvObj(colorPopState.rgb);
  ctx.clearRect(0, 0, COLOR_PLANE, COLOR_PLANE);
  // 円環 (色相): 1度ごとの弧を線で描く。
  const rMid = (COLOR_WHEEL_R_OUT + COLOR_WHEEL_R_RING) / 2;
  ctx.lineWidth = COLOR_WHEEL_R_OUT - COLOR_WHEEL_R_RING;
  for (let h = 0; h < 360; h++) {
    const a0 = (h - 90) * Math.PI / 180;
    const a1 = (h - 89) * Math.PI / 180;
    const rgb = hsvToRgb(h, 1, 1);
    ctx.strokeStyle = hexOf(rgb.r, rgb.g, rgb.b);
    ctx.beginPath();
    ctx.arc(c, c, rMid, a0, a1 + 0.02);
    ctx.stroke();
  }
  // 三角 (彩度 × 明度)。
  ctx.drawImage(renderWheelTriangle(hsv.h), 0, 0);
  const tri = wheelTriPoints();
  ctx.beginPath();
  ctx.moveTo(tri.white[0], tri.white[1]);
  ctx.lineTo(tri.black[0], tri.black[1]);
  ctx.lineTo(tri.pure[0], tri.pure[1]);
  ctx.closePath();
  ctx.strokeStyle = 'rgba(255,255,255,.75)';
  ctx.lineWidth = 1.5;
  ctx.stroke();
  // ハンドル: 円環上の色相位置と三角内の現在位置。
  const ha = (hsv.h - 90) * Math.PI / 180;
  ctx.beginPath();
  ctx.arc(c + rMid * Math.cos(ha), c + rMid * Math.sin(ha), 7, 0, Math.PI * 2);
  ctx.fillStyle = '#fff'; ctx.fill();
  ctx.strokeStyle = '#111'; ctx.lineWidth = 2; ctx.stroke();
  const wts = wheelWeightsFromSV(hsv.s, hsv.v);
  const mx = wts.white * tri.white[0] + wts.black * tri.black[0] + wts.pure * tri.pure[0];
  const my = wts.white * tri.white[1] + wts.black * tri.black[1] + wts.pure * tri.pure[1];
  ctx.beginPath();
  ctx.arc(mx, my, 7, 0, Math.PI * 2);
  ctx.fillStyle = '#fff'; ctx.fill();
  ctx.strokeStyle = '#111'; ctx.lineWidth = 2; ctx.stroke();
}
function applyColorSurface() {
  const surface = (colorPopState && colorPopState.surface) || 'oklch';
  const plane = document.getElementById('colorPopPlane');
  const strip = document.getElementById('colorPopHue');
  const wheel = document.getElementById('colorPopWheel');
  if (plane) plane.style.display = surface === 'wheel' ? 'none' : '';
  if (strip) strip.style.display = surface === 'wheel' ? 'none' : '';
  if (wheel) wheel.style.display = surface === 'wheel' ? '' : 'none';
  document.querySelectorAll('#colorPop .colorSurfaceBtn').forEach(btn => {
    btn.classList.toggle('active', btn.dataset.colorSurface === surface);
  });
}
function colorModeFieldDefs(mode) {
  if (mode === 'rgb') return [
    { key: 'r', label: 'R', min: 0, max: 255, step: 1, digits: 0 },
    { key: 'g', label: 'G', min: 0, max: 255, step: 1, digits: 0 },
    { key: 'b', label: 'B', min: 0, max: 255, step: 1, digits: 0 },
  ];
  if (mode === 'hsl') return [
    { key: 'h', label: 'H °', min: 0, max: 360, step: 1, digits: 0 },
    { key: 's', label: 'S %', min: 0, max: 100, step: 0.5, digits: 1 },
    { key: 'l', label: 'L %', min: 0, max: 100, step: 0.5, digits: 1 },
  ];
  if (mode === 'cmyk') return [
    { key: 'c', label: 'C %', min: 0, max: 100, step: 1, digits: 0 },
    { key: 'm', label: 'M %', min: 0, max: 100, step: 1, digits: 0 },
    { key: 'y', label: 'Y %', min: 0, max: 100, step: 1, digits: 0 },
    { key: 'k', label: 'K %', min: 0, max: 100, step: 1, digits: 0 },
  ];
  return [
    { key: 'L', label: 'L %', min: 0, max: 100, step: 0.5, digits: 1 },
    { key: 'C', label: 'C', min: 0, max: COLOR_CHROMA_MAX, step: 0.005, digits: 3 },
    { key: 'H', label: 'H °', min: 0, max: 360, step: 1, digits: 0 },
  ];
}
function colorModeValues(mode, rgb) {
  if (mode === 'rgb') return { r: rgb.r, g: rgb.g, b: rgb.b };
  if (mode === 'hsl') {
    const o = rgbToHslObj(rgb);
    return { h: Math.round(o.h), s: o.s * 100, l: o.l * 100 };
  }
  if (mode === 'cmyk') return rgbToCmyk(rgb);
  const o = rgbToOklch(rgb);
  return { L: o.L * 100, C: o.C, H: Math.round(o.H) };
}
function colorModeApply(mode, vals) {
  if (mode === 'rgb') return { r: vals.r, g: vals.g, b: vals.b };
  if (mode === 'hsl') return hslToRgb(vals.h, vals.s / 100, vals.l / 100);
  if (mode === 'cmyk') return cmykToRgb(vals);
  return oklchToRgb({ L: vals.L / 100, C: vals.C, H: vals.H });
}
function sliderGradient(rangeEl, def, mode) {
  const stops = [];
  const cur = colorModeValues(mode, colorPopState.rgb);
  for (let i = 0; i <= 8; i++) {
    const v = def.min + (def.max - def.min) * i / 8;
    const rgb = colorModeApply(mode, { ...cur, [def.key]: v });
    stops.push(hexOf(rgb.r, rgb.g, rgb.b));
  }
  rangeEl.style.background = `linear-gradient(90deg, ${stops.join(', ')})`;
}
function buildColorModeFields() {
  const host = document.getElementById('colorModeFields');
  if (!host || !colorPopState) return;
  host.innerHTML = '';
  document.querySelectorAll('#colorPop .colorModeBtn').forEach(btn => {
    btn.classList.toggle('active', btn.dataset.colorMode === colorPopState.mode);
  });
  for (const def of colorModeFieldDefs(colorPopState.mode)) {
    const row = document.createElement('div');
    row.className = 'colorFieldRow';
    const lab = document.createElement('label'); lab.textContent = def.label;
    const range = document.createElement('input');
    range.type = 'range'; range.min = def.min; range.max = def.max; range.step = def.step;
    range.dataset.colorField = def.key;
    const num = document.createElement('input');
    num.type = 'number'; num.min = def.min; num.max = def.max; num.step = def.step;
    num.dataset.colorFieldNum = def.key;
    const apply = () => {
      const vals = {};
      for (const d of colorModeFieldDefs(colorPopState.mode)) {
        const el = host.querySelector(`[data-color-field-num="${d.key}"]`);
        const n = el ? parseFloat(el.value) : NaN;
        vals[d.key] = Number.isFinite(n) ? n : colorModeValues(colorPopState.mode, colorPopState.rgb)[d.key];
      }
      applyColorRgb(colorModeApply(colorPopState.mode, vals), true);
    };
    range.addEventListener('input', () => { num.value = range.value; apply(); });
    num.addEventListener('input', () => { range.value = num.value; apply(); });
    row.appendChild(lab); row.appendChild(range); row.appendChild(num);
    host.appendChild(row);
  }
  refreshColorModeFields();
}
function refreshColorModeFields() {
  if (!colorPopState) return;
  const mode = colorPopState.mode;
  const vals = colorModeValues(mode, colorPopState.rgb);
  for (const def of colorModeFieldDefs(mode)) {
    const range = document.querySelector(`#colorPop [data-color-field="${def.key}"]`);
    const num = document.querySelector(`#colorPop [data-color-field-num="${def.key}"]`);
    const v = vals[def.key];
    if (range) {
      if (document.activeElement !== range) range.value = v;
      sliderGradient(range, def, mode);
    }
    if (num && document.activeElement !== num) num.value = Number(v).toFixed(def.digits);
  }
  const ar = document.getElementById('colorPopAlphaRange');
  const an = document.getElementById('colorPopAlphaNum');
  if (ar) {
    if (document.activeElement !== ar) ar.value = Math.round(colorPopState.a * 100);
    const hex = hexOf(colorPopState.rgb.r, colorPopState.rgb.g, colorPopState.rgb.b);
    ar.style.background = `linear-gradient(90deg, transparent, ${hex})`;
  }
  if (an && document.activeElement !== an) an.value = Math.round(colorPopState.a * 100);
}
function refreshColorPop(fire) {
  if (!colorPopState) return;
  drawColorPlaneAndHue();
  drawColorWheel();
  const hex = hexWithAlpha(colorPopState.rgb, colorPopState.a);
  const prev = document.getElementById('colorPopPreview');
  if (prev) prev.style.background = hex;
  const hexIn = document.getElementById('colorPopHex');
  if (hexIn && document.activeElement !== hexIn) hexIn.value = hex;
  refreshColorModeFields();
  if (fire && colorPopState.onPick) colorPopState.onPick(hex);
}
function applyColorRgb(rgb, fire) {
  if (!colorPopState) return;
  const cl = (x) => Math.max(0, Math.min(255, Math.round(x)));
  colorPopState.rgb = { r: cl(rgb.r), g: cl(rgb.g), b: cl(rgb.b) };
  refreshColorPop(fire);
}
function ensureColorPicker() {
  if (colorPopEl) return colorPopEl;
  const pop = document.createElement('div');
  pop.id = 'colorPop';
  pop.hidden = true;
  const surfaces = document.createElement('div');
  surfaces.className = 'colorSurfaceBtns';
  for (const [s, label] of [['oklch', '▭ Oklch plane'], ['wheel', '◯△ Hue wheel']]) {
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'colorSurfaceBtn'; b.dataset.colorSurface = s; b.textContent = label;
    b.addEventListener('click', () => {
      if (!colorPopState) return;
      colorPopState.surface = s;
      try { localStorage.setItem(COLOR_WHEEL_SURFACE_KEY, s); } catch (e) {}
      applyColorSurface();
      refreshColorPop(false);
    });
    surfaces.appendChild(b);
  }
  pop.appendChild(surfaces);
  const top = document.createElement('div');
  top.className = 'colorPopTop';
  const plane = document.createElement('canvas');
  plane.id = 'colorPopPlane'; plane.width = COLOR_PLANE; plane.height = COLOR_PLANE;
  plane.tabIndex = 0; plane.title = 'Lightness × Chroma (Oklch). Arrow keys adjust.';
  const strip = document.createElement('canvas');
  strip.id = 'colorPopHue'; strip.width = 18; strip.height = COLOR_PLANE;
  strip.tabIndex = 0; strip.title = 'Hue (Oklch)';
  const wheel = document.createElement('canvas');
  wheel.id = 'colorPopWheel'; wheel.width = COLOR_PLANE; wheel.height = COLOR_PLANE;
  wheel.tabIndex = 0; wheel.title = 'Hue wheel (ring) + saturation/value triangle (HSV). Arrow keys: ←/→ hue, ↑/↓ value (Alt: saturation).';
  wheel.style.display = 'none';
  top.appendChild(plane); top.appendChild(strip); top.appendChild(wheel);
  pop.appendChild(top);
  const modes = document.createElement('div');
  modes.className = 'colorModeBtns';
  for (const [m, label] of [['rgb', 'RGB'], ['hsl', 'HSL'], ['oklch', 'Oklch'], ['cmyk', 'CMYK']]) {
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'colorModeBtn'; b.dataset.colorMode = m; b.textContent = label;
    b.addEventListener('click', () => {
      if (!colorPopState) return;
      colorPopState.mode = m;
      buildColorModeFields();
    });
    modes.appendChild(b);
  }
  pop.appendChild(modes);
  const fields = document.createElement('div');
  fields.id = 'colorModeFields';
  pop.appendChild(fields);
  const alphaRow = document.createElement('div');
  alphaRow.className = 'colorFieldRow';
  const aLab = document.createElement('label'); aLab.textContent = 'A %';
  const aRange = document.createElement('input');
  aRange.type = 'range'; aRange.id = 'colorPopAlphaRange'; aRange.min = 0; aRange.max = 100; aRange.step = 1;
  const aNum = document.createElement('input');
  aNum.type = 'number'; aNum.id = 'colorPopAlphaNum'; aNum.min = 0; aNum.max = 100; aNum.step = 1;
  const applyAlpha = () => {
    if (!colorPopState) return;
    const n = parseFloat(aNum.value);
    if (!Number.isFinite(n)) return;
    colorPopState.a = Math.max(0, Math.min(100, n)) / 100;
    refreshColorPop(true);
  };
  aRange.addEventListener('input', () => { aNum.value = aRange.value; applyAlpha(); });
  aNum.addEventListener('input', () => { aRange.value = aNum.value; applyAlpha(); });
  alphaRow.appendChild(aLab); alphaRow.appendChild(aRange); alphaRow.appendChild(aNum);
  pop.appendChild(alphaRow);
  const hexRow = document.createElement('div');
  hexRow.className = 'colorHexRow';
  const prev = document.createElement('span');
  prev.id = 'colorPopPreview'; prev.className = 'swatchPrev';
  const hexIn = document.createElement('input');
  hexIn.type = 'text'; hexIn.id = 'colorPopHex'; hexIn.title = 'Hex color (#rrggbb or #rrggbbaa)';
  hexIn.addEventListener('change', () => {
    const p = parseColorString(hexIn.value);
    if (p) {
      colorPopState.a = p.a !== undefined ? p.a : 1;
      applyColorRgb(p, true);
    }
  });
  const done = document.createElement('button');
  done.type = 'button'; done.className = 'miniBtn'; done.textContent = 'Done';
  done.addEventListener('click', () => hideColorPicker());
  hexRow.appendChild(prev); hexRow.appendChild(hexIn);
  if (window.EyeDropper) {
    const drop = document.createElement('button');
    drop.type = 'button'; drop.className = 'miniBtn'; drop.textContent = '💧';
    drop.title = 'Pick from screen (EyeDropper)';
    drop.addEventListener('click', async () => {
      try {
        const res = await new window.EyeDropper().open();
        const p = parseColorString(res.sRGBHex);
        if (p) applyColorRgb(p, true);
      } catch (e) { /* キャンセル時は無視 */ }
    });
    hexRow.appendChild(drop);
  }
  hexRow.appendChild(done);
  pop.appendChild(hexRow);
  document.body.appendChild(pop);
  const planePoint = (e) => {
    const r = plane.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(COLOR_PLANE - 1, (e.clientX - r.left) * COLOR_PLANE / r.width)),
      y: Math.max(0, Math.min(COLOR_PLANE - 1, (e.clientY - r.top) * COLOR_PLANE / r.height)),
    };
  };
  const applyPlanePoint = (p) => {
    if (!colorPopState) return;
    const cur = rgbToOklch(colorPopState.rgb);
    const L = 1 - p.y / (COLOR_PLANE - 1);
    const C = COLOR_CHROMA_MAX * p.x / (COLOR_PLANE - 1);
    applyColorRgb(oklchToRgb({ L, C, H: cur.H }), true);
  };
  plane.addEventListener('pointerdown', (e) => {
    if (!colorPopState) return;
    colorPopState.dragging = 'plane';
    plane.setPointerCapture(e.pointerId);
    applyPlanePoint(planePoint(e));
    e.preventDefault();
  });
  plane.addEventListener('pointermove', (e) => {
    if (colorPopState && colorPopState.dragging === 'plane') applyPlanePoint(planePoint(e));
  });
  strip.addEventListener('pointerdown', (e) => {
    if (!colorPopState) return;
    colorPopState.dragging = 'hue';
    strip.setPointerCapture(e.pointerId);
    const applyHue = (ev) => {
      const r = strip.getBoundingClientRect();
      const y = Math.max(0, Math.min(COLOR_PLANE - 1, (ev.clientY - r.top) * COLOR_PLANE / r.height));
      const H = 360 - 360 * y / (COLOR_PLANE - 1);
      const cur = rgbToOklch(colorPopState.rgb);
      applyColorRgb(oklchToRgb({ L: cur.L, C: cur.C, H }), true);
    };
    strip.onpointermove = applyHue;
    applyHue(e);
    e.preventDefault();
  });
  const endDrag = () => {
    if (colorPopState) colorPopState.dragging = null;
    strip.onpointermove = null;
  };
  plane.addEventListener('pointerup', endDrag);
  plane.addEventListener('pointercancel', endDrag);
  strip.addEventListener('pointerup', endDrag);
  strip.addEventListener('pointercancel', endDrag);
  const applyWheelPoint = (clientX, clientY) => {
    if (!colorPopState) return;
    const r = wheel.getBoundingClientRect();
    const px = (clientX - r.left) * COLOR_PLANE / r.width;
    const py = (clientY - r.top) * COLOR_PLANE / r.height;
    const c = COLOR_PLANE / 2;
    const dx = px - c, dy = py - c;
    const dist = Math.hypot(dx, dy);
    const cur = rgbToHsvObj(colorPopState.rgb);
    if (colorPopState.dragging === 'wheel-hue' || dist >= COLOR_WHEEL_R_RING - 4) {
      let h = Math.atan2(dy, dx) * 180 / Math.PI + 90;
      h = ((h % 360) + 360) % 360;
      applyColorRgb(hsvToRgb(h, cur.s, cur.v), true);
    } else {
      const { s, v } = wheelSVFromWeights(wheelBarycentric(px, py));
      applyColorRgb(hsvToRgb(cur.h, s, v), true);
    }
  };
  wheel.addEventListener('pointerdown', (e) => {
    if (!colorPopState) return;
    const r = wheel.getBoundingClientRect();
    const px = (e.clientX - r.left) * COLOR_PLANE / r.width;
    const py = (e.clientY - r.top) * COLOR_PLANE / r.height;
    const c = COLOR_PLANE / 2;
    const dist = Math.hypot(px - c, py - c);
    colorPopState.dragging = dist >= COLOR_WHEEL_R_RING - 4 ? 'wheel-hue' : 'wheel-sv';
    wheel.setPointerCapture(e.pointerId);
    applyWheelPoint(e.clientX, e.clientY);
    e.preventDefault();
  });
  wheel.addEventListener('pointermove', (e) => {
    if (colorPopState && (colorPopState.dragging === 'wheel-hue' || colorPopState.dragging === 'wheel-sv')) {
      applyWheelPoint(e.clientX, e.clientY);
    }
  });
  wheel.addEventListener('pointerup', endDrag);
  wheel.addEventListener('pointercancel', endDrag);
  wheel.addEventListener('keydown', (e) => {
    if (!colorPopState) return;
    const cur = rgbToHsvObj(colorPopState.rgb);
    let used = true;
    if (e.key === 'ArrowLeft') applyColorRgb(hsvToRgb(cur.h - (e.shiftKey ? 1 : 5), cur.s, cur.v), true);
    else if (e.key === 'ArrowRight') applyColorRgb(hsvToRgb(cur.h + (e.shiftKey ? 1 : 5), cur.s, cur.v), true);
    else if (e.key === 'ArrowUp' && e.altKey) applyColorRgb(hsvToRgb(cur.h, Math.min(1, cur.s + 0.02), cur.v), true);
    else if (e.key === 'ArrowDown' && e.altKey) applyColorRgb(hsvToRgb(cur.h, Math.max(0, cur.s - 0.02), cur.v), true);
    else if (e.key === 'ArrowUp') applyColorRgb(hsvToRgb(cur.h, cur.s, Math.min(1, cur.v + 0.02)), true);
    else if (e.key === 'ArrowDown') applyColorRgb(hsvToRgb(cur.h, cur.s, Math.max(0, cur.v - 0.02)), true);
    else used = false;
    if (used) e.preventDefault();
  });
  plane.addEventListener('keydown', (e) => {
    if (!colorPopState) return;
    const cur = rgbToOklch(colorPopState.rgb);
    const stepC = 0.01, stepL = 0.02;
    let used = true;
    if (e.key === 'ArrowLeft') applyColorRgb(oklchToRgb({ L: cur.L, C: Math.max(0, cur.C - stepC), H: cur.H }), true);
    else if (e.key === 'ArrowRight') applyColorRgb(oklchToRgb({ L: cur.L, C: Math.min(COLOR_CHROMA_MAX, cur.C + stepC), H: cur.H }), true);
    else if (e.key === 'ArrowUp') applyColorRgb(oklchToRgb({ L: Math.min(1, cur.L + stepL), C: cur.C, H: cur.H }), true);
    else if (e.key === 'ArrowDown') applyColorRgb(oklchToRgb({ L: Math.max(0, cur.L - stepL), C: cur.C, H: cur.H }), true);
    else used = false;
    if (used) e.preventDefault();
  });
  document.addEventListener('pointerdown', (e) => {
    if (!colorPopEl || colorPopEl.hidden) return;
    if (colorPopState && (e.target === colorPopState.anchor || colorPopEl.contains(e.target))) return;
    hideColorPicker();
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') hideColorPicker();
  });
  colorPopEl = pop;
  return pop;
}
function hideColorPicker() {
  if (colorPopEl) colorPopEl.hidden = true;
  if (colorPopState) colorPopState.dragging = null;
}
function openColorPicker(anchor, value, onPick) {
  const pop = ensureColorPicker();
  if (!pop.hidden && colorPopState && colorPopState.anchor === anchor) {
    hideColorPicker();
    return;
  }
  const parsed = parseColorString(String(value ?? '')) || { r: 0, g: 0, b: 0 };
  colorPopState = {
    rgb: { r: parsed.r, g: parsed.g, b: parsed.b },
    a: parsed.a !== undefined ? parsed.a : 1,
    mode: colorPopState ? colorPopState.mode : 'oklch',
    surface: (colorPopState && colorPopState.surface)
      || storedColorSurface() || 'oklch',
    onPick, anchor, dragging: null,
  };
  pop.hidden = false;
  applyColorSurface();
  const rect = anchor.getBoundingClientRect();
  const pw = 300, ph = 560;
  pop.style.left = Math.max(8, Math.min(rect.left, window.innerWidth - pw - 8)) + 'px';
  pop.style.top = (rect.bottom + ph + 12 <= window.innerHeight
    ? rect.bottom + 6
    : Math.max(8, rect.top - ph - 6)) + 'px';
  buildColorModeFields();
  refreshColorPop(false);
}
function setColorSwatch(el, hex) {
  if (el) el.style.background = hex;
}

const sleep = (ms) => new Promise(r => setTimeout(r, ms));

const $ = (id) => document.getElementById(id);
const status = (msg) => { $('status').textContent = msg; };
const fmtDate = (unixSecs) => {
  if (!unixSecs) return '';
  return new Date(unixSecs * 1000).toLocaleString();
};
const trunc = (s, n) => { s = String(s); return s.length > n ? s.slice(0, n) + '…' : s; };

// ---------- server URL persistence ----------
try {
  const srv = localStorage.getItem('comfyc-generate-server');
  if (srv) $('server').value = srv;
} catch (e) {}
$('server').addEventListener('change', () => {
  try { localStorage.setItem('comfyc-generate-server', $('server').value); } catch (e) {}
  if (recipe) populateFileSelects();
});

// ---------- backend 接続状態 (GET /api/backend, 10秒ポーリング) ----------
async function pollBackendStatus() {
  const el = $('backendStatus');
  if (!el) return;
  const server = $('server').value.trim();
  try {
    const resp = await fetch('/api/backend?server=' + encodeURIComponent(server));
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    const data = await resp.json();
    if (data.connected) {
      el.textContent = 'Connected';
      el.className = 'backendStatus ok';
      el.title = server;
    } else {
      el.textContent = 'Disconnected';
      el.className = 'backendStatus down';
      el.title = data.error || server;
    }
  } catch (e) {
    el.textContent = 'Disconnected';
    el.className = 'backendStatus down';
    el.title = e.message;
  }
}
$('server').addEventListener('change', pollBackendStatus);
pollBackendStatus();
setInterval(pollBackendStatus, 10000);

// ---------- Settings モーダル (ComfyUI URL はここに収める) ----------
function setGenSettingsOpen(open) {
  $('genSettingsModal').classList.toggle('hidden', !open);
  if (open) $('server').focus();
}
$('genSettingsBtn').addEventListener('click', () => setGenSettingsOpen(true));
$('backendStatus').addEventListener('click', () => setGenSettingsOpen(true));
$('genSettingsClose').addEventListener('click', () => setGenSettingsOpen(false));
$('genSettingsDone').addEventListener('click', () => setGenSettingsOpen(false));
$('genSettingsModal').addEventListener('click', (e) => {
  if (e.target === $('genSettingsModal')) setGenSettingsOpen(false);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !$('genSettingsModal').classList.contains('hidden')) setGenSettingsOpen(false);
});

// ---------- recipe loading ----------
function normalizeRecipe(obj) {
  if (obj && typeof obj === 'object' && !Array.isArray(obj)) {
    if (obj.graph && typeof obj.graph === 'object' && !Array.isArray(obj.graph)) {
      if (!Array.isArray(obj.params)) obj = {...obj, params: []};
      return obj;
    }
    // prompt JSON (ノード id → {class_type, inputs}) として扱う
    const vals = Object.values(obj);
    if (vals.length && vals.every(v => v && typeof v === 'object' && typeof v.class_type === 'string')) {
      return {graph: obj, params: [], meta: {name: 'pasted prompt'}};
    }
  }
  throw new Error('not a recipe — expected {"graph": {...}, "params": [...]} (.recipe.json) or a prompt object');
}

function recipeValuesKey() {
  if (currentLibraryId) return 'lib:' + currentLibraryId;
  // transient な recipe は内容の簡易ハッシュでキーを作る (再読込時の値復元用)
  let h = 5381;
  const s = JSON.stringify(recipe || {});
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) >>> 0;
  return 'hash:' + h.toString(36);
}
function loadStoredValues() {
  try {
    const raw = localStorage.getItem('comfyc-generate-values:' + recipeValuesKey());
    return raw ? JSON.parse(raw) : null;
  } catch (e) { return null; }
}
function storeValues(values) {
  try { localStorage.setItem('comfyc-generate-values:' + recipeValuesKey(), JSON.stringify(values)); } catch (e) {}
}
function scheduleStoreValues() {
  clearTimeout(persistTimer);
  persistTimer = setTimeout(() => { if (recipe) storeValues(collectRawValues()); }, 300);
}

function loadRecipeObject(obj, sourceLabel, libraryId) {
  recipe = normalizeRecipe(obj);
  currentLibraryId = libraryId || null;
  currentRecipeLabel = (recipe.meta && recipe.meta.name) || '';
  buildForm(loadStoredValues());
  $('generate').disabled = false;
  $('batchRun').disabled = false;
  $('resetParamsBtn').disabled = false;
  $('previewBtn').disabled = false;
  $('saveRecipeBtn').disabled = false;
  if (!currentRecipeLabel) currentRecipeLabel = sourceLabel;
  $('saveName').value = currentRecipeLabel;
  const nUnused = (recipe.params || []).filter(p => !hasAnyPaths(p) && !isToggleParam(p)).length;
  const nVariants = Array.isArray(recipe.variants) ? recipe.variants.length : 0;
  const metaDesc = (recipe.meta && recipe.meta.description) || '';
  $('meta').textContent =
    'recipe: ' + (recipe.meta?.name || '(unnamed)') +
    ' / params: ' + (recipe.params || []).length +
    (nUnused ? ' (' + nUnused + ' unused — no effect)' : '') +
    (nVariants ? ' / graph toggles: ' + nVariants + ' variant' + (nVariants === 1 ? '' : 's') : '') +
    ' / source: ' + sourceLabel +
    (metaDesc ? '\n' + metaDesc : '');
  // 生成例は Recipe 由来のときだけ残す (renderRecipeExamples が後から埋める)。
  if (!String(sourceLabel).startsWith('recipe:')) clearRecipeExamples();
  if (libraryId) {
    try { localStorage.setItem('comfyc-generate-last-recipe-id', libraryId); } catch (e) {}
  }
  $('promptPreview').hidden = true;
  updateBanner(sourceLabel);
  // 読み込み直後は recipe パネルを畳んで、widget 領域を広く使う。
  setRecipePanelOpen(false);
  status('recipe loaded (' + sourceLabel + ')');
  // フォームの描画を先に終えてからファイル候補の取得 (サーバ往復) を始める。
  setTimeout(() => { if (recipe) populateFileSelects(); }, 0);
}

// recipe パネルの折りたたみ (上部領域を widget のために空ける)。
// 折りたたみ時はサマリ行だけが見え、recipe 名と meta がそこに表示される。
const RECIPE_PANEL_KEY = 'comfyc-generate-recipe-panel';
function setRecipePanelOpen(open) {
  const panel = $('recipePanel');
  if (!panel) return;
  panel.open = !!open;
  try { localStorage.setItem(RECIPE_PANEL_KEY, open ? 'open' : 'closed'); } catch (e) {}
}
function initRecipePanel() {
  const panel = $('recipePanel');
  if (!panel) return;
  panel.addEventListener('toggle', () => {
    try { localStorage.setItem(RECIPE_PANEL_KEY, panel.open ? 'open' : 'closed'); } catch (e) {}
  });
  let pref = null;
  try { pref = localStorage.getItem(RECIPE_PANEL_KEY); } catch (e) {}
  if (pref === 'closed') panel.open = false;
}

// ---------- recipe sidebar (foldable) ----------
const SIDEBAR_KEY = 'comfyc-generate-sidebar';
const ICON_PANEL_OPEN = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/><path d="m14 9 3 3-3 3"/></svg><span>Recipes</span>';
const ICON_PANEL_CLOSE = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/><path d="m17 9-3 3 3 3"/></svg>';
function setSidebarFolded(folded) {
  document.body.classList.toggle('sbFolded', folded);
  try { localStorage.setItem(SIDEBAR_KEY, folded ? 'closed' : 'open'); } catch (e) {}
  const toggle = $('sidebarToggle');
  // 閉じているときは「開く」アイコン+ラベル、開いているときは「閉じる」アイコン。
  if (toggle) toggle.innerHTML = folded ? ICON_PANEL_OPEN : ICON_PANEL_CLOSE;
}
function initSidebar() {
  let pref = null;
  try { pref = localStorage.getItem(SIDEBAR_KEY); } catch (e) {}
  setSidebarFolded(pref === 'closed');
  $('sidebarToggle').addEventListener('click', () => {
    setSidebarFolded(!document.body.classList.contains('sbFolded'));
  });
  $('sidebarFold').addEventListener('click', () => setSidebarFolded(true));
}

// ---------- 入力 / 出力ペインの境界ドラッグで幅調整 ----------
const SPLIT_KEY = 'comfyc-generate-split';
let storedSplit = null;
function clampSplit(px) {
  const main = $('genMain');
  const total = main ? main.clientWidth : window.innerWidth;
  const min = 280;
  const max = Math.max(min, total - 10 - 280);
  return Math.round(Math.max(min, Math.min(max, px)));
}
function applySplit(px) {
  const main = $('genMain');
  const handle = $('splitHandle');
  if (!main) return;
  // モバイル幅では1カラムに戻す (inline style がメディアクエリを上書きしないように)。
  if (window.innerWidth <= 980) { main.style.gridTemplateColumns = ''; return; }
  if (px === null || px === undefined) {
    main.style.gridTemplateColumns = '';
    if (handle) handle.removeAttribute('aria-valuenow');
    return;
  }
  const w = clampSplit(px);
  main.style.gridTemplateColumns = w + 'px 10px minmax(280px, 1fr)';
  if (handle) handle.setAttribute('aria-valuenow', String(w));
}
function saveSplit(px) {
  storedSplit = px;
  try {
    if (px === null) localStorage.removeItem(SPLIT_KEY);
    else localStorage.setItem(SPLIT_KEY, String(px));
  } catch (e) {}
}
function initSplitHandle() {
  const handle = $('splitHandle');
  const main = document.querySelector('.colMain');
  if (!handle || !main) return;
  try {
    const saved = parseInt(localStorage.getItem(SPLIT_KEY) || '', 10);
    if (Number.isFinite(saved)) { storedSplit = saved; applySplit(saved); }
  } catch (e) {}
  window.addEventListener('resize', () => {
    if (storedSplit !== null) applySplit(storedSplit);
  });
  let dragStartX = 0;
  let dragStartW = 0;
  handle.addEventListener('pointerdown', (e) => {
    if (window.innerWidth <= 980) return;
    dragStartX = e.clientX;
    dragStartW = main.getBoundingClientRect().width;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('dragging');
    e.preventDefault();
  });
  handle.addEventListener('pointermove', (e) => {
    if (!handle.classList.contains('dragging')) return;
    const w = clampSplit(dragStartW + (e.clientX - dragStartX));
    storedSplit = w;
    applySplit(w);
  });
  const endDrag = () => {
    if (!handle.classList.contains('dragging')) return;
    handle.classList.remove('dragging');
    saveSplit(storedSplit);
  };
  handle.addEventListener('pointerup', endDrag);
  handle.addEventListener('pointercancel', endDrag);
  handle.addEventListener('dblclick', () => {
    saveSplit(null);
    applySplit(null);
  });
  handle.addEventListener('keydown', (e) => {
    const cur = storedSplit !== null ? storedSplit : main.getBoundingClientRect().width;
    const step = e.shiftKey ? 64 : 16;
    if (e.key === 'ArrowLeft') { saveSplit(clampSplit(cur - step)); applySplit(storedSplit); e.preventDefault(); }
    else if (e.key === 'ArrowRight') { saveSplit(clampSplit(cur + step)); applySplit(storedSplit); e.preventDefault(); }
  });
}

// 現在の recipe をバナーに大きく表示する (どの recipe が入っているか一目で分かるように)
function updateBanner(sourceLabel) {
  const banner = $('recipeBanner');
  const displayName = currentRecipeLabel || (recipe.meta && recipe.meta.name) || '(unnamed recipe)';
  banner.classList.remove('empty');
  banner.classList.add('loaded');
  $('bannerName').textContent = '✓ ' + displayName;
  const chip = $('bannerSource');
  chip.textContent = sourceLabel;
  chip.className = 'srcChip';
  const note = $('bannerNote');
  if (sourceLabel === 'editor') {
    chip.classList.add('src-editor');
    banner.classList.add('fresh');
    note.textContent = 'Received from the Editor.';
  } else if (sourceLabel.startsWith('library')) {
    chip.classList.add('src-library');
    banner.classList.remove('fresh');
    note.textContent = 'Library recipe. Values are remembered.';
  } else if (sourceLabel.startsWith('recipe:')) {
    chip.classList.add('src-recipe');
    banner.classList.remove('fresh');
    note.textContent = 'Recipe tree. Click an example below to apply its values.';
  } else {
    banner.classList.remove('fresh');
    note.textContent = 'Loaded from ' + sourceLabel + '.';
  }
  $('saveRecipeBtn').textContent = currentLibraryId ? 'Update in library' : 'Save to library';
  document.title = displayName + ' — Generate';
  const sumName = $('recipeSummaryName');
  if (sumName) sumName.textContent = '✓ ' + displayName;
  const sumMeta = $('recipeSummaryMeta');
  if (sumMeta) {
    const nVariants = Array.isArray(recipe.variants) ? recipe.variants.length : 0;
    sumMeta.textContent = sourceLabel + ((recipe.params || []).length ? ' · ' + recipe.params.length + ' params' : '')
      + (nVariants ? ' · ' + nVariants + ' variants' : '');
  }
}

function hasPaths(p) {
  return (Array.isArray(p.json_paths) && p.json_paths.length > 0) || !!p.json_path;
}
// トグル param は、別バリアント側にだけ使用先がある場合もある
// (例: `if` の枝の中だけで使う param)。全バリアントで使用先が無いときだけ unused。
function hasAnyPaths(p) {
  if (hasPaths(p)) return true;
  const variants = (recipe && Array.isArray(recipe.variants)) ? recipe.variants : [];
  return variants.some(v => ((v.params || []).some(q => q.name === p.name && hasPaths(q))));
}
function isToggleParam(p) {
  return !!(p && p.toggle);
}

function parseRecipeText(text, sourceLabel, libraryId) {
  const obj = JSON.parse(text);
  loadRecipeObject(obj, sourceLabel, libraryId || null);
}

$('recipeFile').addEventListener('change', async (e) => {
  const file = e.target.files[0];
  if (!file) return;
  try {
    parseRecipeText(await file.text(), 'file: ' + file.name, null);
  } catch (err) {
    status('error: failed to load recipe file ' + file.name + ': ' + err.message);
  }
});

$('loadPasteBtn').addEventListener('click', () => {
  const text = $('recipePaste').value.trim();
  if (!text) { status('error: paste area is empty'); return; }
  try {
    parseRecipeText(text, 'paste', null);
  } catch (err) {
    status('error: failed to parse pasted recipe: ' + err.message);
  }
});

// ページ上ならどこに貼っても recipe として読み込む (入力欄への貼り付けは通常動作)
// メディアファイルが貼られた場合はファイルパラメータへのアップロードとして扱う。
document.addEventListener('paste', async (e) => {
  const file = e.clipboardData && e.clipboardData.files && e.clipboardData.files[0];
  if (file && fileMatchesMediaKind(file, null)) {
    const target = await pickFileParamInteractive(file);
    if (target) {
      e.preventDefault();
      uploadImageFileToParam(target, file, 'clipboard paste');
      return;
    }
    if (fileParamCandidates(mediaKindOfFilename(file.name)).length) {
      e.preventDefault();
      status('upload cancelled');
      return;
    }
  }
  const tag = ((e.target && e.target.tagName) || '').toLowerCase();
  if (tag === 'input' || tag === 'textarea' || tag === 'select') return;
  const text = e.clipboardData && e.clipboardData.getData('text');
  if (!text || !text.trim().startsWith('{')) return;
  try {
    parseRecipeText(text, 'paste', null);
    e.preventDefault();
  } catch (err) { /* recipe でなければ無視する */ }
});

// .json ファイルのドラッグ&ドロップ (メディアファイルはファイルパラメータへ)
window.addEventListener('dragover', (e) => e.preventDefault());
window.addEventListener('drop', async (e) => {
  e.preventDefault();
  const file = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
  if (!file) return;
  if (fileMatchesMediaKind(file, null)) {
    const target = await pickFileParamInteractive(file);
    if (target) { uploadImageFileToParam(target, file, 'drop'); return; }
    if (fileParamCandidates(mediaKindOfFilename(file.name)).length) {
      status('upload cancelled');
      return;
    }
    status('error: load a recipe with a media file parameter first, then drop a media file onto it');
    return;
  }
  try {
    parseRecipeText(await file.text(), 'drop: ' + file.name, null);
  } catch (err) {
    status('error: failed to load dropped file ' + file.name + ': ' + err.message);
  }
});

// ---------- library ----------
async function loadLibrary(selectId) {
  let data;
  try {
    const resp = await fetch('/api/generate/library');
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    data = await resp.json();
  } catch (e) {
    status('error: failed to load recipe library: ' + e.message);
    return;
  }
  libraryCache = data.recipes || [];
  renderSavedList(selectId);
}

// 保存済みライブラリをサイドバーに一覧表示する (クリックで読み込み)。
function renderSavedList(selectId) {
  const box = $('savedList');
  if (!box) return;
  const activeId = selectId || selectedSavedId;
  box.innerHTML = '';
  if (!libraryCache.length) {
    box.innerHTML = '<div class="muted">No saved recipes yet</div>';
    $('deleteRecipeBtn').disabled = true;
    return;
  }
  const q = recipeSearchQuery;
  const items = q ? libraryCache.filter(b => (b.name || '').toLowerCase().includes(q)) : libraryCache;
  if (q && !items.length) {
    box.innerHTML = '<div class="muted">No saved recipes match "' + q + '"</div>';
    return;
  }
  for (const b of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'secondary savedItem' + (b.id === activeId ? ' active' : '');
    btn.textContent = b.name + ' (' + (b.paramCount || 0) + ')';
    btn.title = b.name + (b.updatedAt ? ' · ' + fmtDate(b.updatedAt) : '');
    btn.addEventListener('click', async () => {
      selectedSavedId = b.id;
      $('deleteRecipeBtn').disabled = false;
      renderSavedList(b.id);
      try {
        await loadLibraryRecipe(b.id);
      } catch (err) {
        status('error: failed to load saved recipe: ' + err.message);
      }
    });
    box.appendChild(btn);
  }
  $('deleteRecipeBtn').disabled = !activeId;
}

async function loadLibraryRecipe(id) {
  const resp = await fetch('/api/generate/library/' + encodeURIComponent(id));
  if (!resp.ok) throw new Error('HTTP ' + resp.status);
  const data = await resp.json();
  loadRecipeObject(data.recipe, 'library: ' + data.name, data.id);
  $('saveName').value = data.name;
  currentRecipeLabel = data.name;
  updateBanner('library: ' + data.name);
  selectedSavedId = data.id;
  renderSavedList(data.id);
  $('deleteRecipeBtn').disabled = false;
}

$('saveRecipeBtn').addEventListener('click', async () => {
  if (!recipe) return;
  const name = $('saveName').value.trim();
  const body = {recipe};
  if (currentLibraryId) body.id = currentLibraryId;
  if (name) body.name = name;
  const btn = $('saveRecipeBtn');
  btn.disabled = true;
  try {
    const resp = await fetch('/api/generate/library', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify(body),
    });
    if (!resp.ok) throw new Error(await resp.text());
    const data = await resp.json();
    currentLibraryId = data.id;
    selectedSavedId = data.id;
    currentRecipeLabel = data.name || currentRecipeLabel;
    await loadLibrary(data.id);
    $('saveRecipeBtn').textContent = 'Update in library';
    $('bannerName').textContent = '✓ ' + currentRecipeLabel;
    const chip = $('bannerSource');
    chip.textContent = 'library: ' + currentRecipeLabel;
    chip.className = 'srcChip src-library';
    $('recipeBanner').classList.remove('fresh');
    $('bannerNote').textContent = 'Saved to the sidebar library.';
    $('deleteRecipeBtn').disabled = false;
    storeValues(collectRawValues());
    status('saved to library: ' + (data.name || data.id));
  } catch (err) {
    status('error: failed to save recipe: ' + err.message);
  } finally {
    btn.disabled = false;
  }
});

$('deleteRecipeBtn').addEventListener('click', async () => {
  const id = selectedSavedId || currentLibraryId;
  if (!id) return;
  const entry = libraryCache.find(b => b.id === id);
  if (!confirm('Delete saved recipe "' + (entry ? entry.name : id) + '" from the library?')) return;
  try {
    const resp = await fetch('/api/generate/library/' + encodeURIComponent(id), {method: 'DELETE'});
    const text = await resp.text();
    if (!resp.ok) throw new Error(text);
    if (currentLibraryId === id) currentLibraryId = null;
    selectedSavedId = null;
    await loadLibrary();
    status('deleted saved recipe: ' + (entry ? entry.name : id));
  } catch (err) {
    status('error: failed to delete recipe: ' + err.message);
  }
});

// ---------- recipes (directory tree + generation examples) ----------
function clearRecipeExamples() {
  const box = $('recipeExamples');
  if (box) box.innerHTML = '';
}

function renderRecipeExamples(recipeEntry) {
  const box = $('recipeExamples');
  if (!box) return;
  box.innerHTML = '';
  const examples = (recipeEntry && recipeEntry.examples) || [];
  if (!examples.length) return;
  const head = document.createElement('div');
  head.className = 'muted';
  head.textContent = 'Generation examples — click to apply values:';
  box.appendChild(head);
  const row = document.createElement('div');
  row.className = 'recipeExamplesRow';
  for (const ex of examples) {
    const fig = document.createElement('figure');
    fig.className = 'recipeExample';
    fig.style.margin = '0';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'secondary';
    btn.title = ex.name + (ex.hasValues ? ' (apply values)' : ' (no saved values)');
    btn.addEventListener('click', () => {
      if (ex.values) {
        applyValues(ex.values);
        scheduleStoreValues();
        status('example values applied: ' + ex.name);
      } else {
        status('example has no saved values: ' + ex.name);
      }
    });
    if (ex.imageUrl) {
      const img = document.createElement('img');
      img.src = ex.imageUrl;
      img.alt = ex.name;
      img.loading = 'lazy';
      btn.appendChild(img);
    } else {
      btn.textContent = ex.name;
    }
    const cap = document.createElement('figcaption');
    cap.className = 'recipeExampleName';
    cap.textContent = ex.name;
    fig.appendChild(btn);
    fig.appendChild(cap);
    row.appendChild(fig);
  }
  box.appendChild(row);
}

async function loadRecipeEntry(entry) {
  if (!entry || entry.error) return;
  try {
    const resp = await fetch('/api/generate/recipes/' + encodeURIComponent(entry.id));
    if (!resp.ok) throw new Error('HTTP ' + resp.status + ' ' + (await resp.text()));
    const data = await resp.json();
    loadRecipeObject(data.recipe, 'recipe: ' + data.id, null);
    currentEntryId = entry.id;
    renderRecipeTree(recipesCache);
    currentRecipeLabel = data.name || currentRecipeLabel;
    $('saveName').value = currentRecipeLabel;
    updateBanner('recipe: ' + data.id);
    $('recipeInfo').textContent = entry.description || entry.dirDescription || '';
    renderRecipeExamples(entry);
  } catch (err) {
    status('error: failed to load recipe: ' + err.message);
  }
}

// recipe の path 配列から階層ツリーを組み立てる (カテゴリは <details>、葉は recipe)。
function renderRecipeTreeLevel(prefix, recipes, container) {
  const keyOf = (r) => (r.path || []).join('/');
  const here = recipes.filter(r => keyOf(r) === prefix.join('/'));
  for (const entry of here) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'secondary recipeTreeLeaf' + (entry.id === currentEntryId ? ' active' : '');
    btn.textContent = entry.name + ' (' + (entry.paramCount || 0) + ' params' + (entry.error ? ' · unavailable' : '') + ')';
    btn.title = entry.error || entry.description || entry.entry;
    btn.disabled = !!entry.error;
    btn.addEventListener('click', () => loadRecipeEntry(entry));
    container.appendChild(btn);
  }
  const childSegs = [...new Set(
    recipes
      .map(r => (r.path || [])[prefix.length])
      .filter(s => s !== undefined)
  )].sort();
  for (const seg of childSegs) {
    const childPrefix = [...prefix, seg];
    const below = recipes.filter(r => (r.path || []).length > prefix.length && (r.path || [])[prefix.length] === seg);
    const details = document.createElement('details');
    details.open = true;
    const summary = document.createElement('summary');
    const dirEntry = below.find(r => keyOf(r) === childPrefix.join('/'));
    summary.textContent = seg + ' (' + below.length + ')';
    if (dirEntry && dirEntry.dirDescription) summary.title = dirEntry.dirDescription;
    summary.addEventListener('click', () => {
      $('recipeInfo').textContent = dirEntry ? (dirEntry.dirDescription || '') : '';
    });
    details.appendChild(summary);
    renderRecipeTreeLevel(childPrefix, below, details);
    container.appendChild(details);
  }
}

function renderRecipeTree(recipes) {
  const box = $('recipeTree');
  if (!box) return;
  box.innerHTML = '';
  const q = recipeSearchQuery;
  const filtered = q
    ? recipes.filter(r => ((r.name || '') + ' ' + (r.path || []).join('/') + ' ' + (r.description || '') + ' ' + (r.id || '')).toLowerCase().includes(q))
    : recipes;
  if (!filtered.length) {
    const div = document.createElement('div');
    div.className = 'muted';
    div.textContent = q
      ? 'No recipes match "' + q + '"'
      : 'No recipes found (check --recipe-dir / ./recipes)';
    box.appendChild(div);
    return;
  }
  renderRecipeTreeLevel([], filtered, box);
}

async function loadRecipes() {
  let data;
  try {
    const resp = await fetch('/api/generate/recipes');
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    data = await resp.json();
  } catch (e) {
    status('error: failed to load recipes: ' + e.message);
    return;
  }
  recipesCache = data.recipes || [];
  renderRecipeTree(recipesCache);
}

// Recipe 検索 (ツリーと保存済みライブラリを絞り込む)
$('recipeSearch').addEventListener('input', (e) => {
  recipeSearchQuery = (e.target.value || '').trim().toLowerCase();
  renderRecipeTree(recipesCache);
  renderSavedList(selectedSavedId);
});

// ---------- param form ----------
// 画像ファイルを受け取るパラメータか (名前・既定値・使用先ノードから判定する)
function paramPathsList(p) {
  if (Array.isArray(p.json_paths) && p.json_paths.length) return p.json_paths;
  return p.json_path ? [p.json_path] : [];
}
// ---------- メディア種別 (image / audio / video) とファイルパラメータ判定 ----------
// カスタムノードのファイル入力も対象にするため、クラス名・入力名・拡張子の
// いずれかから種別を推定する (LoadImage への接続だけが条件ではない)。
const MEDIA_EXTS = {
  image: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'avif'],
  audio: ['wav', 'mp3', 'flac', 'ogg', 'm4a', 'aac'],
  video: ['mp4', 'webm', 'mov', 'mkv', 'avi', 'm4v'],
};
function mediaKindOfFilename(name) {
  const m = String(name || '').toLowerCase().match(/\.([a-z0-9]+)$/);
  if (!m) return null;
  for (const kind of Object.keys(MEDIA_EXTS)) {
    if (MEDIA_EXTS[kind].includes(m[1])) return kind;
  }
  return null;
}
// メディア種別は descriptor の media 指定だけで決まる (推定はしない)。
function mediaKindOfParam(p) {
  return paramTypeOf(p).media || 'file';
}
function fileMatchesMediaKind(file, kind) {
  if (!file) return false;
  const byExt = mediaKindOfFilename(file.name);
  const type = file.type || '';
  if (kind && kind !== 'file') {
    if (byExt) return byExt === kind;
    return type.startsWith(kind + '/');
  }
  return !!byExt || /^(image|audio|video)\//.test(type);
}
// ファイルパラメータかは descriptor の明示指定だけで決まる (推定はしない)。
function isFileParam(p) {
  return paramTypeOf(p).widget === 'file';
}
// list のメディアファイル一覧パラメータか (要素ごとのファイル選択等)。
function isFileListParam(p) {
  const t = paramTypeOf(p);
  return t.kind === 'list' && t.element_widget === 'file';
}
// サーバの入力ファイル一覧 (種別ごとにキャッシュする)。
let inputFilesCache = {};
function fetchInputFiles(kind) {
  const k = kind && kind !== 'file' ? kind : 'all';
  const server = $('server').value.replace(/\/+$/, '');
  const key = server + '|' + k;
  if (inputFilesCache[key]) return inputFilesCache[key];
  inputFilesCache[key] = (async () => {
    try {
      const resp = await fetch('/api/generate/input-files?server=' + encodeURIComponent(server)
        + '&kind=' + encodeURIComponent(k));
      if (!resp.ok) return [];
      const data = await resp.json();
      return data.files || [];
    } catch (e) { return []; }
  })();
  return inputFilesCache[key];
}
function mediaThumbElement(kind) {
  let el;
  if (kind === 'audio') {
    el = document.createElement('audio');
    el.controls = true;
  } else if (kind === 'video') {
    el = document.createElement('video');
    el.controls = true;
    el.preload = 'metadata';
  } else {
    el = document.createElement('img');
  }
  el.loading = 'lazy';
  return el;
}
function thumbTagMatches(el, kind) {
  return (kind === 'image' && el.tagName === 'IMG')
    || (kind === 'audio' && el.tagName === 'AUDIO')
    || (kind === 'video' && el.tagName === 'VIDEO');
}
// グラフ出力ファイル (画像/動画/音声/テキスト) のサムネイル要素を作る。
// kind はサーバの収集結果 (item.kind) を優先し、無ければ拡張子で判定する。
function outputKindOfItem(item) {
  if (item && item.kind) return item.kind;
  const byExt = mediaKindOfFilename((item && item.filename) || '');
  if (byExt) return byExt;
  if (item && /\.(txt|json|md|csv|srt|vtt)$/i.test(item.filename || '')) return 'text';
  return 'image';
}
function outputThumbElement(item, onOpen) {
  const kind = outputKindOfItem(item);
  if (kind === 'video') {
    const el = document.createElement('video');
    el.src = item.url; el.controls = true; el.preload = 'metadata';
    el.title = item.filename; el.loading = 'lazy';
    return el;
  }
  if (kind === 'audio') {
    const el = document.createElement('audio');
    el.src = item.url; el.controls = true;
    el.title = item.filename;
    return el;
  }
  if (kind === 'text' || kind === 'file') {
    const a = document.createElement('a');
    a.href = item.url; a.download = item.filename;
    a.textContent = '📄 ' + item.filename;
    a.title = item.filename;
    a.className = 'outputFileLink';
    return a;
  }
  const el = document.createElement('img');
  el.src = item.url; el.alt = item.filename;
  el.title = item.filename + ' — click to enlarge';
  el.loading = 'lazy';
  el.addEventListener('error', () => el.classList.add('broken'));
  if (onOpen) el.addEventListener('click', onOpen);
  return el;
}
function fillListFileSelect(sel, files, currentValue) {
  const current = currentValue !== undefined ? currentValue : sel.value;
  sel.innerHTML = '';
  const empty = document.createElement('option');
  empty.value = ''; empty.textContent = '(no file)';
  sel.appendChild(empty);
  if (current && !files.includes(current)) {
    const o = document.createElement('option');
    o.value = current; o.textContent = current;
    sel.appendChild(o);
  }
  for (const f of files) {
    const o = document.createElement('option');
    o.value = f; o.textContent = f;
    sel.appendChild(o);
  }
  sel.value = current;
}
function syncListFileRow(name, idx) {
  const els = listItemEls(name);
  const inp = els[idx];
  if (!inp) return;
  const v = inp.value || '';
  const sel = document.querySelector(
    '.listFileSelect[data-list-for-file="' + name + '"][data-list-index="' + idx + '"]');
  if (sel && sel.value !== v) {
    if (v && ![...sel.options].some(o => o.value === v)) {
      const o = document.createElement('option');
      o.value = v; o.textContent = v;
      sel.appendChild(o);
    }
    sel.value = v;
  }
  const thumb = document.querySelector(
    '.listFileThumb[data-thumb-for="' + name + '"][data-thumb-index="' + idx + '"]');
  if (thumb) {
    const p = paramByName(name);
    const pk = p ? mediaKindOfParam(p) : 'file';
    const vk = mediaKindOfFilename(v);
    if (v && vk && (pk === 'file' || pk === vk) && thumbTagMatches(thumb, vk)) {
      const server = $('server').value.replace(/\/+$/, '');
      thumb.src = '/api/view?server=' + encodeURIComponent(server)
        + '&filename=' + encodeURIComponent(v) + '&subfolder=&type=input';
      thumb.hidden = false;
    } else {
      thumb.hidden = true;
    }
  }
}

// ファイルパラメータ (enum / str) の選択肢を ComfyUI サーバから取得し直して最新化する。
// recipe に埋め込まれた選択肢はコンパイル時点のものなので、サーバの入力ファイル一覧で置き換える。
async function populateFileSelects() {
  if (!recipe) return;
  const byKind = new Map();
  for (const p of recipe.params || []) {
    const el = $('param-' + p.name);
    if (el && el.dataset.fileParam) {
      const kind = mediaKindOfParam(p);
      if (!byKind.has(kind)) byKind.set(kind, []);
      byKind.get(kind).push(p.name);
    }
  }
  if (!byKind.size) return;
  let loaded = 0;
  // 種別ごとの取得は並列に行う (直列だと種別の数だけ /object_info の遅延が積み上がる)。
  const fetched = await Promise.all(
    [...byKind.entries()].map(async ([kind, names]) => ({ kind, names, files: await fetchInputFiles(kind) })),
  );
  for (const { kind, names, files } of fetched) {
    if (!files.length) continue; // 取れなければ元の入力 (テキスト / コンパイル時の選択肢) のまま
    loaded += files.length;
    for (const name of names) {
      const el = $('param-' + name);
      if (!el) continue;
      const current = el.value;
      let sel = el;
      if (el.tagName !== 'SELECT') {
        // テキスト入力の場合は select へ置き換える (以降は同じ要素を使い回す)。
        sel = document.createElement('select');
        sel.id = el.id;
        sel.dataset.kind = el.dataset.kind || '';
        sel.dataset.fileParam = '1';
        if (el.parentNode) el.parentNode.replaceChild(sel, el);
      }
      fillListFileSelect(sel, files, current);
      updateFileThumb(name);
    }
  }
  if (loaded) status('media file list loaded from the server (' + loaded + ' files)');
}

// アップロード等でファイル一覧が変わった後に全候補をリフレッシュする。
function refreshAllFileCandidates() {
  inputFilesCache = {};
  populateFileSelects();
  document.querySelectorAll('.listFileSelect').forEach(sel => {
    if (!sel.isConnected) return;
    const p = paramByName(sel.dataset.listForFile);
    const kind = p ? mediaKindOfParam(p) : 'file';
    fetchInputFiles(kind).then(files => {
      if (!sel.isConnected) return;
      const idx = parseInt(sel.dataset.listIndex || '0', 10);
      const els = listItemEls(sel.dataset.listForFile);
      const cur = els[idx] ? els[idx].value : sel.value;
      fillListFileSelect(sel, files, cur);
    });
  });
}

function buildForm(restoreValues) {
  destroyCustomWidgetInstances();
  const form = $('params');
  form.innerHTML = '';
  for (const p of recipe.params || []) {
    const wrap = document.createElement('div');
    wrap.className = 'paramCard';
    if (!hasAnyPaths(p) && !isToggleParam(p)) wrap.classList.add('unused');
    const t = paramTypeOf(p);
    const isFileList = isFileListParam(p);
    const isFile = isFileParam(p) || isFileList;
    if (isFile) wrap.classList.add('fileDropZone');
    const label = document.createElement('label');
    label.textContent = p.name;
    label.htmlFor = 'param-' + p.name;
    if (!hasAnyPaths(p) && !isToggleParam(p)) {
      const badge = document.createElement('span');
      badge.className = 'badge';
      badge.textContent = 'unused — no effect';
      label.appendChild(badge);
    }
    const usage = firstUsage(p);
    if (usage) {
      const uh = document.createElement('span');
      uh.className = 'usageHint';
      uh.textContent = usage.class + '.' + usage.input;
      uh.title = 'first usage in the graph';
      label.appendChild(uh);
    }
    let input;
    const range = numericRangeOf(p);
    const isCustom = isCustomWidgetParam(p);
    if (isCustom) {
      // フォールバック入力: plugin が mount できたらホスト側で隠す (10 §3.3)。
      // 値は宣言型のまま保持し、collectValues / applyValues は従来経路のまま効く。
      if (t.kind === 'bool') {
        input = document.createElement('input');
        input.type = 'checkbox';
        input.checked = !!p.default;
      } else if (t.kind === 'list') {
        input = document.createElement('input');
        input.type = 'text';
        input.value = JSON.stringify(Array.isArray(p.default) ? p.default : []);
      } else {
        input = document.createElement('input');
        input.type = 'text';
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      }
    } else if (t.kind === 'enum') {
      if (t.widget === 'radio') {
        // 隠し入力 + ラジオ群 (buildRadioGroup)。値は従来通り hidden 経由。
        input = document.createElement('input');
        input.type = 'text'; input.hidden = true;
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      } else {
        input = document.createElement('select');
        for (const opt of t.options || []) {
          const o = document.createElement('option');
          o.value = String(opt); o.textContent = String(opt);
          input.appendChild(o);
        }
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
        if (isFile) input.dataset.fileParam = '1';
      }
    } else if (t.kind === 'bool') {
      input = document.createElement('input');
      input.type = 'checkbox';
      // グラフを切り替えるトグル param は常にスイッチとして出す。
      if (t.widget === 'toggle' || isToggleParam(p)) input.className = 'toggleSwitch';
      input.checked = !!p.default;
    } else if (t.kind === 'str') {
      if (t.multiline || t.widget === 'textarea') { input = document.createElement('textarea'); input.rows = /prompt|text/.test(p.name) ? 6 : 4; }
      else { input = document.createElement('input'); input.type = 'text'; }
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      if (!t.multiline && isFile) input.dataset.fileParam = '1';
    } else if (t.kind === 'color') {
      input = document.createElement('input');
      input.type = 'text';
      input.value = (p.default !== null && p.default !== undefined) ? String(p.default) : '#000000';
    } else if (t.kind === 'int' || t.kind === 'float' || t.kind === 'seed') {
      input = document.createElement('input');
      input.type = 'number';
      input.step = range ? String(range.step) : (t.kind === 'float' ? 'any' : '1');
      if (typeof t.min === 'number' && t.kind !== 'seed') input.min = String(t.min);
      if (typeof t.max === 'number' && t.kind !== 'seed' && Math.abs(t.max) < 1e15) input.max = String(t.max);
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
    } else if (t.kind === 'list') {
      input = document.createElement('input');
      input.type = 'text'; input.hidden = true;
      input.value = JSON.stringify(Array.isArray(p.default) ? p.default : []);
    } else {
      input = document.createElement('input');
      input.type = 'text';
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
    }
    input.id = 'param-' + p.name;
    input.dataset.kind = t.kind || '';
    wrap.appendChild(label);
    if (!isCustom && (t.kind === 'int' || t.kind === 'float' || t.kind === 'seed')) {
      const row = document.createElement('div');
      row.className = 'numRow';
      if (range) {
        const slider = document.createElement('input');
        slider.type = 'range';
        slider.id = 'param-' + p.name + '-slider';
        slider.dataset.sliderFor = p.name;
        slider.min = String(range.min); slider.max = String(range.max); slider.step = String(range.step);
        if (input.value !== '') slider.value = input.value;
        slider.title = fmtRangeNum(range.min) + ' … ' + fmtRangeNum(range.max);
        row.appendChild(slider);
      }
      row.appendChild(input);
      // dice (random) は seed 専用。通常の数値 param には付けない。
      if (t.kind === 'seed') {
        const dice = document.createElement('button');
        dice.type = 'button';
        dice.className = 'miniBtn';
        dice.textContent = '🎲';
        dice.dataset.diceFor = p.name;
        dice.title = 'Random seed';
        row.appendChild(dice);
      }
      wrap.appendChild(row);
      if (range) {
        const hint = document.createElement('div');
        hint.className = 'rangeHint';
        hint.textContent = fmtRangeNum(range.min) + ' … ' + fmtRangeNum(range.max)
          + (typeof t.step === 'number' ? ' · step ' + t.step : '')
          + (t.max_exclusive ? ' · max exclusive' : '');
        wrap.appendChild(hint);
      }
    } else {
      wrap.appendChild(input);
    }
    if (isCustom) {
      const host = document.createElement('div');
      host.className = 'customWidgetHost';
      host.dataset.customFor = p.name;
      wrap.appendChild(host);
      mountCustomWidget(p, host, input);
    }
    if (t.kind === 'list' && !isCustom) {
      if (t.widget === 'tags') wrap.appendChild(buildTagsEditor(p, input));
      else {
        wrap.appendChild(buildListEditor(p));
        syncListHidden(p.name);
      }
    }
    if (t.kind === 'enum' && t.widget === 'radio' && !isCustom) {
      wrap.appendChild(buildRadioGroup(p, input));
    }
    if (t.kind === 'bool' && (t.on || t.off)) {
      const hint = document.createElement('div');
      hint.className = 'paramHint';
      hint.textContent = (t.on || 'true') + ' / ' + (t.off || 'false');
      wrap.appendChild(hint);
    }
    if (isToggleParam(p)) {
      const hint = document.createElement('div');
      hint.className = 'toggleHint';
      hint.textContent = 'graph toggle — ON/OFF でグラフ自体が切り替わります (compile 時の既定: ' + (!!p.default ? 'ON' : 'OFF') + ')';
      wrap.appendChild(hint);
    }
    if (t.kind === 'color' && !isCustom) {
      const row = document.createElement('div');
      row.className = 'colorRow';
      const picker = document.createElement('button');
      picker.type = 'button';
      picker.className = 'colorSwatchBtn';
      picker.dataset.colorPickerFor = p.name;
      picker.title = 'Pick a color (Oklch plane + hue bar; RGB/HSL/Oklch/CMYK). Output format is decided by .to_str/.to_int(fmt = ...) in the graph';
      const parsed = parseColorString(input.value);
      setColorSwatch(picker, parsed ? hexOf(parsed.r, parsed.g, parsed.b) : '#000000');
      picker.addEventListener('click', () => {
        openColorPicker(picker, input.value, (hex) => {
          input.value = hex;
          setColorSwatch(picker, hex);
          input.dispatchEvent(new Event('input', { bubbles: true }));
        });
      });
      row.appendChild(picker);
      wrap.appendChild(row);
    }
    if (t.kind === 'enum' && !isFile && !isCustom && t.widget !== 'radio') {
      const row = document.createElement('div');
      row.className = 'fileTools';
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'miniBtn';
      b.dataset.comboRefresh = p.name;
      b.textContent = '↻ options';
      b.title = 'Re-fetch this combo\'s options from the ComfyUI server (e.g. after adding a checkpoint)';
      row.appendChild(b);
      wrap.appendChild(row);
    }
    if (isFile) {
      // list 画像パラメータは要素ごとにツールを持つため単体用ツールは付けない。
      if (!isFileList) wrap.appendChild(buildFileTools(p));
      wrap.addEventListener('dragover', (e) => {
        if (e.dataTransfer && [...e.dataTransfer.types].includes('Files')) {
          e.preventDefault();
          wrap.classList.add('dragOver');
        }
      });
      wrap.addEventListener('dragleave', () => wrap.classList.remove('dragOver'));
      wrap.addEventListener('drop', (e) => {
        wrap.classList.remove('dragOver');
        const file = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
        if (file && fileMatchesMediaKind(file, mediaKindOfParam(p))) {
          e.preventDefault();
          e.stopPropagation();
          if (isFileList) uploadImageFileToList(p.name, file, 'drop', null);
          else uploadImageFileToParam(p.name, file, 'drop');
        }
      });
    }
    if (t.kind === 'seed' && p.control === 'randomize' && !isCustom) {
      const cbWrap = document.createElement('div');
      const cb = document.createElement('input');
      cb.type = 'checkbox'; cb.id = 'param-' + p.name + '-random'; cb.checked = true;
      const cbLabel = document.createElement('label');
      cbLabel.htmlFor = cb.id; cbLabel.style.display = 'inline'; cbLabel.textContent = ' randomize';
      cbWrap.appendChild(cb); cbWrap.appendChild(cbLabel);
      wrap.appendChild(cbWrap);
    }
    if (t.tooltip) {
      const hint = document.createElement('div');
      hint.className = 'paramHint';
      hint.textContent = t.tooltip;
      wrap.appendChild(hint);
    }
    form.appendChild(wrap);
  }
  if (restoreValues) applyValues(restoreValues);
  applyVariantVisibility();
  $('promptPreview').hidden = true;
  fillBatchParamSelects();
  loadPresets();
}

// ---------- radio / tags コントロール (@ui(radio) / @ui(tags)) ----------
// どちらも値の保持は従来の隠し入力 (param-<name>) 経由で、collectValues は無変更。
function buildRadioGroup(p, hiddenEl) {
  const t = paramTypeOf(p);
  const wrap = document.createElement('div');
  wrap.className = 'radioGroup';
  const opts = Array.isArray(t.options) ? t.options : [];
  if (!opts.length) {
    const s = document.createElement('span');
    s.className = 'muted';
    s.textContent = '(no options in recipe)';
    wrap.appendChild(s);
    return wrap;
  }
  for (const opt of opts) {
    const lab = document.createElement('label');
    lab.className = 'radioOpt';
    const radio = document.createElement('input');
    radio.type = 'radio';
    radio.name = 'param-' + p.name + '-radio';
    radio.value = String(opt);
    radio.checked = hiddenEl.value === String(opt);
    radio.addEventListener('change', () => {
      hiddenEl.value = radio.value;
      hiddenEl.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const text = document.createElement('span');
    text.textContent = String(opt);
    lab.appendChild(radio);
    lab.appendChild(text);
    wrap.appendChild(lab);
  }
  return wrap;
}
function syncRadioGroup(p) {
  const el = $('param-' + p.name);
  if (!el) return;
  document.querySelectorAll('input[type="radio"][name="param-' + p.name + '-radio"]').forEach(r => {
    r.checked = (r.value === el.value);
  });
}
function tagValuesOf(hiddenEl) {
  try {
    const v = JSON.parse(hiddenEl ? hiddenEl.value : '[]');
    return Array.isArray(v) ? v.map(x => String(x)) : [];
  } catch (e) { return []; }
}
function writeTagValues(hiddenEl, arr) {
  hiddenEl.value = JSON.stringify(arr);
  hiddenEl.dispatchEvent(new Event('input', { bubbles: true }));
}
function renderTagChips(holder, hiddenEl) {
  holder.innerHTML = '';
  const vals = tagValuesOf(hiddenEl);
  if (!vals.length) {
    const s = document.createElement('span');
    s.className = 'muted';
    s.textContent = '(no values)';
    holder.appendChild(s);
    return;
  }
  vals.forEach((v, i) => {
    const chip = document.createElement('span');
    chip.className = 'tagChip';
    chip.textContent = v;
    const x = document.createElement('button');
    x.type = 'button';
    x.className = 'miniBtn';
    x.textContent = '×';
    x.title = 'Remove ' + v;
    x.addEventListener('click', () => {
      const next = tagValuesOf(hiddenEl);
      next.splice(i, 1);
      writeTagValues(hiddenEl, next);
      renderTagChips(holder, hiddenEl);
    });
    chip.appendChild(x);
    holder.appendChild(chip);
  });
}
function syncTagsFromHidden(p) {
  const hidden = $('param-' + p.name);
  const holder = document.getElementById('param-' + p.name + '-tags');
  if (hidden && holder) renderTagChips(holder, hidden);
}
function buildTagsEditor(p, hiddenEl) {
  const wrap = document.createElement('div');
  wrap.className = 'tagsEditor';
  const holder = document.createElement('div');
  holder.className = 'tagChips';
  holder.id = 'param-' + p.name + '-tags';
  wrap.appendChild(holder);
  const row = document.createElement('div');
  row.className = 'tagAddRow';
  const inp = document.createElement('input');
  inp.type = 'text';
  inp.className = 'tagAddInput';
  inp.placeholder = 'add a value… (Enter)';
  inp.setAttribute('aria-label', p.name + ' new tag');
  const add = document.createElement('button');
  add.type = 'button';
  add.className = 'miniBtn';
  add.textContent = 'Add';
  const addNow = () => {
    const v = inp.value;
    if (!v.trim()) return;
    const vals = tagValuesOf(hiddenEl);
    if (vals.includes(v)) return;
    vals.push(v);
    inp.value = '';
    writeTagValues(hiddenEl, vals);
    renderTagChips(holder, hiddenEl);
    inp.focus();
  };
  add.addEventListener('click', addNow);
  inp.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') { e.preventDefault(); addNow(); }
  });
  row.appendChild(inp);
  row.appendChild(add);
  wrap.appendChild(row);
  renderTagChips(holder, hiddenEl);
  return wrap;
}

// ---------- list param editor ----------
function listElementWidget(p) {
  return paramTypeOf(p).element_widget || null;
}
function listElementKind(p) {
  const t = paramTypeOf(p);
  if (t.element_kind) return t.element_kind;
  const d = Array.isArray(p.default) ? p.default[0] : undefined;
  if (typeof d === 'number') return Number.isInteger(d) ? 'int' : 'float';
  if (typeof d === 'boolean') return 'bool';
  return 'str';
}
function coerceListValue(raw, kind) {
  if (kind === 'int') { const v = parseInt(raw, 10); return isNaN(v) ? raw : v; }
  if (kind === 'float') { const v = parseFloat(raw); return isNaN(v) ? raw : v; }
  if (kind === 'bool') return raw === true || raw === 'true';
  return raw;
}
function listItemEls(name) {
  return [...document.querySelectorAll('.listElem[data-list-for="' + name + '"]')];
}
function listItemsOf(name) {
  return listItemEls(name).map(el =>
    el.type === 'checkbox' ? el.checked : coerceListValue(el.value, el.dataset.elemKind));
}
function syncListHidden(name) {
  const main = $('param-' + name);
  if (main) main.value = JSON.stringify(listItemsOf(name));
}
function renderListItems(p, arr, holderEl) {
  // 生成途中の editor はまだ DOM 未接続のため、holderEl が渡された場合はそちらを使う
  // (getElementById では detached な要素を引けない)。
  const holder = holderEl || $('param-' + p.name + '-items');
  if (!holder) return;
  holder.innerHTML = '';
  const kind = listElementKind(p);
  const items = (Array.isArray(arr) && arr.length) ? arr : [''];
  items.forEach((v, i) => {
    const row = document.createElement('div');
    row.className = 'listItemRow';
    const inp = document.createElement('input');
    if (kind === 'bool') {
      inp.type = 'checkbox';
      inp.checked = (v === true || v === 'true');
    } else {
      inp.type = (kind === 'int' || kind === 'float') ? 'number' : 'text';
      if (kind === 'float') inp.step = 'any';
    }
    inp.className = 'listElem';
    inp.dataset.listFor = p.name;
    inp.dataset.elemKind = kind;
    inp.value = (v === null || v === undefined) ? '' : String(v);
    inp.setAttribute('aria-label', p.name + ' element ' + (i + 1));
    const rm = document.createElement('button');
    rm.type = 'button'; rm.className = 'miniBtn'; rm.textContent = '×';
    rm.dataset.listRemove = p.name; rm.dataset.listIndex = String(i);
    rm.title = 'Remove element';
    if (listElementWidget(p) === 'color') {
      const sw = document.createElement('button');
      sw.type = 'button';
      sw.className = 'listColorSwatchBtn';
      sw.dataset.colorListFor = p.name;
      sw.dataset.listIndex = String(i);
      const parsed = parseColorString(String(v ?? ''));
      setColorSwatch(sw, parsed ? hexOf(parsed.r, parsed.g, parsed.b) : '#000000');
      sw.title = 'Pick a color for element ' + (i + 1) + ' (color chart)';
      sw.addEventListener('click', () => {
        openColorPicker(sw, inp.value, (hex) => {
          inp.value = hex;
          setColorSwatch(sw, hex);
          inp.dispatchEvent(new Event('input', { bubbles: true }));
        });
      });
      row.appendChild(sw);
    }
    row.appendChild(inp);
    if (isFileListParam(p)) {
      const sel = document.createElement('select');
      sel.className = 'listFileSelect';
      sel.dataset.listForFile = p.name;
      sel.dataset.listIndex = String(i);
      sel.title = 'Choose an input media file from the server';
      row.appendChild(sel);
      fetchInputFiles(mediaKindOfParam(p)).then(files => {
        if (sel.isConnected) { fillListFileSelect(sel, files); sel.value = inp.value; }
      });
      const lab = document.createElement('label');
      lab.className = 'fileUpBtn';
      lab.textContent = '⬆';
      lab.title = 'Upload a media file for this element';
      const fin = document.createElement('input');
      fin.type = 'file'; fin.accept = acceptForMediaKind(mediaKindOfParam(p)); fin.hidden = true;
      fin.dataset.uploadListFor = p.name;
      fin.dataset.uploadListIndex = String(i);
      lab.appendChild(fin);
      row.appendChild(lab);
      const thumb = mediaThumbElement(mediaKindOfParam(p));
      thumb.className = 'listFileThumb';
      thumb.hidden = true;
      thumb.dataset.thumbFor = p.name;
      thumb.dataset.thumbIndex = String(i);
      thumb.addEventListener('error', () => { thumb.hidden = true; });
      row.appendChild(thumb);
    }
    row.appendChild(rm);
    holder.appendChild(row);
    if (isFileListParam(p)) syncListFileRow(p.name, i);
  });
}
function setListItemsValues(name, arr) {
  const els = listItemEls(name);
  if (els.length === arr.length) {
    els.forEach((el, i) => {
      // 入力中の要素は潰さない ("0." の途中等)。同じ値ならそのままにする。
      const cur = el.type === 'checkbox'
        ? el.checked
        : coerceListValue(el.value, el.dataset.elemKind);
      if (el === document.activeElement && cur === arr[i]) return;
      if (el.type === 'checkbox') el.checked = (arr[i] === true || arr[i] === 'true');
      else el.value = String(arr[i]);
    });
    const p0 = paramByName(name);
    if (p0 && isFileListParam(p0)) els.forEach((_, i) => syncListFileRow(name, i));
  } else {
    const p = paramByName(name);
    if (p) renderListItems(p, arr);
  }
  syncListHidden(name);
}
function syncListItemsFromHidden(p) {
  const el = $('param-' + p.name);
  if (!el) return;
  let arr = null;
  try { arr = JSON.parse(el.value); } catch (e) {}
  renderListItems(p, Array.isArray(arr) ? arr : []);
}
function buildListEditor(p) {
  const wrap = document.createElement('div');
  const holder = document.createElement('div');
  holder.className = 'listItems';
  holder.id = 'param-' + p.name + '-items';
  wrap.appendChild(holder);
  const add = document.createElement('button');
  add.type = 'button'; add.className = 'miniBtn'; add.style.marginTop = '.35rem';
  add.dataset.listAdd = p.name;
  add.textContent = '+ Add element';
  wrap.appendChild(add);
  renderListItems(p, Array.isArray(p.default) ? p.default : [], holder);
  return wrap;
}


// ---------- file param tools ----------
function acceptForMediaKind(kind) {
  if (kind === 'image') return 'image/*';
  if (kind === 'audio') return 'audio/*';
  if (kind === 'video') return 'video/*';
  return Object.values(MEDIA_EXTS).flat().map(e => '.' + e).join(',');
}
function buildFileTools(p) {
  const kind = mediaKindOfParam(p);
  const outer = document.createElement('div');
  const tools = document.createElement('div');
  tools.className = 'fileTools';
  const lab = document.createElement('label');
  lab.className = 'fileUpBtn';
  lab.textContent = kind === 'image' ? '⬆ Upload image…' : '⬆ Upload file…';
  lab.title = 'Upload the selected file to the ComfyUI input folder';
  const fin = document.createElement('input');
  fin.type = 'file';
  fin.accept = acceptForMediaKind(kind);
  fin.hidden = true;
  fin.id = 'param-' + p.name + '-upload';
  fin.dataset.uploadFor = p.name;
  lab.appendChild(fin);
  tools.appendChild(lab);
  const latest = document.createElement('button');
  latest.type = 'button'; latest.className = 'miniBtn';
  latest.dataset.useLatest = p.name;
  latest.textContent = 'Use latest output';
  latest.title = 'Copy the most recent generated media into the input folder and select it';
  tools.appendChild(latest);
  const hint = document.createElement('span');
  hint.className = 'muted';
  hint.textContent = 'or drop / paste (Ctrl+V) a file';
  tools.appendChild(hint);
  outer.appendChild(tools);
  const thumb = mediaThumbElement(kind);
  thumb.className = 'fileThumb';
  thumb.id = 'param-' + p.name + '-thumb';
  thumb.hidden = true;
  thumb.addEventListener('error', () => { thumb.hidden = true; });
  outer.appendChild(thumb);
  return outer;
}
function updateFileThumb(name) {
  const el = $('param-' + name);
  const thumb = $('param-' + name + '-thumb');
  if (!el || !thumb) return;
  const v = el.value || '';
  const p = paramByName(name);
  const pk = p ? mediaKindOfParam(p) : 'file';
  const vk = mediaKindOfFilename(v);
  if (v && vk && (pk === 'file' || pk === vk) && thumbTagMatches(thumb, vk)) {
    const server = $('server').value.replace(/\/+$/, '');
    thumb.src = '/api/view?server=' + encodeURIComponent(server)
      + '&filename=' + encodeURIComponent(v) + '&subfolder=&type=input';
    thumb.hidden = false;
  } else {
    thumb.hidden = true;
  }
}
function pickFileParamFor(file) {
  const fk = mediaKindOfFilename(file && file.name)
    || (((file && file.type) || '').split('/')[0] || null);
  const matches = (p) => {
    const k = mediaKindOfParam(p);
    return k === 'file' || !fk || k === fk;
  };
  if (lastFileParamName && paramByName(lastFileParamName) && matches(paramByName(lastFileParamName))) {
    return lastFileParamName;
  }
  const found = ((recipe && recipe.params) || []).find(
    p => (isFileParam(p) || isFileListParam(p)) && matches(p));
  return found ? found.name : firstFileParamName();
}
// ファイル/画像を受け取れるパラメータ候補 (kind に合うもの。kind 省略時は全て)。
function fileParamCandidates(kind) {
  return ((recipe && recipe.params) || []).filter(p => {
    if (!(isFileParam(p) || isFileListParam(p) || (paramTypeOf(p) && paramTypeOf(p).upload))) return false;
    const k = mediaKindOfParam(p);
    return !kind || k === 'file' || k === kind;
  });
}
let paramChooserResolve = null;
function closeParamChooser(name) {
  $('paramChooser').classList.add('hidden');
  const resolve = paramChooserResolve;
  paramChooserResolve = null;
  if (resolve) resolve(name);
}
$('paramChooserCancel').addEventListener('click', () => closeParamChooser(null));
// 複数の投入先があるときだけ選んでもらう (0件は null、1件はそのまま返す)。
function chooseFileParam(candidates, label) {
  if (!candidates.length) return Promise.resolve(null);
  if (candidates.length === 1) return Promise.resolve(candidates[0].name);
  return new Promise((resolve) => {
    paramChooserResolve = resolve;
    const list = $('paramChooserList');
    list.innerHTML = '';
    $('paramChooserTitle').textContent = (label || 'Send file') + ' — choose target parameter:';
    for (const p of candidates) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'secondary paramChooserBtn';
      const curEl = $('param-' + p.name);
      const cur = curEl ? curEl.value : '';
      const usage = firstUsage(p);
      btn.textContent = p.name
        + (p.name === lastFileParamName ? ' (last used)' : '')
        + (usage ? ' — ' + usage.class + '.' + usage.input : '')
        + (cur ? ' · current: ' + cur : '');
      btn.addEventListener('click', () => closeParamChooser(p.name));
      list.appendChild(btn);
    }
    $('paramChooser').classList.remove('hidden');
  });
}
// 貼り付け/ドロップされたファイルの投入先を決める (複数候補があれば選択UI)。
async function pickFileParamInteractive(file) {
  const fk = mediaKindOfFilename(file && file.name)
    || (((file && file.type) || '').split('/')[0] || null);
  const candidates = fileParamCandidates(fk);
  if (!candidates.length) return firstFileParamName();
  return chooseFileParam(candidates, 'Upload ' + ((file && file.name) || 'file'));
}
function firstFileParamName() {
  const p = ((recipe && recipe.params) || []).find(x => isFileParam(x) || paramTypeOf(x).upload || isFileListParam(x));
  return p ? p.name : null;
}
function setFileParamValue(name, value) {
  lastFileParamName = name;
  const p = paramByName(name);
  // 画像リストパラメータへは要素として追加する。
  if (p && isFileListParam(p)) {
    const items = listItemsOf(name).filter(v => v !== '');
    items.push(value);
    renderListItems(p, items);
    syncListHidden(name);
    scheduleStoreValues();
    return;
  }
  const el = $('param-' + name);
  if (!el) return;
  if (el.tagName === 'SELECT') {
    if (![...el.options].some(o => o.value === value)) {
      const o = document.createElement('option');
      o.value = value; o.textContent = value;
      el.prepend(o);
    }
    el.value = value;
  } else {
    el.value = value;
  }
  syncParamControl(paramByName(name));
  scheduleStoreValues();
}
function defaultUploadName(file) {
  if (file && file.name && file.name.includes('.')) return file.name;
  const ext = ((file && file.type) || '').split('/')[1] || 'png';
  const stamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
  return 'upload-' + stamp + '.' + (ext === 'jpeg' ? 'jpg' : ext);
}
async function uploadImageRaw(file) {
  const server = $('server').value.replace(/\/+$/, '');
  const resp = await fetch('/api/generate/upload-image?server=' + encodeURIComponent(server)
    + '&filename=' + encodeURIComponent(file.name || defaultUploadName(file)), {
    method: 'POST',
    headers: { 'Content-Type': file.type || 'application/octet-stream' },
    body: file,
  });
  const data = await resp.json().catch(() => null);
  if (!resp.ok || !data || !data.value) {
    throw new Error((data && data.error) || ('HTTP ' + resp.status));
  }
  return data.value;
}
async function uploadImageFileToParam(name, file, sourceLabel) {
  status('uploading ' + (file.name || 'image') + ' to the ComfyUI input folder…');
  try {
    const value = await uploadImageRaw(file);
    setFileParamValue(name, value);
    refreshAllFileCandidates();
    status('uploaded → input/' + value + ' (' + (sourceLabel || file.name) + ')');
  } catch (e) {
    status('error: upload failed: ' + e.message);
  }
}
// 画像リストの要素 (index 指定) または末尾へアップロード結果を入れる。
async function uploadImageFileToList(name, file, sourceLabel, index) {
  status('uploading ' + (file.name || 'image') + ' to the ComfyUI input folder…');
  try {
    const value = await uploadImageRaw(file);
    const p = paramByName(name);
    if (!p) return;
    const items = listItemsOf(name);
    if (index !== null && index !== undefined && index >= 0 && index < items.length) {
      items[index] = value;
    } else if (!(items.length === 1 && items[0] === '')) {
      items.push(value);
    } else {
      items[0] = value;
    }
    renderListItems(p, items);
    syncListHidden(name);
    scheduleStoreValues();
    refreshAllFileCandidates();
    status('uploaded → input/' + value + ' (' + (sourceLabel || file.name) + ')');
  } catch (e) {
    status('error: upload failed: ' + e.message);
  }
}
async function useAsInputForParam(name, refBody) {
  const server = $('server').value.replace(/\/+$/, '');
  status('copying previous output into the ComfyUI input folder…');
  try {
    const resp = await fetch('/api/generate/use-as-input', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...refBody, server }),
    });
    const data = await resp.json().catch(() => null);
    if (!resp.ok || !data || !data.value) {
      throw new Error((data && data.error) || ('HTTP ' + resp.status));
    }
    setFileParamValue(name, data.value);
    refreshAllFileCandidates();
    status('using previous output as input: ' + data.value + ' (param "' + name + '")');
  } catch (e) {
    status('error: failed to use output as input: ' + e.message);
  }
}
async function useAsInputForEntry(entry, imageIndex) {
  const img = ((entry && entry.images) || [])[imageIndex || 0];
  const kind = (img && mediaKindOfFilename(img.filename || '')) || 'image';
  const candidates = fileParamCandidates(kind);
  if (!candidates.length) {
    status('error: load a recipe with an image parameter first, then use a generated output as its input');
    return;
  }
  const target = await chooseFileParam(candidates, 'Use output as input');
  if (!target) {
    status('use as input cancelled');
    return;
  }
  useAsInputForParam(target, { historyId: entry.id, imageIndex: imageIndex || 0 });
}
async function refreshComboOptions(p) {
  const usage = firstUsage(p);
  const el = $('param-' + p.name);
  if (!usage || !el || el.tagName !== 'SELECT') return;
  const server = $('server').value.replace(/\/+$/, '');
  status('refreshing options for ' + p.name + ' from the server…');
  try {
    const resp = await fetch('/api/generate/combo-options?server=' + encodeURIComponent(server)
      + '&class=' + encodeURIComponent(usage.class) + '&input=' + encodeURIComponent(usage.input));
    const data = await resp.json().catch(() => null);
    if (!resp.ok || !data || !Array.isArray(data.options) || !data.options.length) {
      throw new Error((data && data.error) || ('HTTP ' + resp.status + ' (no options)'));
    }
    const current = el.value;
    el.innerHTML = '';
    const values = data.options.map(o => String(o));
    if (current && !values.includes(current)) {
      const o = document.createElement('option');
      o.value = current; o.textContent = current;
      el.appendChild(o);
    }
    for (const v of values) {
      const o = document.createElement('option');
      o.value = v; o.textContent = v;
      el.appendChild(o);
    }
    if (current) el.value = current;
    scheduleStoreValues();
    status('options refreshed for ' + p.name + ' (' + values.length + ')');
  } catch (e) {
    status('error: failed to refresh options: ' + e.message);
  }
}

// ---------- values <-> controls ----------
function syncParamControl(p) {
  if (!p) return;
  const el = $('param-' + p.name);
  if (!el) return;
  const t = paramTypeOf(p);
  if (t.widget === 'custom') {
    const rec = customWidgetInstances.get(p.name);
    if (rec && rec.setValue) rec.setValue(decodeParamValue(p));
    return;
  }
  const kind = el.dataset.kind || t.kind || '';
  if (kind === 'int' || kind === 'float' || kind === 'seed') {
    const sl = $('param-' + p.name + '-slider');
    if (sl && el.value !== '') sl.value = el.value;
  }
  if (kind === 'list') {
    if (t.widget === 'tags') syncTagsFromHidden(p);
    else syncListItemsFromHidden(p);
  }
  if (kind === 'enum' && t.widget === 'radio') syncRadioGroup(p);
  if (kind === 'color') {
    const picker = document.querySelector('[data-color-picker-for="' + p.name + '"]');
    const parsed = picker ? parseColorString(el.value) : null;
    if (picker && parsed) setColorSwatch(picker, hexOf(parsed.r, parsed.g, parsed.b));
  }
  if (el.dataset.fileParam) updateFileThumb(p.name);
}
// DYNAMICCOMBO サブ入力 param (`variant` 付き) の表示を親 param の選択肢で切り替える。
// 非表示でも値は収集・パッチされる (サーバは非選択のサブキーを無視するため無害)。
function paramCurrentStringValue(p) {
  const el = $('param-' + p.name);
  if (!el) return null;
  if (el.dataset.kind === 'bool') return el.checked ? 'true' : 'false';
  return el.value;
}
function applyVariantVisibility() {
  if (!recipe) return;
  for (const p of recipe.params || []) {
    const v = p.variant;
    if (!v || !v.param) continue;
    const parent = paramByName(v.param);
    const el = $('param-' + p.name);
    if (!parent || !el) continue;
    const cur = paramCurrentStringValue(parent);
    const show = cur !== null && (v.values || []).map(String).includes(cur);
    const wrap = el.closest('.paramCard');
    if (wrap) wrap.style.display = show ? '' : 'none';
  }
}
function applyValues(values) {
  for (const p of recipe.params || []) {
    if (!(p.name in values)) continue;
    const el = $('param-' + p.name);
    if (!el) continue;
    if (el.dataset.kind === 'bool') el.checked = !!values[p.name];
    else if (el.dataset.kind === 'list') el.value = JSON.stringify(values[p.name]);
    else el.value = String(values[p.name]);
    syncParamControl(p);
  }
  applyVariantVisibility();
}
function validateValues(values) {
  for (const p of recipe.params || []) {
    const el = $('param-' + p.name);
    if (el) el.classList.remove('invalid');
    const t = paramTypeOf(p);
    if (!['int', 'float'].includes(t.kind)) continue;
    const v = values[p.name];
    if (v === undefined) continue;
    let bad = null;
    if (t.kind === 'int' && !Number.isInteger(v)) bad = p.name + ': ' + v + ' is not an integer';
    else if (typeof t.min === 'number' && v < t.min) bad = p.name + ': ' + v + ' is below min ' + t.min;
    else if (typeof t.max === 'number' && (t.max_exclusive ? v >= t.max : v > t.max)) bad = p.name + ': ' + v + ' is above max ' + t.max;
    if (bad) {
      if (el) el.classList.add('invalid');
      return bad;
    }
  }
  return null;
}
function collectListValue(el) {
  try {
    const v = JSON.parse(el.value);
    return Array.isArray(v) ? v : el.value;
  } catch (e) { return el.value; }
}

// 実際に投げる値 (seed randomize を実値化する)。生成時は必ず1回だけ呼んで共有する。
function collectValues() {
  const values = {};
  for (const p of recipe.params || []) {
    const el = $('param-' + p.name);
    if (!el) continue;
    const kind = el.dataset.kind;
    if (kind === 'bool') { values[p.name] = el.checked; continue; }
    if (kind === 'list') { values[p.name] = collectListValue(el); continue; }
    if (kind === 'int' || kind === 'seed') {
      const rnd = $('param-' + p.name + '-random');
      if (rnd && rnd.checked) { values[p.name] = randomSeedValue(); continue; }
      if (el.value === '') continue;
      values[p.name] = parseInt(el.value, 10); continue;
    }
    if (kind === 'float') {
      if (el.value === '') continue;
      values[p.name] = parseFloat(el.value); continue;
    }
    values[p.name] = el.value;
  }
  return values;
}

// 保存用 (randomize の実値を焼き込まない入力そのものの値)
function collectRawValues() {
  const values = {};
  for (const p of (recipe && recipe.params) || []) {
    const el = $('param-' + p.name);
    if (!el) continue;
    const kind = el.dataset.kind;
    if (kind === 'bool') { values[p.name] = el.checked; continue; }
    if (kind === 'list') { values[p.name] = collectListValue(el); continue; }
    if (kind === 'int' || kind === 'seed') {
      if (el.value === '') continue;
      values[p.name] = parseInt(el.value, 10); continue;
    }
    if (kind === 'float') {
      if (el.value === '') continue;
      values[p.name] = parseFloat(el.value); continue;
    }
    values[p.name] = el.value;
  }
  return values;
}
// randomize で振った seed は入力へ書き戻す (再現できるように)
function writeBackRandomSeeds(values) {
  for (const p of (recipe && recipe.params) || []) {
    if (paramTypeOf(p).kind !== 'seed') continue;
    const rnd = $('param-' + p.name + '-random');
    const el = $('param-' + p.name);
    if (rnd && rnd.checked && el && values[p.name] !== undefined) el.value = String(values[p.name]);
  }
}

$('params').addEventListener('input', (e) => {
  applyVariantVisibility();
  const t = e.target;
  const ds = t.dataset || {};
  if (ds.sliderFor) {
    const main = $('param-' + ds.sliderFor);
    if (main) main.value = t.value;
  } else if (ds.kind === 'int' || ds.kind === 'float' || ds.kind === 'seed') {
    const sl = $('param-' + (t.id || '').slice('param-'.length) + '-slider');
    if (sl && t.value !== '') sl.value = t.value;
    t.classList.remove('invalid');
  }
  if (ds.colorPickerFor) {
    const main = $('param-' + ds.colorPickerFor);
    if (main) main.value = t.value;
  } else if (ds.kind === 'color') {
    const picker = document.querySelector(
      '[data-color-picker-for="' + (t.id || '').slice('param-'.length) + '"]');
    const parsed = picker ? parseColorString(t.value) : null;
    if (picker && parsed) setColorSwatch(picker, hexOf(parsed.r, parsed.g, parsed.b));
  }
  if (t.classList && t.classList.contains('listElem') && ds.listFor) {
    syncListHidden(ds.listFor);
    const idx = listItemEls(ds.listFor).indexOf(t);
    if (idx >= 0) syncListFileRow(ds.listFor, idx);
    if (idx >= 0) {
      const sw = document.querySelector(
        '.listColorSwatchBtn[data-color-list-for="' + ds.listFor + '"][data-list-index="' + idx + '"]');
      const parsed = parseColorString(t.value);
      if (sw && parsed) setColorSwatch(sw, hexOf(parsed.r, parsed.g, parsed.b));
    }
  }
  if (ds.colorListFor) {
    const idx = parseInt(ds.listIndex || '0', 10);
    const els = listItemEls(ds.colorListFor);
    if (els[idx]) {
      els[idx].value = t.value;
      syncListHidden(ds.colorListFor);
    }
  }
  if (ds.fileParam) updateFileThumb((t.id || '').slice('param-'.length));
  scheduleStoreValues();
  $('promptPreview').hidden = true;
});
$('params').addEventListener('change', (e) => {
  applyVariantVisibility();
  const t = e.target;
  if (t.dataset && t.dataset.uploadFor) {
    const file = t.files && t.files[0];
    if (file) uploadImageFileToParam(t.dataset.uploadFor, file, 'file dialog');
    t.value = '';
  }
  if (t.dataset && t.dataset.uploadListFor) {
    const file = t.files && t.files[0];
    if (file) {
      uploadImageFileToList(t.dataset.uploadListFor, file, 'file dialog',
        parseInt(t.dataset.uploadListIndex || '0', 10));
    }
    t.value = '';
  }
  if (t.classList && t.classList.contains('listFileSelect')) {
    const name = t.dataset.listForFile;
    const idx = parseInt(t.dataset.listIndex || '0', 10);
    const els = listItemEls(name);
    if (els[idx]) {
      els[idx].value = t.value;
      syncListHidden(name);
      syncListFileRow(name, idx);
    }
  }
  scheduleStoreValues();
});
$('params').addEventListener('focusin', (e) => {
  const t = e.target;
  if (t.dataset && t.dataset.fileParam) lastFileParamName = (t.id || '').slice('param-'.length);
});
$('params').addEventListener('click', (e) => {
  const t = e.target;
  const ds = t.dataset || {};
  if (ds.diceFor) {
    // dice は seed 専用 (数値 param のランダム値は slider / 直接入力で足りる)。
    const p = paramByName(ds.diceFor);
    const el = $('param-' + ds.diceFor);
    if (!p || !el) return;
    const v = randomSeedValue();
    el.value = String(v);
    syncParamControl(p);
    scheduleStoreValues();
    status(p.name + ' rolled to ' + v);
  } else if (ds.listAdd) {
    const p = paramByName(ds.listAdd);
    if (!p) return;
    const items = listItemsOf(p.name);
    items.push('');
    renderListItems(p, items);
    syncListHidden(p.name);
    scheduleStoreValues();
  } else if (ds.listRemove) {
    const p = paramByName(ds.listRemove);
    if (!p) return;
    const items = listItemsOf(p.name);
    const idx = parseInt(ds.listIndex || '0', 10);
    if (idx >= 0 && idx < items.length) items.splice(idx, 1);
    renderListItems(p, items.length ? items : ['']);
    syncListHidden(p.name);
    scheduleStoreValues();
  } else if (ds.comboRefresh) {
    const p = paramByName(ds.comboRefresh);
    if (p) refreshComboOptions(p);
  } else if (ds.useLatest) {
    const entry = historyEntries.find(x => (x.images || []).length);
    if (!entry) {
      status('error: no generated image yet — generate once, then “Use latest output” can chain it');
      return;
    }
    useAsInputForParam(ds.useLatest, { historyId: entry.id, imageIndex: 0 });
  }
});

$('resetParamsBtn').addEventListener('click', () => {
  if (!confirm('Reset to recipe defaults?\n現在の入力値と、このレシピ向けに保存済みの値は破棄されます。')) return;
  try { localStorage.removeItem('comfyc-generate-values:' + recipeValuesKey()); } catch (e) {}
  buildForm(null);
  status('params reset to recipe defaults');
});

// ---------- generate ----------
function setProgress(pct, show) {
  const clamped = Math.max(0, Math.min(100, Math.round(pct || 0)));
  $('progressWrap').style.display = show ? 'block' : 'none';
  $('progressWrap').setAttribute('aria-valuenow', String(clamped));
  $('progressBar').style.width = clamped + '%';
  const pctEl = $('progressPct');
  if (pctEl) pctEl.textContent = show ? clamped + '%' : '';
}

async function patchPrompt(values) {
  const resp = await fetch('/api/patch', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({recipe, values}),
  });
  if (!resp.ok) throw new Error('patch failed: ' + (await resp.text()));
  return resp.json();
}

$('previewBtn').addEventListener('click', async () => {
  if (!recipe) return;
  try {
    const prompt = await patchPrompt(collectValues());
    const pre = $('promptPreview');
    pre.textContent = JSON.stringify(prompt, null, 2);
    pre.hidden = false;
    status('prompt preview updated');
  } catch (e) {
    status('error: ' + e.message);
  }
});

// prompt を投入して完了まで待つ (単発・batch 共用)。
// 投入・画像取得は comfyc-web サーバ経由で行う。
// ブラウザから ComfyUI を直接叩くと Origin/Host チェックで 403 になるため。
async function submitAndWait(prompt, meta, labelPrefix) {
  const server = $('server').value.replace(/\/+$/, '');
  const prefix = labelPrefix ? labelPrefix + ' — ' : '';
  status(prefix + 'submitting...');
  const resp = await fetch('/api/submit', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({ prompt, server, timeoutSecs: 600, meta }),
  });
  if (!resp.ok) throw new Error('submit failed: ' + resp.status + ' ' + (await resp.text()));
  const {jobId} = await resp.json();
  status(prefix + 'queued (job ' + jobId + ')');
  for (;;) {
    await sleep(700);
    const jobResp = await fetch('/api/jobs/' + encodeURIComponent(jobId));
    const job = await jobResp.json();
    if (job.status === 'running') {
      if (job.progress && job.progress.max > 0) {
        setProgress(Math.round(5 + 90 * job.progress.value / job.progress.max), true);
        status(prefix + 'running ' + job.progress.value + '/' + job.progress.max + ' (node ' + (job.progress.node ?? '?') + ')');
      } else {
        setProgress(10, true);
        status(prefix + (job.message || 'running…'));
      }
      continue;
    }
    if (job.status !== 'succeeded') {
      throw new Error('execution failed: ' + (job.error || JSON.stringify(job.entry)));
    }
    setProgress(100, true);
    status(prefix + 'done' + (job.promptId ? ' — prompt ' + job.promptId : ''));
    return job;
  }
}

// 1回分の生成 (patch → submit → 履歴反映)。batch の各回もこれを使う。
async function runOne(overrides, metaExtra, runLabel) {
  const values = { ...collectValues(), ...(overrides || {}) };
  const invalid = validateValues(values);
  if (invalid) throw new Error(invalid);
  status((runLabel ? runLabel + ' — ' : '') + 'patching params...');
  const prompt = await patchPrompt(values);
  const meta = {
    recipeName: currentRecipeLabel,
    recipeId: currentLibraryId,
    label: currentRecipeLabel,
    values,
    ...(metaExtra || {}),
  };
  const job = await submitAndWait(prompt, meta, runLabel);
  writeBackRandomSeeds(values);
  storeValues(collectRawValues());
  // サーバ側で履歴に記録済みのはず。取り直してギャラリーへ反映する。
  const refreshed = await refreshHistory();
  if (!refreshed) {
    // 履歴 API が届かない場合はジョブ結果からローカルに仮表示する
    historyEntries.unshift({
      id: 'local-' + job.id,
      createdAt: Math.floor(Date.now() / 1000),
      server: $('server').value.replace(/\/+$/, ''),
      promptId: job.promptId || null,
      recipeId: currentLibraryId,
      recipeName: currentRecipeLabel,
      label: currentRecipeLabel,
      values,
      prompt,
      batch: (metaExtra && metaExtra.batch) || null,
      images: (job.images || []).map(img => ({...img})),
    });
    renderHistory();
  }
  return job;
}

async function generate() {
  if (generating || batchRunning) return;
  generating = true;
  $('generate').disabled = true;
  setProgress(2, true);
  try {
    await runOne({}, null, null);
  } catch (e) {
    status('error: ' + e.message);
  } finally {
    generating = false;
    $('generate').disabled = batchRunning;
    setTimeout(() => setProgress(0, false), 1200);
  }
}
$('generate').addEventListener('click', generate);
document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !batchRunning && !generating) {
    e.preventDefault();
    generate();
  }
});

// ---------- batch / sweep / auto ----------
function setBatchRunning(on) {
  batchRunning = on;
  $('batchRun').disabled = on || !recipe;
  $('batchStop').disabled = !on;
  $('generate').disabled = on || generating;
}
function seedOverrides() {
  const overrides = {};
  for (const p of recipe.params || []) {
    if (paramTypeOf(p).kind === 'seed') overrides[p.name] = randomSeedValue();
  }
  return overrides;
}
function parseSweepNumericValues(p) {
  const t = paramTypeOf(p);
  if ($('sweepNumMode').value === 'range') {
    const from = parseFloat($('sweepFrom').value);
    const to = parseFloat($('sweepTo').value);
    const steps = Math.round(parseFloat($('sweepSteps').value));
    if (isNaN(from) || isNaN(to) || !steps || steps < 2 || steps > 50) {
      throw new Error('sweep range needs from, to and 2..50 steps');
    }
    const decimals = (() => {
      const s = String(t.step ?? '');
      const dot = s.indexOf('.');
      return dot >= 0 ? s.length - dot - 1 : 0;
    })();
    const out = [];
    for (let i = 0; i < steps; i++) {
      let v = from + (to - from) * (steps === 1 ? 0 : i / (steps - 1));
      v = t.kind === 'int' ? Math.round(v) : Math.round(v * 10 ** Math.max(decimals, 6)) / 10 ** Math.max(decimals, 6);
      out.push(v);
    }
    return out;
  }
  const parts = $('sweepValues').value.split(/[,\s]+/).filter(x => x !== '');
  if (!parts.length) throw new Error('enter at least one sweep value');
  return parts.map(x => {
    const v = t.kind === 'int' ? parseInt(x, 10) : parseFloat(x);
    if (isNaN(v)) throw new Error('sweep value is not a number: ' + x);
    return v;
  });
}
function buildBatchRuns() {
  const mode = $('batchMode').value;
  let runs = [];
  if (mode === 'repeat') {
    const count = Math.round(parseFloat($('batchCount').value));
    if (!count || count < 1 || count > 100) throw new Error('count must be 1..100');
    const vary = $('batchVarySeed').checked;
    for (let i = 0; i < count; i++) {
      runs.push({ label: 'run ' + (i + 1), overrides: vary ? seedOverrides() : {} });
    }
  } else if (mode === 'sweepNumeric') {
    const p = paramByName($('sweepParamNum').value);
    if (!p) throw new Error('pick a numeric parameter to sweep');
    runs = parseSweepNumericValues(p).map(v => ({
      label: p.name + '=' + v,
      overrides: { [p.name]: v },
    }));
  } else if (mode === 'sweepEnum') {
    const p = paramByName($('sweepParamEnum').value);
    if (!p) throw new Error('pick an enum parameter to sweep');
    runs = (paramTypeOf(p).options || []).map(o => ({
      label: p.name + '=' + o,
      overrides: { [p.name]: String(o) },
    }));
  } else if (mode === 'sweepBool') {
    const p = paramByName($('sweepParamBool').value);
    if (!p) throw new Error('pick a bool parameter to sweep');
    runs = [true, false].map(v => ({
      label: p.name + '=' + (v ? 'on' : 'off'),
      overrides: { [p.name]: v },
    }));
  } else if (mode === 'sweepList') {
    const p = paramByName($('sweepParamList').value);
    if (!p) throw new Error('pick a parameter to sweep');
    const lines = $('sweepLines').value.split('\n').map(x => x.trim()).filter(x => x !== '');
    if (!lines.length) throw new Error('enter at least one value (one per line)');
    const kind = paramTypeOf(p).kind;
    runs = lines.map(line => {
      let v = line;
      if (kind === 'int') v = parseInt(line, 10);
      else if (kind === 'float') v = parseFloat(line);
      return { label: p.name + '=' + line, overrides: { [p.name]: v } };
    });
  }
  if (runs.length > 100) throw new Error('batch is capped at 100 runs (got ' + runs.length + ')');
  return runs;
}
async function runBatch() {
  if (!recipe || batchRunning || generating) return;
  const mode = $('batchMode').value;
  if (mode === 'auto') { await runAuto(); return; }
  let runs;
  try {
    runs = buildBatchRuns();
  } catch (e) {
    status('error: ' + e.message);
    return;
  }
  if (!runs.length) { status('error: batch produced no runs'); return; }
  if (!confirm('Run ' + runs.length + ' generation(s) sequentially? Each takes as long as a normal Generate, and each occupies one History slot.')) return;
  batchStopRequested = false;
  setBatchRunning(true);
  const batchId = 'batch-' + Date.now().toString(36);
  let done = 0, failed = 0;
  try {
    for (let i = 0; i < runs.length; i++) {
      if (batchStopRequested) break;
      const run = runs[i];
      const label = 'batch ' + (i + 1) + '/' + runs.length + (run.label ? ' · ' + run.label : '');
      $('batchProgress').textContent = label + '…';
      setProgress(Math.round(100 * i / runs.length), true);
      try {
        await runOne(run.overrides, { batch: { id: batchId, index: i + 1, total: runs.length, label: run.label || '' } }, label);
        done++;
      } catch (e) {
        failed++;
        status('batch run ' + (i + 1) + ' failed: ' + e.message);
      }
    }
    const msg = 'batch finished: ' + done + ' succeeded' + (failed ? ', ' + failed + ' failed' : '') + ' / ' + runs.length
      + (batchStopRequested ? ' (stopped)' : '');
    $('batchProgress').textContent = msg;
    status(msg);
  } finally {
    setBatchRunning(false);
    setTimeout(() => setProgress(0, false), 1200);
  }
}
async function runAuto() {
  const maxRuns = Math.min(200, Math.max(1, Math.round(parseFloat($('batchMaxRuns').value)) || 50));
  const interval = Math.max(0, parseFloat($('batchInterval').value) || 0);
  const stopOnError = $('batchStopOnError').checked;
  if (!confirm('Auto-generate up to ' + maxRuns + ' run(s) with fresh seeds until you press Stop? This keeps the GPU busy the whole time.')) return;
  batchStopRequested = false;
  setBatchRunning(true);
  const batchId = 'batch-' + Date.now().toString(36);
  const startedAt = Date.now();
  let done = 0, failed = 0;
  try {
    for (let i = 0; i < maxRuns && !batchStopRequested; i++) {
      const label = 'auto ' + (i + 1) + '/' + maxRuns;
      const elapsed = Math.round((Date.now() - startedAt) / 1000);
      $('batchProgress').textContent = label + ' · elapsed ' + elapsed + 's · stop after current to end';
      try {
        await runOne(seedOverrides(), { batch: { id: batchId, index: i + 1, total: maxRuns, label: 'auto' } }, label);
        done++;
      } catch (e) {
        failed++;
        status(label + ' failed: ' + e.message);
        if (stopOnError) break;
      }
      if (interval > 0 && i + 1 < maxRuns && !batchStopRequested) {
        await sleep(interval * 1000);
      }
    }
    const msg = 'auto-generate finished: ' + done + ' succeeded' + (failed ? ', ' + failed + ' failed' : '');
    $('batchProgress').textContent = msg;
    status(msg);
  } finally {
    setBatchRunning(false);
    setTimeout(() => setProgress(0, false), 1200);
  }
}
$('batchRun').addEventListener('click', runBatch);
$('batchStop').addEventListener('click', () => {
  batchStopRequested = true;
  $('batchStop').disabled = true;
  $('batchProgress').textContent = 'stopping after the current run…';
});
const BATCH_MODE_HELP = {
  repeat: 'Repeat: 同じ入力で Count 回生成します。「Vary seed」を ON にすると毎回 seed が変わります (seed param がある場合)。結果は History に batch タグ付きで1回ずつ残ります。',
  sweepNumeric: 'Sweep numeric: 数値 param を1つ選び、列挙した値 (または範囲を等分した値) へ順に差し替えて生成します。他の入力はフォームのままです。',
  sweepEnum: 'Sweep enum: enum param の選択肢を上から順に1つずつ生成します。checkpoint や sampler_name の比較にどうぞ。',
  sweepList: 'Sweep string/file: 文字列・ファイル系 param を「1行1値」で列挙した値へ順に差し替えて生成します。',
  sweepBool: 'Sweep bool: bool param を ON → OFF の順に2回生成します。グラフを切り替えるトグル param では、グラフ自体も切り替わります。',
  auto: 'Auto-generate: Stop を押すまで、現在の入力 (seed は毎回新しい値) で生成し続けます。Interval は合間の待ち秒数、Max runs は安全上限です。',
};
function updateBatchModeHelp() {
  const el = $('batchModeHelp');
  if (el) el.textContent = BATCH_MODE_HELP[$('batchMode').value] || '';
}
$('batchMode').addEventListener('change', (e) => {
  const mode = e.target.value;
  $('batchRepeatRow').hidden = mode !== 'repeat';
  $('batchSweepNumericRow').hidden = mode !== 'sweepNumeric';
  $('batchSweepEnumRow').hidden = mode !== 'sweepEnum';
  $('batchSweepListRow').hidden = mode !== 'sweepList';
  $('batchSweepBoolRow').hidden = mode !== 'sweepBool';
  $('batchAutoRow').hidden = mode !== 'auto';
  updateBatchModeHelp();
});
updateBatchModeHelp();
$('sweepNumMode').addEventListener('change', (e) => {
  const range = e.target.value === 'range';
  $('sweepListRow').style.display = range ? 'none' : '';
  $('sweepRangeRow').style.display = range ? 'contents' : 'none';
});
$('sweepUseRangeBtn').addEventListener('click', () => {
  const p = paramByName($('sweepParamNum').value);
  if (!p) return;
  const t = paramTypeOf(p);
  const range = numericRangeOf(p);
  const el = $('param-' + p.name);
  const cur = el && el.value !== '' ? parseFloat(el.value) : null;
  $('sweepFrom').value = String(typeof t.min === 'number' ? t.min : (cur !== null ? cur : 0));
  $('sweepTo').value = String(typeof t.max === 'number' ? t.max : (cur !== null ? cur * 2 : 1));
  status('sweep range filled from ' + p.name + (range ? ' (' + range.min + ' … ' + range.max + ')' : ''));
});
function fillBatchParamSelects() {
  const fill = (selId, params) => {
    const sel = $(selId);
    if (!sel) return;
    const prev = sel.value;
    sel.innerHTML = '';
    if (!params.length) {
      const o = document.createElement('option');
      o.value = ''; o.textContent = '(none in this recipe)';
      sel.appendChild(o);
      return;
    }
    for (const p of params) {
      const o = document.createElement('option');
      o.value = p.name; o.textContent = p.name;
      sel.appendChild(o);
    }
    if (params.some(p => p.name === prev)) sel.value = prev;
  };
  const all = (recipe && recipe.params) || [];
  fill('sweepParamNum', all.filter(p => ['int', 'float'].includes(paramTypeOf(p).kind)));
  fill('sweepParamEnum', all.filter(p => paramTypeOf(p).kind === 'enum'));
  fill('sweepParamList', all.filter(p => ['str', 'list'].includes(paramTypeOf(p).kind)));
  fill('sweepParamBool', all.filter(p => paramTypeOf(p).kind === 'bool'));
}

// ---------- presets (per recipe, localStorage) ----------
function presetsKey() { return 'comfyc-generate-presets:' + recipeValuesKey(); }
function readPresets() {
  try {
    const raw = localStorage.getItem(presetsKey());
    const v = raw ? JSON.parse(raw) : {};
    return (v && typeof v === 'object' && !Array.isArray(v)) ? v : {};
  } catch (e) { return {}; }
}
function writePresets(presets) {
  try { localStorage.setItem(presetsKey(), JSON.stringify(presets)); } catch (e) {}
}
function loadPresets(selectName) {
  const sel = $('presetSelect');
  if (!sel || !recipe) return;
  const prev = selectName || sel.value;
  const presets = readPresets();
  sel.innerHTML = '';
  const ph = document.createElement('option');
  ph.value = ''; ph.textContent = '— no preset —';
  sel.appendChild(ph);
  for (const name of Object.keys(presets).sort()) {
    const o = document.createElement('option');
    o.value = name; o.textContent = name;
    sel.appendChild(o);
  }
  if (prev && presets[prev]) sel.value = prev;
  $('deletePresetBtn').disabled = !sel.value;
}
$('savePresetBtn').addEventListener('click', () => {
  if (!recipe) return;
  const name = $('presetName').value.trim() || $('presetSelect').value;
  if (!name) { status('error: type a preset name first'); return; }
  const presets = readPresets();
  presets[name] = collectRawValues();
  writePresets(presets);
  loadPresets(name);
  $('presetName').value = '';
  status('preset saved: ' + name);
});
$('presetSelect').addEventListener('change', (e) => {
  $('deletePresetBtn').disabled = !e.target.value;
  if (!e.target.value) return;
  const presets = readPresets();
  const values = presets[e.target.value];
  if (values) {
    applyValues(values);
    scheduleStoreValues();
    status('preset applied: ' + e.target.value);
  }
});
$('deletePresetBtn').addEventListener('click', () => {
  const name = $('presetSelect').value;
  if (!name) return;
  const presets = readPresets();
  delete presets[name];
  writePresets(presets);
  loadPresets();
  status('preset deleted: ' + name);
});
$('copyValuesBtn').addEventListener('click', async (e) => {
  if (!recipe) return;
  try {
    await navigator.clipboard.writeText(JSON.stringify(collectRawValues(), null, 2));
    flashCopyButton(e.currentTarget, true);
    status('values copied to clipboard');
  } catch (err) {
    flashCopyButton(e.currentTarget, false);
    status('error: clipboard write failed: ' + err.message);
  }
});
$('pasteValuesBtn').addEventListener('click', async () => {
  if (!recipe) return;
  try {
    const text = await navigator.clipboard.readText();
    const obj = JSON.parse(text);
    if (!obj || typeof obj !== 'object' || Array.isArray(obj)) throw new Error('expected a JSON object of param values');
    const known = new Set((recipe.params || []).map(p => p.name));
    const unknown = Object.keys(obj).filter(k => !known.has(k));
    applyValues(obj);
    scheduleStoreValues();
    status('values pasted' + (unknown.length ? ' (ignored unknown keys: ' + unknown.join(', ') + ')' : ''));
  } catch (e) {
    status('error: failed to paste values: ' + e.message);
  }
});

// ---------- history gallery ----------
function valuesChips(values, limit) {
  const box = document.createElement('div');
  box.className = 'chips';
  const entries = Object.entries(values || {});
  for (const [k, v] of entries.slice(0, limit || 8)) {
    const chip = document.createElement('span');
    chip.className = 'chip';
    chip.textContent = k + ': ' + trunc(typeof v === 'string' ? v : JSON.stringify(v), 42);
    chip.title = k + ': ' + (typeof v === 'string' ? v : JSON.stringify(v));
    box.appendChild(chip);
  }
  if (entries.length > (limit || 8)) {
    const more = document.createElement('span');
    more.className = 'chip';
    more.textContent = '+' + (entries.length - (limit || 8)) + ' more';
    box.appendChild(more);
  }
  return box;
}

async function fetchHistoryDetail(entry) {
  if (detailCache[entry.id]) return detailCache[entry.id];
  if (String(entry.id).startsWith('local-')) return entry;
  const resp = await fetch('/api/generate/history/' + encodeURIComponent(entry.id));
  if (!resp.ok) throw new Error('HTTP ' + resp.status);
  const detail = await resp.json();
  detailCache[entry.id] = detail;
  return detail;
}

// ---------- history detail view ----------
// history カードからはコピー系ボタンを無くし、詳細を開いて各 input を1行ずつ確認・コピーする。
// (prompt のような入力が1箇所とは限らないため、単一の「prompt」値を決め打ちしない。)
function formatInputValue(v) {
  return typeof v === 'string' ? v : JSON.stringify(v);
}
function detailStatus(msg) {
  const el = $('histDetailStatus');
  if (el) el.textContent = msg;
}
// コピー成功/失敗をボタン自体に一時表示する (無言で終わらないようにする)。
function flashCopyButton(btn, ok) {
  if (!btn) return;
  if (!btn.dataset.origText) btn.dataset.origText = btn.textContent;
  btn.textContent = ok ? 'Copied ✓' : 'Copy failed';
  btn.disabled = true;
  clearTimeout(btn._copyFlashTimer);
  btn._copyFlashTimer = setTimeout(() => {
    btn.textContent = btn.dataset.origText;
    btn.disabled = false;
  }, 1400);
}
async function copyInputValue(text, label, btn) {
  try {
    await navigator.clipboard.writeText(text);
    const msg = 'copied "' + label + '" to clipboard';
    status(msg);
    detailStatus(msg);
    flashCopyButton(btn, true);
  } catch (e) {
    const msg = 'error: clipboard write failed: ' + e.message;
    status(msg);
    detailStatus(msg);
  }
}
function closeHistoryDetail() {
  $('historyDetail').classList.add('hidden');
}
async function openHistoryDetail(entry) {
  $('historyDetail').classList.remove('hidden');
  $('histDetailTitle').textContent = entry.recipeName || entry.label || '(generation)';
  $('histDetailMeta').textContent = 'loading…';
  $('histDetailImages').innerHTML = '';
  $('histDetailInputs').textContent = 'loading…';
  $('histDetailActions').innerHTML = '';
  $('histDetailPrompt').innerHTML = '';
  detailStatus('');
  try {
    renderHistoryDetail(await fetchHistoryDetail(entry), entry);
  } catch (e) {
    $('histDetailMeta').textContent = '';
    $('histDetailInputs').textContent = 'failed to load detail: ' + e.message;
  }
}
function renderHistoryDetail(detail, fallbackEntry) {
  const entry = fallbackEntry || detail;
  const values = detail.values || entry.values || {};
  const images = detail.images || entry.images || [];
  const recipeId = detail.recipeId || entry.recipeId || null;
  const recipeName = detail.recipeName || entry.recipeName || '';
  $('histDetailTitle').textContent = recipeName || detail.label || entry.label || '(generation)';
  $('histDetailMeta').textContent = [
    fmtDate(detail.createdAt || entry.createdAt),
    detail.promptId ? 'prompt ' + detail.promptId : (entry.promptId ? 'prompt ' + entry.promptId : ''),
    detail.server || entry.server || '',
    (detail.batch || entry.batch) ? 'batch ' + ((detail.batch || entry.batch).index || '?') + '/' + ((detail.batch || entry.batch).total || '?') + ((detail.batch || entry.batch).label ? ' · ' + (detail.batch || entry.batch).label : '') : '',
  ].filter(Boolean).join(' · ');

  const imagesHost = $('histDetailImages');
  imagesHost.innerHTML = '';
  images.forEach((img, imgIdx) => {
    imagesHost.appendChild(outputThumbElement(img, () => openLightbox(entry.id, imgIdx)));
  });

  // 各 input を1行ずつ表示し、それぞれに Copy ボタンを付ける。
  const host = $('histDetailInputs');
  host.innerHTML = '';
  const inputEntries = Object.entries(values);
  if (!inputEntries.length) {
    host.textContent = '(no inputs recorded for this entry)';
    host.className = 'muted';
  } else {
    host.className = '';
    const table = document.createElement('table');
    table.className = 'histInputTable';
    for (const [k, v] of inputEntries) {
      const text = formatInputValue(v);
      const tr = document.createElement('tr');
      const tdK = document.createElement('td');
      tdK.className = 'histInputName';
      tdK.textContent = k;
      const tdV = document.createElement('td');
      const valDiv = document.createElement('div');
      valDiv.className = 'histInputValueDiv';
      valDiv.textContent = text === '' ? '(empty)' : text;
      valDiv.title = text;
      tdV.appendChild(valDiv);
      const tdCopy = document.createElement('td');
      tdCopy.className = 'histInputCopy';
      const copyBtn = document.createElement('button');
      copyBtn.type = 'button';
      copyBtn.className = 'secondary small';
      copyBtn.textContent = 'Copy';
      copyBtn.title = 'Copy the value of "' + k + '" to the clipboard';
      copyBtn.addEventListener('click', () => copyInputValue(text, k, copyBtn));
      tdCopy.appendChild(copyBtn);
      tr.appendChild(tdK); tr.appendChild(tdV); tr.appendChild(tdCopy);
      table.appendChild(tr);
    }
    host.appendChild(table);
  }

  const actions = $('histDetailActions');
  actions.innerHTML = '';
  const mkDetailBtn = (text, fn, opts) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = text;
    b.className = 'secondary small' + (opts && opts.danger ? ' danger' : '');
    if (opts && opts.disabled) { b.disabled = true; b.title = opts.title || ''; }
    b.addEventListener('click', fn);
    return b;
  };
  actions.appendChild(mkDetailBtn('Copy all values (JSON)', (e) => copyInputValue(JSON.stringify(values, null, 2), 'all values', e.currentTarget)));
  actions.appendChild(mkDetailBtn('Re-run', () => rerunEntry(entry)));
  const inLibrary = recipeId && libraryCache.some(b => b.id === recipeId);
  actions.appendChild(mkDetailBtn('Reuse inputs', () => reuseEntryInputs(entry), {
    disabled: !inLibrary, title: 'this recipe is not in the library — save it to the library to reuse its inputs',
  }));
  actions.appendChild(mkDetailBtn('Delete', () => deleteEntry(entry), {danger: true}));

  const promptHost = $('histDetailPrompt');
  promptHost.innerHTML = '';
  if (detail.prompt) {
    const promptText = JSON.stringify(detail.prompt, null, 2);
    const row = document.createElement('div');
    row.className = 'histActions';
    row.appendChild(mkDetailBtn('Copy submitted prompt JSON', (e) => copyInputValue(promptText, 'submitted prompt JSON', e.currentTarget)));
    promptHost.appendChild(row);
    const det = document.createElement('details');
    const sum = document.createElement('summary');
    sum.textContent = 'submitted prompt JSON';
    const pre = document.createElement('pre');
    pre.className = 'prompt';
    pre.textContent = promptText;
    det.appendChild(sum); det.appendChild(pre);
    promptHost.appendChild(det);
  } else {
    const note = document.createElement('div');
    note.className = 'muted';
    note.style.marginTop = '.5rem';
    note.textContent = '(prompt not stored for this entry)';
    promptHost.appendChild(note);
  }
}

// history エントリ共通の操作 (カードと詳細ビューから使う)
async function rerunEntry(entry) {
  if (generating || batchRunning) { status('error: another generation is running'); return; }
  closeHistoryDetail();
  generating = true;
  $('generate').disabled = true;
  setProgress(2, true);
  try {
    const detail = await fetchHistoryDetail(entry);
    if (!detail.prompt) throw new Error('the submitted prompt is not stored for this entry');
    await submitAndWait(detail.prompt, {
      recipeName: entry.recipeName || currentRecipeLabel,
      recipeId: entry.recipeId || currentLibraryId,
      label: entry.label || entry.recipeName || '',
      values: entry.values || {},
    }, 're-run');
    await refreshHistory();
  } catch (e) {
    status('error: re-run failed: ' + e.message);
  } finally {
    generating = false;
    $('generate').disabled = batchRunning;
    setTimeout(() => setProgress(0, false), 1200);
  }
}
async function reuseEntryInputs(entry) {
  closeHistoryDetail();
  try {
    await loadLibraryRecipe(entry.recipeId);
    applyValues(entry.values || {});
    storeValues(collectRawValues());
    status('restored inputs from ' + fmtDate(entry.createdAt) + ' (' + (entry.recipeName || 'generation') + ')');
    window.scrollTo({top: 0, behavior: 'smooth'});
  } catch (e) {
    status('error: failed to reuse inputs: ' + e.message);
  }
}
async function deleteEntry(entry) {
  if (!confirm('Delete this history entry? (the image file on the ComfyUI server is not touched)')) return;
  try {
    const resp = await fetch('/api/generate/history/' + encodeURIComponent(entry.id), {method: 'DELETE'});
    const text = await resp.text();
    if (!resp.ok) throw new Error(text);
    delete detailCache[entry.id];
    closeHistoryDetail();
    await refreshHistory();
  } catch (e) {
    status('error: failed to delete history entry: ' + e.message);
  }
}

function renderHistory() {
  const gallery = $('gallery');
  gallery.innerHTML = '';
  const q = ($('historySearch').value || '').toLowerCase();
  const tokens = q.split(/\s+/).filter(Boolean);
  const filtered = historyEntries.filter(entry => {
    if (!tokens.length) return true;
    const hay = [
      entry.recipeName, entry.label, entry.promptId, entry.server,
      JSON.stringify(entry.values || {}),
      (entry.images || []).map(i => i.filename).join(' '),
    ].join(' ').toLowerCase();
    return tokens.every(t => hay.includes(t));
  });
  const empty = $('historyEmpty');
  if (!historyEntries.length) {
    empty.textContent = 'No generations yet — generated images and their inputs will appear here.';
  } else if (!filtered.length) {
    empty.textContent = 'No history entries match the filter.';
  } else {
    empty.textContent = '';
  }

  for (const entry of filtered) {
    const card = document.createElement('div');
    card.className = 'histCard';

    const thumbs = document.createElement('div');
    thumbs.className = 'histThumbs';
    (entry.images || []).forEach((img, imgIdx) => {
      thumbs.appendChild(outputThumbElement(img, () => openLightbox(entry.id, imgIdx)));
    });
    if (!(entry.images || []).length) {
      const none = document.createElement('div');
      none.className = 'muted';
      none.textContent = '(no file outputs)';
      thumbs.appendChild(none);
    }
    card.appendChild(thumbs);

    const title = document.createElement('div');
    title.className = 'histTitle';
    title.textContent = entry.recipeName || entry.label || '(generation)';
    title.title = 'Open detail — inputs and per-input copy buttons';
    title.style.cursor = 'pointer';
    title.addEventListener('click', () => openHistoryDetail(entry));
    card.appendChild(title);

    const sub = document.createElement('div');
    sub.className = 'histSub';
    sub.textContent = [fmtDate(entry.createdAt), entry.promptId ? 'prompt ' + entry.promptId : '', entry.server || '',
      entry.batch ? 'batch ' + (entry.batch.index || '?') + '/' + (entry.batch.total || '?') + (entry.batch.label ? ' · ' + entry.batch.label : '') : '']
      .filter(Boolean).join(' · ');
    card.appendChild(sub);

    card.appendChild(valuesChips(entry.values, 6));

    const actions = document.createElement('div');
    actions.className = 'histActions';
    const mkBtn = (text, fn, opts) => {
      const b = document.createElement('button');
      b.textContent = text;
      b.className = 'secondary small' + (opts && opts.danger ? ' danger' : '');
      if (opts && opts.disabled) { b.disabled = true; b.title = opts.title || ''; }
      b.addEventListener('click', fn);
      return b;
    };

    if ((entry.images || []).length) {
      actions.appendChild(mkBtn('Expand', () => openLightbox(entry.id, 0)));
      actions.appendChild(mkBtn('Use as input', () => useAsInputForEntry(entry, 0), {
        title: 'Copy this image into the ComfyUI input folder and set it as the current recipe\'s image parameter',
      }));
      actions.appendChild(mkBtn('Download', () => {
        const img = entry.images[0];
        const a = document.createElement('a');
        a.href = img.url;
        a.download = img.filename;
        document.body.appendChild(a);
        a.click();
        a.remove();
      }));
    }

    // 入力一覧とコピーは詳細ビューに集約する (カードには Details のみ置く)。
    actions.appendChild(mkBtn('Details', () => openHistoryDetail(entry), {
      title: 'Open detail — every input listed with its own copy button',
    }));

    actions.appendChild(mkBtn('Re-run', () => rerunEntry(entry)));

    const inLibrary = entry.recipeId && libraryCache.some(b => b.id === entry.recipeId);
    actions.appendChild(mkBtn('Reuse inputs', () => reuseEntryInputs(entry),
      {disabled: !inLibrary, title: 'this recipe is not in the library — save it to the library to reuse its inputs'}));

    actions.appendChild(mkBtn('Delete', () => deleteEntry(entry), {danger: true}));

    card.appendChild(actions);
    gallery.appendChild(card);
  }
  renderLastOutput();
}

// ---------- Last output (履歴とは別枠で最新結果を表示する) ----------
// 入力値のコピーはここでは行わない。Details から詳細ビューで各 input ごとにコピーする。
function renderLastOutput() {
  const host = $('lastOutput');
  if (!host) return;
  const entry = (historyEntries || []).find(e => (e.images || []).length) || null;
  if (!entry) {
    host.className = 'muted';
    host.textContent = 'No output yet — generated images will appear here (they also land in History).';
    return;
  }
  host.className = '';
  host.innerHTML = '';
  const thumbs = document.createElement('div');
  thumbs.className = 'lastThumbs';
  (entry.images || []).forEach((img, imgIdx) => {
    thumbs.appendChild(outputThumbElement(img, () => openLightbox(entry.id, imgIdx)));
  });
  host.appendChild(thumbs);

  const meta = document.createElement('div');
  meta.className = 'lastMeta';
  meta.textContent = [entry.recipeName || entry.label || '(generation)', fmtDate(entry.createdAt),
    entry.promptId ? 'prompt ' + entry.promptId : '']
    .filter(Boolean).join(' · ');
  host.appendChild(meta);

  const row = document.createElement('div');
  row.className = 'histActions';
  const expand = document.createElement('button');
  expand.type = 'button'; expand.className = 'secondary small'; expand.textContent = 'Expand';
  expand.addEventListener('click', () => openLightbox(entry.id, 0));
  row.appendChild(expand);
  const detailsBtn = document.createElement('button');
  detailsBtn.type = 'button'; detailsBtn.className = 'secondary small'; detailsBtn.textContent = 'Details';
  detailsBtn.title = 'Open detail — every input listed with its own copy button';
  detailsBtn.addEventListener('click', () => openHistoryDetail(entry));
  row.appendChild(detailsBtn);
  host.appendChild(row);
}

async function refreshHistory() {
  try {
    const resp = await fetch('/api/generate/history');
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    const data = await resp.json();
    historyEntries = data.entries || [];
    detailCache = {};
    renderHistory();
    return true;
  } catch (e) {
    $('historyEmpty').textContent = 'failed to load history: ' + e.message;
    return false;
  }
}

// ---------- 履歴オーバーレイ (output の上に一時表示する。状態は保存) ----------
function setHistoryPaneOpen(open) {
  const pane = $('historyPane');
  if (pane) pane.classList.toggle('hidden', !open);
  const btn = $('historyToggle');
  if (btn) btn.textContent = open ? 'Hide history' : 'History';
  try { localStorage.setItem('comfyc-generate-history-open', open ? '1' : '0'); } catch (e) {}
}
function historyPaneOpen() {
  // 一時的なオーバーレイなので既定は閉じる (保存されていればそれに従う)。
  try { return localStorage.getItem('comfyc-generate-history-open') === '1'; } catch (e) { return false; }
}
$('historyToggle').addEventListener('click', () => {
  const pane = $('historyPane');
  setHistoryPaneOpen(!!(pane && pane.classList.contains('hidden')));
});
$('historyClose').addEventListener('click', () => setHistoryPaneOpen(false));

// ---------- history detail view の閉じ操作 ----------
$('histDetailClose').addEventListener('click', closeHistoryDetail);
$('historyDetail').addEventListener('click', (e) => {
  if (e.target === $('historyDetail')) closeHistoryDetail();
});
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  // lightbox が開いていればそちらを先に閉じる (lightbox 側のハンドラ参照)。
  if (!$('lightbox').classList.contains('hidden')) return;
  closeHistoryDetail();
});

$('historySearch').addEventListener('input', renderHistory);
$('refreshHistoryBtn').addEventListener('click', refreshHistory);
$('clearHistoryBtn').addEventListener('click', async () => {
  if (!confirm('Clear all generation history? (image files on the ComfyUI server are not touched)')) return;
  try {
    const resp = await fetch('/api/generate/history/clear', {method: 'POST'});
    const text = await resp.text();
    if (!resp.ok) throw new Error(text);
    await refreshHistory();
    status('history cleared');
  } catch (e) {
    status('error: failed to clear history: ' + e.message);
  }
});

// ---------- lightbox ----------
function openLightbox(entryId, imgIdx) {
  flatImages = [];
  let start = -1;
  for (const e of historyEntries) {
    for (let i = 0; i < (e.images || []).length; i++) {
      if (e.id === entryId && start < 0) start = flatImages.length + imgIdx;
      flatImages.push({img: e.images[i], entry: e});
    }
  }
  if (!flatImages.length) return;
  showLightbox(start >= 0 ? start : 0);
}

function showLightbox(idx) {
  if (!flatImages.length) return;
  lightboxIdx = ((idx % flatImages.length) + flatImages.length) % flatImages.length;
  const {img, entry} = flatImages[lightboxIdx];
  const imageEl = $('lightboxImg');
  imageEl.src = img.url;
  imageEl.alt = img.filename;
  imageEl.classList.remove('zoomed');
  $('lightboxCaption').textContent =
    img.filename + ' — ' + (entry.recipeName || entry.label || '(generation)') +
    (entry.createdAt ? ' · ' + fmtDate(entry.createdAt) : '') +
    ' (' + (lightboxIdx + 1) + ' / ' + flatImages.length + ')';
  const vs = Object.entries(entry.values || {}).slice(0, 5)
    .map(([k, v]) => k + '=' + trunc(typeof v === 'string' ? v : JSON.stringify(v), 36))
    .join(' · ');
  $('lightboxMeta').textContent = vs + (entry.promptId ? ' · prompt ' + entry.promptId : '');
  $('lbDownload').disabled = false;
  $('lightbox').classList.remove('hidden');
}

function closeLightbox() {
  $('lightbox').classList.add('hidden');
  $('lightboxImg').src = '';
}

$('lbClose').addEventListener('click', closeLightbox);
$('lbPrev').addEventListener('click', () => showLightbox(lightboxIdx - 1));
$('lbNext').addEventListener('click', () => showLightbox(lightboxIdx + 1));
$('lbUseInput').addEventListener('click', () => {
  const cur = flatImages[lightboxIdx];
  if (!cur) return;
  const idx = (cur.entry.images || []).findIndex(
    im => im.filename === cur.img.filename && im.subfolder === cur.img.subfolder);
  useAsInputForEntry(cur.entry, idx >= 0 ? idx : 0);
  closeLightbox();
});
$('lbDownload').addEventListener('click', () => {
  const cur = flatImages[lightboxIdx];
  if (!cur) return;
  const a = document.createElement('a');
  a.href = cur.img.url;
  a.download = cur.img.filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
});
$('lightboxImg').addEventListener('click', (e) => {
  e.currentTarget.classList.toggle('zoomed');
});
$('lightbox').addEventListener('click', (e) => {
  if (e.target === $('lightbox')) closeLightbox();
});
document.addEventListener('keydown', (e) => {
  if ($('lightbox').classList.contains('hidden')) return;
  if (e.key === 'Escape') closeLightbox();
  else if (e.key === 'ArrowLeft') showLightbox(lightboxIdx - 1);
  else if (e.key === 'ArrowRight') showLightbox(lightboxIdx + 1);
});

// ---------- init: handoff (?handoff=) / direct (?recipe=) / last library recipe ----------
// handoff の Recipe 表示を最優先する。ライブラリ/ツリー/履歴の読み込みは
// フォーム表示をブロックしないよう裏で走らせる (従来はツリー探索のコンパイル
// 完了まで数秒フォームが出なかった)。
(async function init() {
  initRecipePanel();
  initSidebar();
  initSplitHandle();
  setHistoryPaneOpen(historyPaneOpen());
  const bg = [
    loadLibrary().catch(() => {}),
    loadRecipes().catch(() => {}),
    refreshHistory().catch(() => {}),
  ];
  const params = new URLSearchParams(location.search);
  const handoffId = params.get('handoff');
  if (handoffId) {
    try {
      const resp = await fetch('/api/generate/handoff/' + encodeURIComponent(handoffId));
      if (!resp.ok) throw new Error('HTTP ' + resp.status + ' (expired or already used — send it again from the editor)');
      const data = await resp.json();
      if (data.server) {
        $('server').value = data.server;
        try { localStorage.setItem('comfyc-generate-server', data.server); } catch (e) {}
        pollBackendStatus();
      }
      loadRecipeObject(data.recipe, 'editor', null);
      if (data.name) { currentRecipeLabel = data.name; $('saveName').value = data.name; updateBanner('editor'); }
      status('recipe received from the editor — Save to library to keep it');
    } catch (e) {
      status('error: failed to receive recipe from the editor: ' + e.message);
    }
    history.replaceState(null, '', location.pathname);
    await Promise.allSettled(bg);
    return;
  }
  const recipeId = params.get('recipe');
  let targetId = recipeId;
  if (!targetId) {
    try { targetId = localStorage.getItem('comfyc-generate-last-recipe-id'); } catch (e) {}
  }
  if (targetId) {
    await loadLibrary();
    if (libraryCache.some(b => b.id === targetId)) {
      try { await loadLibraryRecipe(targetId); } catch (e) { /* fall through with an empty form */ }
    }
  }
  await Promise.allSettled(bg);
})();
