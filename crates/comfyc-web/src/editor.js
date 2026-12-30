const $ = (id) => document.getElementById(id);
const sourceEl = $('source');
const gutterEl = $('gutter');

// ---------- UI localization (default: English; Japanese optional) ----------
// Static text is keyed from the HTML via data-i18n / data-i18n-title /
// data-i18n-placeholder / data-i18n-aria; dynamic messages go through t().
// The choice persists in localStorage ('comfyc-ui-lang').
const COMFYC_I18N = {
  en: {
    project: 'Project', format: 'Format', formatTitle: 'Format DSL (re-indent the source)',
    check: 'Check', checkTitle: 'Check: LSP diagnostics, syntax and static problems',
    run: 'Run', runTitle: 'Run: compile to prompt.json and run it on ComfyUI to verify the .chanpuru (Ctrl+Enter). While a run is in progress, press again (or Ctrl+Enter) to enqueue another run; queued runs start FIFO after the current one. Repeated / sweep generation lives in Generate mode.',
    runRunning: 'Running…', runEnqueueCount: 'Enqueue ({count})',
    runEnqueueTitle: 'Run is in progress — click to enqueue another run (FIFO). Ctrl+Enter also enqueues.',
    runQueued: 'Run enqueued ({count} waiting) — starts when the current run finishes (FIFO).',
    runQueueTitle: 'Runs (running + queued)',
    runQueueItem: '#{id} — {name} · {time}',
    runQueueCancel: '✕ Cancel',
    runQueueDetailTitle: 'Queued run detail (source snapshot)',
    runQueueCancelTitle: 'Cancel queued run #{id}',
    runQueueCancelled: 'Queued run #{id} cancelled',
    runRunningItem: '#{id} — {name} · {time} (running)',
    runRunningCancelTitle: 'Cancel running run #{id} (interrupts it on ComfyUI; queued runs still start afterwards)',
    runRunningCancelling: 'Cancelling running run #{id}…',
    runRunningCancelled: 'Running run #{id} cancelled',
    runHistoryTitle: 'Run history (this session)', runHistoryClear: 'Clear',
    runHistoryRunning: 'running', runHistorySucceeded: 'done', runHistoryFailed: 'failed', runHistoryCancelled: 'cancelled',
    runHistoryNoOutputs: '(no file outputs)', runHistoryImages: '{count} outputs',
    lastOutput: 'Last output', noOutputYet: 'No output yet — run outputs will appear here (they also land in Run history).',
    historyToggleTitle: 'Show / hide run history',
    resizeOutputHistory: 'Resize output / history panes', resizeOutputHistoryTitle: 'Drag to resize output / history (double-click to reset)',
    filterRunHistory: 'Filter history', runHistorySearchPlaceholder: 'file name / outputs / #id…',
    runHistoryPrevPage: '← Prev page', runHistoryNextPage: 'Next page →',
    runHistoryPageInfo: 'Page {page} / {totalPages} ({total} runs)', runHistoryEmpty: 'No runs match the filter.',
    panelMaxTitle: 'Maximize panel', panelRestoreTitle: 'Restore panel (dock)',
    lbEdgePrev: 'Previous output', lbEdgeNext: 'Next output',
    resultViewer: 'Result detail viewer', prev: '← Prev', next: 'Next →', closeEsc: 'Close (Esc)',
    runCompiling: 'compiling…', runCompileFailed: 'compile failed — see Problems panel',
    build: 'Build', buildTitle: 'Build only: produce prompt.json / workflow.json into Artifacts (no ComfyUI execution, no navigation). Skipped when nothing changed since the last build.',
    buildOpen: 'Build & Open in Generate', buildOpenTitle: 'Open the .chanpuru in Generate mode (hands off the latest source for compile-per-run)',
    openComfyTitle: 'Open in ComfyUI: copy workflow.json to the clipboard and open the ComfyUI web app (paste it there yourself)',
    navGenerateTitle: 'Open Generate mode in a new tab', langSelectAria: 'Interface language',
    settings: 'Settings', settingsTitle: 'Settings (backend URL, project directory, schema)',
    explorer: 'Explorer', explorerTitle: 'Explorer (project files & samples)',
    apiRefTitle: 'API Reference (nodes you can call from the DSL)', editingBuffer: 'The buffer being edited',
    openChanpuru: 'Open .chanpuru', download: 'Download', downloadTitle: 'Download the buffer as .chanpuru (Ctrl+S)',
    samples: 'Samples', samplesPlaceholder: 'Samples…', sampleSelectTitle: 'Load a sample file (replaces the editor content)',
    artifacts: 'Artifacts', sideHintBefore: 'Project directory and backend settings live in ', sideHintAfter: '.',
    editorMode: 'Editor',
    apiReference: 'API Reference', libSearchPlaceholder: 'Search nodes… (e.g. KSampler)',
    libModeCategory: 'Category', libModeProvider: 'Provider', libModeFlat: 'Flat', libModeWidgets: 'Widgets',
    widgetRefIntro: 'Primitive / @ui / const / custom widget reference for graph parameters',
    nodeDetails: 'Node details', closeDetails: 'Close details',
    selectNodeHint: 'Select a node to see its inputs and outputs.',
    nodeDescription: 'Description',
    showNodeDetails: 'Show node details', showNodeDetailsText: '▸ Node details',
    resizeSidebar: 'Drag to resize the sidebar', newTab: '+ New', newTabTitle: 'New tab (untitled .chanpuru)',
    highlight: 'Highlight', hlToggleTitle: 'Syntax highlighting + diagnostic underlines (hover shows type/definition info; Ctrl+click jumps to definition)',
    vim: 'Vim', vimToggleTitle: 'Vim mode (subset): Esc/i, hjkl, w/b/e, 0/$/^, gg/G, x, dd, yy, p, u',
    problems: 'Problems', console: 'Console', results: 'Results', hidePanel: 'Hide panel',
    consoleEmpty: '(Run / Build log output appears here)',
    copy: 'Copy', outViewEmpty: '(Build / Run output will appear here)',
    copyWorkflow: 'Copy Workflow', copyWorkflowTitle: 'Copy workflow.json to the clipboard (for pasting into the ComfyUI web app)',
    artNote: 'Paste into ComfyUI yourself.', notRunYet: 'not run yet',
    stLspTitle: 'Built-in LSP in comfyc-web (completion, diagnostics)', stBackendTitle: 'Connection state of the ComfyUI server',
    openProblems: 'Open Problems', backendComfyui: 'Backend — ComfyUI', comfyuiUrl: 'ComfyUI URL (browser)',
    publicUrlHint: 'The address the browser uses (e.g. http://localhost:8188). Set it with COMFYUI_PUBLIC_URL. Backend API calls always use COMFYUI_INTERNAL_URL and never this address.',
    comfyuiHeaders: 'ComfyUI request headers',
    headersHint: 'Custom headers added to ComfyUI requests (run, upload, history, …), one per line as `Name: value`. Saving persists them to the server settings (config.json) and applies them immediately.',
    syncNodes: 'Sync nodes', syncNodesTitle: 'Fetch /object_info from the server and use it as the node schema',
    loadSchemaFile: 'Load schema file…', projectSection: 'Project', projectDirectory: 'Project directory',
    projectDirTitle: 'Server-side project directory for multi-file projects: this buffer is treated as an entry file in that directory and used .chanpuru modules are loaded from disk. Empty = server default (--project-dir)',
    serverDefault: '(server default)',
    projectHintA: 'For multi-file projects. Leave empty to use the server default (startup argument ',
    projectHintB: ' / environment variable, otherwise ', projectHintC: ' under your user directory).',
    directoriesSection: 'Directories (fixed locations)',
    userDirectory: 'User directory', dataDirectory: 'Data (generate store)', projectsDirectory: 'Projects (.chanpuru)',
    recipesDirectory: 'Recipes', libraryDirectory: 'Library (.chanpuru modules)', inputsDirectory: 'Input assets', outputsDirectory: 'Outputs (run results)',
    openDir: 'Open', openDirTitle: 'Open this directory on the server host',
    dirsHint: 'Fixed locations under the OS-standard user directory by default. Library / Recipes / Inputs / Outputs can be moved: type a new path here (applies on Done), or set COMFYC_*_DIR env vars / config.json keys. Empty resets to the default.',
    saveOutput: 'Save to outputs', savingOutput: 'Saving…', savedOutput: 'Saved ✓', saveOutputFailed: 'Save failed: {msg}',
    hlVimHint: 'Toggle Highlight / Vim from the toggles at the top of the editor.',
    done: 'Done', closeSettings: 'Close settings', sourceAria: 'ComfyChanpuru source',
    sampleClassicalComment: '// A graph using only classical image processing (no model needed, CPU only)',
    commError: 'Network error: cannot reach comfyc-web ({msg})',
    staleTabConfirm: 'This tab has changes made after the last build. Close it?',
    skipRebuild: 'No changes since the last build — skipping rebuild.',
    buildFailed: 'Build failed — check Problems.',
    skipRebuildOpenGenerate: 'No changes since the last build — reusing the existing source handoff in Generate mode.',
    openingInGenerate: 'Opening the source in Generate mode.',
    sendToGenerateFailed: 'Failed to send to Generate: {msg}',
    workflowCopiedClipboard: 'Copied workflow.json to the clipboard. Paste it into the ComfyUI web app.',
    copyWorkflowFailed: 'Failed to copy workflow.json: {msg}',
    invalidServerUrl: 'Invalid ComfyUI server URL (enter a URL starting with http:// or https:// in Settings): {url}',
    workflowBuildFailed: 'Failed to build the workflow — check Problems.',
    clipboardCopyFailed: 'Failed to copy to the clipboard: {msg}',
    workflowCopiedOpenComfy: 'Copied workflow.json. Paste it into ComfyUI.',
    schemaSyncFailed: 'Node schema sync failed: {msg}',
    schemaSynced: 'Synced the node schema: {classes} classes',
    editorGreeting: 'ComfyChanpuru Editor — edit the DSL, then use [Build & Open in Generate] to hand off the source and open it in Generate mode (compiled per run).',
  },
  ja: {
    project: 'プロジェクト', format: '整形', formatTitle: 'DSL を整形 (ソースの再インデント)',
    check: 'チェック', checkTitle: 'チェック: LSP 診断・構文・静的な問題',
    run: '実行', runTitle: '実行: prompt.json にコンパイルして ComfyUI で実行し .chanpuru を検証します (Ctrl+Enter)。実行中にもう一度押す (または Ctrl+Enter) と実行をキューに追加でき、現在の実行が終わると FIFO で順に実行されます。繰り返し・スイープ生成は Generate mode で行います。',
    runRunning: '実行中…', runEnqueueCount: 'キューに追加 ({count})',
    runEnqueueTitle: '実行中です — 押すと別の実行をキューに追加します (FIFO)。Ctrl+Enter でも追加できます。',
    runQueued: '実行をキューに追加しました (待ち {count} 件) — 現在の実行が終わると順に実行されます (FIFO)。',
    runQueueTitle: '実行・待ちキュー',
    runQueueItem: '#{id} — {name} · {time}',
    runQueueCancel: '✕ キャンセル',
    runQueueDetailTitle: '実行待ちの詳細 (ソースのスナップショット)',
    runQueueCancelTitle: '実行待ち # {id} をキャンセル',
    runQueueCancelled: '実行待ち # {id} をキャンセルしました',
    runRunningItem: '#{id} — {name} · {time} (実行中)',
    runRunningCancelTitle: '実行中の実行 # {id} をキャンセル (ComfyUI 上で中断します。待ちキューはその後も実行されます)',
    runRunningCancelling: '実行中の実行 # {id} をキャンセルしています…',
    runRunningCancelled: '実行中の実行 # {id} をキャンセルしました',
    runHistoryTitle: '実行履歴 (このセッション)', runHistoryClear: 'クリア',
    runHistoryRunning: '実行中', runHistorySucceeded: '完了', runHistoryFailed: '失敗', runHistoryCancelled: 'キャンセル',
    runHistoryNoOutputs: '(ファイル出力なし)', runHistoryImages: '{count} 出力',
    lastOutput: '最後の出力', noOutputYet: '出力はまだありません — 実行結果がここに表示されます (実行履歴にも残ります)。',
    historyToggleTitle: '実行履歴の表示 / 非表示',
    resizeOutputHistory: '出力 / 履歴ペインのリサイズ', resizeOutputHistoryTitle: 'ドラッグで出力 / 履歴の比率を変更 (ダブルクリックでリセット)',
    filterRunHistory: '履歴を絞り込み', runHistorySearchPlaceholder: 'ファイル名 / 出力 / #id…',
    runHistoryPrevPage: '← 前ページ', runHistoryNextPage: '次ページ →',
    runHistoryPageInfo: '{page} / {totalPages} ページ ({total} 件)', runHistoryEmpty: '絞り込みに合う実行はありません。',
    panelMaxTitle: 'パネルを最大化', panelRestoreTitle: 'パネルを元に戻す (ドック)',
    lbEdgePrev: '前の出力', lbEdgeNext: '次の出力',
    resultViewer: '結果の詳細表示', prev: '← 前へ', next: '次へ →', closeEsc: '閉じる (Esc)',
    runCompiling: 'コンパイル中…', runCompileFailed: 'コンパイル失敗 — Problems を確認してください',
    build: 'ビルド', buildTitle: 'ビルドのみ: prompt.json / workflow.json を Artifacts に生成します (ComfyUI での実行も画面遷移もなし)。前回のビルドから変更がなければ再ビルドをスキップします。',
    buildOpen: 'ビルドして Generate で開く', buildOpenTitle: '最新の .chanpuru ソースを Generate mode へ引き継ぎ、実行ごとに再 compile します',
    openComfyTitle: 'ComfyUI で開く: workflow.json をクリップボードへコピーして ComfyUI Web app を開きます (貼り付けはユーザー側で行います)',
    navGenerateTitle: 'Generate mode を新しいタブで開く', langSelectAria: 'UI 言語',
    settings: '設定', settingsTitle: '設定 (バックエンド URL・プロジェクト directory・スキーマ)',
    explorer: 'エクスプローラー', explorerTitle: 'エクスプローラー (プロジェクトファイルとサンプル)',
    apiRefTitle: 'API リファレンス (DSL から呼べるノード)', editingBuffer: '編集中のバッファ',
    openChanpuru: '.chanpuru を開く', download: 'ダウンロード', downloadTitle: 'バッファを .chanpuru としてダウンロード (Ctrl+S)',
    samples: 'サンプル', samplesPlaceholder: 'サンプル…', sampleSelectTitle: 'サンプルファイルを開く (エディタの内容を置き換えます)',
    artifacts: '成果物', sideHintBefore: 'プロジェクト directory とバックエンドの設定は ', sideHintAfter: ' にあります。',
    editorMode: 'Editor',
    apiReference: 'API リファレンス', libSearchPlaceholder: 'ノードを検索… (例: KSampler)',
    libModeCategory: 'カテゴリー', libModeProvider: 'プロバイダー', libModeFlat: '一覧', libModeWidgets: 'Widget',
    widgetRefIntro: 'graph 引数に使える primitive / @ui / const / custom widget のリファレンス',
    nodeDetails: 'ノード詳細', closeDetails: '詳細を閉じる',
    selectNodeHint: 'ノードを選ぶと入力・出力が表示されます。',
    nodeDescription: '説明',
    showNodeDetails: 'ノード詳細を表示', showNodeDetailsText: '▸ ノード詳細',
    resizeSidebar: 'ドラッグしてサイドバーをリサイズ', newTab: '+ 新規', newTabTitle: '新しいタブ (無題の .chanpuru)',
    highlight: 'ハイライト', hlToggleTitle: '構文ハイライト + 診断の下線 (ホバーで型・定義情報を表示、Ctrl+クリックで定義へジャンプ)',
    vim: 'Vim', vimToggleTitle: 'Vim モード (部分集合): Esc/i, hjkl, w/b/e, 0/$/^, gg/G, x, dd, yy, p, u',
    problems: '問題', console: 'コンソール', results: '結果', hidePanel: 'パネルを隠す',
    consoleEmpty: '(Run / Build のログはここに表示されます)',
    copy: 'コピー', outViewEmpty: '(Build / Run 後に生成物がここに表示されます)',
    copyWorkflow: 'Workflow をコピー', copyWorkflowTitle: 'workflow.json をクリップボードへコピー (ComfyUI Web app への貼り付け用)',
    artNote: 'ComfyUI への貼り付けはユーザー側で行います。', notRunYet: '未実行',
    stLspTitle: 'comfyc-web 内蔵の LSP (補完・診断)', stBackendTitle: 'ComfyUI サーバへの接続状態',
    openProblems: '問題を開く', backendComfyui: 'バックエンド — ComfyUI', comfyuiUrl: 'ComfyUI URL (ブラウザ用)',
    publicUrlHint: 'ブラウザから見えるアドレス (例: http://localhost:8188)。COMFYUI_PUBLIC_URL で設定します。バックエンドの API 呼び出しは常に COMFYUI_INTERNAL_URL を使い、このアドレスは使いません。',
    comfyuiHeaders: 'ComfyUI リクエストヘッダー',
    headersHint: 'ComfyUI へのリクエスト (実行・upload・履歴取得など) に付加するカスタムヘッダを1行1件 (`名前: 値`) で書きます。保存するとサーバ設定 (config.json) に永続化され即時適用されます。',
    syncNodes: 'ノードを同期', syncNodesTitle: 'サーバーから /object_info を取得してノードスキーマとして使います',
    loadSchemaFile: 'スキーマファイルを開く…', projectSection: 'プロジェクト', projectDirectory: 'プロジェクト directory',
    projectDirTitle: '複数ファイルプロジェクト用のサーバー側 directory。バッファはその directory 内のエントリファイルとして扱われ、使われる .chanpuru モジュールはディスクから読み込まれます。空欄 = サーバーの既定 (--project-dir)',
    serverDefault: '(サーバーの既定)',
    projectHintA: '複数ファイルプロジェクト用。空欄ならサーバー側の既定を使います (起動引数 ',
    projectHintB: ' / 環境変数、無ければユーザー directory 配下の ', projectHintC: ')。',
    directoriesSection: 'ディレクトリ (固定の保存場所)',
    userDirectory: 'ユーザー directory', dataDirectory: 'データ (生成ストア)', projectsDirectory: 'プロジェクト (.chanpuru)',
    recipesDirectory: 'レシピ', libraryDirectory: 'ライブラリ (.chanpuru モジュール)', inputsDirectory: '入力アセット', outputsDirectory: '出力 (run 結果)',
    openDir: '開く', openDirTitle: 'サーバーホスト上でこのディレクトリを開きます',
    dirsHint: '既定では OS 標準のユーザー directory 配下に固定されます。ライブラリ / レシピ / 入力アセット / 出力はここに新しいパスを書いて移動できます (Done で適用)。環境変数 COMFYC_*_DIR や config.json でも指定でき、空欄で既定に戻ります。',
    saveOutput: '出力先へ保存', savingOutput: '保存中…', savedOutput: '保存済み ✓', saveOutputFailed: '保存に失敗しました: {msg}',
    hlVimHint: 'Highlight / Vim の切替はエディタ上部のトグルから。',
    done: '閉じる', closeSettings: '設定を閉じる', sourceAria: 'ComfyChanpuru ソース',
    sampleClassicalComment: '// 古典的画像処理だけのグラフ (モデル不要・CPU実行用)',
    commError: '通信エラー: comfyc-web に接続できません ({msg})',
    staleTabConfirm: 'このタブにはビルド後に変更された内容があります。閉じますか？',
    skipRebuild: '変更がないため再ビルドをスキップします。',
    buildFailed: 'Build に失敗しました — Problems を確認してください。',
    skipRebuildOpenGenerate: '変更がないため再ビルドをスキップし、既存の handoff ソースで Generate を開きます。',
    openingInGenerate: 'ソースを Generate mode で開きます。',
    sendToGenerateFailed: 'Generate への送信に失敗しました: {msg}',
    workflowCopiedClipboard: 'workflow.json を Clipboard へコピーしました。ComfyUI Web app に貼り付けてください。',
    copyWorkflowFailed: 'workflow.json のコピーに失敗しました: {msg}',
    invalidServerUrl: 'ComfyUI server URL が不正です (Settings で http:// / https:// から始まる URL を入力してください): {url}',
    workflowBuildFailed: 'workflow のビルドに失敗しました — Problems を確認してください。',
    clipboardCopyFailed: 'クリップボードへのコピーに失敗しました: {msg}',
    workflowCopiedOpenComfy: 'workflow.json をコピーしました。ComfyUI に貼り付けてください。',
    schemaSyncFailed: 'スキーマ同期に失敗しました: {msg}',
    schemaSynced: 'ノードスキーマを同期しました: {classes} classes',
    editorGreeting: 'ComfyChanpuru Editor — DSL を編集し、[Build & Open in Generate] でソースを handoff して Generate mode で開きます (実行ごとに再 compile)。',
  },
};
let uiLang = 'en';
try { if (localStorage.getItem('comfyc-ui-lang') === 'ja') uiLang = 'ja'; } catch (e) {}
function t(key, params) {
  let s = (COMFYC_I18N[uiLang] && COMFYC_I18N[uiLang][key]) || COMFYC_I18N.en[key] || key;
  if (params) for (const k in params) s = s.split('{' + k + '}').join(String(params[k]));
  return s;
}
function applyUiLang(lang) {
  if (lang) uiLang = lang === 'ja' ? 'ja' : 'en';
  try { localStorage.setItem('comfyc-ui-lang', uiLang); } catch (e) {}
  document.documentElement.lang = uiLang;
  document.querySelectorAll('[data-i18n]').forEach(el => { el.textContent = t(el.dataset.i18n); });
  document.querySelectorAll('[data-i18n-title]').forEach(el => { el.title = t(el.dataset.i18nTitle); });
  document.querySelectorAll('[data-i18n-placeholder]').forEach(el => { el.placeholder = t(el.dataset.i18nPlaceholder); });
  document.querySelectorAll('[data-i18n-aria]').forEach(el => { el.setAttribute('aria-label', t(el.dataset.i18nAria)); });
  if (typeof updateRunButton === 'function') updateRunButton();
  if (typeof renderRunQueue === 'function') renderRunQueue();
  if (typeof refreshHistoryPaneChrome === 'function') refreshHistoryPaneChrome();
  if (typeof refreshPanelMaxChrome === 'function') refreshPanelMaxChrome();
  const sel = $('uiLangSelect');
  if (sel) sel.value = uiLang;
}

