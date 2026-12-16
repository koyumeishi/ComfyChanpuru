// xy-curve: 平たい点列 [x1, y1, x2, y2, ...] (list<float>) を 2D カーブで編集する
// ユーザー定義ウィジェットのサンプル plugin (docs/en/agent/design/10-custom-widgets.md §3)。
//
// 使い方:
//   - 点をドラッグして移動する
//   - 空所をクリックすると点が追加される (そのままドラッグできる)
//   - 点をダブルクリックすると削除される (最低 2 点は残る)
// 値は宣言型のまま返すだけであり、prompt 側の符号化はホストが行う。
(function () {
  'use strict';

  function num(v, fallback) {
    const n = typeof v === 'number' ? v : parseFloat(v);
    return Number.isFinite(n) ? n : fallback;
  }
  function clamp01(v) { return Math.max(0, Math.min(1, v)); }
  function round3(v) { return Math.round(v * 1000) / 1000; }
  // 値 (平たい配列) を [x, y] の点列へ正規化する (最低 2 点、範囲は 0..1)。
  function normalizePoints(v) {
    const pts = [];
    if (Array.isArray(v)) {
      for (let i = 0; i + 1 < v.length; i += 2) {
        pts.push([clamp01(num(v[i], 0)), clamp01(num(v[i + 1], 0))]);
      }
    }
    if (pts.length < 2) return [[0, 0], [1, 0]];
    return pts;
  }

  function mount(el, ctx) {
    const opts = ctx.options || {};
    const width = Math.max(80, num(opts.width, 220));
    const height = Math.max(40, num(opts.height, 80));
    let points = normalizePoints(ctx.value);

    const canvas = document.createElement('canvas');
    canvas.style.width = width + 'px';
    canvas.style.height = height + 'px';
    canvas.style.touchAction = 'none';
    canvas.title = 'Drag points; click empty space to add; double-click a point to remove';
    const scale = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    el.appendChild(canvas);
    const g = canvas.getContext('2d');
    g.scale(scale, scale);

    function flat() {
      const out = [];
      for (const [x, y] of points) out.push(round3(x), round3(y));
      return out;
    }
    function emit() { ctx.onChange(flat()); }

    function px(x) { return x * width; }
    function py(y) { return height - y * height; }
    function draw() {
      g.clearRect(0, 0, width, height);
      g.fillStyle = 'rgba(127,127,127,0.08)';
      g.fillRect(0, 0, width, height);
      g.strokeStyle = 'rgba(127,127,127,0.35)';
      g.lineWidth = 1;
      for (let i = 1; i < 4; i++) {
        g.beginPath(); g.moveTo(px(i / 4), 0); g.lineTo(px(i / 4), height); g.stroke();
        g.beginPath(); g.moveTo(0, py(i / 4)); g.lineTo(width, py(i / 4)); g.stroke();
      }
      const sorted = points.slice().sort((a, b) => a[0] - b[0]);
      g.strokeStyle = '#6ea8fe';
      g.lineWidth = 2;
      g.beginPath();
      sorted.forEach(([x, y], i) => {
        if (i === 0) g.moveTo(px(x), py(y)); else g.lineTo(px(x), py(y));
      });
      g.stroke();
      for (const [x, y] of points) {
        g.fillStyle = '#6ea8fe';
        g.beginPath(); g.arc(px(x), py(y), 4.5, 0, Math.PI * 2); g.fill();
        g.fillStyle = '#ffffff';
        g.beginPath(); g.arc(px(x), py(y), 1.8, 0, Math.PI * 2); g.fill();
      }
    }

    function posOf(e) {
      const rect = canvas.getBoundingClientRect();
      return [
        clamp01((e.clientX - rect.left) / rect.width),
        clamp01(1 - (e.clientY - rect.top) / rect.height),
      ];
    }
    function nearestIndex(p) {
      let best = -1;
      let bestDist = 10; // px
      points.forEach(([x, y], i) => {
        const d = Math.hypot(px(x) - px(p[0]), py(y) - py(p[1]));
        if (d < bestDist) { bestDist = d; best = i; }
      });
      return best;
    }

    let dragIdx = -1;
    function onPointerDown(e) {
      const p = posOf(e);
      let idx = nearestIndex(p);
      if (idx < 0) {
        points.push(p);
        idx = points.length - 1;
      }
      dragIdx = idx;
      points[dragIdx] = p;
      try { canvas.setPointerCapture(e.pointerId); } catch (err) { /* noop */ }
      draw();
      emit();
      e.preventDefault();
    }
    function onPointerMove(e) {
      if (dragIdx < 0) return;
      points[dragIdx] = posOf(e);
      draw();
      emit();
    }
    function onPointerUp() { dragIdx = -1; }
    function onDblClick(e) {
      const idx = nearestIndex(posOf(e));
      if (idx >= 0 && points.length > 2) {
        points.splice(idx, 1);
        draw();
        emit();
      }
    }
    canvas.addEventListener('pointerdown', onPointerDown);
    canvas.addEventListener('pointermove', onPointerMove);
    canvas.addEventListener('pointerup', onPointerUp);
    canvas.addEventListener('dblclick', onDblClick);
    draw();

    return {
      setValue(v) {
        points = normalizePoints(v);
        draw();
      },
      destroy() {
        canvas.removeEventListener('pointerdown', onPointerDown);
        canvas.removeEventListener('pointermove', onPointerMove);
        canvas.removeEventListener('pointerup', onPointerUp);
        canvas.removeEventListener('dblclick', onDblClick);
      },
    };
  }

  window.ComfycWidgets.register('xy-curve', mount);
})();
