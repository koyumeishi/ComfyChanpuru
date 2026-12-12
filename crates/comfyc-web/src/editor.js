const $ = (id) => document.getElementById(id);
const sourceEl = $('source');
const gutterEl = $('gutter');

const SAMPLE = [
  'use comfy.std as n;',
  '',
  '// 古典的画像処理だけのグラフ (モデル不要・CPU実行用)',
  'pub graph classical_upscale() -> Image {',
  '    let img = n.LoadImage(image = "cfl_test.png");',
  '    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);',
  '    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");',
  '    up',
  '}',
  '',
].join('\n');

let currentDiags = [];
let outputs = { prompt: null, workflow: null, recipe: null };
let outputStale = false;
let currentOut = 'recipe';
let checkTimer = null;
let running = false;
let currentFileName = 'workflow.chanpuru';

// ---------- status bar / debug console / file name ----------
function setLspReady() {
  const el = $('stLsp');
  if (el) { el.textContent = 'LSP Ready'; el.classList.add('ok'); }
}
function setBackendStatus(state) {
  const el = $('stBackend');
  if (!el) return;
  el.classList.remove('ok', 'bad');
  if (state === 'ok') { el.textContent = 'Backend Connected'; el.classList.add('ok'); }
  else if (state === 'bad') { el.textContent = 'Backend Unavailable'; el.classList.add('bad'); }
  else { el.textContent = 'Backend —'; }
}
function logConsole(msg, cls) {
  const el = $('debugConsole');
  if (!el) return;
  if (el.dataset.empty !== '0') { el.innerHTML = ''; el.dataset.empty = '0'; }
  const line = document.createElement('div');
  if (cls) line.className = cls;
  line.textContent = msg;
  el.appendChild(line);
  while (el.children.length > 400) el.removeChild(el.firstChild);
  el.scrollTop = el.scrollHeight;
}
function setCurrentFileName(name) {
  if (!name) return;
  currentFileName = name;
  for (const id of ['fileName', 'expFileName', 'editorTabName']) {
    const el = $(id);
    if (el) el.textContent = name;
  }
}

// ---------- persistence ----------
function saveLocal() {
  try {
    localStorage.setItem('comfyc-editor-source', sourceEl.value);
    localStorage.setItem('comfyc-editor-server', $('server').value);
    localStorage.setItem('comfyc-editor-project', $('projectDir').value);
  } catch (e) {}
}
function restoreLocal() {
  try {
    const s = localStorage.getItem('comfyc-editor-source');
    if (s !== null) sourceEl.value = s;
    const srv = localStorage.getItem('comfyc-editor-server');
    if (srv) $('server').value = srv;
    const prj = localStorage.getItem('comfyc-editor-project');
    if (prj) $('projectDir').value = prj;
  } catch (e) {}
}
// 複数ファイルプロジェクト用: 空ならサーバ側の既定 (--project-dir) を使う。
function projectFields() {
  const v = $('projectDir').value.trim();
  return v ? { projectDir: v } : {};
}

// ---------- gutter / cursor ----------
function diagByLine() {
  const first = new Map();
  for (const d of currentDiags) {
    if (d.external) continue; // 依存ファイルの診断はバッファの行に付けない
    if (!first.has(d.line)) first.set(d.line, d.severity);
  }
  return first;
}
function updateGutter() {
  const byLine = diagByLine();
  const n = sourceEl.value.split('\n').length;
  let html = '';
  for (let i = 1; i <= n; i++) {
    const sev = byLine.get(i);
    if (sev === 'error') html += '<span class="err">' + i + '</span>\n';
    else if (sev === 'warning') html += '<span class="warn">' + i + '</span>\n';
    else html += i + '\n';
  }
  gutterEl.innerHTML = html;
  gutterEl.scrollTop = sourceEl.scrollTop;
}
function syncHlTransform() {
  const code = $('hlCode');
  if (code) {
    code.style.transform = 'translate(' + (-sourceEl.scrollLeft) + 'px,' + (-sourceEl.scrollTop) + 'px)';
  }
}
function syncScroll() {
  gutterEl.scrollTop = sourceEl.scrollTop; gutterEl.scrollLeft = 0;
  syncHlTransform();
}
window.addEventListener('resize', syncScroll);
function updateCursor() {
  const pos = sourceEl.selectionStart;
  const upto = sourceEl.value.slice(0, pos);
  const line = upto.split('\n').length;
  const col = pos - upto.lastIndexOf('\n');
  $('cursorPos').textContent = 'Ln ' + line + ', Col ' + col;
  scheduleHighlight();
}
function jumpToUtf16Range(start, end) {
  sourceEl.focus();
  sourceEl.setSelectionRange(start, end);
  const line = sourceEl.value.slice(0, start).split('\n').length - 1;
  sourceEl.scrollTop = Math.max(0, (line - 2) * 19);
  updateCursor();
}
function jumpToByteRange(byteStart, byteEnd) {
  const src = sourceEl.value;
  jumpToUtf16Range(byteToUtf16(src, byteStart), Math.max(byteToUtf16(src, byteStart) + 1, byteToUtf16(src, byteEnd)));
}
function jumpTo(line, column) {
  const lines = sourceEl.value.split('\n');
  let offset = 0;
  for (let i = 0; i < line - 1 && i < lines.length; i++) offset += lines[i].length + 1;
  offset += Math.max(0, column - 1);
  sourceEl.focus();
  sourceEl.setSelectionRange(offset, offset);
  sourceEl.scrollTop = Math.max(0, (line - 3) * 19);
  updateCursor();
}

// ---------- syntax highlighting (overlay <pre> + transparent textarea) ----------
// textarea の value は権威のまま保持し、ここでは #hl の中身しか書かない
// (undo / IME / 補完挿入に干渉しない)。トークン分類はクライアント側で
// lexer.rs の規則を鏡写しにする (即時反映・サーバ往復なし)。
let hlEnabled = true;
try { hlEnabled = localStorage.getItem('comfyc-editor-highlight') !== '0'; } catch (e) {}
let hlDiagRanges = [];
let hlHoverRange = null;
let hlComposing = false;
let hlRafPending = false;
let hlLastTokens = [];

function utf8ByteLen(cp) { return cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4; }
// UTF-16 index → UTF-8 バイトオフセット (サーバは後者で話す)
function utf16ToByte(src, idx) {
  let b = 0, u = 0;
  for (const ch of src) {
    const ul = ch.length;
    if (u + ul > idx) break;
    u += ul;
    b += utf8ByteLen(ch.codePointAt(0));
  }
  return b;
}
// UTF-8 バイトオフセット → UTF-16 index
function byteToUtf16(src, boff) {
  let b = 0, u = 0;
  for (const ch of src) {
    const bl = utf8ByteLen(ch.codePointAt(0));
    if (b + bl > boff) break;
    b += bl;
    u += ch.length;
  }
  return u;
}

const HL_KEYWORDS = new Set(['pub', 'use', 'as', 'graph', 'fn', 'let', 'for', 'in', 'if', 'else']);
const HL_BOOLS = new Set(['true', 'false', 'True', 'False']);
const HL_PUNCT3 = ['..=', '->'];
const HL_PUNCT2 = ['..', '==', '!=', '<=', '>=', '&&', '||', '|>'];
const HL_PUNCT1 = '(){}[],:;.=<>+-*/%!@#';