// 処理時間 (ms) を読みやすい形にする (issue #10)。
function fmtDuration(ms) {
  if (ms === null || ms === undefined || ms === '') return '';
  const n = Number(ms);
  if (!isFinite(n) || n < 0) return '';
  const secs = Math.round(n / 100) / 10;
  if (secs < 60) return secs.toFixed(1) + 's';
  const total = Math.floor(secs);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h) return (h ? h + 'h ' : '') + (m ? String(m).padStart(2, '0') + 'm ' : '') + String(s).padStart(2, '0') + 's';
  return m + 'm ' + String(s).padStart(2, '0') + 's';
}

const SAMPLE = [
  'use comfy.nodes as n;',
  '',
  t('sampleClassicalComment'),
  'pub graph classical_upscale() -> Image {',
  '    let img = n.LoadImage(image = "cfl_test.png");',
  '    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);',
  '    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");',
  '    up',
  '}',
  '',
].join('\n');

let currentDiags = [];
let outputs = { prompt: null, workflow: null };
// 成果物 (outputs) は「どのバッファから作ったか」を覚えておく。
// 無いと別バッファへ移動したときに outputStale だけが再計算され、
// 直前のバッファのソースをそのまま Generate へ送ってしまう (#19)。
let outputsTabId = null;
let outputStale = false;
let currentOut = 'prompt';
let checkTimer = null;
let running = false;
// Run 実行中に押されたリクエストを FIFO で溜める (Ctrl+Enter / ボタンどちらも enqueue される)。
// 各要素は id を持ち、実行待ちのものを個別にキャンセルできる。
const runQueue = [];
let runSeq = 0;
// 実行中の 1 件もキュー一覧に出し、そこからキャンセルできるようにする (issue #64)。
let runningRunRequest = null;
// session 中の Run 履歴 (issue #23)。リロードで消えてよく、サーバには保存しない。
const runHistory = [];
const RUN_HISTORY_MAX = 50;
let selectedRunId = null;
// issue #46: generate の履歴ページャ / フィルタ / 非表示トグルを session 履歴へも適用する。
const RUN_HISTORY_PER_PAGE = 10;
let runHistoryPage = 1;
let runHistoryFilter = '';
let runHistoryPaneOpen = true;
try { runHistoryPaneOpen = localStorage.getItem('comfyc-editor-history-open') !== '0'; } catch (e) {}
let resultLightboxEntry = null;
let resultLightboxMetaBase = '';
let currentFileName = 'workflow.chanpuru';
// 結果の詳細 (拡大) 表示用 (issue #30)
let resultLightboxItems = [];
let resultLightboxIdx = 0;
let resultZoom = 1;
let resultPanX = 0;
let resultPanY = 0;
let resultDragMoved = false;

