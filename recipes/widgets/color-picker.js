// color-picker: 色パラメータ (kind=color) 用のユーザー定義ウィジェット。
// 元は generate ページ本体に組み込まれていたピッカーを plugin へ移行したもの
// (docs/en/agent/design/10-custom-widgets.md §11)。ポップオーバーの DOM 構築・描画・
// 変換ヘルパーはこのファイルに自己完結させ、ホスト CSS の .colorPop* /
// .colorSwatchBtn / .colorRow 等のクラスを利用する。
//
// v3 の改善 (2026-12-15 feedback): 設計の参考にした公開資料は MDN の
// `<input type=color>` 解説 (視覚ピッカー + テキスト入力の併用、CSS 色値の
// 書式を広く受理すること) と CSS Color 4 のガマットマッピング節
// (色相を保ったまま彩度を詰める chroma reduction) および oklch.com の
// UI 構成であり、コードの転用はしていない。変更点:
//   - 既定面を HSV の彩度×明度スクエア (慣用的なピッカーの形) にし、
//     Oklch 面と色相環+三角も残す。表示とクリック結果が一致するよう、
//     Oklch 面の gamut 外はチャンネルクリップではなく彩度を二分探索で
//     詰めて (同じ L/H で) sRGB 内へ寄せる。
//   - 描画は表示中の面だけ行い、色相帯の土台と色相環はキャッシュして、
//     ドラッグ中の再描画を rAF に寄せる (従来は毎回 360 弧と帯を描き直していた)。
//   - 数値フィールドは入力の途中で色が跳ねないようコミット時 (change /
//     スピナー) に適用し、hex は完全な形式になった時点でライブ適用する。
//   - 最近使った色のスウォッチ行と、alpha が判るチェッカーボード背景。
//   - ポップオーバー位置は固定推定高さでなく実測サイズで画面内に収める。
//   - parseColorString が #rgba・スペース区切り rgb()/hsl()・oklch() ・
//     transparent を受理する。
//
// 登録は2形式で提供する:
//   mount(el, ctx)              単一色パラメータのインライン編集器
//   openPicker(anchor, v, cb)   色見本 (list<color>) 等からのポップオーバー起動
// 値は正規化 hex (#rrggbb / #rrggbbaa) として ctx.onChange で返し、
// 出力形式 (.to_str/.to_int) への変換はホスト/グラフ側が行う (従来通り)。
(function () {
  'use strict';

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
  if (v === 'transparent') return { r: 0, g: 0, b: 0, a: 0 };
  let m = v.match(/^#([0-9a-f]{6})$/);
  if (m) return { r: parseInt(m[1].slice(0,2),16), g: parseInt(m[1].slice(2,4),16), b: parseInt(m[1].slice(4,6),16) };
  m = v.match(/^#([0-9a-f]{3})$/);
  if (m) return { r: parseInt(m[1][0]+m[1][0],16), g: parseInt(m[1][1]+m[1][1],16), b: parseInt(m[1][2]+m[1][2],16) };
  m = v.match(/^#([0-9a-f]{8})$/);
  if (m) return { r: parseInt(m[1].slice(0,2),16), g: parseInt(m[1].slice(2,4),16), b: parseInt(m[1].slice(4,6),16), a: Math.round(parseInt(m[1].slice(6,8),16) / 255 * 100) / 100 };
  m = v.match(/^#([0-9a-f]{4})$/);
  if (m) return { r: parseInt(m[1][0]+m[1][0],16), g: parseInt(m[1][1]+m[1][1],16), b: parseInt(m[1][2]+m[1][2],16), a: Math.round(parseInt(m[1][3]+m[1][3],16) / 255 * 100) / 100 };
  // 関数表記: rgb()/rgba()・hsl()/hsla()・oklch()。カンマ区切りと
  // スペース区切り (alpha は `/` の後) の両方を受ける。% は文脈で解釈する。
  m = v.match(/^(rgba?|hsla?|oklch)\((.*)\)$/);
  if (m) {
    const fn = m[1];
    const [main, alphaPart] = m[2].split('/').map(x => x.trim());
    const toks = main.split(/[\s,]+/).filter(Boolean);
    if (toks.length < 3) return null;
    const clamp01 = (x) => Math.max(0, Math.min(1, x));
    const parseAlpha = () => {
      if (alphaPart === undefined || alphaPart === '') return undefined;
      const t = alphaPart.trim();
      return t.endsWith('%') ? clamp01(parseFloat(t) / 100) : clamp01(parseFloat(t));
    };
    const withAlpha = (rgb) => {
      const a = parseAlpha();
      if (a === undefined || Number.isNaN(a)) return rgb;
      return { ...rgb, a: Math.round(a * 100) / 100 };
    };
    if (fn.startsWith('rgb')) {
      const chan = (t) => t.endsWith('%')
        ? Math.round(Math.max(0, Math.min(100, parseFloat(t))) * 255 / 100)
        : Math.round(parseFloat(t));
      const nums = toks.slice(0, 3).map(chan);
      if (nums.some(Number.isNaN)) return null;
      const cl = (x) => Math.max(0, Math.min(255, x));
      return withAlpha({ r: cl(nums[0]), g: cl(nums[1]), b: cl(nums[2]) });
    }
    if (fn.startsWith('hsl')) {
      let h = parseFloat(toks[0]);
      if (toks[0].endsWith('turn')) h *= 360;
      else if (toks[0].endsWith('rad')) h *= 180 / Math.PI;
      const sat = parseFloat(toks[1]) / 100;
      const lig = parseFloat(toks[2]) / 100;
      if ([h, sat, lig].some(Number.isNaN)) return null;
      return withAlpha(hslToRgb(h, clamp01(sat), clamp01(lig)));
    }
    // oklch(L C H): L は % か 0..1、C は数値か % (0.4 = 100% 扱い)、H は角度。
    let L = parseFloat(toks[0]);
    if (toks[0].endsWith('%')) L /= 100;
    let C = parseFloat(toks[1]);
    if (toks[1].endsWith('%')) C = C / 100 * 0.4;
    let H = parseFloat(toks[2]);
    if (toks[2].endsWith('turn')) H *= 360;
    else if (toks[2].endsWith('rad')) H *= 180 / Math.PI;
    if ([L, C, H].some(Number.isNaN)) return null;
    return withAlpha(oklchToRgbInGamut({ L: clamp01(L), C: Math.max(0, C), H }));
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
// sRGB gamut 内にあるかの判定 (線形 RGB が 0..1 に収まるか)。
function oklchInGamut(L, C, H) {
  const rad = H * Math.PI / 180;
  const lin = oklabToLinear({ L, a: C * Math.cos(rad), b: C * Math.sin(rad) });
  return lin.every(v => v >= -0.001 && v <= 1.001);
}
// CSS Color 4 の chroma reduction の考え方で gamut へ寄せる: 同じ L/H のまま
// C を二分探索で sRGB gamut 内の最大まで詰める。チャンネルクリップより
// 色相が保たれ、面の表示色とクリック結果が一致する。
function oklchToRgbInGamut(o) {
  if (oklchInGamut(o.L, o.C, o.H)) return oklchToRgb(o);
  let lo = 0, hi = Math.max(0, o.C);
  for (let i = 0; i < 8; i++) {
    const mid = (lo + hi) / 2;
    if (oklchInGamut(o.L, mid, o.H)) lo = mid; else hi = mid;
  }
  return oklchToRgb({ L: o.L, C: lo, H: o.H });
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
// alpha の見分け用チェッカーボード。色レイヤーを上に、チェッカーを下に敷くことで、
// 不透明なときは色だけが、半透明なときはチェッカーが透けて見える。
const COLOR_CHECKER_BG = 'conic-gradient(rgba(128,128,128,.5) 25%, rgba(128,128,128,.12) 0 50%, rgba(128,128,128,.5) 0 75%, rgba(128,128,128,.12) 0)';
function paintSwatch(el, hex) {
  el.style.backgroundColor = '';
  el.style.backgroundImage = 'linear-gradient(' + hex + ', ' + hex + '), ' + COLOR_CHECKER_BG;
  el.style.backgroundSize = 'auto, 10px 10px';
}
let colorPopEl = null;
let colorPopState = null;
let colorPlaneCache = { key: '', canvas: null };
const COLOR_PLANE = 232;
const COLOR_CHROMA_MAX = 0.37;
// 面の土台キャンバス (色相ごとに作り直しはせずキャッシュする)。
// surface='hsv':  x=彩度, y=明度 (上=1)。すべて sRGB 内で gamut の問題がない。
// surface='oklch': x=Chroma, y=Lightness。gamut 外は chroma reduction 済みの色で
//                    描くため、表示色 = クリック結果になる。
function renderColorPlane(hue, surface) {
  const key = surface + ':' + Math.round(hue * 2);
  if (colorPlaneCache.key === key && colorPlaneCache.canvas) return colorPlaneCache.canvas;
  const off = document.createElement('canvas');
  off.width = COLOR_PLANE; off.height = COLOR_PLANE;
  const ctx = off.getContext('2d');
  const img = ctx.createImageData(COLOR_PLANE, COLOR_PLANE);
  for (let y = 0; y < COLOR_PLANE; y++) {
    for (let x = 0; x < COLOR_PLANE; x++) {
      let rgb;
      if (surface === 'hsv') {
        rgb = hsvToRgb(hue, x / (COLOR_PLANE - 1), 1 - y / (COLOR_PLANE - 1));
      } else {
        const L = 1 - y / (COLOR_PLANE - 1);
        const C = COLOR_CHROMA_MAX * x / (COLOR_PLANE - 1);
        rgb = oklchToRgbInGamut({ L, C, H: hue });
      }
      const i = (y * COLOR_PLANE + x) * 4;
      img.data[i] = rgb.r; img.data[i + 1] = rgb.g; img.data[i + 2] = rgb.b; img.data[i + 3] = 255;
    }
  }
  ctx.putImageData(img, 0, 0);
  colorPlaneCache = { key, canvas: off };
  return off;
}
// 色相帯の土台 (面によらない基準色で1回だけ描く)。毎フレームの描き直しを避ける。
let colorHueStripCache = { surface: '', canvas: null };
function renderHueStripBase(surface) {
  if (colorHueStripCache.surface === surface && colorHueStripCache.canvas) return colorHueStripCache.canvas;
  const off = document.createElement('canvas');
  off.width = 18; off.height = COLOR_PLANE;
  const ctx = off.getContext('2d');
  for (let y = 0; y < COLOR_PLANE; y++) {
    const hh = 360 - 360 * y / (COLOR_PLANE - 1);
    const c = surface === 'hsv'
      ? hsvToRgb(hh, 1, 1)
      : oklchToRgbInGamut({ L: 0.7, C: 0.25, H: hh });
    ctx.fillStyle = hexOf(c.r, c.g, c.b);
    ctx.fillRect(0, y, off.width, 1);
  }
  colorHueStripCache = { surface, canvas: off };
  return off;
}
function drawColorPlaneAndHue() {
  if (!colorPopState) return;
  const plane = document.getElementById('colorPopPlane');
  const strip = document.getElementById('colorPopHue');
  const surface = colorPopState.surface === 'hsv' ? 'hsv' : 'oklch';
  let hue, hx, hy;
  if (surface === 'hsv') {
    const hsv = rgbToHsvObj(colorPopState.rgb);
    hue = hsv.h;
    hx = Math.min(COLOR_PLANE - 1, hsv.s * (COLOR_PLANE - 1));
    hy = (1 - Math.max(0, Math.min(1, hsv.v))) * (COLOR_PLANE - 1);
  } else {
    const oc = rgbToOklch(colorPopState.rgb);
    hue = oc.H;
    hx = Math.min(COLOR_PLANE - 1, oc.C / COLOR_CHROMA_MAX * (COLOR_PLANE - 1));
    hy = (1 - Math.max(0, Math.min(1, oc.L))) * (COLOR_PLANE - 1);
  }
  if (plane) {
    const ctx = plane.getContext('2d');
    ctx.clearRect(0, 0, COLOR_PLANE, COLOR_PLANE);
    ctx.drawImage(renderColorPlane(hue, surface), 0, 0);
    ctx.beginPath(); ctx.arc(hx, hy, 7, 0, Math.PI * 2);
    ctx.fillStyle = '#fff'; ctx.fill();
    ctx.strokeStyle = '#111'; ctx.lineWidth = 2; ctx.stroke();
  }
  if (strip) {
    const ctx = strip.getContext('2d');
    ctx.clearRect(0, 0, strip.width, strip.height);
    ctx.drawImage(renderHueStripBase(surface), 0, 0);
    const hy2 = (1 - hue / 360) * (strip.height - 1);
    ctx.fillStyle = '#fff';
    ctx.fillRect(0, hy2 - 1.5, strip.width, 3);
    strip.setAttribute('aria-valuenow', String(Math.round(hue)));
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
// 色相環の土台は色相に依らないので1回だけ描いて再利用する。
let colorWheelRingCache = null;
function renderWheelRingBase() {
  if (colorWheelRingCache) return colorWheelRingCache;
  const off = document.createElement('canvas');
  off.width = COLOR_PLANE; off.height = COLOR_PLANE;
  const ctx = off.getContext('2d');
  const c = COLOR_PLANE / 2;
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
  colorWheelRingCache = off;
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
  ctx.drawImage(renderWheelRingBase(), 0, 0);
  const rMid = (COLOR_WHEEL_R_OUT + COLOR_WHEEL_R_RING) / 2;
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
  const surface = (colorPopState && colorPopState.surface) || 'hsv';
  const plane = document.getElementById('colorPopPlane');
  const strip = document.getElementById('colorPopHue');
  const wheel = document.getElementById('colorPopWheel');
  if (plane) plane.style.display = surface === 'wheel' ? 'none' : '';
  if (strip) strip.style.display = surface === 'wheel' ? 'none' : '';
  if (wheel) wheel.style.display = surface === 'wheel' ? '' : 'none';
  if (plane) {
    plane.title = surface === 'hsv'
      ? 'Saturation × Value (HSV). Arrow keys adjust (Shift = fine).'
      : 'Lightness × Chroma (Oklch; out-of-gamut colors are chroma-reduced into sRGB). Arrow keys adjust (Shift = fine).';
  }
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
  return oklchToRgbInGamut({ L: vals.L / 100, C: vals.C, H: vals.H });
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
    // 数値欄はキー入力の途中 (例: "255" の "2") で色が跳ねないよう、
    // change (Enter/フォーカス外れ) でのみ適用する。スピナークリックは
    // inputType が insertText にならないため即時適用してよい。
    num.addEventListener('change', apply);
    num.addEventListener('input', (e) => {
      if (e.inputType && e.inputType.startsWith('insert')) return;
      range.value = num.value; apply();
    });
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
  // 表示中の面だけ描く (従来は Oklch 面・色相環の両方を毎回描いていた)。
  if (colorPopState.surface === 'wheel') drawColorWheel();
  else drawColorPlaneAndHue();
  const hex = hexWithAlpha(colorPopState.rgb, colorPopState.a);
  const prev = document.getElementById('colorPopPreview');
  // 色レイヤーの下にチェッカーを敷き、alpha が判るようにする。
  if (prev) paintSwatch(prev, hex);
  const hexIn = document.getElementById('colorPopHex');
  if (hexIn && document.activeElement !== hexIn) hexIn.value = hex;
  refreshColorModeFields();
  if (fire && colorPopState.onPick) colorPopState.onPick(hex);
}
// ドラッグ中の連続した変更は次フレームに寄せて描画を間引く。onPick (ホストへの
// 反映) は即時行い、見た目の追従だけを rAF に同期させる。
let colorRefreshRaf = 0;
function scheduleRefreshColorPop() {
  if (colorRefreshRaf) return;
  colorRefreshRaf = requestAnimationFrame(() => {
    colorRefreshRaf = 0;
    refreshColorPop(false);
  });
}
function applyColorRgb(rgb, fire) {
  if (!colorPopState) return;
  const cl = (x) => Math.max(0, Math.min(255, Math.round(x)));
  colorPopState.rgb = { r: cl(rgb.r), g: cl(rgb.g), b: cl(rgb.b) };
  if (fire) {
    colorPopState.pickedHex = hexWithAlpha(colorPopState.rgb, colorPopState.a);
    if (colorPopState.onPick) colorPopState.onPick(colorPopState.pickedHex);
    scheduleRefreshColorPop();
  } else {
    refreshColorPop(false);
  }
}
// ---------- 最近使った色 ----------
const COLOR_RECENTS_KEY = 'comfyc-colorpicker-recents-v1';
const COLOR_RECENTS_MAX = 12;
function loadColorRecents() {
  try {
    const raw = localStorage.getItem(COLOR_RECENTS_KEY);
    const arr = raw ? JSON.parse(raw) : [];
    return Array.isArray(arr) ? arr.filter(x => parseColorString(String(x))) : [];
  } catch (e) { return []; }
}
function pushColorRecent(hex) {
  const p = parseColorString(hex);
  if (!p) return;
  const norm = hexWithAlpha(p, p.a !== undefined ? p.a : 1);
  const next = [norm, ...loadColorRecents().filter(x => x.toLowerCase() !== norm.toLowerCase())]
    .slice(0, COLOR_RECENTS_MAX);
  try { localStorage.setItem(COLOR_RECENTS_KEY, JSON.stringify(next)); } catch (e) {}
  renderColorRecents();
}
function renderColorRecents() {
  const host = document.getElementById('colorPopRecents');
  if (!host) return;
  const recents = loadColorRecents();
  host.innerHTML = '';
  host.style.display = recents.length ? '' : 'none';
  if (!recents.length) return;
  const lab = document.createElement('span');
  lab.className = 'recentsLabel';
  lab.textContent = 'Recent';
  host.appendChild(lab);
  for (const hex of recents) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'recentSwatch alphaChecker';
    paintSwatch(b, hex);
    b.title = hex;
    b.setAttribute('aria-label', 'Recent color ' + hex);
    b.addEventListener('click', () => {
      if (!colorPopState) return;
      const p = parseColorString(hex);
      if (!p) return;
      colorPopState.a = p.a !== undefined ? p.a : 1;
      applyColorRgb(p, true);
      refreshColorPop(false);
    });
    host.appendChild(b);
  }
}
function recordColorRecent() {
  if (!colorPopState) return;
  const picked = colorPopState.pickedHex;
  if (picked && picked.toLowerCase() !== (colorPopState.initialHex || '').toLowerCase()) {
    pushColorRecent(picked);
  }
}
function ensureColorPicker() {
  if (colorPopEl) return colorPopEl;
  const pop = document.createElement('div');
  pop.id = 'colorPop';
  pop.hidden = true;
  const surfaces = document.createElement('div');
  surfaces.className = 'colorSurfaceBtns';
  for (const [s, label] of [['hsv', '▦ HSV square'], ['oklch', '▭ Oklch plane'], ['wheel', '◯△ Hue wheel']]) {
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
  plane.tabIndex = 0; plane.title = 'Saturation × Value (HSV). Arrow keys adjust (Shift = fine).';
  const strip = document.createElement('canvas');
  strip.id = 'colorPopHue'; strip.width = 18; strip.height = COLOR_PLANE;
  strip.tabIndex = 0; strip.title = 'Hue. Arrow keys adjust (Shift = fine).';
  strip.setAttribute('role', 'slider');
  strip.setAttribute('aria-label', 'Hue');
  strip.setAttribute('aria-valuemin', '0');
  strip.setAttribute('aria-valuemax', '360');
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
    colorPopState.pickedHex = hexWithAlpha(colorPopState.rgb, colorPopState.a);
    refreshColorPop(true);
  };
  aRange.addEventListener('input', () => { aNum.value = aRange.value; applyAlpha(); });
  // 数値欄はフィールド行と同じくコミット時 (change / スピナー) に適用する。
  aNum.addEventListener('change', applyAlpha);
  aNum.addEventListener('input', (e) => {
    if (e.inputType && e.inputType.startsWith('insert')) return;
    aRange.value = aNum.value; applyAlpha();
  });
  alphaRow.appendChild(aLab); alphaRow.appendChild(aRange); alphaRow.appendChild(aNum);
  pop.appendChild(alphaRow);
  const hexRow = document.createElement('div');
  hexRow.className = 'colorHexRow';
  const prev = document.createElement('span');
  prev.id = 'colorPopPreview'; prev.className = 'swatchPrev alphaChecker';
  const hexIn = document.createElement('input');
  hexIn.type = 'text'; hexIn.id = 'colorPopHex'; hexIn.title = 'Color value (#rrggbb, #rrggbbaa, rgb(...), hsl(...), oklch(...) など)';
  const applyHexText = () => {
    if (!colorPopState) return false;
    const p = parseColorString(hexIn.value);
    if (!p) return false;
    colorPopState.a = p.a !== undefined ? p.a : 1;
    applyColorRgb(p, true);
    return true;
  };
  // 完全な形式になった時点でライブ適用し、change で不正なら現在色へ戻す。
  hexIn.addEventListener('input', applyHexText);
  hexIn.addEventListener('change', () => {
    if (!applyHexText() && colorPopState) {
      hexIn.value = hexWithAlpha(colorPopState.rgb, colorPopState.a);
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
  const recents = document.createElement('div');
  recents.id = 'colorPopRecents';
  recents.className = 'colorRecents';
  recents.style.display = 'none';
  pop.appendChild(recents);
  document.body.appendChild(pop);
  renderColorRecents();
  const planePoint = (e) => {
    const r = plane.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(COLOR_PLANE - 1, (e.clientX - r.left) * COLOR_PLANE / r.width)),
      y: Math.max(0, Math.min(COLOR_PLANE - 1, (e.clientY - r.top) * COLOR_PLANE / r.height)),
    };
  };
  const applyPlanePoint = (p) => {
    if (!colorPopState) return;
    if (colorPopState.surface === 'hsv') {
      const cur = rgbToHsvObj(colorPopState.rgb);
      applyColorRgb(hsvToRgb(cur.h, p.x / (COLOR_PLANE - 1), 1 - p.y / (COLOR_PLANE - 1)), true);
      return;
    }
    const cur = rgbToOklch(colorPopState.rgb);
    const L = 1 - p.y / (COLOR_PLANE - 1);
    const C = COLOR_CHROMA_MAX * p.x / (COLOR_PLANE - 1);
    applyColorRgb(oklchToRgbInGamut({ L, C, H: cur.H }), true);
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
      if (colorPopState.surface === 'hsv') {
        const cur = rgbToHsvObj(colorPopState.rgb);
        applyColorRgb(hsvToRgb(H, cur.s, cur.v), true);
      } else {
        const cur = rgbToOklch(colorPopState.rgb);
        applyColorRgb(oklchToRgbInGamut({ L: cur.L, C: cur.C, H }), true);
      }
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
    // Shift = 微調整 (1/5 刻み)。
    const fine = e.shiftKey ? 0.2 : 1;
    let used = true;
    if (colorPopState.surface === 'hsv') {
      const cur = rgbToHsvObj(colorPopState.rgb);
      const stepS = 0.05 * fine, stepV = 0.05 * fine;
      if (e.key === 'ArrowLeft') applyColorRgb(hsvToRgb(cur.h, Math.max(0, cur.s - stepS), cur.v), true);
      else if (e.key === 'ArrowRight') applyColorRgb(hsvToRgb(cur.h, Math.min(1, cur.s + stepS), cur.v), true);
      else if (e.key === 'ArrowUp') applyColorRgb(hsvToRgb(cur.h, cur.s, Math.min(1, cur.v + stepV)), true);
      else if (e.key === 'ArrowDown') applyColorRgb(hsvToRgb(cur.h, cur.s, Math.max(0, cur.v - stepV)), true);
      else used = false;
    } else {
      const cur = rgbToOklch(colorPopState.rgb);
      const stepC = 0.01 * fine, stepL = 0.02 * fine;
      if (e.key === 'ArrowLeft') applyColorRgb(oklchToRgbInGamut({ L: cur.L, C: Math.max(0, cur.C - stepC), H: cur.H }), true);
      else if (e.key === 'ArrowRight') applyColorRgb(oklchToRgbInGamut({ L: cur.L, C: Math.min(COLOR_CHROMA_MAX, cur.C + stepC), H: cur.H }), true);
      else if (e.key === 'ArrowUp') applyColorRgb(oklchToRgbInGamut({ L: Math.min(1, cur.L + stepL), C: cur.C, H: cur.H }), true);
      else if (e.key === 'ArrowDown') applyColorRgb(oklchToRgbInGamut({ L: Math.max(0, cur.L - stepL), C: cur.C, H: cur.H }), true);
      else used = false;
    }
    if (used) e.preventDefault();
  });
  strip.addEventListener('keydown', (e) => {
    if (!colorPopState) return;
    const step = e.shiftKey ? 1 : 5;
    let delta = 0;
    if (e.key === 'ArrowRight' || e.key === 'ArrowUp') delta = step;
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') delta = -step;
    else return;
    e.preventDefault();
    if (colorPopState.surface === 'hsv') {
      const cur = rgbToHsvObj(colorPopState.rgb);
      applyColorRgb(hsvToRgb(cur.h + delta, cur.s, cur.v), true);
    } else {
      const cur = rgbToOklch(colorPopState.rgb);
      applyColorRgb(oklchToRgbInGamut({ L: cur.L, C: cur.C, H: cur.H + delta }), true);
    }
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
  recordColorRecent();
  if (colorRefreshRaf) { cancelAnimationFrame(colorRefreshRaf); colorRefreshRaf = 0; }
  if (colorPopEl) colorPopEl.hidden = true;
  if (colorPopState) colorPopState.dragging = null;
}
function openColorPicker(anchor, value, onPick) {
  const pop = ensureColorPicker();
  if (!pop.hidden && colorPopState && colorPopState.anchor === anchor) {
    hideColorPicker();
    return;
  }
  if (!pop.hidden) recordColorRecent();
  const parsed = parseColorString(String(value ?? '')) || { r: 0, g: 0, b: 0 };
  const initialRgb = { r: parsed.r, g: parsed.g, b: parsed.b };
  const initialA = parsed.a !== undefined ? parsed.a : 1;
  colorPopState = {
    rgb: initialRgb,
    a: initialA,
    mode: colorPopState ? colorPopState.mode : 'oklch',
    surface: (colorPopState && colorPopState.surface)
      || storedColorSurface() || 'hsv',
    onPick, anchor, dragging: null,
    initialHex: hexWithAlpha(initialRgb, initialA),
    pickedHex: null,
  };
  pop.hidden = false;
  applyColorSurface();
  buildColorModeFields();
  renderColorRecents();
  refreshColorPop(false);
  // 固定の推定サイズではなく実測で配置し、画面の外へはみ出さないようにする。
  const rect = anchor.getBoundingClientRect();
  const pw = pop.offsetWidth || 300;
  const ph = pop.offsetHeight || 560;
  const left = Math.max(8, Math.min(rect.left, Math.max(8, window.innerWidth - pw - 8)));
  let top = rect.bottom + 6;
  if (top + ph > window.innerHeight - 8) top = Math.max(8, rect.top - ph - 6);
  pop.style.left = left + 'px';
  pop.style.top = top + 'px';
}

  function normalizeHex(v) {
    const p = parseColorString(String(v === null || v === undefined ? "" : v));
    if (!p) return "#000000";
    return hexWithAlpha(p, p.a !== undefined ? p.a : 1);
  }
  function mount(el, ctx) {
    const row = document.createElement('div');
    row.className = 'colorRow';
    const picker = document.createElement('button');
    picker.type = 'button';
    picker.className = 'colorSwatchBtn alphaChecker';
    picker.title = 'Pick a color (HSV square / Oklch plane / hue wheel; RGB/HSL/Oklch/CMYK, recent colors). Output format is decided by .to_str/.to_int(fmt = ...) in the graph';
    const inp = document.createElement('input');
    inp.type = 'text';
    inp.placeholder = '#rrggbb';
    inp.setAttribute('aria-label', ctx.name + ' color');
    let destroyed = false;
    function show(v) {
      const h = normalizeHex(v);
      paintSwatch(picker, h);
      if (document.activeElement !== inp) inp.value = h;
    }
    picker.addEventListener('click', () => {
      openColorPicker(picker, inp.value || ctx.value || "#000000", (hex) => {
        if (destroyed) return;
        inp.value = hex;
        paintSwatch(picker, hex);
        ctx.onChange(hex);
      });
    });
    inp.addEventListener('input', () => {
      const p = parseColorString(inp.value);
      if (!p) return;
      const h = hexWithAlpha(p, p.a !== undefined ? p.a : 1);
      paintSwatch(picker, h);
      ctx.onChange(h);
    });
    row.appendChild(picker);
    row.appendChild(inp);
    el.appendChild(row);
    show(ctx.value);
    return {
      setValue(v) { show(v); },
      destroy() {
        destroyed = true;
        if (colorPopState && colorPopState.anchor === picker) hideColorPicker();
      },
    };
  }
  window.ComfycWidgets.register('color-picker', { mount, openPicker: openColorPicker });
})();