// lexer.rs と同等の手書きスキャナ (UTF-16 index 単位)
function tokenizeChanpuru(src) {
  const toks = [];
  const n = src.length;
  let i = 0;
  const isDigit = (c) => c >= '0' && c <= '9';
  const isIdentStart = (c) => (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c === '_';
  const isIdent = (c) => isIdentStart(c) || isDigit(c);
  function scanQuoted(start, quotePos) {
    // quotePos は '"' の位置。エスケープを処理し、改行で早打ち (未閉文字列の回復)
    let j = quotePos + 1;
    while (j < n) {
      const c = src[j];
      if (c === '\\') { j += 2; continue; }
      if (c === '"') return j + 1;
      if (c === '\n') return j;
      j++;
    }
    return n;
  }
  while (i < n) {
    const c = src[i];
    if (c === ' ' || c === '\t' || c === '\r' || c === '\n') { i++; continue; }
    if (c === '/' && src[i + 1] === '/') {
      let j = src.indexOf('\n', i);
      if (j < 0) j = n;
      toks.push({ start: i, end: j, text: src.slice(i, j), kind: 'comment' });
      i = j; continue;
    }
    // raw string: r"..." / r#"..."# / r##"..."##
    if (c === 'r') {
      let h = i + 1;
      while (src[h] === '#') h++;
      if (src[h] === '"') {
        const hashes = src.slice(i + 1, h);
        const close = '"' + hashes;
        const endAt = src.indexOf(close, h + 1);
        if (endAt >= 0) {
          const end = endAt + close.length;
          toks.push({ start: i, end, text: src.slice(i, end), kind: 'str' });
          i = end; continue;
        }
      }
    }
    if (c === 'f' && src[i + 1] === '"' && !isIdent(src[i - 1] || '')) {
      const end = scanQuoted(i, i + 1);
      toks.push({ start: i, end, text: src.slice(i, end), kind: 'str' });
      i = end; continue;
    }
    if (c === '"') {
      const end = scanQuoted(i, i);
      toks.push({ start: i, end, text: src.slice(i, end), kind: 'str' });
      i = end; continue;
    }
    if (isDigit(c)) {
      let j = i;
      while (j < n && (isDigit(src[j]) || src[j] === '_')) j++;
      if (src[j] === '.' && isDigit(src[j + 1])) {
        j++;
        while (j < n && (isDigit(src[j]) || src[j] === '_')) j++;
      }
      if (src[j] === 'e' || src[j] === 'E') {
        let k = j + 1;
        if (src[k] === '+' || src[k] === '-') k++;
        if (isDigit(src[k])) { while (k < n && isDigit(src[k])) k++; j = k; }
      }
      toks.push({ start: i, end: j, text: src.slice(i, j), kind: 'num' });
      i = j; continue;
    }
    if (isIdentStart(c)) {
      let j = i + 1;
      while (j < n && isIdent(src[j])) j++;
      const text = src.slice(i, j);
      const kind = HL_BOOLS.has(text) ? 'bool' : HL_KEYWORDS.has(text) ? 'kw' : 'ident';
      toks.push({ start: i, end: j, text, kind });
      i = j; continue;
    }
    const three = src.slice(i, i + 3);
    if (HL_PUNCT3.includes(three)) {
      toks.push({ start: i, end: i + 3, text: three, kind: 'punct' });
      i += 3; continue;
    }
    const two = src.slice(i, i + 2);
    if (HL_PUNCT2.includes(two)) {
      toks.push({ start: i, end: i + 2, text: two, kind: 'punct' });
      i += 2; continue;
    }
    if (HL_PUNCT1.includes(c)) {
      toks.push({ start: i, end: i + 1, text: c, kind: 'punct' });
      i++; continue;
    }
    i++; // その他の文字 (日本語の括弧等) は平文として流す
  }
  return toks;
}

// 文脈付き分類: [{start,end,cls}] (UTF-16, ソート済み・重なりなし)
function classifyTokens(src, toks) {
  const aliases = new Set();
  for (const m of src.matchAll(/^[ \t]*use[ \t]+([A-Za-z_][A-Za-z0-9_.]*)(?:[ \t]+as[ \t]+([A-Za-z_][A-Za-z0-9_]*))?/gm)) {
    aliases.add(m[2] || m[1].split('.').pop());
  }
  const declFnNames = new Set();
  const declNameIdx = new Set();
  const declaredVars = new Set();
  for (let i = 0; i < toks.length; i++) {
    const t = toks[i], prev = toks[i - 1];
    if (!prev) continue;
    if ((prev.text === 'graph' || prev.text === 'fn') && t.kind === 'ident') {
      declFnNames.add(t.text); declNameIdx.add(i);
    }
    if ((prev.text === 'let' || prev.text === 'for') && t.kind === 'ident') {
      declaredVars.add(t.text);
    }
    if (t.kind === 'ident' && toks[i + 1] && toks[i + 1].text === ':'
        && (prev.text === '(' || prev.text === ',')) {
      declaredVars.add(t.text);
    }
  }
  const spans = [];
  const parenStack = []; // 'decl' | 'call' | 'attr'
  let braceDepth = 0;
  let frame = null; // {kind:'ret'|'param', paren, brace, angle}
  const innermostParen = () => parenStack[parenStack.length - 1] || null;
  for (let i = 0; i < toks.length; i++) {
    const t = toks[i], prev = toks[i - 1] || null, prev2 = toks[i - 2] || null, next = toks[i + 1] || null;
    // 型モードの終了・開始判定
    if (frame) {
      if (frame.kind === 'ret' && frame.angle === 0 && t.text === '{' && braceDepth === frame.brace) frame = null;
      else if (frame.angle === 0 && (t.text === '=' || t.text === ',') && parenStack.length === frame.paren) frame = null;
      else if (frame.angle === 0 && t.text === ')' && parenStack.length === frame.paren) frame = null;
    }
    if (!frame && t.text === '->') {
      frame = { kind: 'ret', paren: parenStack.length, brace: braceDepth, angle: 0 };
    } else if (!frame && t.text === ':' && t.kind === 'punct'
        && (innermostParen() === 'decl' || (prev2 && prev2.text === 'let'))) {
      frame = { kind: 'param', paren: parenStack.length, brace: braceDepth, angle: 0 };
    }
    if (frame && t.text === '<' && t.kind === 'punct') frame.angle++;
    if (frame && t.text === '>' && t.kind === 'punct' && frame.angle > 0) frame.angle--;
    if (t.text === '{') braceDepth++;
    if (t.text === '}') braceDepth = Math.max(0, braceDepth - 1);
    if (t.text === '(') {
      let ctx = 'call';
      if (prev && (declFnNames.has(prev.text) || prev.text === 'graph' || prev.text === 'fn')) ctx = 'decl';
      else if (prev && prev2 && prev2.text === '@') ctx = 'attr';
      parenStack.push(ctx);
    }

    let cls = '';
    if (t.kind === 'comment') cls = 'tok-com';
    else if (t.kind === 'str') cls = 'tok-str';
    else if (t.kind === 'num') cls = 'tok-num';
    else if (t.kind === 'bool') cls = 'tok-bool';
    else if (t.kind === 'punct') cls = 'tok-punct';
    else { // ident / kw
      const isArgName = next && next.text === '=' && (innermostParen() === 'call' || innermostParen() === 'attr');
      if (prev && prev.text === '.' && prev2) {
        cls = (aliases.has(prev2.text) && next && next.text === '(') ? 'tok-class' : 'tok-field';
      } else if (isArgName) cls = 'tok-arg';
      else if (frame) cls = t.text === 'len' ? 'tok-kw' : 'tok-type';
      else if (prev && prev.text === '@') cls = 'tok-attr';
      else if (prev && prev.text === '[' && prev2 && prev2.text === '#') cls = 'tok-attr';
      else if (declNameIdx.has(i)) cls = 'tok-fn';
      else if (prev && (prev.text === 'let' || prev.text === 'for')) cls = 'tok-decl';
      else if (prev && prev.text === 'as') cls = 'tok-decl';
      else if (t.kind === 'kw') cls = 'tok-kw';
      else if (next && next.text === '(' && declFnNames.has(t.text)) cls = 'tok-fn';
      else if (next && next.text === '(' && t.text[0] >= 'A' && t.text[0] <= 'Z') cls = 'tok-class';
      else if (declaredVars.has(t.text)) cls = 'tok-var';
      else if (/^[A-Z][A-Z0-9_]*$/.test(t.text)) cls = 'tok-type';
    }
    if (cls) spans.push({ start: t.start, end: t.end, cls });
    if (t.text === ')') parenStack.pop();
  }
  return spans;
}

function currentWordRanges(src, toks) {
  const pos = sourceEl.selectionStart || 0;
  const tok = toks.find(t => (t.kind === 'ident' || t.kind === 'kw')
    && pos >= t.start && pos <= t.end);
  if (!tok) return [];
  return toks
    .filter(t => (t.kind === 'ident' || t.kind === 'kw') && t.text === tok.text)
    .map(t => ({ start: t.start, end: t.end }));
}

function renderHighlightNow() {
  const hl = $('hl'), code = $('hlCode');
  if (!hlEnabled) { code.textContent = ''; return; }
  const src = sourceEl.value;
  if (src.length > 200000) { code.textContent = src + ' '; hlLastTokens = []; return; }
  const toks = tokenizeChanpuru(src);
  hlLastTokens = toks;
  const spans = classifyTokens(src, toks);
  const curRanges = currentWordRanges(src, toks);
  const cuts = new Set([0, src.length]);
  for (const s of spans) { cuts.add(s.start); cuts.add(s.end); }
  for (const d of hlDiagRanges) { cuts.add(d.start); cuts.add(d.end); }
  for (const r of curRanges) { cuts.add(r.start); cuts.add(r.end); }
  if (hlHoverRange) { cuts.add(hlHoverRange.start); cuts.add(hlHoverRange.end); }
  const sorted = [...cuts].filter(x => x >= 0 && x <= src.length).sort((a, b) => a - b);
  let html = '';
  let si = 0, di = 0, ci = 0;
  for (let k = 0; k + 1 < sorted.length; k++) {
    const a = sorted[k], b = sorted[k + 1];
    if (b <= a) continue;
    while (si < spans.length && spans[si].end <= a) si++;
    while (di < hlDiagRanges.length && hlDiagRanges[di].end <= a) di++;
    while (ci < curRanges.length && curRanges[ci].end <= a) ci++;
    const classes = [];
    if (si < spans.length && spans[si].start <= a && a < spans[si].end) classes.push(spans[si].cls);
    if (di < hlDiagRanges.length && hlDiagRanges[di].start <= a && a < hlDiagRanges[di].end) classes.push(hlDiagRanges[di].cls);
    if (ci < curRanges.length && curRanges[ci].start <= a && a < curRanges[ci].end) classes.push('tok-cur');
    if (hlHoverRange && hlHoverRange.start <= a && a < hlHoverRange.end) classes.push('tok-hov');
    const text = escapeHtml(src.slice(a, b));
    html += classes.length ? '<span class="' + classes.join(' ') + '">' + text + '</span>' : text;
  }
  code.innerHTML = html + ' ';
  syncHlTransform();
}

function scheduleHighlight() {
  if (hlComposing || hlRafPending) return;
  hlRafPending = true;
  requestAnimationFrame(() => { hlRafPending = false; renderHighlightNow(); });
}

function applyHlEnabled() {
  $('editorWrap').classList.toggle('hl-off', !hlEnabled);
  $('hlToggle').checked = hlEnabled;
  scheduleHighlight();
}
$('hlToggle').addEventListener('change', (e) => {
  hlEnabled = e.target.checked;
  try { localStorage.setItem('comfyc-editor-highlight', hlEnabled ? '1' : '0'); } catch (err) {}
  applyHlEnabled();
});
sourceEl.addEventListener('compositionstart', () => {
  hlComposing = true;
  $('hlCode').textContent = sourceEl.value + ' ';
});
sourceEl.addEventListener('compositionend', () => {
  hlComposing = false;
  scheduleHighlight();
});

// ---------- diagnostics ----------
function renderDiags(diags) {
  currentDiags = diags || [];
  const list = $('diagList');
  list.innerHTML = '';
  const errors = currentDiags.filter(d => d.severity === 'error').length;
  const warnings = currentDiags.filter(d => d.severity === 'warning').length;
  $('diagCount').textContent = currentDiags.length ? String(currentDiags.length) : '';
  $('diagSummary').textContent = currentDiags.length
    ? errors + ' error(s), ' + warnings + ' warning(s)'
    : 'no diagnostics';
  if (!currentDiags.length) {
    const div = document.createElement('div');
    div.className = 'diag ok';
    div.textContent = '✓ no problems';
    list.appendChild(div);
  }
  for (const d of currentDiags) {
    const div = document.createElement('div');
    div.className = 'diag ' + (d.severity === 'error' ? 'error' : '');
    const code = document.createElement('span');
    code.className = 'code'; code.textContent = d.code + ' ';
    const pos = document.createElement('span');
    pos.className = 'pos';
    if (d.external && d.file) {
      const base = d.file.replace(/\\/g, '/').split('/').pop();
      pos.textContent = base + ':' + d.line + ':' + d.column + ' ';
      div.title = d.file;
    } else {
      pos.textContent = d.line + ':' + d.column + ' ';
      div.title = 'click to jump';
    }
    const msg = document.createElement('span'); msg.textContent = d.message;
    div.appendChild(code); div.appendChild(pos); div.appendChild(msg);
    if (!d.external) {
      div.addEventListener('click', () => {
        if (typeof d.start === 'number') jumpToByteRange(d.start, d.end);
        else jumpTo(d.line, d.column);
      });
    }
    list.appendChild(div);
  }
  // 波下線用範囲 (バイトオフセット → UTF-16)。編集すると無効化される (input 側で clear)
  hlDiagRanges = currentDiags
    .filter(d => !d.external && typeof d.start === 'number' && d.end > d.start)
    .map(d => ({
      start: byteToUtf16(sourceEl.value, d.start),
      end: byteToUtf16(sourceEl.value, d.end),
      cls: d.severity === 'error' ? 'diagE' : 'diagW',
    }))
    .sort((a, b) => a.start - b.start);
  updateGutter();
  scheduleHighlight();
}

async function postJson(url, body) {
  const resp = await fetch(url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  let data = null;
  try { data = await resp.json(); } catch (e) {}
  return { ok: resp.ok, status: resp.status, data };
}

async function check() {
  const sent = sourceEl.value;
  try {
    const { data } = await postJson('/api/check', { source: sent, ...projectFields() });
    if (sourceEl.value !== sent) { scheduleCheck(); return; } // 応答中に編集されたら捨てる
    if (data && data.diagnostics) { renderDiags(data.diagnostics); setLspReady(); }
  } catch (e) { /* server unreachable: keep last diagnostics */ }
}
function scheduleCheck() {
  clearTimeout(checkTimer);
  checkTimer = setTimeout(check, 400);
}

// ---------- bottom panel / compile / output ----------
let bottomPanelOpen = false;
function setBottomPanelOpen(open) {
  bottomPanelOpen = open;
  $('bottomPanel').classList.toggle('hidden', !open);
  try { localStorage.setItem('comfyc-editor-panel', open ? 'open' : 'closed'); } catch (e) {}
}
function showTab(name) {
  setBottomPanelOpen(true);
  document.querySelectorAll('.panelTabs button[data-panel]').forEach(b => {
    b.classList.toggle('active', b.dataset.panel === name);
  });
  for (const t of ['problems', 'console', 'artifacts', 'results']) {
    $('tab-' + t).classList.toggle('hidden', t !== name);
  }
}
document.querySelectorAll('.panelTabs button[data-panel]').forEach(b => {
  b.addEventListener('click', () => showTab(b.dataset.panel));
});
$('panelCloseBtn').addEventListener('click', () => setBottomPanelOpen(false));
$('diagSummary').addEventListener('click', () => showTab('problems'));

function fmtSize(v) {
  if (!v) return '—';
  const n = JSON.stringify(v).length;
  return n < 1024 ? n + ' B' : (n / 1024).toFixed(1) + ' KB';
}
function renderOutput() {
  const v = outputs[currentOut];
  $('outView').textContent = v ? JSON.stringify(v, null, 2) : '(no ' + currentOut + ' output — Build Recipe / Debug Run first)';
  $('artifactTitle').textContent = currentOut + '.json';
  document.querySelectorAll('.artifactItem').forEach(b => {
    b.classList.toggle('active', b.dataset.out === currentOut);
  });
  for (const k of ['recipe', 'prompt', 'workflow']) {
    const s = fmtSize(outputs[k]);
    const a = $('artSize-' + k); if (a) a.textContent = s;
    const e = $('expSize-' + k); if (e) e.textContent = s;
  }
}
document.querySelectorAll('.artifactItem').forEach(b => {
  b.addEventListener('click', () => { currentOut = b.dataset.out; renderOutput(); });
});
document.querySelectorAll('.expArtifact').forEach(b => {
  b.addEventListener('click', () => { currentOut = b.dataset.art; renderOutput(); showTab('artifacts'); });
});

function markRecipeStale() {
  const b = $('rpStaleBanner');
  if (b) b.classList.remove('hidden');
}
function setBuildStale(stale) {
  const cb = $('compileBtn');
  cb.classList.toggle('stale', stale);
  const bl = cb.querySelector('.buildLabel');
  if (bl) bl.textContent = stale ? 'Build Recipe *' : 'Build Recipe';
  cb.title = stale
    ? 'Source changed since the last build — click to rebuild the Recipe'
    : 'Build Recipe: generate the Recipe used by Generate mode from the DSL';
}

// コンパイルは安いので、Run / Send to Generate の前にも必ず最新ソースで行う
// (古い outputs.recipe を送ってしまう事故を防ぐ)。
// 引数 false のときは Output タブへ切り替えない (呼び出し側がタブを管理する)。
async function compile(showOutput) {
  const { ok, data } = await postJson('/api/compile', {
    source: sourceEl.value, workflow: true, recipe: true, ...projectFields(),
  });
  if (data && data.diagnostics) renderDiags(data.diagnostics);
  if (!ok) {
    showTab('problems');
    return null;
  }
  outputs = { prompt: data.prompt, workflow: data.workflow, recipe: data.recipe };
  outputStale = false;
  setBuildStale(false);
  if (data.recipe) renderRecipePreview(data.recipe);
  renderOutput();
  if (showOutput !== false) showTab('artifacts');
  return data;
}

// Build Recipe (primary action): compile, then show what Generate mode users
// will get in the Recipe Preview inspector.
async function buildRecipe() {
  logConsole('Build Recipe: compiling DSL → recipe.json …');
  const data = await compile(false);
  if (!data) {
    logConsole('Build Recipe failed — see the Problems panel.', 'logErr');
    return;
  }
  currentOut = 'recipe';
  renderOutput();
  if (data.recipe) renderRecipePreview(data.recipe);
  setInspectorOpen(true);
  const name = (data.recipe && data.recipe.meta && data.recipe.meta.name) || data.graphName || '';
  const nParams = data.recipe && Array.isArray(data.recipe.params) ? data.recipe.params.length : 0;
  logConsole('Recipe built: ' + name + ' (exposed params: ' + nParams + ')', 'logOk');
}

function downloadText(filename, text) {
  const blob = new Blob([text], { type: 'text/plain;charset=utf-8' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = filename;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

// ---------- run ----------
function setProgress(pct, msg) {
  $('progressBar').style.width = (pct || 0) + '%';
  if (msg !== undefined) $('runStatus').textContent = msg;
  $('runError').textContent = '';
}

async function run() {
  if (running) return;
  const server = $('server').value.replace(/\/+$/, '');
  if (!server) { showTab('results'); setProgress(0, 'error: ComfyUI server URL is empty'); return; }
  running = true;
  $('runBtn').disabled = true;
  showTab('results');
  $('gallery').innerHTML = '';
  setProgress(2, 'compiling…');
  try {
    // Run 前にも必ずコンパイルして Output / 診断を最新化する (失敗時は実行しない)。
    const compiled = await compile(false);
    if (!compiled) throw new Error('compile failed — see Problems panel');
    showTab('results');
    logConsole('Debug Run: prompt.json → ' + server + ' …');
    const { ok, data } = await postJson('/api/run', {
      source: sourceEl.value, server, timeoutSecs: 600, ...projectFields(),
    });
    if (data && data.diagnostics) renderDiags(data.diagnostics);
    if (!ok || !data || !data.jobId) {
      throw new Error((data && data.error) || ('run request failed: HTTP ' + (data ? '' : 'unknown')));
    }
    setProgress(5, 'queued (job ' + data.jobId + ')');
    for (;;) {
      await new Promise(r => setTimeout(r, 700));
      const resp = await fetch('/api/jobs/' + encodeURIComponent(data.jobId));
      const job = await resp.json();
      if (job.status === 'running') {
        let pct = 10;
        let msg = job.message || 'running…';
        if (job.progress) {
          const { value, max, node } = job.progress;
          pct = max > 0 ? Math.round(10 + 85 * value / max) : 10;
          msg = 'running ' + value + '/' + max + (node ? ' (node ' + node + ')' : '');
        }
        setProgress(pct, msg);
        continue;
      }
      if (job.status === 'succeeded') {
        setProgress(100, 'done' + (job.promptId ? ' — prompt ' + job.promptId : ''));
        setBackendStatus('ok');
        logConsole('Debug Run done' + (job.promptId ? ' — prompt ' + job.promptId : ''), 'logOk');
        for (const img of job.images || []) {
          const el = document.createElement('img');
          el.src = img.url;
          el.alt = img.filename;
          el.title = img.filename;
          $('gallery').prepend(el);
        }
        if (!(job.images || []).length) {
          $('runStatus').textContent += ' (no image outputs)';
        }
        break;
      }
      // failed
      setProgress(0, 'failed');
      logConsole('Debug Run failed: ' + (job.error || 'execution failed'), 'logErr');
      $('runError').textContent = job.error || 'execution failed';
      if (job.entry) $('runError').textContent += '\n' + JSON.stringify(job.entry, null, 2);
      break;
    }
  } catch (e) {
    setProgress(0, 'error');
    logConsole('Debug Run error: ' + e.message, 'logErr');
    $('runError').textContent = e.message;
  } finally {
    running = false;
    $('runBtn').disabled = false;
  }
}

// ---------- schema ----------
async function refreshSchemaInfo() {
  try {
    const resp = await fetch('/api/schema');
    const info = await resp.json();
    $('schemaInfo').textContent = info.loaded
      ? 'schema: ' + info.classes + ' node classes' + (info.fingerprint ? ' (' + info.fingerprint.slice(0, 19) + '…)' : '')
      : 'schema: none — open Settings and use “Sync nodes”, or load an object_info file';
    $('stSchema').textContent = info.loaded ? 'schema: ' + info.classes + ' classes' : 'schema: none';
    loadLibrary();
  } catch (e) {
    $('schemaInfo').textContent = 'schema: server unreachable';
    $('stSchema').textContent = 'schema: unreachable';
  }
}

// ---------- node library (sidebar: 階層ツリー) ----------
let libNodes = [];
let libSelected = null;
let libDetailOpen = false;
try { libDetailOpen = localStorage.getItem('comfyc-lib-detail') === 'open'; } catch (e) {}
let libMode = 'category';
try { libMode = localStorage.getItem('comfyc-lib-mode') || 'category'; } catch (e) {}
let libExpanded = new Set();
let libSeeded = false;

async function loadLibrary() {
  try {
    const resp = await fetch('/api/library');
    const data = await resp.json();
    libNodes = data.nodes || [];
  } catch (e) {
    libNodes = [];
  }
  libSeeded = false;
  libExpanded = new Set();
  renderLib();
}

function libSegments(node) {
  if (libMode === 'provider') {
    const segs = (node.provider || '').split('.').filter(Boolean);
    return segs.length ? segs : ['(unknown provider)'];
  }
  const segs = (node.category || '').split('/').filter(Boolean);
  return segs.length ? segs : ['(uncategorized)'];
}

function leafMatches(node, q) {
  if (!q) return true;
  const hay = (node.name + ' ' + (node.displayName || '') + ' ' + (node.category || '') + ' ' + (node.provider || '')).toLowerCase();
  return q.split(/\s+/).every(tok => hay.includes(tok));
}

// [{label,key,children:[],leaves:[],count}] のツリーを作る
function buildLibTree(query) {
  const q = (query || '').toLowerCase();
  const root = { label: '', key: '', children: [], leaves: [], count: 0 };
  const byKey = new Map();
  function groupFor(path) {
    let node = root;
    let key = '';
    for (const seg of path) {
      key = key ? key + '/' + seg : seg;
      let child = byKey.get(key);
      if (!child) {
        child = { label: seg, key, children: [], leaves: [], count: 0 };
        byKey.set(key, child);
        node.children.push(child);
      }
      node = child;
    }
    return node;
  }
  for (const n of libNodes) {
    if (!leafMatches(n, q)) continue;
    const g = groupFor(libSegments(n));
    g.leaves.push(n);
    let cur = g;
    while (cur && cur !== root) { cur.count++; cur = byKeyParent(cur, byKey, root); }
    root.count++;
  }
  return root;

  function byKeyParent(node, map, rootNode) {
    const idx = node.key.lastIndexOf('/');
    if (idx < 0) return rootNode;
    return map.get(node.key.slice(0, idx)) || rootNode;
  }
}

function renderLibLeaf(container, node, depth) {
  const div = document.createElement('div');
  div.className = 'libItem' + (node.name === libSelected ? ' sel' : '');
  div.style.paddingLeft = (14 + depth * 14) + 'px';
  div.textContent = node.name;
  div.title = node.name + (node.displayName && node.displayName !== node.name ? ' — ' + node.displayName : '');
  div.dataset.name = node.name;
  container.appendChild(div);
}

function renderLibTreeInto(container, tree, depth, query) {
  const searching = !!query;
  // 件数の多いグループを上にする
  const groups = [...tree.children].sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
  for (const g of groups) {
    const open = searching || libExpanded.has(g.key);
    const head = document.createElement('div');
    head.className = 'libGroup';
    head.style.paddingLeft = (8 + depth * 14) + 'px';
    head.dataset.groupKey = g.key;
    const chev = document.createElement('span');
    chev.className = 'chev';
    chev.textContent = open ? '▾' : '▸';
    const label = document.createElement('span');
    label.className = 'glabel';
    label.textContent = g.label;
    const cnt = document.createElement('span');
    cnt.className = 'cnt';
    cnt.textContent = g.count;
    head.appendChild(chev); head.appendChild(label); head.appendChild(cnt);
    head.title = g.key + ' (' + g.count + ')';
    container.appendChild(head);
    if (open) {
      renderLibTreeInto(container, g, depth + 1, query);
      const leaves = [...g.leaves].sort((a, b) => a.name.localeCompare(b.name));
      for (const leaf of leaves) renderLibLeaf(container, leaf, depth + 1);
    }
  }
}

function renderFlat(query) {
  const list = $('libList');
  const q = (query || '').toLowerCase();
  const names = libNodes.map(n => n.name);
  const filtered = q ? names.filter(n => n.toLowerCase().includes(q)) : names;
  const CAP = 250;
  list.innerHTML = '';
  if (!libNodes.length) {
    const div = document.createElement('div');
    div.className = 'libMore';
    div.textContent = 'no schema loaded — use “Sync nodes”';
    list.appendChild(div);
    return;
  }
  for (const name of filtered.slice(0, CAP)) {
    const div = document.createElement('div');
    div.className = 'libItem' + (name === libSelected ? ' sel' : '');
    div.textContent = name;
    div.title = name;
    div.dataset.name = name;
    list.appendChild(div);
  }
  if (filtered.length > CAP) {
    const div = document.createElement('div');
    div.className = 'libMore';
    div.textContent = '… and ' + (filtered.length - CAP) + ' more — narrow the filter';
    list.appendChild(div);
  }
}

function renderLib() {
  document.querySelectorAll('.libModes button').forEach(b => {
    b.classList.toggle('active', b.dataset.libmode === libMode);
  });
  const query = $('libSearch').value || '';
  if (libMode === 'flat') {
    renderFlat(query);
    return;
  }
  const list = $('libList');
  list.innerHTML = '';
  if (!libNodes.length) {
    const div = document.createElement('div');
    div.className = 'libMore';
    div.textContent = 'no schema loaded — use “Sync nodes”';
    list.appendChild(div);
    return;
  }
  const tree = buildLibTree(query);
  if (!libSeeded && !query) {
    // 初期表示: 第1階層だけ開く
    for (const g of tree.children) libExpanded.add(g.key);
    libSeeded = true;
  }
  if (!tree.count) {
    const div = document.createElement('div');
    div.className = 'libMore';
    div.textContent = 'no nodes match “' + query + '”';
    list.appendChild(div);
    return;
  }
  renderLibTreeInto(list, tree, 0, query);
}

// クリック委譲: グループ見出しは開閉、ノード名は詳細表示、ダブルクリックで挿入
$('libList').addEventListener('click', (e) => {
  const group = e.target.closest('.libGroup');
  if (group) {
    const key = group.dataset.groupKey;
    if (libExpanded.has(key)) libExpanded.delete(key); else libExpanded.add(key);
    renderLib();
    return;
  }
  const item = e.target.closest('.libItem');
  if (item) selectNode(item.dataset.name);
});
$('libList').addEventListener('dblclick', (e) => {
  const item = e.target.closest('.libItem');
  if (item) insertCall(item.dataset.name);
});

document.querySelectorAll('.libModes button').forEach(b => {
  b.addEventListener('click', () => {
    libMode = b.dataset.libmode;
    try { localStorage.setItem('comfyc-lib-mode', libMode); } catch (err) {}
    libExpanded = new Set();
    libSeeded = false;
    renderLib();
  });
});

// Node details の開閉。閉じると一覧が全面に広がり、下端の細バーから再表示できる。
// 選択中ノードを再クリックしても閉じる。状態は localStorage に保存する。
function setLibDetailOpen(open) {
  libDetailOpen = open;
  $('libDetail').classList.toggle('hidden', !open);
  $('libDetailShow').classList.toggle('hidden', open);
  try { localStorage.setItem('comfyc-lib-detail', open ? 'open' : 'closed'); } catch (e) {}
}
$('libDetailClose').addEventListener('click', () => setLibDetailOpen(false));
$('libDetailShow').addEventListener('click', () => {
  setLibDetailOpen(true);
  if (libSelected) selectNode(libSelected, true);
});

async function selectNode(name, force) {
  // 選択中のノードを再クリックしたら詳細を閉じる (force 時は開いたまま再描画)
  if (!force && libSelected === name && libDetailOpen) {
    setLibDetailOpen(false);
    return;
  }
  libSelected = name;
  setLibDetailOpen(true);
  document.querySelectorAll('.libItem').forEach(el => {
    el.classList.toggle('sel', el.dataset.name === name);
  });
  const detail = $('libDetailBody');
  $('libDetailTitle').textContent = name;
  detail.innerHTML = '<span class="muted">loading ' + name + '…</span>';
  try {
    const resp = await fetch('/api/node?name=' + encodeURIComponent(name));
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    const d = await resp.json();
    detail.innerHTML = '';
    $('libDetailTitle').textContent = d.name;
    const sub = document.createElement('div');
    sub.className = 'muted';
    sub.textContent = [d.displayName, d.category, d.provider].filter(x => x && x !== d.name).join(' · ');
    detail.appendChild(sub);
    if (d.description) {
      const p = document.createElement('div');
      p.style.marginTop = '.3rem';
      p.textContent = d.description;
      detail.appendChild(p);
    }
    const btn = document.createElement('button');
    btn.textContent = 'Insert call';
    btn.style.marginTop = '.45rem';
    btn.addEventListener('click', () => insertCall(d.name));
    detail.appendChild(btn);
    if ((d.inputs || []).length) {
      const t = document.createElement('div');
      t.style.marginTop = '.55rem';
      t.innerHTML = '<strong>Inputs</strong>';
      detail.appendChild(t);
      const table = document.createElement('table');
      for (const inp of d.inputs) {
        const tr = document.createElement('tr');
        const tdName = document.createElement('td');
        tdName.className = 'mono';
        tdName.textContent = inp.name + (inp.required ? ' *' : '');
        if (inp.required) tdName.classList.add('req');
        const tdType = document.createElement('td');
        let typeText = inp.type || inp.kind;
        if (inp.kind === 'widget') {
          if (inp.default !== null && inp.default !== undefined) typeText += ' = ' + JSON.stringify(inp.default);
          if ((inp.options || []).length) typeText += ' (' + inp.options.slice(0, 4).join(' | ') + ((inp.options.length > 4) ? ' …' : '') + ')';
        }
        tdType.textContent = typeText;
        tdType.title = inp.tooltip || '';
        tr.appendChild(tdName); tr.appendChild(tdType);
        table.appendChild(tr);
      }
      detail.appendChild(table);
    }
    if ((d.outputs || []).length) {
      const t = document.createElement('div');
      t.style.marginTop = '.45rem';
      const parts = d.outputs.map(o => (o.name && o.name !== o.type) ? (o.name + ': ' + o.type) : o.type);
      t.innerHTML = '<strong>Outputs</strong> <span class="mono">' + escapeHtml(parts.join(', ')) + '</span>';
      detail.appendChild(t);
    }
  } catch (e) {
    detail.innerHTML = '<span class="muted">failed to load: ' + escapeHtml(e.message) + '</span>';
  }
}

function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'}[c]));
}

function insertAtCursor(text) {
  sourceEl.setRangeText(text, sourceEl.selectionStart, sourceEl.selectionEnd, 'end');
  sourceEl.focus();
  sourceEl.dispatchEvent(new Event('input'));
}

function insertCall(className) {
  insertAtCursor('n.' + className + '(');
  updateCursor();
}

$('libSearch').addEventListener('input', () => renderLib());

// ---------- samples ----------
let samplesCache = [];
async function loadSamples() {
  try {
    const resp = await fetch('/api/samples');
    const data = await resp.json();
    samplesCache = data.samples || [];
    const sel = $('sampleSelect');
    for (const s of samplesCache) {
      const opt = document.createElement('option');
      opt.value = s.file;
      opt.textContent = s.name;
      sel.appendChild(opt);
    }
  } catch (e) { /* dropdown stays empty */ }
}
$('sampleSelect').addEventListener('change', (e) => {
  const file = e.target.value;
  e.target.value = '';
  const s = samplesCache.find(x => x.file === file);
  if (!s) return;
  sourceEl.value = s.source;
  setCurrentFileName(s.file);
  saveLocal();
  updateGutter();
  hlDiagRanges = [];
  scheduleHighlight();
  scheduleCheck();
  sourceEl.focus();
});

// ---------- completion (LSP completion_items 経由) ----------
const compPopup = $('completionPopup');
let compItems = [];
let compIdx = 0;
let compTimer = null;
let compSuppress = false;

function currentWordRange() {
  const pos = sourceEl.selectionStart || 0;
  let s = pos;
  const isWord = (c) => /[A-Za-z0-9_]/.test(c);
  while (s > 0 && isWord(sourceEl.value[s - 1])) s--;
  return { start: s, end: pos };
}

const measureCanvas = document.createElement('canvas');
function measureTextWidth(text) {
  const ctx = measureCanvas.getContext('2d');
  const cs = getComputedStyle(sourceEl);
  ctx.font = cs.fontSize + ' ' + cs.fontFamily;
  return ctx.measureText(text).width;
}

function positionComp() {
  const pos = sourceEl.selectionStart || 0;
  const upto = sourceEl.value.slice(0, pos);
  const line = upto.split('\n').length - 1;
  const colText = upto.slice(upto.lastIndexOf('\n') + 1);
  const cs = getComputedStyle(sourceEl);
  const lineHeight = parseFloat(cs.lineHeight) || 19;
  const x = measureTextWidth(colText) - sourceEl.scrollLeft;
  const y = line * lineHeight - sourceEl.scrollTop + lineHeight;
  let left = sourceEl.offsetLeft + 8 + x;
  let top = sourceEl.offsetTop + 8 + y;
  const paneW = $('editorWrap').clientWidth;
  if (left + 300 > paneW) left = Math.max(8, paneW - 310);
  compPopup.style.left = left + 'px';
  compPopup.style.top = top + 'px';
}

function renderComp() {
  hideHover();
  compPopup.innerHTML = '';
  compItems.forEach((it, i) => {
    const div = document.createElement('div');
    div.className = 'compItem' + (i === compIdx ? ' sel' : '');
    const kind = document.createElement('span');
    kind.className = 'kind'; kind.textContent = it.kind || '';
    const label = document.createElement('span');
    label.textContent = it.label;
    if (it.detail) label.title = it.detail + (it.documentation ? '\n\n' + it.documentation : '');
    const det = document.createElement('span');
    det.className = 'det'; det.textContent = it.detail || '';
    div.appendChild(kind); div.appendChild(label); div.appendChild(det);
    div.addEventListener('mousedown', (e) => { e.preventDefault(); acceptComp(i); });
    compPopup.appendChild(div);
  });
  compPopup.classList.remove('hidden');
  positionComp();
  const sel = compPopup.children[compIdx];
  if (sel) sel.scrollIntoView({ block: 'nearest' });
}

function closeComp() {
  compPopup.classList.add('hidden');
  compItems = [];
  compIdx = 0;
}

function acceptComp(i) {
  const it = compItems[i];
  if (!it) return;
  const { start, end } = currentWordRange();
  let text = it.label;
  if (it.kind === 'property') text += ' = ';
  else if (it.kind === 'class' || it.kind === 'function' || it.kind === 'method') text += '(';
  compSuppress = true;
  closeComp();
  sourceEl.setRangeText(text, start, end, 'end');
  sourceEl.focus();
  sourceEl.dispatchEvent(new Event('input'));
  updateCursor();
}

// selectionStart は UTF-16 単位。サーバ側は UTF-8 バイトオフセットで解釈するため、
// 日本語などマルチバイト文字の途中に当たってサーバが panic しないよう変換する。
function byteOffsetOfCursor() {
  return utf16ToByte(sourceEl.value, sourceEl.selectionStart || 0);
}

async function requestCompletion() {
  if (compSuppress) { compSuppress = false; return; }
  try {
    const { ok, data } = await postJson('/api/completion', {
      source: sourceEl.value,
      offset: byteOffsetOfCursor(),
    });
    if (!ok || !data || !data.items || !data.items.length) { closeComp(); return; }
    compItems = data.items.slice(0, 30);
    compIdx = 0;
    renderComp();
  } catch (e) { closeComp(); }
}

function scheduleCompletion() {
  clearTimeout(compTimer);
  compTimer = setTimeout(requestCompletion, 200);
}

function completionWanted() {
  const pos = sourceEl.selectionStart || 0;
  const ch = sourceEl.value[pos - 1] || '';
  return /[A-Za-z0-9_.(,=]/.test(ch);
}

// ---------- hover (型・定義情報) / go-to-definition ----------
let hoverTimer = null;
let hoverSeq = 0;
let hoverLastMouse = null;
let hoverLastKey = '';
let hoverDefinition = null;
let hoverDefinitionFor = null; // {start,end(byte), source}
const mirrorEl = $('mirror');
let mirrorCache = { lineIdx: -1, text: null };

function setMirrorLine(lineIdx, lines) {
  if (mirrorCache.lineIdx === lineIdx && mirrorCache.text === lines[lineIdx]) return;
  mirrorEl.textContent = lines[lineIdx] || '';
  mirrorCache = { lineIdx, text: lines[lineIdx] || '' };
}

// マウス座標 → UTF-16 index。行は行高割り算、列は mirror の実レイアウトで二分探索。
function pointToUtf16Index(clientX, clientY) {
  const src = sourceEl.value;
  const rect = sourceEl.getBoundingClientRect();
  const cs = getComputedStyle(sourceEl);
  const lineHeight = parseFloat(cs.lineHeight) || 19;
  const padTop = parseFloat(cs.paddingTop) || 8;
  const padLeft = parseFloat(cs.paddingLeft) || 8;
  const relY = clientY - rect.top + sourceEl.scrollTop - padTop;
  const lineIdx = Math.floor(relY / lineHeight);
  const lines = src.split('\n');
  if (lineIdx < 0 || lineIdx >= lines.length) return -1;
  const relX = clientX - rect.left + sourceEl.scrollLeft - padLeft;
  if (relX < 0) return -1;
  setMirrorLine(lineIdx, lines);
  const line = lines[lineIdx];
  // mirror は .codefont の padding (8px) を持つため、素の rect.left はテキスト開始位置より
  // padding 分だけ左にずれる。relX は textarea の padding を差し引いた値なので、
  // mirror 側も padding (+ border) を差し引いてテキスト原点を揃える。
  const mirrorCs = getComputedStyle(mirrorEl);
  const baseLeft = mirrorEl.getBoundingClientRect().left
    + (parseFloat(mirrorCs.borderLeftWidth) || 0)
    + (parseFloat(mirrorCs.paddingLeft) || 0);
  let lo = 0, hi = line.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    const range = document.createRange();
    range.setStart(mirrorEl.firstChild, mid);
    range.setEnd(mirrorEl.firstChild, mid);
    const r = range.getBoundingClientRect();
    if (r.right - baseLeft <= relX) lo = mid; else hi = mid - 1;
  }
  let idx = lo;
  for (let i = 0; i < lineIdx; i++) idx += lines[i].length + 1;
  return idx;
}

function wordRangeAt(src, idx) {
  const isWord = (c) => c !== undefined && /[A-Za-z0-9_]/.test(c);
  let s = idx, e = idx;
  if (!isWord(src[e]) && isWord(src[e - 1])) { s = e - 1; }
  while (s > 0 && isWord(src[s - 1])) s--;
  while (e < src.length && isWord(src[e])) e++;
  return e > s ? { start: s, end: e, text: src.slice(s, e) } : null;
}

function renderHoverMarkdown(md) {
  const inline = (s) => s
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/`([^`]+)`/g, '<code>$1</code>');
  return escapeHtml(md).split('\n').map(line => {
    if (!line.trim()) return '';
    if (line.startsWith('### ')) return '<div class="hovH">' + inline(line.slice(4)) + '</div>';
    if (line.startsWith('- ')) return '<div>• ' + inline(line.slice(2)) + '</div>';
    return '<div>' + inline(line) + '</div>';
  }).join('');
}

function hideHover() {
  clearTimeout(hoverTimer);
  hoverSeq++;
  hoverLastKey = '';
  hoverDefinition = null;
  hoverDefinitionFor = null;
  $('hoverPopup').classList.add('hidden');
  if (hlHoverRange) { hlHoverRange = null; scheduleHighlight(); }
}

function scheduleHover() {
  clearTimeout(hoverTimer);
  hoverTimer = setTimeout(fireHover, 300);
}

async function fireHover() {
  if (!hoverLastMouse) return;
  if (!$('completionPopup').classList.contains('hidden')) return;
  const src = sourceEl.value;
  const idx = pointToUtf16Index(hoverLastMouse.x, hoverLastMouse.y);
  if (idx < 0) { hideHover(); return; }
  const word = wordRangeAt(src, idx);
  if (!word) { hideHover(); return; }
  const key = word.start + ':' + word.end + ':' + src.length;
  if (key === hoverLastKey && !$('hoverPopup').classList.contains('hidden')) return;
  hoverLastKey = key;
  hlHoverRange = { start: word.start, end: word.end };
  scheduleHighlight();
  const seq = ++hoverSeq;
  const byteOff = utf16ToByte(src, word.start);
  try {
    const { data } = await postJson('/api/hover', { source: src, offset: byteOff });
    if (seq !== hoverSeq || sourceEl.value !== src) return;
    if (!data || !data.found) { hideHover(); return; }
    hoverDefinition = data.definition || null;
    hoverDefinitionFor = data.definition ? { start: word.start, end: word.end, source: src } : null;
    const popup = $('hoverPopup');
    popup.innerHTML = renderHoverMarkdown(data.markdown || '')
      + (data.definition ? '<div class="hoverHint">Ctrl+click to jump to definition</div>' : '');
    popup.classList.remove('hidden');
    const wrapRect = $('editorWrap').getBoundingClientRect();
    let left = hoverLastMouse.x - wrapRect.left + 14;
    let top = hoverLastMouse.y - wrapRect.top + 18;
    const pw = popup.offsetWidth, ph = popup.offsetHeight;
    if (left + pw > wrapRect.width) left = Math.max(4, wrapRect.width - pw - 4);
    if (top + ph > wrapRect.height) top = Math.max(4, hoverLastMouse.y - wrapRect.top - ph - 10);
    popup.style.left = left + 'px';
    popup.style.top = top + 'px';
  } catch (e) { hideHover(); }
}

async function jumpToDefinitionAtUtf16(idx) {
  const src = sourceEl.value;
  const word = wordRangeAt(src, idx);
  if (!word) return;
  let def = null;
  if (hoverDefinitionFor && hoverDefinitionFor.source === src
      && idx >= hoverDefinitionFor.start && idx <= hoverDefinitionFor.end) {
    def = hoverDefinition;
  }
  if (!def) {
    const { data } = await postJson('/api/definition', {
      source: src, offset: utf16ToByte(src, word.start),
    });
    if (data) def = data.definition;
  }
  if (!def || typeof def.start !== 'number') return;
  jumpToByteRange(def.start, def.end);
}

sourceEl.addEventListener('mousemove', (e) => {
  hoverLastMouse = { x: e.clientX, y: e.clientY };
  if (!$('completionPopup').classList.contains('hidden')) return;
  scheduleHover();
});
sourceEl.addEventListener('mouseleave', hideHover);
sourceEl.addEventListener('mousedown', async (e) => {
  if (!((e.ctrlKey || e.metaKey) && e.button === 0)) return;
  const idx = pointToUtf16Index(e.clientX, e.clientY);
  if (idx < 0) return;
  e.preventDefault();
  await jumpToDefinitionAtUtf16(idx);
});

// ---------- wiring ----------
sourceEl.addEventListener('input', () => {
  saveLocal();
  updateGutter();
  hlDiagRanges = [];
  hideHover();
  scheduleHighlight();
  scheduleCheck();
  if (outputs.prompt && !outputStale) {
    // ビルド後に編集されたら Build Recipe を目立たせて再ビルドを促す
    outputStale = true;
    setBuildStale(true);
    markRecipeStale();
  }
  if (compSuppress) { compSuppress = false; }
  else if (completionWanted()) scheduleCompletion();
  else closeComp();
});
sourceEl.addEventListener('scroll', () => { syncScroll(); hideHover(); if (!compPopup.classList.contains('hidden')) positionComp(); });
sourceEl.addEventListener('click', updateCursor);
sourceEl.addEventListener('keyup', updateCursor);
sourceEl.addEventListener('blur', () => setTimeout(closeComp, 150));
// ---------- vim mode (subset) ----------
// Esc/i でモード切替、hjkl・w/b/e・0/$/^・gg/G 移動、x/dd/yy/p/u。
// 補完ポップアップ表示中と Ctrl/Meta の組み合わせは通常ハンドラに委ねる。
let vimEnabled = false;
let vimMode = 'normal';
let vimPending = '';
let vimPendingTimer = null;
let vimRegister = '';
let vimRegisterLinewise = false;
function vimBadge() {
  const el = $('vimMode');
  if (el) el.textContent = vimEnabled ? (vimMode === 'normal' ? 'NORMAL' : 'INSERT') : '';
}
function setVimEnabled(on) {
  vimEnabled = on;
  vimMode = 'normal';
  vimPending = '';
  $('vimToggle').checked = on;
  vimBadge();
}
try { vimEnabled = localStorage.getItem('comfyc-editor-vim') === '1'; } catch (e) {}
$('vimToggle').addEventListener('change', (e) => {
  setVimEnabled(e.target.checked);
  try { localStorage.setItem('comfyc-editor-vim', e.target.checked ? '1' : '0'); } catch (err) {}
  if (vimEnabled) sourceEl.focus();
});
function vimInfo() {
  const v = sourceEl.value;
  const pos = sourceEl.selectionStart || 0;
  const upto = v.slice(0, pos);
  const line = upto.split('\n').length - 1;
  const col = pos - (upto.lastIndexOf('\n') + 1);
  return { v, pos, line, col };
}
function vimSetCursor(pos) {
  pos = Math.max(0, Math.min(pos, sourceEl.value.length));
  sourceEl.setSelectionRange(pos, pos);
  updateCursor();
}
function vimLineStart(line) {
  const lines = sourceEl.value.split('\n');
  let off = 0;
  for (let i = 0; i < line && i < lines.length; i++) off += lines[i].length + 1;
  return off;
}
function vimFirstNonBlank(line) {
  const text = sourceEl.value.split('\n')[line] || '';
  const m = text.match(/\S/);
  return vimLineStart(line) + (m ? m.index : 0);
}
function vimWordClass(ch) {
  if (ch === undefined || ch === '' || /\s/.test(ch)) return 'space';
  return /[A-Za-z0-9_]/.test(ch) ? 'word' : 'punct';
}
function vimMotionWord(forward) {
  const { v, pos } = vimInfo();
  let i = pos;
  if (forward) {
    const cls = vimWordClass(v[i]);
    while (i < v.length && vimWordClass(v[i]) === cls) i++;
    while (i < v.length && /\s/.test(v[i])) i++;
  } else {
    i = pos - 1;
    while (i > 0 && /\s/.test(v[i])) i--;
    const cls = vimWordClass(v[i]);
    while (i > 0 && vimWordClass(v[i - 1]) === cls) i--;
  }
  return i;
}
function vimMotionEnd() {
  const { v, pos } = vimInfo();
  let i = pos + 1;
  while (i < v.length && /\s/.test(v[i])) i++;
  if (i >= v.length) return v.length;
  const cls = vimWordClass(v[i]);
  while (i + 1 < v.length && vimWordClass(v[i + 1]) === cls) i++;
  return i;
}
function vimReplaceRange(start, end, text) {
  sourceEl.setRangeText(text, start, end, 'end');
  sourceEl.dispatchEvent(new Event('input'));
}
$('editorWrap').addEventListener('keydown', (e) => {
  if (!vimEnabled || e.isComposing) return;
  const compOpen = !$('completionPopup').classList.contains('hidden');
  if (e.ctrlKey && e.key === '[' && vimMode === 'insert' && !compOpen) {
    e.preventDefault(); e.stopPropagation();
    vimMode = 'normal'; vimPending = ''; vimBadge();
    return;
  }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (vimMode === 'insert') {
    if (e.key === 'Escape' && !compOpen && $('hoverPopup').classList.contains('hidden')) {
      e.preventDefault(); e.stopPropagation();
      vimMode = 'normal'; vimPending = ''; vimBadge();
    }
    return;
  }
  if (compOpen) return;
  const { v, pos, line, col } = vimInfo();
  const lines = v.split('\n');
  const lineText = lines[line] || '';
  const lineStart = vimLineStart(line);
  const lineEnd = lineStart + lineText.length;
  const handled = () => { e.preventDefault(); e.stopPropagation(); };
  const setPending = (p) => {
    vimPending = p;
    clearTimeout(vimPendingTimer);
    vimPendingTimer = setTimeout(() => { vimPending = ''; }, 800);
  };
  if (vimPending === 'g') {
    vimPending = '';
    if (e.key === 'g') { handled(); vimSetCursor(vimFirstNonBlank(0)); }
    return;
  }
  if (vimPending === 'd' || vimPending === 'y') {
    const op = vimPending;
    vimPending = '';
    if (e.key === op) {
      handled();
      vimRegister = lineText;
      vimRegisterLinewise = true;
      if (op === 'd' && lines.length > 1) {
        let start, end;
        if (line < lines.length - 1) { start = lineStart; end = lineEnd + 1; }
        else { start = lineStart - 1; end = lineEnd; }
        vimReplaceRange(start, end, '');
        vimSetCursor(Math.min(start, sourceEl.value.length));
      }
    }
    return;
  }
  switch (e.key) {
    case 'Escape': handled(); return;
    case 'i': handled(); vimMode = 'insert'; vimBadge(); return;
    case 'a': handled(); vimSetCursor(Math.min(pos + 1, lineEnd)); vimMode = 'insert'; vimBadge(); return;
    case 'A': handled(); vimSetCursor(lineEnd); vimMode = 'insert'; vimBadge(); return;
    case 'I': handled(); vimSetCursor(vimFirstNonBlank(line)); vimMode = 'insert'; vimBadge(); return;
    case 'o': {
      handled();
      const indent = (lineText.match(/^\s*/) || [''])[0];
      vimReplaceRange(lineEnd, lineEnd, '\n' + indent);
      vimSetCursor(lineEnd + 1 + indent.length);
      vimMode = 'insert'; vimBadge();
      return;
    }
    case 'O': {
      handled();
      const indent = (lineText.match(/^\s*/) || [''])[0];
      vimReplaceRange(lineStart, lineStart, indent + '\n');
      vimSetCursor(lineStart + indent.length);
      vimMode = 'insert'; vimBadge();
      return;
    }
    case 'h': case 'ArrowLeft': case 'Backspace':
      handled(); vimSetCursor(Math.max(pos - 1, lineStart)); return;
    case 'l': case 'ArrowRight': case ' ':
      handled(); vimSetCursor(Math.min(pos + 1, lineEnd)); return;
    case 'j': case 'ArrowDown': {
      handled();
      const nl = Math.min(line + 1, lines.length - 1);
      vimSetCursor(vimLineStart(nl) + Math.min(col, (lines[nl] || '').length));
      return;
    }
    case 'k': case 'ArrowUp': {
      handled();
      const pl = Math.max(line - 1, 0);
      vimSetCursor(vimLineStart(pl) + Math.min(col, (lines[pl] || '').length));
      return;
    }
    case 'w': handled(); vimSetCursor(vimMotionWord(true)); return;
    case 'b': handled(); vimSetCursor(vimMotionWord(false)); return;
    case 'e': handled(); vimSetCursor(vimMotionEnd()); return;
    case '0': handled(); vimSetCursor(lineStart); return;
    case '^': handled(); vimSetCursor(vimFirstNonBlank(line)); return;
    case '$': handled(); vimSetCursor(lineEnd); return;
    case 'Enter': {
      handled();
      const nl = Math.min(line + 1, lines.length - 1);
      vimSetCursor(vimFirstNonBlank(nl));
      return;
    }
    case 'g': handled(); setPending('g'); return;
    case 'G': handled(); vimSetCursor(vimFirstNonBlank(lines.length - 1)); return;
    case 'd': handled(); setPending('d'); return;
    case 'y': handled(); setPending('y'); return;
    case 'x': {
      handled();
      if (pos < lineEnd) {
        vimRegister = v.slice(pos, pos + 1);
        vimRegisterLinewise = false;
        vimReplaceRange(pos, pos + 1, '');
        vimSetCursor(pos);
      }
      return;
    }
    case 'p': {
      handled();
      if (vimRegister) {
        if (vimRegisterLinewise) {
          const at = lineEnd < v.length ? lineEnd + 1 : lineEnd;
          const text = (lineEnd < v.length ? '' : '\n') + vimRegister;
          vimReplaceRange(at, at, text);
          vimSetCursor(lineEnd < v.length ? at : at + 1);
        } else {
          vimReplaceRange(pos, pos, vimRegister);
          vimSetCursor(pos + vimRegister.length - 1);
        }
      }
      return;
    }
    case 'u':
      handled();
      try { document.execCommand('undo'); } catch (err) {}
      updateCursor();
      return;
    default:
      if (e.key.length === 1) handled();
  }
}, true);
if (vimEnabled) { $('vimToggle').checked = true; vimBadge(); }

sourceEl.addEventListener('keydown', (e) => {
  if (e.key === 'F12') {
    e.preventDefault();
    jumpToDefinitionAtUtf16(sourceEl.selectionStart || 0);
    return;
  }
  if (e.key === 'Escape' && !$('hoverPopup').classList.contains('hidden')) {
    hideHover();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.code === 'Space') {
    e.preventDefault();
    compSuppress = false;
    requestCompletion();
    return;
  }
  if (!compPopup.classList.contains('hidden') && compItems.length) {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      compIdx = (compIdx + 1) % compItems.length;
      renderComp();
      return;
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault();
      compIdx = (compIdx + compItems.length - 1) % compItems.length;
      renderComp();
      return;
    }
    if (e.key === 'Enter' || e.key === 'Tab') {
      e.preventDefault();
      acceptComp(compIdx);
      return;
    }
    if (e.key === 'Escape') {
      e.preventDefault();
      closeComp();
      return;
    }
  }
  if (e.key === 'Tab') {
    e.preventDefault();
    const s = sourceEl.selectionStart;
    sourceEl.setRangeText('    ', s, sourceEl.selectionEnd, 'end');
    sourceEl.dispatchEvent(new Event('input'));
  }
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') { e.preventDefault(); run(); }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
    e.preventDefault();
    downloadText(currentFileName, sourceEl.value);
  }
});

$('openFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  sourceEl.value = await f.text();
  setCurrentFileName(f.name);
  saveLocal();
  updateGutter();
  hlDiagRanges = [];
  scheduleHighlight();
  scheduleCheck();
});
$('downloadBtn').addEventListener('click', () => downloadText(currentFileName, sourceEl.value));

$('formatBtn').addEventListener('click', async () => {
  const { ok, data } = await postJson('/api/format', { source: sourceEl.value });
  if (data && data.diagnostics) renderDiags(data.diagnostics);
  if (ok && data && typeof data.source === 'string') {
    sourceEl.value = data.source;
    saveLocal();
    updateGutter();
    hlDiagRanges = [];
    scheduleHighlight();
    scheduleCheck();
  }
});
$('checkBtn').addEventListener('click', async () => { await check(); showTab('problems'); });
$('compileBtn').addEventListener('click', buildRecipe);
$('runBtn').addEventListener('click', run);
$('server').addEventListener('change', () => { saveLocal(); setBackendStatus('unknown'); });

// コピー成功/失敗をボタン自体に一時表示する (無言で終わらないようにする)。
function flashCopyButton(btn, ok) {
  if (!btn) return;
  if (!btn.dataset.origText) btn.dataset.origText = btn.textContent;
  btn.textContent = ok ? 'Copied ✓' : 'Copy failed';
  clearTimeout(btn._copyFlashTimer);
  btn._copyFlashTimer = setTimeout(() => { btn.textContent = btn.dataset.origText; }, 1600);
}
async function copyTextToClipboard(text) {
  if (navigator.clipboard && navigator.clipboard.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.style.position = 'fixed';
  ta.style.opacity = '0';
  document.body.appendChild(ta);
  ta.select();
  try {
    if (!document.execCommand('copy')) throw new Error('copy command refused');
  } finally {
    ta.remove();
  }
}
$('copyOutBtn').addEventListener('click', async (e) => {
  const btn = e.currentTarget;
  const v = outputs[currentOut];
  if (!v) { flashCopyButton(btn, false); return; }
  try {
    await copyTextToClipboard(JSON.stringify(v, null, 2));
    flashCopyButton(btn, true);
  } catch (err) {
    flashCopyButton(btn, false);
  }
});
$('downloadOutBtn').addEventListener('click', () => {
  const v = outputs[currentOut];
  const names = { recipe: 'recipe.json', prompt: 'prompt.json', workflow: 'workflow.json' };
  if (v) downloadText(names[currentOut] || 'output.json', JSON.stringify(v, null, 2) + '\n');
});

// editor → generate へのリダイレクト: 常に最新ソースをコンパイルしてから
// サーバ側の handoff に預け、Generate ページ (別タブ) で受け取る。
// (編集後にコンパイルし直していない古い recipe を送らないため「変わってない」を防ぐ。)
// Preview in Generate Mode: 常に最新ソースから Recipe をビルドしてから
// サーバ側の handoff に預け、Generate ページ (別タブ) で受け取る。
async function sendToGenerate() {
  const server = $('server').value.replace(/\/+$/, '');
  const btn = $('sendGenBtn');
  btn.disabled = true;
  const data = await compile();
  if (!data || !data.recipe) { btn.disabled = false; return; } // compile() が Problems を開いて理由を表示済み
  const b = data.recipe;
  try {
    const { ok, data } = await postJson('/api/generate/handoff', { recipe: b, server });
    if (!ok || !data || !data.url) {
      throw new Error((data && data.error) || ('handoff failed: HTTP ' + (ok ? '?' : 'error')));
    }
    logConsole('Recipe を Generate mode でプレビューします。', 'logOk');
    window.open(data.url, '_blank');
  } catch (e) {
    showTab('artifacts');
    $('outView').textContent = 'failed to send recipe to Generate: ' + e.message;
    logConsole('Generate プレビューへの送信に失敗しました: ' + e.message, 'logErr');
  } finally {
    btn.disabled = false;
  }
}
$('sendGenBtn').addEventListener('click', sendToGenerate);
$('previewGenBtn').addEventListener('click', sendToGenerate);

// ---------- workflow export (Copy Workflow / Open in ComfyUI) ----------
// ComfyUI フロントエンドには workflow を自動で読み込ませる手段が無いため、
// 仕様どおり workflow.json を Clipboard へコピーし、ComfyUI はユーザーに
// 貼り付けてもらう。Open in ComfyUI も「コピーしてから開く」。
async function ensureWorkflow() {
  if (!outputs.workflow || outputStale) {
    const d = await compile(false);
    if (!d) return null;
  }
  return outputs.workflow;
}
$('copyWorkflowBtn').addEventListener('click', async (e) => {
  const btn = e.currentTarget;
  const wf = await ensureWorkflow();
  if (!wf) { flashCopyButton(btn, false); return; }
  try {
    await copyTextToClipboard(JSON.stringify(wf, null, 2));
    flashCopyButton(btn, true);
    logConsole('workflow.json を Clipboard へコピーしました。ComfyUI Web app に貼り付けてください。', 'logOk');
  } catch (err) {
    flashCopyButton(btn, false);
    logConsole('workflow.json のコピーに失敗しました: ' + err.message, 'logErr');
  }
});
$('openComfyBtn').addEventListener('click', async () => {
  const msg = $('openComfyMsg');
  const server = $('server').value.replace(/\/+$/, '');
  if (!/^https?:\/\//.test(server)) {
    msg.textContent = 'ComfyUI server URL が不正です (http:// / https:// から始まる URL を入力してください): ' + (server || '(empty)');
    return;
  }
  const wf = await ensureWorkflow();
  if (!wf) {
    msg.textContent = 'workflow のビルドに失敗しました — Problems を確認してください。';
    return;
  }
  try {
    await copyTextToClipboard(JSON.stringify(wf, null, 2));
  } catch (err) {
    msg.textContent = 'クリップボードへのコピーに失敗しました: ' + err.message;
    return;
  }
  msg.textContent = '';
  setBackendStatus('ok');
  logConsole('workflow.json をコピーしました。ComfyUI に貼り付けてください。', 'logOk');
  window.open(server + '/', '_blank');
});

$('syncBtn').addEventListener('click', async () => {
  const server = $('server').value.replace(/\/+$/, '');
  $('schemaInfo').textContent = 'schema: syncing from ' + server + '…';
  const { ok, data } = await postJson('/api/nodes/sync', { server });
  if (ok && data && data.loaded) {
    setBackendStatus('ok');
    logConsole('ノードスキーマを同期しました: ' + data.classes + ' classes', 'logOk');
    refreshSchemaInfo();
    check();
  } else {
    setBackendStatus('bad');
    logConsole('スキーマ同期に失敗しました: ' + ((data && data.error) || 'server unreachable'), 'logErr');
    $('schemaInfo').textContent = 'schema: sync failed — ' + ((data && data.error) || 'server unreachable');
  }
});
$('schemaFile').addEventListener('change', async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  try {
    const parsed = JSON.parse(await f.text());
    const { ok, data } = await postJson('/api/schema', { object_info: parsed });
    if (ok && data && data.loaded) { refreshSchemaInfo(); check(); }
    else $('schemaInfo').textContent = 'schema: load failed — ' + ((data && data.error) || 'invalid object_info');
  } catch (err) {
    $('schemaInfo').textContent = 'schema: load failed — ' + err.message;
  }
});

// ---------- layout: sidebar views / inspector / settings / resizers ----------
let sidebarView = 'api';
try { sidebarView = localStorage.getItem('comfyc-editor-view') || 'api'; } catch (e) {}
let sidebarOpen = true;
try { sidebarOpen = localStorage.getItem('comfyc-editor-sidebar') !== 'closed'; } catch (e) {}
function applySidebar() {
  $('sidebar').classList.toggle('hidden', !sidebarOpen);
  $('sidebarResizer').classList.toggle('hidden', !sidebarOpen);
  $('viewExplorer').classList.toggle('hidden', sidebarView !== 'explorer');
  $('viewApi').classList.toggle('hidden', sidebarView !== 'api');
  $('viewExplorerBtn').classList.toggle('active', sidebarOpen && sidebarView === 'explorer');
  $('viewApiBtn').classList.toggle('active', sidebarOpen && sidebarView === 'api');
}
function setSidebarView(v) {
  if (sidebarOpen && sidebarView === v) sidebarOpen = false;
  else { sidebarView = v; sidebarOpen = true; }
  try {
    localStorage.setItem('comfyc-editor-view', sidebarView);
    localStorage.setItem('comfyc-editor-sidebar', sidebarOpen ? 'open' : 'closed');
  } catch (e) {}
  applySidebar();
}
$('viewExplorerBtn').addEventListener('click', () => setSidebarView('explorer'));
$('viewApiBtn').addEventListener('click', () => setSidebarView('api'));

// Recipe Preview (right inspector)
let inspectorOpen = false;
function setInspectorOpen(open) {
  inspectorOpen = open;
  $('inspector').classList.toggle('hidden', !open);
  $('recipeBtn').classList.toggle('toggled', open);
  try { localStorage.setItem('comfyc-editor-inspector', open ? 'open' : 'closed'); } catch (e) {}
}
$('recipeBtn').addEventListener('click', () => setInspectorOpen(!inspectorOpen));
$('inspectorClose').addEventListener('click', () => setInspectorOpen(false));
$('viewArtifactsBtn').addEventListener('click', () => {
  currentOut = 'recipe'; renderOutput(); showTab('artifacts');
});

// Settings (backend URL / project dir / schema live here, not in the toolbar)
function setSettingsOpen(open) {
  $('settingsModal').classList.toggle('hidden', !open);
  if (open) $('server').focus();
}
$('settingsBtn').addEventListener('click', () => setSettingsOpen(true));
$('expSettingsLink').addEventListener('click', () => setSettingsOpen(true));
$('settingsClose').addEventListener('click', () => setSettingsOpen(false));
$('settingsDone').addEventListener('click', () => setSettingsOpen(false));
$('settingsModal').addEventListener('click', (e) => {
  if (e.target === $('settingsModal')) setSettingsOpen(false);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !$('settingsModal').classList.contains('hidden')) setSettingsOpen(false);
});

// Drag resizers (sidebar width / bottom panel height), persisted.
function initDragResizer(el, onMove, storeKey) {
  if (!el) return;
  let dragging = false;
  el.addEventListener('pointerdown', (e) => {
    dragging = true;
    try { el.setPointerCapture(e.pointerId); } catch (err) {}
    e.preventDefault();
  });
  el.addEventListener('pointermove', (e) => { if (dragging) onMove(e); });
  el.addEventListener('pointerup', () => {
    if (!dragging) return;
    dragging = false;
    try { localStorage.setItem(storeKey, getComputedStyle(document.documentElement).getPropertyValue(storeKey === 'comfyc-editor-sidebar-w' ? '--sidebar-w' : '--panel-h').trim()); } catch (err) {}
  });
}
initDragResizer($('sidebarResizer'), (e) => {
  const w = Math.max(180, Math.min(480, e.clientX - 49));
  document.documentElement.style.setProperty('--sidebar-w', w + 'px');
}, 'comfyc-editor-sidebar-w');
initDragResizer($('panelResizer'), (e) => {
  const h = Math.max(140, Math.min(Math.round(document.body.clientHeight * .65), document.body.clientHeight - e.clientY - 26));
  document.documentElement.style.setProperty('--panel-h', h + 'px');
}, 'comfyc-editor-panel-h');
function restoreLayoutSizes() {
  try {
    const w = localStorage.getItem('comfyc-editor-sidebar-w');
    if (w) document.documentElement.style.setProperty('--sidebar-w', w);
    const h = localStorage.getItem('comfyc-editor-panel-h');
    if (h) document.documentElement.style.setProperty('--panel-h', h);
  } catch (e) {}
}

// ---------- Recipe Preview ----------
// Shows what Generate mode users will get: the recipe meta and the exposed
// parameters (kind / widget / default / range). Everything else in the DSL
// stays internal and is not part of the generated form.
function rpEl(tag, cls, text) {
  const d = document.createElement(tag);
  if (cls) d.className = cls;
  if (text !== undefined) d.textContent = text;
  return d;
}
function paramKindLabel(p) {
  const t = p.type || {};
  let s = t.kind || 'value';
  if (t.widget) s += ' · ' + t.widget;
  if (p.control === 'randomize') s += ' · randomize';
  return s;
}
function renderRecipePreview(recipe) {
  const box = $('recipePreview');
  box.innerHTML = '';
  const stale = rpEl('div', 'rpStale hidden', 'ソースが編集されています — 現在のプレビューは古い可能性があります。[Build Recipe] で更新してください。');
  stale.id = 'rpStaleBanner';
  box.appendChild(stale);
  if (!recipe) {
    const e = rpEl('div', 'rpEmpty');
    const s = rpEl('strong', null, 'Recipe はまだビルドされていません。');
    e.appendChild(s);
    e.appendChild(document.createTextNode('[Build Recipe] を実行すると、Generate mode で公開される入力フォームがここに表示されます。'));
    box.appendChild(e);
    return;
  }
  const meta = recipe.meta || {};
  box.appendChild(rpEl('h3', 'rpName', meta.name || '(unnamed recipe)'));
  if (meta.description) box.appendChild(rpEl('p', 'rpDesc', meta.description));
  const params = Array.isArray(recipe.params) ? recipe.params : [];
  const nodeCount = recipe.graph && typeof recipe.graph === 'object' ? Object.keys(recipe.graph).length : 0;
  const chips = rpEl('div', 'rpMeta');
  if (meta.source_filename) chips.appendChild(rpEl('span', 'rpChip', meta.source_filename));
  chips.appendChild(rpEl('span', 'rpChip', 'exposed: ' + params.length));
  chips.appendChild(rpEl('span', 'rpChip', 'nodes: ' + nodeCount));
  if (Array.isArray(recipe.variants) && recipe.variants.length) {
    chips.appendChild(rpEl('span', 'rpChip', 'variants: ' + recipe.variants.length));
  }
  box.appendChild(chips);

  box.appendChild(rpEl('div', 'rpSection', '公開入力 — Exposed Parameters'));
  if (!params.length) {
    box.appendChild(rpEl('p', 'rpInternal', '公開パラメータはありません。Generate mode のフォームには入力項目が表示されません。'));
  }
  for (const p of params) {
    const card = rpEl('div', 'rpParam');
    if (p.type && p.type.tooltip) card.title = p.type.tooltip;
    const head = rpEl('div', 'rpParamHead');
    head.appendChild(rpEl('span', 'rpParamName', p.name || ''));
    head.appendChild(rpEl('span', 'rpKind', paramKindLabel(p)));
    if (p.toggle) head.appendChild(rpEl('span', 'rpToggle', 'toggle'));
    if (p.default !== null && p.default !== undefined) {
      head.appendChild(rpEl('span', 'rpDefault', '= ' + JSON.stringify(p.default)));
    }
    card.appendChild(head);
    const t = p.type || {};
    const details = [];
    if (t.kind !== 'seed' && (t.min !== undefined || t.max !== undefined)) {
      details.push('range: ' + (t.min !== undefined ? t.min : '…') + ' … ' + (t.max !== undefined ? t.max : '…'));
    }
    if (Array.isArray(t.options) && t.options.length) {
      details.push('options: ' + t.options.slice(0, 6).map(o => JSON.stringify(o)).join(' | ') + (t.options.length > 6 ? ' …' : ''));
    }
    if (t.multiline) details.push('multiline');
    if (details.length) card.appendChild(rpEl('div', 'rpDetail', details.join(' · ')));
    box.appendChild(card);
  }

  box.appendChild(rpEl('div', 'rpSection', '内部パラメータ — Internal'));
  const outCount = Array.isArray(recipe.outputs) ? recipe.outputs.length : 0;
  box.appendChild(rpEl('p', 'rpInternal',
    '宣言されたパラメータ以外の値は DSL 内で固定されます。Generate mode のフォームには公開されず、Recipe 利用者は変更できません。'
    + '（グラフ: ' + nodeCount + ' ノード / ' + outCount + ' 出力）'));
  if (Array.isArray(recipe.variants) && recipe.variants.length) {
    box.appendChild(rpEl('p', 'rpInternal',
      'bool トグルのバリアントが ' + recipe.variants.length + ' 件含まれます。条件は Generate mode 側で切り替わります。'));
  }
}

// ---------- init ----------
applyHlEnabled();
setLibDetailOpen(libDetailOpen);
restoreLayoutSizes();
applySidebar();
try { setBottomPanelOpen(localStorage.getItem('comfyc-editor-panel') === 'open'); } catch (e) { setBottomPanelOpen(false); }
try { setInspectorOpen(localStorage.getItem('comfyc-editor-inspector') === 'open'); } catch (e) {}
renderRecipePreview(null);
renderOutput();
logConsole('ComfyChanpuru Editor — DSL を編集し、[Build Recipe] で Recipe を生成します。');
restoreLocal();
$('projectDir').addEventListener('change', () => { saveLocal(); scheduleCheck(); });
// サーバ側の既定プロジェクトディレクトリ (--project-dir) を入力欄へ反映する
// (ローカル保存値がある場合はそちらを優先し、上書きしない)。
fetch('/api/project').then(r => r.json()).then(data => {
  if (data && data.projectDir && !$('projectDir').value) {
    $('projectDir').value = data.projectDir;
    scheduleCheck();
  }
}).catch(() => {});
if (!sourceEl.value) sourceEl.value = SAMPLE;
updateGutter();
updateCursor();
refreshSchemaInfo();
loadSamples();
check();