// ---------- status bar / debug console / file name ----------
function setLspStatus(state) {
  const el = $('stLsp');
  if (!el) return;
  el.classList.remove('ok', 'bad');
  if (state === 'ready') { el.textContent = 'LSP Ready'; el.classList.add('ok'); }
  else if (state === 'down') { el.textContent = 'LSP Unreachable'; el.classList.add('bad'); }
  else { el.textContent = 'LSP —'; }
}
function setLspReady() { setLspStatus('ready'); }
// Backend (ComfyUI) の死活を定期確認する。サーバ停止後に Connected 表示が
// 固まらないよう、5 秒ごとに /api/backend を叩いて状態を更新する。
let backendPollTimer = null;
async function pollBackend() {
  const server = ($('server').value || '').replace(/\/+$/, '');
  if (!server) { setBackendStatus('unknown'); return; }
  try {
    const resp = await fetch('/api/backend?server=' + encodeURIComponent(server));
    const data = await resp.json();
    setBackendStatus(data && data.connected ? 'ok' : 'bad');
  } catch (e) {
    // comfyc-web 自体に届かない = LSP も使えない状態
    setBackendStatus('bad');
    setLspStatus('down');
  }
}
function startBackendPolling() {
  if (backendPollTimer) return;
  pollBackend();
  backendPollTimer = setInterval(pollBackend, 5000);
}
// 通信エラーを Problems に1件表示して気付けるようにする (従来は握りつぶしていた)。
function reportNetError(e) {
  setLspStatus('down');
  renderDiags([{
    code: 'NET001',
    message: 'comfyc-web server unreachable: ' + e.message,
    severity: 'error', line: 1, column: 1,
  }]);
  logConsole(t('commError', { msg: e.message }), 'logErr');
  showTab('problems');
}
function setBackendStatus(state) {
  const el = $('stBackend');
  if (!el) return;
  el.classList.remove('ok', 'bad');
  if (state === 'ok') { el.textContent = 'ComfyUI Connected'; el.classList.add('ok'); }
  else if (state === 'bad') { el.textContent = 'ComfyUI Unavailable'; el.classList.add('bad'); }
  else { el.textContent = 'ComfyUI —'; }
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
// ---------- tabs (multiple buffers) ----------
const TABS_KEY = 'comfyc-editor-tabs-v1';
let tabs = [];
let activeTabId = null;
let tabSeq = 0;
function activeTab() {
  return tabs.find(t => t.id === activeTabId) || null;
}
function isTabStale(t) {
  if (!t || !outputs.prompt) return false;
  // 表示中の成果物が別バッファのものなら、このタブは未ビルドとして扱う。
  if (outputsTabId !== t.id) return true;
  if (t.builtSource !== null && t.builtSource !== undefined) return t.builtSource !== t.buffer;
  return true; // 成果物はあるがこのタブでは未ビルド
}
function syncActiveTabBuffer() {
  const t = activeTab();
  if (t) {
    t.buffer = sourceEl.value;
    t.cursor = sourceEl.selectionStart || 0;
  }
}
function refreshStaleForActive() {
  outputStale = isTabStale(activeTab());
  setBuildStale(outputStale);
}
function updateFileLabels() {
  const t = activeTab();
  const name = t ? t.name : currentFileName;
  for (const id of ['fileName', 'expFileName']) {
    const el = $(id);
    if (el) el.textContent = name;
  }
}
function setCurrentFileName(name) {
  if (!name) return;
  currentFileName = name;
  const t = activeTab();
  if (t) t.name = name;
  updateFileLabels();
  renderTabs();
}
function persistTabs() {
  try {
    localStorage.setItem(TABS_KEY, JSON.stringify({ tabs, activeId: activeTabId, seq: tabSeq }));
    const t = activeTab();
    localStorage.setItem('comfyc-editor-source', t ? t.buffer : '');
  } catch (e) {}
}
// ミドルクリックでは mousedown (button===1) で閉じる。auxclick だけに頼ると
// ブラウザのオートスクロール開始で発火しない環境があるため、mousedown で
// preventDefault (オートスクロール/貼り付けの抑止) しつつ閉じる。
// auxclick も保険として残すが、二重に confirm しないよう閉じた id を覚える。
const middleClosedTabIds = new Set();
function renderTabs() {
  const box = $('tabList');
  if (!box) return;
  box.innerHTML = '';
  for (const t of tabs) {
    const el = document.createElement('div');
    el.className = 'edtab' + (t.id === activeTabId ? ' active' : '') + (isTabStale(t) ? ' dirty' : '');
    el.title = t.name;
    el.setAttribute('role', 'tab');
    el.setAttribute('aria-selected', t.id === activeTabId ? 'true' : 'false');
    const dot = document.createElement('span');
    dot.className = 'edtabDot';
    dot.setAttribute('aria-hidden', 'true');
    el.appendChild(dot);
    const label = document.createElement('span');
    label.textContent = t.name;
    el.appendChild(label);
    const close = document.createElement('span');
    close.className = 'edtabClose';
    close.textContent = '×';
    close.title = 'Close tab';
    close.addEventListener('click', (e) => { e.stopPropagation(); closeTab(t.id); });
    el.appendChild(close);
    el.addEventListener('click', () => activateTab(t.id));
    el.addEventListener('mousedown', (e) => {
      if (e.button === 1) {
        e.preventDefault();
        middleClosedTabIds.add(t.id);
        closeTab(t.id);
      }
    });
    el.addEventListener('auxclick', (e) => {
      if (e.button !== 1) return;
      if (middleClosedTabIds.has(t.id)) { middleClosedTabIds.delete(t.id); return; }
      closeTab(t.id);
    });
    box.appendChild(el);
  }
}
function makeUntitledTab() {
  tabSeq += 1;
  let name = 'untitled-' + tabSeq + '.chanpuru';
  while (tabs.some(t => t.name === name)) {
    tabSeq += 1;
    name = 'untitled-' + tabSeq + '.chanpuru';
  }
  // buffer は必ず空。activateTab の同期に旧バッファが混ざらないよう完全な新規タブにする。
  return { id: 'tab-' + tabSeq, name, buffer: '', builtSource: null, cursor: 0 };
}
function activateTab(id) {
  syncActiveTabBuffer();
  const next = tabs.find(t => t.id === id);
  if (!next) return;
  activeTabId = id;
  const t = activeTab();
  currentFileName = t.name;
  sourceEl.value = t.buffer || '';
  hlDiagRanges = [];
  updateFileLabels();
  updateGutter();
  scheduleHighlight();
  try { sourceEl.setSelectionRange(t.cursor || 0, t.cursor || 0); } catch (e) {}
  updateCursor();
  refreshStaleForActive();
  renderTabs();
  persistTabs();
  scheduleCheck();
}
function openTab(name, buffer) {
  const existing = tabs.find(t => t.name === name);
  if (existing) {
    existing.buffer = buffer;
    activateTab(existing.id);
    return existing;
  }
  tabSeq += 1;
  const t = { id: 'tab-' + tabSeq, name, buffer: buffer || '', builtSource: null, cursor: 0 };
  tabs.push(t);
  activateTab(t.id);
  return t;
}
function closeTab(id) {
  const idx = tabs.findIndex(t => t.id === id);
  if (idx < 0) return;
  const tab = tabs[idx];
  const wasActive = id === activeTabId;
  // 閉じるタブがアクティブなら表示中の編集内容を先にバッファへ反映してから判定する。
  if (wasActive) syncActiveTabBuffer();
  if (isTabStale(tab) && !confirm(t('staleTabConfirm'))) return;
  tabs.splice(idx, 1);
  if (outputsTabId === id) {
    // 成果物の元になったバッファが消えたら再利用できないように破棄する。
    outputs = { prompt: null, workflow: null };
    outputsTabId = null;
    outputStale = false;
    setBuildStale(false);
  }
  if (!tabs.length) {
    // 最後のタブを閉じたときは空の Untitled を開く。
    // 注意: activeTabId を先に新タブへ差し替えてから activateTab() を呼ぶと、
    // activateTab 先頭の syncActiveTabBuffer() が「新タブ = アクティブ」として
    // 表示中の旧内容を空タブへ書き写してしまう (従来の不具合)。ここでは
    // activeTabId は閉じたタブのままにし、表示も先に空へ倒しておくことで、
    // 同期が旧バッファを新タブへ持ち込まないようにする。
    const fresh = makeUntitledTab();
    tabs.push(fresh);
    sourceEl.value = '';
    activateTab(fresh.id);
    sourceEl.focus();
    return;
  }
  if (wasActive) {
    activateTab(tabs[Math.min(idx, tabs.length - 1)].id);
  } else {
    renderTabs();
    persistTabs();
  }
}
function newUntitledTab() {
  const t = makeUntitledTab();
  tabs.push(t);
  activateTab(t.id);
  sourceEl.focus();
}
function restoreTabs() {
  try {
    const raw = localStorage.getItem(TABS_KEY);
    if (raw) {
      const data = JSON.parse(raw);
      if (data && Array.isArray(data.tabs) && data.tabs.length) {
        tabs = data.tabs;
        tabSeq = data.seq || tabs.length;
        activeTabId = data.activeId;
        if (!activeTab()) activeTabId = tabs[0].id;
        return;
      }
    }
  } catch (e) {}
  let initial = '';
  try { initial = localStorage.getItem('comfyc-editor-source') || ''; } catch (e) {}
  tabSeq = 1;
  const t = { id: 'tab-1', name: 'workflow.chanpuru', buffer: initial || SAMPLE, builtSource: null, cursor: 0 };
  tabs = [t];
  activeTabId = t.id;
}

// ---------- persistence ----------
function saveLocal() {
  syncActiveTabBuffer();
  persistTabs();
  try {
    localStorage.setItem('comfyc-editor-project', $('projectDir').value);
  } catch (e) {}
}
function restoreLocal() {
  try {
    const prj = localStorage.getItem('comfyc-editor-project');
    if (prj) $('projectDir').value = prj;
  } catch (e) {}
}
// ComfyUI のブラウザ用 URL はサーバ側設定 (COMFYUI_PUBLIC_URL) が唯一の信息来源。
// 旧バージョンが localStorage に保存した値は、内部的な host.docker.internal 等
// なので上書きしないよう無視する。
async function loadComfyPublicUrl() {
  try {
    const resp = await fetch('/api/comfy-url');
    const data = await resp.json().catch(() => null);
    if (data && data.server) {
      $('server').value = data.server;
      pollBackend();
    }
  } catch (e) {}
}
// ComfyUI 向けカスタムヘッダ設定 (サーバ側 config.json に永続化、generate と共有)。
async function loadComfyHeaders() {
  const el = $('comfyHeaders');
  if (!el) return;
  try {
    const resp = await fetch('/api/comfy-headers');
    const data = await resp.json().catch(() => null);
    if (data && Array.isArray(data.headers)) {
      el.value = data.headers.map(h => h.name + ': ' + h.value).join('\n');
    }
  } catch (e) {}
}
async function saveComfyHeaders() {
  const el = $('comfyHeaders');
  if (!el) return;
  const lines = (el.value || '').split('\n').map(s => s.trim()).filter(s => s && !s.startsWith('#'));
  const resp = await fetch('/api/comfy-headers', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ headers: lines }),
  });
  const data = await resp.json().catch(() => null);
  if (!resp.ok) {
    const msg = 'custom headers invalid: ' + ((data && data.error) || ('HTTP ' + resp.status));
    const info = $('schemaInfo');
    if (info) info.textContent = msg;
    throw new Error(msg);
  }
}
loadComfyHeaders();

// ---------- 固定ディレクトリ (Settings の Directories セクション) ----------
let lastDirs = null;
async function loadDirs() {
  try {
    const resp = await fetch('/api/dirs');
    const data = await resp.json().catch(() => null);
    if (!data) return;
    lastDirs = data;
    const setText = (id, v) => { const el = $(id); if (el) el.textContent = v || '(none)'; };
    const setVal = (id, v) => { const el = $(id); if (el && document.activeElement !== el) el.value = v || ''; };
    setText('dirUserPathVal', data.userDir);
    setText('dirDataPathVal', data.dataDir);
    setText('dirProjectsPathVal', data.projectDir || data.projectsDir);
    setVal('dirLibInput', data.libDir);
    setVal('dirRecipesInput', data.recipesDir);
    setVal('dirInputsInput', data.inputsDir);
    setVal('dirOutputsInput', data.outputsDir);
  } catch (e) {}
}
async function saveDirs() {
  if (!lastDirs) return;
  const body = {};
  const put = (key, id, current) => {
    const v = $(id).value.trim();
    if (v !== (current || '')) body[key] = v;
  };
  put('inputsDir', 'dirInputsInput', lastDirs.inputsDir);
  put('outputsDir', 'dirOutputsInput', lastDirs.outputsDir);
  put('libDir', 'dirLibInput', lastDirs.libDir);
  put('recipesDir', 'dirRecipesInput', lastDirs.recipesDir);
  if (!Object.keys(body).length) return;
  const resp = await fetch('/api/dirs', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  const data = await resp.json().catch(() => null);
  if (!resp.ok) {
    const msg = 'directories invalid: ' + ((data && data.error) || ('HTTP ' + resp.status));
    const info = $('schemaInfo');
    if (info) info.textContent = msg;
    throw new Error(msg);
  }
  lastDirs = data;
}
document.querySelectorAll('.openDirBtn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const kind = btn.getAttribute('data-kind');
    try {
      const resp = await fetch('/api/open-directory?kind=' + encodeURIComponent(kind));
      const data = await resp.json().catch(() => null);
      if (!resp.ok) logConsole(t('saveOutputFailed', { msg: (data && data.error) || ('HTTP ' + resp.status) }), 'logErr');
    } catch (e) {
      logConsole(t('saveOutputFailed', { msg: e.message }), 'logErr');
    }
  });
});
loadDirs();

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
  updateVimCursor();
}
window.addEventListener('resize', syncScroll);
function updateCursor() {
  const pos = sourceEl.selectionStart;
  const upto = sourceEl.value.slice(0, pos);
  const line = upto.split('\n').length;
  const col = pos - upto.lastIndexOf('\n');
  $('cursorPos').textContent = 'Ln ' + line + ', Col ' + col;
  updateVimCursor();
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

const HL_KEYWORDS = new Set(['pub', 'use', 'as', 'graph', 'fn', 'let', 'const', 'mut', 'for', 'in', 'if', 'else']);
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
  const aliases = new Set(['nodes']); // comfy.nodes は use なしでも完全修飾で呼べる (issue #12)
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

let checkNetErrorShown = false;
async function check() {
  const sent = sourceEl.value;
  try {
    const { data } = await postJson('/api/check', { source: sent, ...projectFields() });
    if (sourceEl.value !== sent) { scheduleCheck(); return; } // 応答中に編集されたら捨てる
    if (data && data.diagnostics) { renderDiags(data.diagnostics); setLspReady(); checkNetErrorShown = false; }
  } catch (e) {
    // サーバに届かない間は「LSP Ready」のまま固めない。Problems への表示は
    // 入力のたびに繰り返さないよう初回だけ出す。
    setLspStatus('down');
    if (!checkNetErrorShown) { checkNetErrorShown = true; reportNetError(e); }
  }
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
  // Results を開いたときにレイアウトが確定してから履歴ペインの高さを再計算する
  // (隠れている間は clientHeight が取れないため。issue #46)。
  if (name === 'results') syncRunHistoryPane();
}
document.querySelectorAll('.panelTabs button[data-panel]').forEach(b => {
  b.addEventListener('click', () => showTab(b.dataset.panel));
});
$('panelCloseBtn').addEventListener('click', () => setBottomPanelOpen(false));
$('diagSummary').addEventListener('click', () => showTab('problems'));

// ---------- panel maximize (issue #46: generate の出力最大化に対応) ----------
let panelMaximized = false;
try { panelMaximized = localStorage.getItem('comfyc-editor-panel-max') === '1'; } catch (e) {}
function refreshPanelMaxChrome() {
  const btn = $('panelMaxBtn');
  if (!btn) return;
  btn.setAttribute('aria-pressed', String(panelMaximized));
  btn.title = t(panelMaximized ? 'panelRestoreTitle' : 'panelMaxTitle');
  btn.setAttribute('aria-label', btn.title);
}
function setPanelMaximized(on) {
  panelMaximized = !!on;
  $('centerColumn').classList.toggle('panelMaximized', panelMaximized);
  try { localStorage.setItem('comfyc-editor-panel-max', panelMaximized ? '1' : '0'); } catch (e) {}
  refreshPanelMaxChrome();
  // 最大化で基準高さが変わるため履歴ペインの比率を反映し直す。
  applyRunHistoryRatio(runHistoryRatio, false);
}
$('panelMaxBtn').addEventListener('click', () => setPanelMaximized(!panelMaximized));

// ---------- Last output / 履歴の境界ドラッグ (issue #41 相当を editor へ) ----------
const RUN_HISTORY_RATIO_KEY = 'comfyc-editor-history-ratio';
const DEFAULT_RUN_HISTORY_RATIO = 0.38;
let runHistoryRatio = DEFAULT_RUN_HISTORY_RATIO;
function clampRunHistoryRatio(r) { return Math.max(0.12, Math.min(0.85, r)); }
function applyRunHistoryRatio(ratio, persist) {
  runHistoryRatio = clampRunHistoryRatio(ratio);
  const section = $('runHistorySection');
  const split = $('outputHistorySplit');
  const layout = $('resultsLayout');
  if (section && layout && !section.classList.contains('hidden')) {
    const avail = Math.max(1, layout.clientHeight - (split ? split.offsetHeight : 0));
    const h = Math.max(120, Math.round(avail * runHistoryRatio));
    section.style.setProperty('--hist-height', h + 'px');
  }
  if (split) split.setAttribute('aria-valuenow', String(Math.round(runHistoryRatio * 100)));
  if (persist) {
    try { localStorage.setItem(RUN_HISTORY_RATIO_KEY, String(runHistoryRatio)); } catch (e) {}
  }
}
function initRunHistorySplit() {
  const handle = $('outputHistorySplit');
  if (!handle) return;
  try {
    const saved = parseFloat(localStorage.getItem(RUN_HISTORY_RATIO_KEY) || '');
    if (Number.isFinite(saved)) runHistoryRatio = clampRunHistoryRatio(saved);
  } catch (e) {}
  window.addEventListener('resize', () => applyRunHistoryRatio(runHistoryRatio, false));
  let startY = 0, startH = 0;
  handle.addEventListener('pointerdown', (e) => {
    const section = $('runHistorySection');
    if (!section || section.classList.contains('hidden')) return;
    startY = e.clientY;
    startH = section.getBoundingClientRect().height;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('dragging');
    e.preventDefault();
  });
  handle.addEventListener('pointermove', (e) => {
    if (!handle.classList.contains('dragging')) return;
    const layout = $('resultsLayout');
    if (!layout) return;
    const availH = Math.max(1, layout.clientHeight - handle.offsetHeight);
    const minH = 120;
    const maxH = Math.max(minH, availH - minH);
    const h = Math.max(minH, Math.min(maxH, startH - (e.clientY - startY)));
    applyRunHistoryRatio(h / availH, false);
  });
  const endDrag = () => {
    if (!handle.classList.contains('dragging')) return;
    handle.classList.remove('dragging');
    applyRunHistoryRatio(runHistoryRatio, true);
  };
  handle.addEventListener('pointerup', endDrag);
  handle.addEventListener('pointercancel', endDrag);
  handle.addEventListener('dblclick', () => applyRunHistoryRatio(DEFAULT_RUN_HISTORY_RATIO, true));
  handle.addEventListener('keydown', (e) => {
    const step = e.shiftKey ? 0.1 : 0.04;
    if (e.key === 'ArrowUp') { applyRunHistoryRatio(runHistoryRatio + step, true); e.preventDefault(); }
    else if (e.key === 'ArrowDown') { applyRunHistoryRatio(runHistoryRatio - step, true); e.preventDefault(); }
  });
}
initRunHistorySplit();
setPanelMaximized(panelMaximized);

function fmtSize(v) {
  if (!v) return '—';
  const n = JSON.stringify(v).length;
  return n < 1024 ? n + ' B' : (n / 1024).toFixed(1) + ' KB';
}
function renderOutput() {
  const v = outputs[currentOut];
  $('outView').textContent = v ? JSON.stringify(v, null, 2) : '(no ' + currentOut + ' output — Build / Run first)';
  $('artifactTitle').textContent = currentOut + '.json';
  // workflow.json 専用の操作 (Copy Workflow) は workflow 表示中だけ出す。
  $('workflowActions').classList.toggle('hidden', currentOut !== 'workflow');
  document.querySelectorAll('.artifactItem').forEach(b => {
    b.classList.toggle('active', b.dataset.out === currentOut);
  });
  for (const k of ['prompt', 'workflow']) {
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

function setBuildStale(stale) {
  const cb = $('compileBtn');
  cb.classList.toggle('stale', stale);
  const bl = cb.querySelector('.buildLabel');
  if (bl) bl.textContent = stale ? 'Build & Open in Generate *' : 'Build & Open in Generate';
  cb.title = stale
    ? 'Source changed since the last build — click to rebuild and open in Generate mode'
    : 'Hand off the latest .chanpuru source and open it in Generate mode';
}

// コンパイルは安いので、Run / Send to Generate の前にも必ず最新ソースで行う
// (古い outputs を送ってしまう事故を防ぐ)。
// 引数 false のときは Output タブへ切り替えない (呼び出し側がタブを管理する)。
// sourceOverride を渡すと、キューに入れた時点のソースをコンパイルする
// (実行中にエディタが書き換わっても enqueue 時のスナップショットを使う)。
async function compile(showOutput, sourceOverride) {
  const sentSource = sourceOverride !== undefined ? sourceOverride : sourceEl.value;
  const sentTab = activeTab();
  let ok = false, data = null;
  try {
    ({ ok, data } = await postJson('/api/compile', {
      source: sentSource, workflow: true, descriptor: true, ...projectFields(),
    }));
  } catch (e) {
    reportNetError(e);
    return null;
  }
  setLspReady();
  checkNetErrorShown = false;
  if (data && data.diagnostics) renderDiags(data.diagnostics);
  if (!ok) {
    showTab('problems');
    return null;
  }
  outputs = { prompt: data.prompt, workflow: data.workflow };
  // 現在のバッファと違うスナップショットをビルドした場合は「このタブはビルド済み」とは記録しない。
  // (#19) 成果物の所有者も記録し、別バッファでは再利用しないようにする。
  const ownsOutputs = !!(sentTab && sentSource === sourceEl.value);
  outputsTabId = ownsOutputs ? sentTab.id : null;
  if (ownsOutputs) sentTab.builtSource = sentSource;
  refreshStaleForActive();
  renderTabs();
  persistTabs();
  renderOutput();
  if (showOutput !== false) showTab('artifacts');
  return data;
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

function updateRunButton() {
  const btn = $('runBtn');
  if (!btn) return;
  const label = btn.querySelector('[data-i18n="run"]');
  const pending = runQueue.length;
  if (label) label.textContent = running
    ? (pending ? t('runEnqueueCount', { count: pending }) : t('runRunning'))
    : t('run');
  const title = running ? t('runEnqueueTitle') : t('runTitle');
  btn.title = title;
  btn.setAttribute('aria-label', title);
}

let runQueueDetailId = null;
function runQueueItems() {
  return [...(runningRunRequest ? [runningRunRequest] : []), ...runQueue];
}
function openRunQueueDetail(id) {
  const req = runQueueItems().find(r => r.id === id);
  if (!req) return;
  const isRunning = runningRunRequest === req;
  runQueueDetailId = id;
  showTab('results');
  const host = $('runQueueDetail');
  if (host) {
    host.classList.remove('hidden');
    $('runQueueDetailTitle').textContent =
      t('runQueueDetailTitle') + ' — ' + t(isRunning ? 'runRunningItem' : 'runQueueItem', { id: req.id, name: req.name, time: req.time });
    $('runQueueDetailSource').textContent = req.source || '';
    const cancel = $('runQueueDetailCancel');
    cancel.textContent = req.cancelRequested ? t('runRunningCancelling', { id: req.id }) : t('runQueueCancel');
    cancel.disabled = !!req.cancelRequested;
    cancel.title = t(isRunning ? 'runRunningCancelTitle' : 'runQueueCancelTitle', { id: req.id });
    cancel.onclick = () => { if (isRunning) cancelRunningRun(req.id); else cancelQueuedRun(req.id); };
  }
}
$('runQueueDetailClose').addEventListener('click', closeRunQueueDetail);
function closeRunQueueDetail() {
  runQueueDetailId = null;
  const host = $('runQueueDetail');
  if (host) host.classList.add('hidden');
}

// 実行待ちの一覧を描画する。実行中の 1 件も先頭に含め (issue #64)、
// 待ち・実行中のどちらも各行から個別にキャンセルできる。
function renderRunQueue() {
  const panel = $('runQueuePanel');
  if (!panel) return;
  if (runQueueDetailId !== null && !runQueueItems().some(r => r.id === runQueueDetailId)) {
    closeRunQueueDetail();
  }
  panel.classList.toggle('hidden', runQueueItems().length === 0);
  const list = $('runQueueList');
  if (!list) return;
  list.innerHTML = '';
  for (const req of runQueueItems()) {
    const isRunning = runningRunRequest === req;
    const row = document.createElement('div');
    row.className = 'runQueueItem';
    // ラベルをクリックするとキュー詳細 (積んだ時点のソース) を開く (issue #57)。
    const label = document.createElement('button');
    label.type = 'button';
    label.className = 'runQueueLabel runQueueLabelBtn';
    label.textContent = t(isRunning ? 'runRunningItem' : 'runQueueItem', { id: req.id, name: req.name, time: req.time });
    label.title = label.textContent;
    label.addEventListener('click', () => openRunQueueDetail(req.id));
    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.className = 'ghostBtn small runQueueCancel';
    cancel.textContent = req.cancelRequested ? t('runRunningCancelling', { id: req.id }) : t('runQueueCancel');
    cancel.disabled = !!req.cancelRequested;
    cancel.title = t(isRunning ? 'runRunningCancelTitle' : 'runQueueCancelTitle', { id: req.id });
    cancel.setAttribute('aria-label', cancel.title);
    if (isRunning) {
      cancel.addEventListener('click', () => cancelRunningRun(req.id));
    } else {
      cancel.addEventListener('click', () => cancelQueuedRun(req.id));
    }
    row.appendChild(label);
    row.appendChild(cancel);
    list.appendChild(row);
  }
  const count = $('runQueueCount');
  if (count) count.textContent = String(runQueueItems().length);
}

// 待ち行列から指定された 1 件だけ取り除く。実行中のジョブには影響しない。
function cancelQueuedRun(id) {
  const i = runQueue.findIndex(r => r.id === id);
  if (i < 0) return;
  const [removed] = runQueue.splice(i, 1);
  updateRunButton();
  renderRunQueue();
  logConsole(t('runQueueCancelled', { id: removed.id }));
}

// 実行中の run をキャンセルする (issue #64): サーバへ /interrupt を要求し、
// ポーリング側が cancelled を検知して次へ進む。jobId がまだ無ければ
// runOne が投入直後にキャンセル要求を送るよう印だけ付けておく。
async function cancelRunningRun(id) {
  const req = runningRunRequest;
  if (!req || req.id !== id || req.cancelRequested) return;
  req.cancelRequested = true;
  renderRunQueue();
  logConsole(t('runRunningCancelling', { id: req.id }));
  if (req.jobId) {
    try {
      const resp = await fetch('/api/jobs/' + encodeURIComponent(req.jobId) + '/cancel', { method: 'POST' });
      if (!resp.ok && resp.status !== 409) throw new Error('HTTP ' + resp.status + ' ' + (await resp.text()));
    } catch (e) {
      logConsole(t('runRunningCancelling', { id: req.id }) + ' (' + e.message + ')', 'logErr');
    }
  }
  renderRunQueue();
}

// ---------- session-only run history (issue #23, #46) ----------
// issue #46: generate の履歴 UI (フィルタ・ページ送り・開閉・比率リサイズ) を適用。
function runHistoryMatches(entry, tokens) {
  if (!tokens.length) return true;
  const outputs = (entry.images || []).map(im => im.filename || '').join(' ');
  const hay = ['#' + entry.id, entry.name, entry.time, entry.status, entry.statusText || '',
    entry.error || '', outputs].join(' ').toLowerCase();
  return tokens.every(tok => hay.includes(tok));
}
function runHistoryFiltered() {
  const tokens = (runHistoryFilter || '').toLowerCase().split(/\s+/).filter(Boolean);
  return runHistory.filter(entry => runHistoryMatches(entry, tokens));
}
// 出力ペイン (Last output) と履歴ペインの表示を同期する。
// 空のときはトグルも splitter も出さない (generate の histOverlay と同じ)。
function syncRunHistoryPane() {
  const show = runHistory.length > 0 && runHistoryPaneOpen;
  const section = $('runHistorySection');
  const split = $('outputHistorySplit');
  if (section) section.classList.toggle('hidden', !show);
  if (split) split.classList.toggle('hidden', !show);
  if (show) applyRunHistoryRatio(runHistoryRatio, false);
  refreshHistoryPaneChrome();
}
function refreshHistoryPaneChrome() {
  const btn = $('historyToggle');
  if (!btn) return;
  btn.setAttribute('aria-pressed', String(runHistoryPaneOpen));
  btn.title = t('historyToggleTitle');
  btn.setAttribute('aria-label', t('historyToggleTitle'));
}
function setRunHistoryPaneOpen(open) {
  runHistoryPaneOpen = !!open;
  syncRunHistoryPane();
  try { localStorage.setItem('comfyc-editor-history-open', runHistoryPaneOpen ? '1' : '0'); } catch (e) {}
}
$('historyToggle').addEventListener('click', () => setRunHistoryPaneOpen(!runHistoryPaneOpen));
$('runHistorySearch').addEventListener('input', (e) => {
  runHistoryFilter = e.target.value || '';
  runHistoryPage = 1;
  renderRunHistory();
});
$('runHistoryPrevPage').addEventListener('click', () => { runHistoryPage--; renderRunHistory(); });
$('runHistoryNextPage').addEventListener('click', () => { runHistoryPage++; renderRunHistory(); });

function renderRunHistory() {
  const list = $('runHistoryList');
  if (!list) return;
  syncRunHistoryPane();
  const filtered = runHistoryFiltered();
  const count = $('runHistoryCount');
  if (count) count.textContent = runHistoryFilter
    ? '(' + filtered.length + '/' + runHistory.length + ')'
    : '(' + runHistory.length + ')';
  const totalPages = Math.max(1, Math.ceil(filtered.length / RUN_HISTORY_PER_PAGE));
  if (runHistoryPage > totalPages) runHistoryPage = totalPages;
  if (runHistoryPage < 1) runHistoryPage = 1;
  list.innerHTML = '';
  if (!filtered.length) {
    const emptyEl = document.createElement('div');
    emptyEl.className = 'muted';
    emptyEl.textContent = t('runHistoryEmpty');
    list.appendChild(emptyEl);
  } else {
    const start = (runHistoryPage - 1) * RUN_HISTORY_PER_PAGE;
    for (const entry of filtered.slice(start, start + RUN_HISTORY_PER_PAGE)) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'runHistoryItem' + (entry.id === selectedRunId ? ' active' : '');
      btn.setAttribute('aria-pressed', entry.id === selectedRunId ? 'true' : 'false');
      const idEl = document.createElement('span');
      idEl.className = 'runHistoryId';
      idEl.textContent = '#' + entry.id;
      const nameEl = document.createElement('span');
      nameEl.className = 'runHistoryName';
      nameEl.textContent = entry.name;
      nameEl.title = entry.name + ' · ' + entry.time;
      const metaEl = document.createElement('span');
      metaEl.className = 'runHistoryMeta';
      const outputs = (entry.images || []).length;
      const took = fmtDuration(entry.durationMs);
      metaEl.textContent = entry.time + (took ? ' · ' + took : '') + ' · '
        + (outputs ? t('runHistoryImages', { count: outputs }) : t('runHistoryNoOutputs'));
      const statusEl = document.createElement('span');
      statusEl.className = 'runHistoryStatus ' + (entry.status === 'succeeded' ? 'ok'
        : entry.status === 'failed' || entry.status === 'cancelled' ? 'err' : 'running');
      statusEl.textContent = entry.status === 'succeeded' ? t('runHistorySucceeded')
        : entry.status === 'cancelled' ? t('runHistoryCancelled')
        : entry.status === 'failed' ? t('runHistoryFailed') : t('runHistoryRunning');
      btn.append(idEl, nameEl, metaEl, statusEl);
      btn.addEventListener('click', () => selectRunHistory(entry.id));
      list.appendChild(btn);
    }
  }
  const pager = $('runHistoryPager');
  if (pager) {
    pager.classList.toggle('hidden', totalPages <= 1);
    const info = $('runHistoryPageInfo');
    if (info) info.textContent = t('runHistoryPageInfo', {
      page: runHistoryPage, totalPages, total: filtered.length,
    });
    const prev = $('runHistoryPrevPage');
    const next = $('runHistoryNextPage');
    if (prev) prev.disabled = runHistoryPage <= 1;
    if (next) next.disabled = runHistoryPage >= totalPages;
  }
}

function selectRunHistory(id) {
  const entry = runHistory.find(e => e.id === id);
  if (!entry) return;
  selectedRunId = id;
  closeResultLightbox();
  // フィルタ後に選択した run が別ページでも、そのページへ移動して選択を見せる。
  const idx = runHistoryFiltered().indexOf(entry);
  if (idx >= 0) runHistoryPage = Math.floor(idx / RUN_HISTORY_PER_PAGE) + 1;
  renderRunHistory();
  renderResultGallery(entry);
  renderLastOutput(entry);
  const detail = $('runHistorySelected');
  if (detail) {
    detail.textContent = (entry.statusText || '') + (entry.error ? '\n' + entry.error : '');
    detail.classList.toggle('logErr', !!entry.error);
  }
}

// 出力 1 件の要素 (動画 / 音声 / テキストリンク / 画像) を作る。
function makeOutputElement(img) {
  let el;
  if (img.kind === 'video') {
    el = document.createElement('video');
    el.src = img.url; el.controls = true; el.preload = 'metadata';
  } else if (img.kind === 'audio') {
    el = document.createElement('audio');
    el.src = img.url; el.controls = true;
  } else if (img.kind === 'text' || img.kind === 'file') {
    el = document.createElement('a');
    el.href = img.url; el.download = img.filename;
    el.textContent = '📄 ' + img.filename;
  } else {
    el = document.createElement('img');
    el.src = img.url; el.alt = img.filename;
    el.loading = 'lazy';
    el.addEventListener('error', () => el.classList.add('broken'));
  }
  el.title = img.filename;
  return el;
}

// 「出力先へ保存」ボタン (Last output とギャラリーで共有)。
function makeSaveButton(entry, img) {
  const saveBtn = document.createElement('button');
  saveBtn.type = 'button';
  saveBtn.className = 'resultSaveBtn secondary small';
  saveBtn.textContent = t('saveOutput');
  saveBtn.title = t('saveOutput');
  saveBtn.addEventListener('click', async () => {
    saveBtn.disabled = true;
    saveBtn.textContent = t('savingOutput');
    try {
      const resp = await fetch('/api/outputs/save', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          server: entry.server,
          filename: img.filename,
          subfolder: img.subfolder || '',
          type: img.type || 'output',
        }),
      });
      const data = await resp.json().catch(() => null);
      if (!resp.ok) throw new Error((data && data.error) || ('HTTP ' + resp.status));
      saveBtn.textContent = t('savedOutput');
      if (data.path) saveBtn.title = data.path;
    } catch (e) {
      saveBtn.textContent = t('saveOutput');
      saveBtn.disabled = false;
      logConsole(t('saveOutputFailed', { msg: e.message }), 'logErr');
    }
  });
  return saveBtn;
}

// issue #16 と同じ方針: 代表出力 (primaryNode → 先頭の画像/動画) を大きく表示する。
function representativeImageIndex(entry) {
  const imgs = (entry && entry.images) || [];
  if (!imgs.length) return -1;
  if (entry.primaryNode) {
    const i = imgs.findIndex(im => im.node === entry.primaryNode);
    if (i >= 0) return i;
  }
  const media = imgs.findIndex(im => !im.kind || im.kind === 'image' || im.kind === 'video');
  return media >= 0 ? media : 0;
}

function resetLastOutput() {
  const host = $('lastOutput');
  if (host) { host.className = 'muted'; host.textContent = t('noOutputYet'); }
  const gallery = $('gallery');
  if (gallery) gallery.innerHTML = '';
  resultLightboxEntry = null;
}

// issue #46: 選択した run の代表出力をペインいっぱいに表示 (generate の Last output 相当)。
function renderLastOutput(entry) {
  const host = $('lastOutput');
  if (!host) return;
  const imgs = (entry && entry.images) || [];
  if (!imgs.length) { resetLastOutput(); return; }
  host.className = '';
  host.innerHTML = '';
  resultLightboxEntry = entry;
  const repIdx = representativeImageIndex(entry);
  if (repIdx >= 0 && imgs[repIdx]) {
    const thumbs = document.createElement('div');
    thumbs.className = 'lastThumbs';
    const lbIdx = resultLightboxItems.findIndex(x => x.idx === repIdx);
    const el = makeOutputElement(imgs[repIdx]);
    if (lbIdx >= 0) {
      el.title = imgs[repIdx].filename + ' — click to enlarge';
      el.addEventListener('click', () => openResultLightbox(lbIdx));
    }
    thumbs.appendChild(el);
    host.appendChild(thumbs);
  }
  const meta = document.createElement('div');
  meta.className = 'lastMeta';
  meta.textContent = [entry.name, entry.time, fmtDuration(entry.durationMs),
    entry.promptId ? 'prompt ' + entry.promptId : ''].filter(Boolean).join(' · ');
  meta.title = meta.textContent;
  host.appendChild(meta);
  const row = document.createElement('div');
  row.className = 'lastOutputActions';
  if (repIdx >= 0 && imgs[repIdx]) row.appendChild(makeSaveButton(entry, imgs[repIdx]));
  if (imgs.length > 1) {
    const more = document.createElement('span');
    more.className = 'muted lastMoreLabel';
    more.textContent = t('runHistoryImages', { count: imgs.length });
    more.style.cursor = 'pointer';
    more.addEventListener('click', () => {
      const g = $('gallery');
      if (g) g.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    });
    row.appendChild(more);
  }
  host.appendChild(row);
}

function renderResultGallery(entry) {
  const gallery = $('gallery');
  if (!gallery) return;
  gallery.innerHTML = '';
  // 拡大表示できるのは画像 / 動画のみ (順序はギャラリーと同じ)
  resultLightboxItems = (entry.images || []).map((img, idx) => ({ img, idx }))
    .filter(x => x.img.kind === 'image' || x.img.kind === 'video' || !x.img.kind);
  const lbIndexFor = (origIdx) => resultLightboxItems.findIndex(x => x.idx === origIdx);
  (entry.images || []).forEach((img, origIdx) => {
    const el = makeOutputElement(img);
    const lbIdx = lbIndexFor(origIdx);
    if (lbIdx >= 0) {
      el.title = img.filename + ' — click to enlarge';
      el.addEventListener('click', () => openResultLightbox(lbIdx));
    }
    const item = document.createElement('div');
    item.className = 'resultItem';
    item.appendChild(el);
    item.appendChild(makeSaveButton(entry, img));
    gallery.prepend(item);
  });
}

// ---------- result detail / enlargement (issue #30) ----------
// zoom は transform (中央基準) + ドラッグ pan (issue #58)。画像は常に stage 中央に置かれ、
// カーソル位置を anchor に補正するので wheel zoom しても anchor がズレない。
const RESULT_ZOOM_MIN = 0.25;
const RESULT_ZOOM_MAX = 8;
function clampResultPan() {
  const stage = $('resultLightboxStage');
  const el = $('resultLightboxImg');
  if (!stage || !el) return;
  if (resultZoom === 1) { resultPanX = 0; resultPanY = 0; return; }
  const limX = Math.max(stage.clientWidth, el.offsetWidth * resultZoom) / 2;
  const limY = Math.max(stage.clientHeight, el.offsetHeight * resultZoom) / 2;
  resultPanX = Math.max(-limX, Math.min(limX, resultPanX));
  resultPanY = Math.max(-limY, Math.min(limY, resultPanY));
}
function applyResultZoom() {
  const stage = $('resultLightboxStage');
  const el = $('resultLightboxImg');
  // zoom 率は meta 行にも出す (generate lightbox と同じ表示)。
  const metaEl = $('resultLightboxMeta');
  if (metaEl) metaEl.textContent = resultLightboxMetaBase
    + (resultZoom !== 1 ? ' · ' + Math.round(resultZoom * 100) + '%' : '');
  if (!stage || !el || el.tagName !== 'IMG') return;
  clampResultPan();
  el.style.transform = resultZoom === 1 ? '' :
    'translate(' + resultPanX + 'px, ' + resultPanY + 'px) scale(' + resultZoom + ')';
  el.classList.toggle('zoomed', resultZoom !== 1);
  stage.classList.toggle('pannable', resultZoom > 1);
}
function setResultZoom(z, anchorX, anchorY) {
  const stage = $('resultLightboxStage');
  const next = Math.max(RESULT_ZOOM_MIN, Math.min(RESULT_ZOOM_MAX, z));
  const factor = resultZoom > 0 ? next / resultZoom : 1;
  if (stage && anchorX !== undefined && anchorY !== undefined) {
    const r = stage.getBoundingClientRect();
    const cx = anchorX - (r.left + r.width / 2);
    const cy = anchorY - (r.top + r.height / 2);
    resultPanX = cx - factor * (cx - resultPanX);
    resultPanY = cy - factor * (cy - resultPanY);
  } else {
    resultPanX *= factor;
    resultPanY *= factor;
  }
  resultZoom = next;
  if (resultZoom === 1) { resultPanX = 0; resultPanY = 0; }
  applyResultZoom();
}
function resetResultZoom() {
  resultZoom = 1;
  resultPanX = 0;
  resultPanY = 0;
  resultDragMoved = false;
  const stage = $('resultLightboxStage');
  if (stage) stage.classList.remove('pannable', 'dragging');
  const el = $('resultLightboxImg');
  if (el) { el.style.transform = ''; el.classList.remove('zoomed'); }
}
function closeResultLightbox() {
  const box = $('resultLightbox');
  if (box) box.classList.add('hidden');
  resetResultZoom();
}
function openResultLightbox(idx) {
  if (!resultLightboxItems.length) return;
  const box = $('resultLightbox');
  if (box) box.classList.remove('hidden');
  showResultLightbox(idx);
}
function showResultLightbox(idx) {
  const n = resultLightboxItems.length;
  if (!n) return;
  resultLightboxIdx = ((idx % n) + n) % n;
  const entry = resultLightboxItems[resultLightboxIdx];
  const img = entry.img;
  const el = $('resultLightboxImg');
  resetResultZoom();
  if (img.kind === 'video') {
    // 動画は拡大ビューでも再生できるよう video 要素に差し替える
    const video = document.createElement('video');
    video.id = 'resultLightboxImg';
    video.src = img.url; video.controls = true; video.autoplay = true;
    el.replaceWith(video);
  } else {
    if (el.tagName !== 'IMG') {
      const image = document.createElement('img');
      image.id = 'resultLightboxImg';
      image.alt = '';
      el.replaceWith(image);
    }
    const image = $('resultLightboxImg');
    image.draggable = false;
    image.src = img.url;
    image.alt = img.filename;
    image.classList.remove('zoomed');
    image.style.transform = '';
  }
  $('resultLightboxCaption').textContent = img.filename + '  (' + (resultLightboxIdx + 1) + '/' + n + ')';
  // meta 行: run 名・処理時間・prompt id (issue #44 相当を editor にも適用)。
  resultLightboxMetaBase = [resultLightboxEntry ? resultLightboxEntry.name : '',
    resultLightboxEntry ? fmtDuration(resultLightboxEntry.durationMs) : '',
    (resultLightboxEntry && resultLightboxEntry.promptId) ? 'prompt ' + resultLightboxEntry.promptId : '']
    .filter(Boolean).join(' · ');
  applyResultZoom();
  $('resultLbDownload').href = img.url;
  $('resultLbDownload').download = img.filename;
}
$('resultLbClose').addEventListener('click', closeResultLightbox);
// 端クリックでページ移動 (issue #44 相当)。stage のクリック閉じと干渉しないよう伝播を止める。
$('resultLbEdgePrev').addEventListener('click', (e) => { e.stopPropagation(); showResultLightbox(resultLightboxIdx - 1); });
$('resultLbEdgeNext').addEventListener('click', (e) => { e.stopPropagation(); showResultLightbox(resultLightboxIdx + 1); });
$('resultLightbox').addEventListener('click', (e) => {
  if (resultDragMoved) { resultDragMoved = false; return; }
  // 画像でない位置 (stage を含む) のクリックで閉じる (issue #58)。
  // stage は残り領域いっぱいに広がるので、画像の上下だけでなく全面が対象になる。
  if (e.target === $('resultLightbox') || e.target === $('resultLightboxStage')) closeResultLightbox();
});
// wheel zoom (カーソル anchor) とドラッグ pan は stage に委譲する
// (動画⇔画像で中身の要素が差し替わっても効くように)。
$('resultLightbox').addEventListener('wheel', (e) => {
  if ($('resultLightbox').classList.contains('hidden')) return;
  const el = $('resultLightboxImg');
  if (!el || el.tagName !== 'IMG') return;
  e.preventDefault();
  setResultZoom(resultZoom * (e.deltaY < 0 ? 1.2 : 1 / 1.2), e.clientX, e.clientY);
}, {passive: false});
let resultDrag = null;
$('resultLightboxStage').addEventListener('dragstart', (e) => e.preventDefault());
$('resultLightboxStage').addEventListener('pointerdown', (e) => {
  const el = $('resultLightboxImg');
  if (!el || el.tagName !== 'IMG' || resultZoom <= 1 || e.button !== 0) return;
  resultDrag = {id: e.pointerId, startX: e.clientX, startY: e.clientY, panX: resultPanX, panY: resultPanY};
  resultDragMoved = false;
  $('resultLightboxStage').setPointerCapture(e.pointerId);
  $('resultLightboxStage').classList.add('dragging');
});
$('resultLightboxStage').addEventListener('pointermove', (e) => {
  if (!resultDrag || e.pointerId !== resultDrag.id) return;
  const dx = e.clientX - resultDrag.startX;
  const dy = e.clientY - resultDrag.startY;
  if (Math.abs(dx) + Math.abs(dy) > 4) resultDragMoved = true;
  resultPanX = resultDrag.panX + dx;
  resultPanY = resultDrag.panY + dy;
  applyResultZoom();
});
function endResultDrag(e) {
  if (!resultDrag || (e && e.pointerId !== resultDrag.id)) return;
  resultDrag = null;
  $('resultLightboxStage').classList.remove('dragging');
}
$('resultLightboxStage').addEventListener('pointerup', endResultDrag);
$('resultLightboxStage').addEventListener('pointercancel', endResultDrag);
$('resultLbPrev').addEventListener('click', () => showResultLightbox(resultLightboxIdx - 1));
$('resultLbNext').addEventListener('click', () => showResultLightbox(resultLightboxIdx + 1));
$('resultLbDownload').addEventListener('click', (e) => {
  // 既定のダウンロード動作 (.download が効かない場合もあるため明示的にリンクを生成)
  const item = resultLightboxItems[resultLightboxIdx];
  if (!item) return;
  e.preventDefault();
  const a = document.createElement('a');
  a.href = item.img.url;
  a.download = item.img.filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
});
// 画像クリックで zoom トグル (要素が差し替わっても効くよう stage へ委譲)。
// ドラッグ後の click は pan として扱いトグルしない。
$('resultLightboxStage').addEventListener('click', (e) => {
  if (e.target !== $('resultLightboxImg') || resultDragMoved) return;
  const el = $('resultLightboxImg');
  if (!el || el.tagName !== 'IMG') return;
  e.stopPropagation();
  setResultZoom(resultZoom > 1 ? 1 : 2, e.clientX, e.clientY);
});
document.addEventListener('keydown', (e) => {
  if ($('resultLightbox').classList.contains('hidden')) return;
  if (e.key === 'Escape') { closeResultLightbox(); e.preventDefault(); }
  else if (e.key === 'ArrowLeft') { showResultLightbox(resultLightboxIdx - 1); e.preventDefault(); }
  else if (e.key === 'ArrowRight') { showResultLightbox(resultLightboxIdx + 1); e.preventDefault(); }
  else if (e.key === '+' || e.key === '=') { setResultZoom(resultZoom * 1.2); e.preventDefault(); }
  else if (e.key === '-') { setResultZoom(resultZoom / 1.2); e.preventDefault(); }
  else if (e.key === '0') { setResultZoom(1); e.preventDefault(); }
});

$('runHistoryClearBtn').addEventListener('click', () => {
  runHistory.length = 0;
  selectedRunId = null;
  runHistoryPage = 1;
  closeResultLightbox();
  resetLastOutput();
  const detail = $('runHistorySelected');
  if (detail) { detail.textContent = ''; detail.classList.remove('logErr'); }
  renderRunHistory();
});

// enqueue した時点のエディタ状態をスナップショットとして残す。
// 実行中にソースを書き換えても、積んだ順にその時点のソースが走る。
function captureRunRequest() {
  return {
    id: ++runSeq,
    name: currentFileName,
    time: new Date().toLocaleTimeString(),
    source: sourceEl.value,
    server: $('server').value.replace(/\/+$/, ''),
    project: projectFields(),
  };
}

function run() {
  const req = captureRunRequest();
  if (running) {
    runQueue.push(req);
    updateRunButton();
    renderRunQueue();
    logConsole(t('runQueued', { count: runQueue.length }));
    return;
  }
  runNext(req);
}

// キューを FIFO で 1 件ずつ捌く。1 件が終わってから次の実行を開始する。
async function runNext(req) {
  running = true;
  runningRunRequest = req;
  updateRunButton();
  renderRunQueue();
  try {
    await runOne(req);
  } finally {
    if (runningRunRequest === req) runningRunRequest = null;
    if (runQueue.length) {
      const next = runQueue.shift();
      updateRunButton();
      renderRunQueue();
      runNext(next);
    } else {
      running = false;
      updateRunButton();
      renderRunQueue();
    }
  }
}

async function runOne(req) {
  const server = req.server;
  const entry = {
    id: req.id, name: req.name, time: req.time, server,
    status: 'running', statusText: '', error: '',
    images: [], durationMs: null, promptId: null,
  };
  runHistory.unshift(entry);
  if (runHistory.length > RUN_HISTORY_MAX) runHistory.length = RUN_HISTORY_MAX;
  selectedRunId = entry.id;
  showTab('results');
  renderRunHistory();
  resetLastOutput();
  const selected = $('runHistorySelected');
  if (selected) { selected.textContent = ''; selected.classList.remove('logErr'); }
  if (!server) {
    setProgress(0, 'error: ComfyUI server URL is empty');
    entry.status = 'failed';
    entry.statusText = $('runStatus').textContent;
    entry.error = entry.statusText;
    renderRunHistory();
    selectRunHistory(entry.id);
    return;
  }
  setProgress(2, t('runCompiling'));
  entry.statusText = $('runStatus').textContent;
  try {
    // Run 前にも必ずコンパイルして Output / 診断を最新化する (失敗時は実行しない)。
    const compiled = await compile(false, req.source);
    if (!compiled) throw new Error(t('runCompileFailed'));
    showTab('results');
    logConsole('Run: prompt.json → ' + server + ' …');
    const { ok, data } = await postJson('/api/run', {
      source: req.source, server, timeoutSecs: 600, ...req.project,
    });
    if (data && data.diagnostics) renderDiags(data.diagnostics);
    if (!ok || !data || !data.jobId) {
      throw new Error((data && data.error) || ('run request failed: HTTP ' + (data ? '' : 'unknown')));
    }
    // 実行中リクエストへ jobId を登録し、キュー一覧からのキャンセルを可能にする (issue #64)。
    req.jobId = data.jobId;
    renderRunQueue();
    // compile 中にキャンセルされていた場合は、投入直後に取り消す。
    if (req.cancelRequested) {
      try { await fetch('/api/jobs/' + encodeURIComponent(data.jobId) + '/cancel', { method: 'POST' }); } catch (e) {}
    }
    setProgress(5, 'queued (job ' + data.jobId + ')');
    entry.statusText = $('runStatus').textContent;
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
        entry.statusText = $('runStatus').textContent;
        continue;
      }
      if (job.status === 'succeeded') {
        const took = fmtDuration(job.durationMs);
        setProgress(100, 'done' + (took ? ' in ' + took : '') + (job.promptId ? ' — prompt ' + job.promptId : ''));
        setBackendStatus('ok');
        logConsole('Run done' + (took ? ' in ' + took : '') + (job.promptId ? ' — prompt ' + job.promptId : ''), 'logOk');
        entry.status = 'succeeded';
        entry.durationMs = job.durationMs || null;
        entry.promptId = job.promptId || null;
        entry.server = job.server || server;
        entry.images = (job.images || []).map(img => ({ ...img }));
        if (!entry.images.length) $('runStatus').textContent += ' (no file outputs)';
        entry.statusText = $('runStatus').textContent;
        renderRunHistory();
        selectRunHistory(entry.id);
        break;
      }
      if (job.status === 'cancelled') {
        const took = fmtDuration(job.durationMs);
        setProgress(0, 'cancelled' + (took ? ' after ' + took : ''));
        logConsole(t('runRunningCancelled', { id: req.id }));
        entry.status = 'cancelled';
        entry.durationMs = job.durationMs || null;
        entry.statusText = $('runStatus').textContent;
        entry.error = '';
        renderRunHistory();
        selectRunHistory(entry.id);
        break;
      }
      // failed
      const took = fmtDuration(job.durationMs);
      setProgress(0, 'failed' + (took ? ' after ' + took : ''));
      logConsole('Run failed' + (took ? ' after ' + took : '') + ': ' + (job.error || 'execution failed'), 'logErr');
      $('runError').textContent = job.error || 'execution failed';
      if (job.entry) $('runError').textContent += '\n' + JSON.stringify(job.entry, null, 2);
      entry.status = 'failed';
      entry.durationMs = job.durationMs || null;
      entry.statusText = $('runStatus').textContent;
      entry.error = $('runError').textContent;
      renderRunHistory();
      selectRunHistory(entry.id);
      break;
    }
  } catch (e) {
    setProgress(0, 'error');
    logConsole('Run error: ' + e.message, 'logErr');
    $('runError').textContent = e.message;
    entry.status = 'failed';
    entry.statusText = $('runStatus').textContent;
    entry.error = e.message;
    renderRunHistory();
    selectRunHistory(entry.id);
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

async function loadLibrary() {
  try {
    const resp = await fetch('/api/library');
    const data = await resp.json();
    libNodes = data.nodes || [];
  } catch (e) {
    libNodes = [];
  }
  // 初期状態は全て折畳み。ユーザーが自分で掘っていく (検索時は自動展開)。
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

// ---------- Widget / primitive リファレンス (issue #15) ----------
// graph 引数に使える primitive 型・@ui ヒント種別・custom widget を
// node reference と同じ sidebar で一覧し、使用前から調べられるようにする。
const WIDGET_REFERENCE = [
  { group: 'primitive', name: 'int', sig: 'int / int<min..=max>',
    desc: '整数。絞り込み範囲付き int<64..=2048> は slider の min/max になる。step は @ui(<kind>, step = 8) で指定。' },
  { group: 'primitive', name: 'float', sig: 'float / float<0.0..=1.0>',
    desc: '浮動小数。範囲付きは slider、範囲なしは数値欄。step は @ui(<kind>, step = 0.1)。' },
  { group: 'primitive', name: 'seed', sig: 'seed = random | fixed(42)',
    desc: '乱数シード。既定は random、fixed(N) で固定値。Generate で 🎲 ボタンが付く。' },
  { group: 'primitive', name: 'str', sig: 'str / str<len>=1>',
    desc: '文字列 (複数行は textarea / commentable_textarea、ファイルは @ui(file))。' },
  { group: 'primitive', name: 'bool', sig: 'bool = true',
    desc: '真偽値 (checkbox / toggle)。bool-enum widget へは on/off 文字列に変換される。' },
  { group: 'primitive', name: 'color', sig: 'color = "#ff0000"',
    desc: '色 (hex / rgb / int 形式)。Generate でカラーピッカーになる。' },
  { group: 'primitive', name: 'list', sig: 'list<T> (T = str / float / color / DynamicEnum …)',
    desc: 'リスト。@ui(tags) / @ui(file_list) / @ui(color_chart) で専用エディタになる。' },
  { group: 'primitive', name: 'DynamicEnum', sig: 'DynamicEnum = "euler"',
    desc: '実行時に解決される選択肢 (checkpoint / sampler 等)。@ui(select / radio / file)。' },
  { group: 'primitive', name: 'Unchecked<T>', sig: 'Unchecked<T>',
    desc: '内側 T と同じ型として扱い、範囲・enum 検査だけをスキップする。' },
  { group: '@ui', name: 'checkbox / toggle', sig: '@ui(checkbox) | @ui(toggle)',
    desc: 'bool 用。toggle はスイッチ表示。' },
  { group: '@ui', name: 'slider', sig: '@ui(slider, step = 0.1)',
    desc: '両端範囲付き int / float 用のスライダー。範囲が無いと CCP0317。step は任意の正の数値リテラル。' },
  { group: '@ui', name: 'number', sig: '@ui(number, step = 8)',
    desc: 'int / float 用の数値入力欄 (範囲があっても slider にしない)。' },
  { group: '@ui', name: 'text / textarea', sig: '@ui(text) | @ui(textarea)',
    desc: 'str 用の1行 / 複数行入力。' },
  { group: '@ui', name: 'commentable_textarea', sig: '@ui(commentable_textarea)',
    desc: 'str 用。左の行番号など操作用 gutter をクリックして行ごとに有効 / 無効を切替えられ、無効行は実行時の値から除去される。複数行文字列も編集可能。' },
  { group: '@ui', name: 'color / color_chart', sig: '@ui(color) | @ui(color_chart)',
    desc: 'color / list<color> 用のカラーピッカー / 色見本リスト。' },
  { group: '@ui', name: 'select / radio', sig: '@ui(select) | @ui(radio)',
    desc: 'DynamicEnum 用のドロップダウン / セグメント化ラジオボタン。' },
  { group: '@ui', name: 'tags', sig: '@ui(tags)',
    desc: 'list<str> / list<DynamicEnum> 用のチップ入力 (追加・削除)。' },
  { group: '@ui', name: 'file / file_list', sig: '@ui(file, media = "image") | @ui(file_list, media = ...)',
    desc: 'DynamicEnum / str 用のファイル選択。media は image / audio / video / file (既定 file)。' },
  { group: '@ui', name: 'custom', sig: '@ui(custom, plugin = "<id>", ...)',
    desc: 'ユーザー定義ウィジェット (JS plugin)。plugin は [a-z0-9][a-z0-9_-]{0,63} の id、他の名前付き引数は定数 option として plugin へ渡る。' },
  { group: '@subgraph', name: '@subgraph', sig: '@subgraph pub graph g(...) -> T',
    desc: 'Run 完結形でない graph を ComfyUI の subgraph workflow としてビルドする。戻り値のノード出力が境界出力になる。' },
  { group: 'const', name: 'const', sig: 'const NAME: str = r#"..."#;',
    desc: 'ファイルスコープの不変定数 (初期化式はコンパイル時定数)。長いプロンプト等を宣言しておき、graph 引数の既定値に `prompt: str = NAME` と指定できる。' },
  { group: 'const', name: 'pub const', sig: 'pub const BASE_PROMPT: str = "...";',
    desc: '他ファイルから参照できる定数。`use my_libs.prompts as p;` のあと `p.BASE_PROMPT` として int / str 定数を import できる。' },
];

function renderWidgetReference(query) {
  const list = $('libList');
  const q = (query || '').toLowerCase();
  list.innerHTML = '';
  const intro = document.createElement('div');
  intro.className = 'libMore';
  intro.textContent = t('widgetRefIntro');
  list.appendChild(intro);
  let count = 0;
  for (const group of ['primitive', '@ui', '@subgraph', 'const']) {
    const items = WIDGET_REFERENCE.filter(w => w.group === group &&
      (!q || (w.name + ' ' + w.sig + ' ' + w.desc).toLowerCase().includes(q)));
    if (!items.length) continue;
    const head = document.createElement('div');
    head.className = 'libGroup';
    head.innerHTML = '<span class="chev">▾</span><span class="glabel"></span><span class="cnt"></span>';
    head.querySelector('.glabel').textContent = group;
    head.querySelector('.cnt').textContent = String(items.length);
    list.appendChild(head);
    for (const w of items) {
      const div = document.createElement('div');
      div.className = 'libItem' + (widgetRefSelected === w.name ? ' sel' : '');
      div.textContent = w.sig;
      div.title = w.sig;
      div.dataset.widgetRef = w.name;
      list.appendChild(div);
      count++;
    }
  }
  if (!count) {
    const div = document.createElement('div');
    div.className = 'libMore';
    div.textContent = 'no widget type matches “' + query + '”';
    list.appendChild(div);
  }
}

let widgetRefSelected = null;
function selectWidgetRef(name) {
  const w = WIDGET_REFERENCE.find(x => x.name === name);
  if (!w) return;
  widgetRefSelected = name;
  renderLib();
  $('libDetailTitle').textContent = w.name;
  const body = $('libDetailBody');
  body.innerHTML = '';
  const sig = document.createElement('div');
  sig.className = 'mono';
  sig.textContent = w.sig;
  body.appendChild(sig);
  const desc = document.createElement('p');
  desc.className = 'muted';
  desc.textContent = w.desc;
  body.appendChild(desc);
  const hint = document.createElement('div');
  hint.className = 'muted';
  hint.textContent = 'Double-click an entry to insert its syntax at the cursor.';
  body.appendChild(hint);
  setLibDetailOpen(true);
}

function renderLib() {
  document.querySelectorAll('.libModes button').forEach(b => {
    b.classList.toggle('active', b.dataset.libmode === libMode);
  });
  const query = $('libSearch').value || '';
  const search = $('libSearch');
  if (search) search.placeholder = libMode === 'widgets'
    ? 'Search widget types / @ui hints…'
    : 'Search nodes… (e.g. KSampler)';
  if (libMode === 'widgets') {
    renderWidgetReference(query);
    return;
  }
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
  if (!item) return;
  if (item.dataset.widgetRef) selectWidgetRef(item.dataset.widgetRef);
  else selectNode(item.dataset.name);
});
$('libList').addEventListener('dblclick', (e) => {
  const item = e.target.closest('.libItem');
  if (!item) return;
  if (item.dataset.widgetRef) {
    const w = WIDGET_REFERENCE.find(x => x.name === item.dataset.widgetRef);
    if (w) insertAtCursor(w.sig.split(' | ')[0]);
  } else {
    insertCall(item.dataset.name);
  }
});

document.querySelectorAll('.libModes button').forEach(b => {
  b.addEventListener('click', () => {
    libMode = b.dataset.libmode;
    try { localStorage.setItem('comfyc-lib-mode', libMode); } catch (err) {}
    libExpanded = new Set();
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
    // description は折りたたんで表示し、入力 widget 一覧と重複させない (issue #15)
    if (d.description) {
      const det = document.createElement('details');
      const sum = document.createElement('summary');
      sum.textContent = t('nodeDescription');
      const p = document.createElement('div');
      p.textContent = d.description;
      det.append(sum, p);
      detail.appendChild(det);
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
  openTab(s.file, s.source);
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
    // 件数で切り捨てない (n. 等の候補はポップアップをスクロールして辿れる)。
    compItems = data.items;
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
  // ビルド後に編集されたら主ボタンとタブを目立たせて再ビルドを促す
  refreshStaleForActive();
  renderTabs();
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
  $('editorWrap').classList.toggle('vim-normal', vimEnabled && vimMode === 'normal');
  updateVimCursor();
}
// Vim normal mode のブロックカーソル (ネイティブの I 型キャレットは CSS で隠す)。
// 位置は補完ポップアップと同じ実測方式 (行テキストの canvas 計測 - スクロール)。
function updateVimCursor() {
  const el = $('vimCursor');
  if (!el) return;
  const show = vimEnabled && vimMode === 'normal';
  el.classList.toggle('hidden', !show);
  if (!show) return;
  const pos = sourceEl.selectionStart || 0;
  const upto = sourceEl.value.slice(0, pos);
  const lineIdx = upto.split('\n').length - 1;
  const colText = upto.slice(upto.lastIndexOf('\n') + 1);
  const lineText = sourceEl.value.split('\n')[lineIdx] || '';
  const ch = lineText[colText.length] || ' ';
  const w = Math.max(8, measureTextWidth(ch));
  el.style.left = (8 + measureTextWidth(colText) - sourceEl.scrollLeft) + 'px';
  el.style.top = (8 + lineIdx * 19 - sourceEl.scrollTop) + 'px';
  el.style.width = w + 'px';
  el.style.height = '19px';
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
  openTab(f.name, await f.text());
});
$('downloadBtn').addEventListener('click', () => downloadText(currentFileName, sourceEl.value));
$('newTabBtn').addEventListener('click', newUntitledTab);

$('formatBtn').addEventListener('click', async () => {
  let ok = false, data = null;
  try {
    ({ ok, data } = await postJson('/api/format', { source: sourceEl.value }));
  } catch (e) {
    reportNetError(e);
    return;
  }
  if (data && data.diagnostics) renderDiags(data.diagnostics);
  if (ok && data && typeof data.source === 'string') {
    sourceEl.value = data.source;
    saveLocal();
    refreshStaleForActive();
    renderTabs();
    updateGutter();
    hlDiagRanges = [];
    scheduleHighlight();
    scheduleCheck();
  }
});
$('checkBtn').addEventListener('click', async () => { await check(); showTab('problems'); });
$('compileBtn').addEventListener('click', sendToGenerate);
$('runBtn').addEventListener('click', run);
$('server').addEventListener('change', () => { saveLocal(); pollBackend(); });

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
  const names = { prompt: 'prompt.json', workflow: 'workflow.json' };
  if (v) downloadText(names[currentOut] || 'output.json', JSON.stringify(v, null, 2) + '\n');
});

// Build (単独コマンド): prompt.json / workflow.json を生成して
// Artifacts に置くだけ。ComfyUI への実行も Generate への遷移も伴わない。
// 前回のビルドから変更がなければ再ビルドせず Artifacts を開く。
async function buildOnly() {
  const btn = $('buildBtn');
  btn.disabled = true;
  try {
    if (!outputStale && outputs.prompt && outputsTabId === activeTabId) {
      logConsole(t('skipRebuild'));
      currentOut = 'prompt';
      renderOutput();
      showTab('artifacts');
      return;
    }
    logConsole('Build: DSL → prompt.json / workflow.json …');
    const data = await compile(false);
    if (!data) {
      logConsole(t('buildFailed'), 'logErr');
      return;
    }
    currentOut = 'prompt';
    renderOutput();
    showTab('artifacts');
    const meta = (data.descriptor && data.descriptor.meta) || {};
    const name = meta.name || data.graphName || '';
    logConsole('Built artifacts: prompt.json / workflow.json (' + name + ')', 'logOk');
    if (meta.description) {
      logConsole('description: ' + meta.description.split('\n')[0] + ' …', '');
    }
  } finally {
    btn.disabled = false;
  }
}
$('buildBtn').addEventListener('click', buildOnly);

// Build & Open in Generate (primary action): 最新の `.chanpuru` ソースをサーバ側の
// handoff に預け、Generate ページ (別タブ) で開く。Generate 側で毎回 compile する。
async function sendToGenerate() {
  const server = $('server').value.replace(/\/+$/, '');
  const btn = $('compileBtn');
  btn.disabled = true;
  let data = null;
  if (!outputStale && outputs.prompt && outputsTabId === activeTabId) {
    logConsole(t('skipRebuildOpenGenerate'));
    data = { graphName: activeTab() ? activeTab().name : null };
  } else {
    logConsole('Compile: DSL → source handoff …');
    data = await compile(false);
  }
  if (!data) { btn.disabled = false; return; } // compile() が Problems を開いて理由を表示済み
  const meta = (data.descriptor && data.descriptor.meta) || {};
  const name = meta.name || data.graphName || '';
  const nParams = Array.isArray(data.descriptor && data.descriptor.params) ? data.descriptor.params.length : 0;
  logConsole('Source ready: ' + name + ' (params: ' + nParams + ')', 'logOk');
  if (meta.description) {
    // pub graph 直上の /// コメント (互換で // も可) が description になる。
    logConsole('description: ' + meta.description.split('\n')[0] + ' …', '');
  }
  try {
    const { ok, data: handoff } = await postJson('/api/generate/handoff', {
      source: sourceEl.value,
      graph: data.graphName || null,
      server,
      ...projectFields(),
    });
    if (!ok || !handoff || !handoff.url) {
      throw new Error((handoff && handoff.error) || ('handoff failed: HTTP ' + (ok ? '?' : 'error')));
    }
    logConsole(t('openingInGenerate'), 'logOk');
    window.open(handoff.url, '_blank');
  } catch (e) {
    showTab('artifacts');
    $('outView').textContent = 'failed to send source to Generate: ' + e.message;
    logConsole(t('sendToGenerateFailed', { msg: e.message }), 'logErr');
  } finally {
    btn.disabled = false;
  }
}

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
    logConsole(t('workflowCopiedClipboard'), 'logOk');
  } catch (err) {
    flashCopyButton(btn, false);
    logConsole(t('copyWorkflowFailed', { msg: err.message }), 'logErr');
  }
});
$('openComfyBtn').addEventListener('click', async () => {
  const msg = $('openComfyMsg');
  const server = $('server').value.replace(/\/+$/, '');
  if (!/^https?:\/\//.test(server)) {
    const m = t('invalidServerUrl', { url: server || '(empty)' });
    msg.textContent = m;
    logConsole(m, 'logErr');
    setSettingsOpen(true);
    return;
  }
  const wf = await ensureWorkflow();
  if (!wf) {
    msg.textContent = t('workflowBuildFailed');
    logConsole(t('workflowBuildFailed'), 'logErr');
    return;
  }
  try {
    await copyTextToClipboard(JSON.stringify(wf, null, 2));
  } catch (err) {
    msg.textContent = t('clipboardCopyFailed', { msg: err.message });
    return;
  }
  msg.textContent = '';
  setBackendStatus('ok');
  logConsole(t('workflowCopiedOpenComfy'), 'logOk');
  window.open(server + '/', '_blank');
});

$('syncBtn').addEventListener('click', async () => {
  const server = $('server').value.replace(/\/+$/, '');
  $('schemaInfo').textContent = 'schema: syncing from ' + server + '…';
  let ok = false, data = null;
  try {
    ({ ok, data } = await postJson('/api/nodes/sync', { server }));
  } catch (e) {
    setBackendStatus('bad');
    logConsole(t('schemaSyncFailed', { msg: e.message }), 'logErr');
    $('schemaInfo').textContent = 'schema: sync failed — ' + e.message;
    return;
  }
  if (ok && data && data.loaded) {
    setBackendStatus('ok');
    logConsole(t('schemaSynced', { classes: data.classes }), 'logOk');
    refreshSchemaInfo();
    check();
  } else {
    setBackendStatus('bad');
    logConsole(t('schemaSyncFailed', { msg: (data && data.error) || 'server unreachable' }), 'logErr');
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

// ---------- layout: sidebar views / settings / resizers ----------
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


// Settings (backend URL / project dir / schema live here, not in the toolbar)
function setSettingsOpen(open) {
  $('settingsModal').classList.toggle('hidden', !open);
  if (open) { loadDirs().catch(() => {}); $('server').focus(); }
}
$('settingsBtn').addEventListener('click', () => setSettingsOpen(true));
$('expSettingsLink').addEventListener('click', () => setSettingsOpen(true));
$('settingsClose').addEventListener('click', () => setSettingsOpen(false));
$('settingsDone').addEventListener('click', () => {
  Promise.all([
    saveComfyHeaders().catch(() => {}),
    saveDirs().catch(() => {}),
  ]).finally(() => setSettingsOpen(false));
});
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
  // パネル高さが変わると Results 内の出力 / 履歴の px 計算も変わるので反映する (issue #46)。
  applyRunHistoryRatio(runHistoryRatio, false);
}, 'comfyc-editor-panel-h');
function restoreLayoutSizes() {
  try {
    const w = localStorage.getItem('comfyc-editor-sidebar-w');
    if (w) document.documentElement.style.setProperty('--sidebar-w', w);
    const h = localStorage.getItem('comfyc-editor-panel-h');
    if (h) document.documentElement.style.setProperty('--panel-h', h);
  } catch (e) {}
}


// ---------- init ----------
applyUiLang();
const langSel = $('uiLangSelect');
if (langSel) langSel.addEventListener('change', () => applyUiLang(langSel.value));
applyHlEnabled();
setLibDetailOpen(libDetailOpen);
restoreLayoutSizes();
applySidebar();
try { setBottomPanelOpen(localStorage.getItem('comfyc-editor-panel') === 'open'); } catch (e) { setBottomPanelOpen(false); }
renderOutput();
startBackendPolling();
logConsole(t('editorGreeting'));
restoreLocal();
loadComfyPublicUrl();
$('projectDir').addEventListener('change', () => { saveLocal(); scheduleCheck(); });
// サーバ側の既定プロジェクトディレクトリ (--project-dir) を入力欄へ反映する
// (ローカル保存値がある場合はそちらを優先し、上書きしない)。
fetch('/api/project').then(r => r.json()).then(data => {
  if (data && data.projectDir && !$('projectDir').value) {
    $('projectDir').value = data.projectDir;
    scheduleCheck();
  }
}).catch(() => {});
restoreTabs();
sourceEl.value = activeTab() ? activeTab().buffer : SAMPLE;
if (activeTab()) currentFileName = activeTab().name;
updateFileLabels();
renderTabs();
updateGutter();
updateCursor();
refreshSchemaInfo();
loadSamples();
check();
