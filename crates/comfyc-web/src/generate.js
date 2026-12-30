let recipe = null; // descriptor (params + outputs + meta)
let currentSource = null; // handoff 由来の .chanpuru 本文
let currentGraph = null; // 選択中の graph 名
let currentProjectDir = null; // handoff 由来のプロジェクトディレクトリ
let currentLibraryId = null;
let currentRecipeLabel = '';
let libraryCache = [];
let recipesCache = [];
let recipeSearchQuery = '';
let currentEntryId = null;
let selectedSavedId = null;
let historyEntries = [];
let historyPage = 1;
let historyTotalPages = 1;
let historyTotal = 0;
let latestOutputEntry = null;
const HISTORY_PER_PAGE = 20;
let historyCompact = false;
try { historyCompact = localStorage.getItem('comfyc-generate-history-compact') === '1'; } catch (e) {}
let detailCache = {};
let flatImages = [];
let lightboxIdx = 0;
let lightboxZoom = 1;
let lightboxPanX = 0;
let lightboxPanY = 0;
let lightboxDragMoved = false;
let lightboxMetaBase = '';
let persistTimer = null;
let lastFileParamName = null;
let generating = false;
let batchRunning = false;
let batchStopRequested = false;
// 生成中に押された ▶ Generate / Ctrl+Enter を FIFO で溜める (issue #22)。
const genQueue = [];
let genSeq = 0;
// 実行中の 1 件もキュー一覧に出し、そこからキャンセルできるようにする (issue #64)。
let runningGenRequest = null;

// ---------- UI localization (default: English; Japanese optional) ----------
// Static text is keyed from the HTML via data-i18n / data-i18n-title /
// data-i18n-placeholder / data-i18n-aria; dynamic messages go through t().
// The choice persists in localStorage ('comfyc-ui-lang').
const COMFYC_I18N = {
  en: {
    sidebarToggleTitle: 'Toggle recipe sidebar', recipes: 'Recipes',
    comfyuiServerSettings: 'ComfyUI server settings', langSelectAria: 'Interface language',
    settings: 'Settings', closeSettings: 'Close settings', backendComfyui: 'Backend — ComfyUI',
    comfyuiServerUrl: 'ComfyUI URL (browser)', uploadedImage: 'Uploaded image',
    publicUrlHint: 'The address the browser uses (e.g. http://localhost:8188). Set it with COMFYUI_PUBLIC_URL. Backend API calls always use COMFYUI_INTERNAL_URL and never this address.',
    persistUploadHint: 'Persist to the ComfyUI input folder', comfyuiHeaders: 'ComfyUI request headers',
    headersHint: 'Custom headers added to ComfyUI requests (run, upload, history, …), one per line as `Name: value`. Saving persists them to the server settings (config.json) and applies them immediately.',
    persistUploadLongHint: 'By default, uploaded images go to a temporary area (temp) and are deleted on the next ComfyUI startup. Check the box to persist them in the input folder.',
    connectionHint: 'The connection state is shown in the top bar. Changing the URL re-checks the connection.',
    directoriesSection: 'Directories (fixed locations)',
    userDirectory: 'User directory', dataDirectory: 'Data (generate store)', projectsDirectory: 'Projects (.chanpuru)',
    recipesDirectory: 'Recipes', libraryDirectory: 'Library (.chanpuru modules)', inputsDirectory: 'Input assets', outputsDirectory: 'Outputs (run results)',
    openDir: 'Open', openDirTitle: 'Open this directory on the server host',
    dirsHint: 'Fixed locations under the OS-standard user directory by default. Library / Recipes / Inputs / Outputs can be moved: type a new path here (applies on Done), or set COMFYC_*_DIR env vars / config.json keys. Empty resets to the default.',
    saveToOutputs: 'Save to outputs', savedToOutputs: 'Saved to outputs: {path}', saveOutputFailed: 'Save failed: {msg}',
    inputAssets: 'Input assets', useAsset: 'Use asset', noInputAssets: 'No input assets yet — put frequently used images in the inputs directory (Settings → Open)',
    done: 'Done', recipeSummaryTitle: 'Select, save, and load recipes (click to expand/collapse)',
    bannerNote: 'Pick a .chanpuru recipe in the sidebar, or hand one off from the Editor.',
    openChanpuruSource: 'Open .chanpuru source', sourceFile: 'Choose a .chanpuru file',
    sourceGraphOptional: 'Graph name (optional)', sourceProjectDirOptional: 'Project directory (for imports, optional)',
    sourceText: 'Paste or edit .chanpuru', sourcePlaceholder: 'use comfy.nodes as n; …',
    loadChanpuru: 'Load source into Generate', seedMode: 'Seed mode',
    dropImageRecipeHint: 'Drop an image here (or on the top bar) to load the recipe embedded in its metadata',
    dropImageRecipeLoaded: 'recipe loaded from image metadata ({name})',
    dropImageRecipeNone: 'error: no .chanpuru source found in the dropped image metadata',
    dropImageRecipeFailed: 'error loading recipe from dropped image: {msg}',
    seedModeRandom: 'Random each run', seedModeFixed: 'Fixed', seedModeIncrement: 'Increment each run',
    rollFixedSeed: 'Roll a value and switch this seed to Fixed',
    saveAs: 'Save as', presetNamePlaceholder: '(preset name)', saveToLibrary: 'Save preset',
    recipeLibrary: 'Presets', foldSidebar: 'Fold sidebar',
    recipeSearchPlaceholder: 'Search recipes… (name / folder)', loadingRecipes: 'Loading recipes…',
    presets: 'Presets', deleteSelected: 'Delete selected',
    parameters: 'Parameters', generateBtn: '▶ Generate', resetToDefaults: 'Reset to defaults',
    genRunning: 'Generating…', genEnqueueCount: 'Enqueue ({count})',
    genEnqueueTitle: 'Generation is in progress — click to enqueue another run (FIFO). Ctrl+Enter also enqueues.',
    genQueued: 'Generation enqueued ({count} waiting) — starts when the current run finishes (FIFO).',
    genQueueTitle: 'Generations (running + queued)',
    genQueueToggle: 'Queue', genQueueToggleTitle: 'Show / hide queued generations (opens without shifting the form)',
    genQueueItem: '#{id} — {name} · {time}',
    genQueueCancel: '✕ Cancel',
    genQueueCancelTitle: 'Cancel queued generation #{id}',
    genQueueCancelled: 'Queued generation #{id} cancelled',
    genRunningItem: '#{id} — {name} · {time} (running)',
    genRunningCancelTitle: 'Cancel running generation #{id} (interrupts it on ComfyUI; queued runs still start afterwards)',
    genRunningCancelling: 'Cancelling running generation #{id}…',
    genRunningCancelled: 'Running generation #{id} cancelled',
    genDiagnostics: 'Diagnostics', genDiagnosticsLog: 'Log', genDiagnosticsClear: 'Clear', genDiagnosticsAria: 'Diagnostics log',
    generateMode: 'Generate', navEditor: 'Editor', navEditorTitle: 'Open ComfyChanpuru Editor',
    outputControls: 'Output pane controls',
    outputCycleTitle: 'Output pane: click to cycle open (dock) → maximize → close',
    outputCycleTitleDock: 'Output pane is docked — click to maximize',
    outputCycleTitleMax: 'Output pane is maximized — click to close',
    outputCycleTitleCollapsed: 'Output pane is closed — click to open (dock)',
    genQueueDetailTitle: 'Queued generation detail',
    genQueueDetailOpen: 'Open detail for queued generation #{id} (values snapshot)',
    historyToggleTitle: 'Show / hide generation history',
    topGenerateTitle: 'Generate (Ctrl+Enter)', recipeInfoSummary: 'Recipe info',
    commentGutterLabel: 'Line toggle gutter (click a line to enable / disable it)',
    commentLineActive: 'Active — click to disable (removed from the generated value)',
    commentLineInactive: 'Inactive — click to enable (kept in the generated value)',
    commentLineToggle: 'Toggle line active / inactive',
    commentLineHint: 'Click a line number on the left to toggle that line, like a breakpoint. Inactive lines are removed when generating; every line stays editable.',
    commentWrapLabel: 'Word wrap',
    generationProgress: 'generation progress', noRecipeForm: 'No recipe loaded yet — the parameter form will appear here.',
    batchSummary: 'Batch / sweep / auto-generate', mode: 'Mode',
    batchOptRepeat: 'Repeat (same inputs, new seeds)', batchOptSweepNumeric: 'Sweep one numeric parameter',
    batchOptSweepEnum: 'Sweep enum options', batchOptSweepList: 'Sweep string/file values (one per line)',
    batchOptSweepBool: 'Sweep bool on/off', batchOptAuto: 'Auto-generate (until Stop)',
    count: 'Count', varySeed: 'Vary seed each run', parameter: 'Parameter', values: 'Values',
    valuesList: 'comma-separated list', valuesRange: 'range (from … to, in N steps)',
    valuesComma: 'Values (comma separated)', from: 'From', to: 'To', steps: 'Steps',
    useParamRange: 'Use parameter range', oneRunPerOption: 'One run per option.',
    valuesPerLine: 'Values (one per line)',
    sweepBoolNote: 'Runs ON, then OFF. Every run recompiles with the current values, so a bool used in `if` re-shapes the graph too.',
    intervalLabel: 'Interval (seconds, 0 = back-to-back)', maxRunsLabel: 'Max runs (safety cap)',
    stopOnError: 'Stop on error', runBatchBtn: '▶ Run batch', stopAfterCurrentBtn: '■ Stop after current',
    batchHelpIntroA: 'Batch runs the normal generation path (the same as ▶ Generate) one run at a time, in order. Runs are not parallel: the next run starts only after the previous one finishes. Each run adds one History entry tagged with the batch (e.g. ',
    batchHelpIntroB: '). Pressing "■ Stop after current" stops the batch as soon as the running generation finishes.',
    batchHelpRepeat: ' — repeats with the same inputs Count times. With "Vary seed each run" ON, each run gets a fresh seed (when the recipe has a seed param); with it OFF, every run uses exactly the same inputs, seed included.',
    batchHelpSweepNumeric: ' — replaces only the selected numeric param and runs once per value. Values can be listed explicitly (comma-separated) or taken from a From→To range divided into Steps.',
    batchHelpSweepEnum: ' — runs once per option of the selected enum param (handy for comparing checkpoints, etc.).',
    batchHelpSweepList: ' — replaces the selected string/file param with each listed value (one per line) and runs once per value (e.g. enumerating image file names).',
    batchHelpSweepBool: ' — runs the selected bool param once with ON and once with OFF. Every run recompiles with the current values, so a bool used in `if` re-shapes the graph too.',
    batchHelpAuto: ' — keeps generating with the current inputs until you press "Stop after current". Interval is the gap in seconds between a finished run and the next (0 = back-to-back); Max runs is the runaway safety cap. With "Stop on error" ON, the batch stops automatically on error.',
    batchHelpOutro: 'All other params (images, strings, seed, bool params, …) use the current form values for every run in the batch (bool params also keep their current ON/OFF for all runs except in Sweep bool). History holds at most 100 entries and drops the oldest, so an N-run batch uses N slots.',
    presetsLabel: 'Presets (per recipe)', noPreset: '— no preset —', presetName: 'Preset name',
    presetNamePlaceholder: 'portrait preset…', savePreset: 'Save preset', delete: 'Delete',
    copyValues: 'Copy values', pasteValues: 'Paste values', previewSummary: 'Preview the patched prompt',
    showPreview: 'Show / refresh preview', resizePanes: 'Resize input/output panes',
    resizePanesTitle: 'Drag to resize panes (double-click to reset)',
    lastOutput: 'Last output', history: 'History',
    noOutputYet: 'No output yet — generated images will appear here (they also land in History).',
    close: 'Close', filterHistory: 'Filter history',
    historyCompact: 'Compact', historyCompactOn: 'Compact: on', historyCompactOff: 'Compact: off',
    moreOutputs: 'more outputs',
    historySearchPlaceholder: 'recipe name / values / filename…', refresh: 'Refresh', clearAll: 'Clear all',
    generationDetail: 'Generation detail', closeEsc: 'Close (Esc)', inputs: 'Inputs',
    chooseParam: 'choose target parameter', sendToWhichParam: 'Send to which parameter?', cancel: 'Cancel',
    imageViewer: 'image viewer', prev: '← Prev',
    download: 'Download', next: 'Next →',
    lbEdgePrev: 'Previous output', lbEdgeNext: 'Next output',
    historyPrevPage: '← Prev page', historyNextPage: 'Next page →',
    historyPageInfo: 'Page {page} / {totalPages} ({total} entries)',
    resizeOutputHistory: 'Resize output / history panes',
    resizeOutputHistoryTitle: 'Drag to resize output / history panes (double-click to reset)',
    colorPickerNoOpenPicker: 'The color-picker plugin does not provide openPicker — edit the color as text',
    colorPickerMissing: 'The color-picker plugin is missing (check widgets/color-picker.js in the plugin directory) — edit the color as text',
    resetConfirm: 'Reset to recipe defaults?\nYour current input values and any values saved for this recipe will be discarded.',
    batchModeHelpRepeat: 'Repeat: generates Count times with the same inputs. With "Vary seed" ON, the seed changes each run (when the recipe has a seed param). Each result is kept separately in History with a batch tag.',
    batchModeHelpSweepNumeric: 'Sweep numeric: picks one numeric param and generates with each listed value (or a value from an evenly divided range) substituted in turn. All other inputs stay as in the form.',
    batchModeHelpSweepEnum: 'Sweep enum: generates once per option of the selected enum param, top to bottom. Handy for comparing checkpoints or sampler_name values.',
    batchModeHelpSweepList: 'Sweep string/file: substitutes the listed values (one per line) into the selected string/file param and generates once per value.',
    batchModeHelpSweepBool: 'Sweep bool: generates twice with the selected bool param, ON then OFF. Each run recompiles with the given values (compile-per-run).',
    batchModeHelpAuto: 'Auto-generate: keeps generating with the current inputs (a fresh seed each run) until Stop is pressed. Interval is the gap in seconds between runs; Max runs is the safety cap.',
  },
  ja: {
    sidebarToggleTitle: 'レシピサイドバーの開閉', recipes: 'レシピ',
    comfyuiServerSettings: 'ComfyUI サーバーの設定', langSelectAria: 'UI 言語',
    settings: '設定', closeSettings: '設定を閉じる', backendComfyui: 'バックエンド — ComfyUI',
    comfyuiServerUrl: 'ComfyUI URL (ブラウザ用)', uploadedImage: 'アップロード画像',
    publicUrlHint: 'ブラウザから見えるアドレス (例: http://localhost:8188)。COMFYUI_PUBLIC_URL で設定します。バックエンドの API 呼び出しは常に COMFYUI_INTERNAL_URL を使い、このアドレスは使いません。',
    persistUploadHint: 'ComfyUI の input フォルダに永続化する', comfyuiHeaders: 'ComfyUI リクエストヘッダー',
    headersHint: 'ComfyUI へのリクエスト (実行・upload・履歴取得など) に付加するカスタムヘッダを1行1件 (`名前: 値`) で書きます。保存するとサーバ設定 (config.json) に永続化され即時適用されます。',
    persistUploadLongHint: '既定ではアップロード画像は一時領域 (temp) に置かれ、次回 ComfyUI 起動時に消去されます。チェックすると input フォルダへ永続保存されます。',
    connectionHint: '接続状態はトップバーに表示されます。URL を変更すると再接続確認します。',
    directoriesSection: 'ディレクトリ (固定の保存場所)',
    userDirectory: 'ユーザー directory', dataDirectory: 'データ (生成ストア)', projectsDirectory: 'プロジェクト (.chanpuru)',
    recipesDirectory: 'レシピ', libraryDirectory: 'ライブラリ (.chanpuru モジュール)', inputsDirectory: '入力アセット', outputsDirectory: '出力 (run 結果)',
    openDir: '開く', openDirTitle: 'サーバーホスト上でこのディレクトリを開きます',
    dirsHint: '既定では OS 標準のユーザー directory 配下に固定されます。ライブラリ / レシピ / 入力アセット / 出力はここに新しいパスを書いて移動できます (Done で適用)。環境変数 COMFYC_*_DIR や config.json でも指定でき、空欄で既定に戻ります。',
    saveToOutputs: '出力先へ保存', savedToOutputs: '出力先へ保存しました: {path}', saveOutputFailed: '保存に失敗しました: {msg}',
    inputAssets: '入力アセット', useAsset: 'アセットを使う', noInputAssets: '入力アセットはまだありません — よく使う画像を inputs ディレクトリへ置いてください (Settings → Open)',
    done: '閉じる', recipeSummaryTitle: 'Recipe の選択・保存・読み込み (クリックで開閉)',
    bannerNote: 'サイドバーで .chanpuru レシピを選ぶか、Editor から引き継いでください。',
    openChanpuruSource: '.chanpuru ソースを開く', sourceFile: '.chanpuru ファイルを選択',
    sourceGraphOptional: 'graph 名 (省略可)', sourceProjectDirOptional: 'Project directory (import 用、任意)',
    sourceText: '.chanpuru を貼り付け・編集', sourcePlaceholder: 'use comfy.nodes as n; …',
    loadChanpuru: 'ソースを Generate に読み込む', seedMode: 'Seed モード',
    dropImageRecipeHint: '画像をここ (または上部バー) にドロップすると、metadata に埋め込まれた recipe を読み込みます',
    dropImageRecipeLoaded: '画像の metadata から recipe を読み込みました ({name})',
    dropImageRecipeNone: 'error: ドロップした画像の metadata に .chanpuru ソースが見つかりません',
    dropImageRecipeFailed: 'ドロップした画像からの recipe 読み込みに失敗しました: {msg}',
    seedModeRandom: '毎回ランダム', seedModeFixed: '固定', seedModeIncrement: '毎回 increment',
    rollFixedSeed: '値を振り、seed モードを固定にする',
    saveAs: '名前を付けて保存', presetNamePlaceholder: '(プリセット名)', saveToLibrary: 'プリセットを保存',
    recipeLibrary: 'プリセット', foldSidebar: 'サイドバーを折りたたむ',
    recipeSearchPlaceholder: 'レシピを検索… (名前 / フォルダ)', loadingRecipes: 'レシピ読み込み中…',
    presets: 'プリセット', deleteSelected: '選択項目を削除',
    parameters: 'パラメータ', generateBtn: '▶ 生成', resetToDefaults: '既定値に戻す',
    genRunning: '生成中…', genEnqueueCount: 'キューに追加 ({count})',
    genEnqueueTitle: '生成中です — 押すと別の生成をキューに追加します (FIFO)。Ctrl+Enter でも追加できます。',
    genQueued: '生成をキューに追加しました (待ち {count} 件) — 現在の生成が終わると順に実行されます (FIFO)。',
    genQueueTitle: '生成・待ちキュー',
    genQueueToggle: '待ちキュー', genQueueToggleTitle: '生成待ちキューを開く / 閉じる (フォームはズレません)',
    genQueueItem: '#{id} — {name} · {time}',
    genQueueCancel: '✕ キャンセル',
    genQueueCancelTitle: '生成待ち #{id} をキャンセル',
    genQueueCancelled: '生成待ち #{id} をキャンセルしました',
    genRunningItem: '#{id} — {name} · {time} (実行中)',
    genRunningCancelTitle: '実行中の生成 #{id} をキャンセル (ComfyUI 上で中断します。待ちキューはその後も実行されます)',
    genRunningCancelling: '実行中の生成 #{id} をキャンセルしています…',
    genRunningCancelled: '実行中の生成 #{id} をキャンセルしました',
    genDiagnostics: '診断 / ログ', genDiagnosticsLog: 'ログ', genDiagnosticsClear: 'クリア', genDiagnosticsAria: '診断ログ',
    generateMode: 'Generate', navEditor: 'Editor', navEditorTitle: 'ComfyChanpuru Editor を開く',
    outputControls: '出力ペイン操作',
    outputCycleTitle: '出力ペイン: 開く (ドック) → 最大化 → 閉じる を順に切替',
    outputCycleTitleDock: '出力ペインはドック表示中 — クリックで最大化',
    outputCycleTitleMax: '出力ペインは最大化中 — クリックで閉じる',
    outputCycleTitleCollapsed: '出力ペインは閉じています — クリックで開く (ドック)',
    genQueueDetailTitle: '生成待ちの詳細',
    genQueueDetailOpen: '生成待ち #{id} の詳細を開く (積んだ時点の入力値)',
    historyToggleTitle: '生成履歴の表示 / 非表示',
    topGenerateTitle: '生成 (Ctrl+Enter)', recipeInfoSummary: 'レシピ情報',
    commentGutterLabel: '行の有効 / 無効を切替える gutter (行をクリック)',
    commentLineActive: '有効 — クリックで無効化 (生成時の値から除去)',
    commentLineInactive: '無効 — クリックで有効化 (生成時の値に含める)',
    commentLineToggle: '行の有効 / 無効を切替',
    commentLineHint: '左の行番号をクリックするとブレークポイントのように行を有効 / 無効に切替えます。無効行は生成時の値から除去され、テキストは全行編集できます。',
    commentWrapLabel: '折り返して表示',
    generationProgress: '生成の進捗', noRecipeForm: 'レシピがまだ読み込まれていません — パラメータフォームはここに表示されます。',
    batchSummary: 'バッチ / スイープ / 自動生成', mode: 'モード',
    batchOptRepeat: '繰り返し (同じ入力・新しい seed)', batchOptSweepNumeric: '数値パラメータ1つをスイープ',
    batchOptSweepEnum: '列挙型の選択肢をスイープ', batchOptSweepList: '文字列/ファイル値をスイープ (1行1値)',
    batchOptSweepBool: 'bool の ON/OFF をスイープ', batchOptAuto: '自動生成 (Stop まで)',
    count: '回数', varySeed: '毎回 seed を変える', parameter: 'パラメータ', values: '値',
    valuesList: 'カンマ区切りリスト', valuesRange: '範囲 (From … To、N 等分)',
    valuesComma: '値 (カンマ区切り)', from: 'From', to: 'To', steps: '等分数 (Steps)',
    useParamRange: 'パラメータの範囲を使う', oneRunPerOption: '選択肢ごとに1回ずつ実行します。',
    valuesPerLine: '値 (1行1値)',
    sweepBoolNote: 'ON で1回、OFF で1回実行します。毎回現在の値で再 compile するため、`if` に使う bool はグラフの形も変えます。',
    intervalLabel: 'Interval (秒、0 = 連続)', maxRunsLabel: 'Max runs (安全上限)',
    stopOnError: 'エラーで停止', runBatchBtn: '▶ バッチ実行', stopAfterCurrentBtn: '■ 現在の1回で停止',
    batchHelpIntroA: 'Batch は通常の生成 (▶ Generate と同じ経路) を1回ずつ順番に繰り返すものです。並列実行はせず、1回が終わってから次が始まります。各回は History に1件ずつ入り、batch タグ (例: ',
    batchHelpIntroB: ') が付きます。「■ Stop after current」を押すと、実行中の1回が終わった時点で止まります。',
    batchHelpRepeat: ' — 同じ入力のまま Count 回繰り返します。「Vary seed each run」が ON なら毎回新しい seed になり (seed param がある場合)、OFF なら seed も含め同じ入力のままです。',
    batchHelpSweepNumeric: ' — 選んだ数値 param だけを差し替えて1値ずつ実行します。値の列挙 (カンマ区切り) か、From→To を Steps 等分した範囲から選べます。',
    batchHelpSweepEnum: ' — 選んだ enum param の選択肢を1つずつ実行します (checkpoint の比較などに)。',
    batchHelpSweepList: ' — 選んだ文字列・ファイル系 param を、1行1値ずつ差し替えて実行します (画像ファイル名の列挙など)。',
    batchHelpSweepBool: ' — 選んだ bool param を ON で1回、OFF で1回実行します。毎回現在の値で再 compile するため、`if` に使う bool はグラフの形も変えます。',
    batchHelpAuto: ' — 「Stop after current」を押すまで現在の入力で繰り返し生成します。Interval は1回の完了から次まで空ける秒数 (0 = 連続)、Max runs は暴走防止の上限です。「Stop on error」が ON ならエラー時に自動で止まります。',
    batchHelpOutro: '他の param (画像・文字列・seed・bool など) はバッチ中も現在のフォームの値を全回共通で使います (bool も Sweep bool 以外では現在の ON/OFF が全回共通です)。History は最大100件で古いものから間引かれるため、N回のバッチは N枠を使います。',
    presetsLabel: 'プリセット (レシピごと)', noPreset: '— プリセットなし —', presetName: 'プリセット名',
    presetNamePlaceholder: 'ポートレートプリセット…', savePreset: 'プリセットを保存', delete: '削除',
    copyValues: '値をコピー', pasteValues: '値を貼り付け', previewSummary: '変更後の prompt をプレビュー',
    showPreview: 'プレビューを表示 / 更新', resizePanes: '入力/出力ペインのリサイズ',
    resizePanesTitle: 'ドラッグでペインをリサイズ (ダブルクリックでリセット)',
    lastOutput: '最後の出力', history: '履歴',
    noOutputYet: 'まだ出力がありません — 生成した画像はここに表示されます (History にも残ります)。',
    close: '閉じる', filterHistory: '履歴を絞り込む',
    historyCompact: 'コンパクト', historyCompactOn: 'コンパクト: ON', historyCompactOff: 'コンパクト: OFF',
    moreOutputs: '他の出力',
    historySearchPlaceholder: 'レシピ名 / 値 / ファイル名…', refresh: '再読み込み', clearAll: 'すべて消去',
    generationDetail: '生成の詳細', closeEsc: '閉じる (Esc)', inputs: '入力',
    chooseParam: '投入先パラメータの選択', sendToWhichParam: 'どのパラメータに送りますか？', cancel: 'キャンセル',
    imageViewer: '画像ビューアー', prev: '← 前へ',
    download: 'ダウンロード', next: '次へ →',
    lbEdgePrev: '前の出力', lbEdgeNext: '次の出力',
    historyPrevPage: '← 前のページ', historyNextPage: '次のページ →',
    historyPageInfo: 'ページ {page} / {totalPages} ({total} 件)',
    resizeOutputHistory: '出力 / 履歴ペインのリサイズ',
    resizeOutputHistoryTitle: 'ドラッグで出力 / 履歴の比率を変更 (ダブルクリックでリセット)',
    colorPickerNoOpenPicker: 'color-picker プラグインが openPicker を提供していません — テキストで色を編集してください',
    colorPickerMissing: 'color-picker プラグインがありません (plugin directory の widgets/color-picker.js を確認してください) — テキストで色を編集してください',
    resetConfirm: 'Reset to recipe defaults?\n現在の入力値と、このレシピ向けに保存済みの値は破棄されます。',
    batchModeHelpRepeat: 'Repeat: 同じ入力で Count 回生成します。「Vary seed」を ON にすると毎回 seed が変わります (seed param がある場合)。結果は History に batch タグ付きで1回ずつ残ります。',
    batchModeHelpSweepNumeric: 'Sweep numeric: 数値 param を1つ選び、列挙した値 (または範囲を等分した値) へ順に差し替えて生成します。他の入力はフォームのままです。',
    batchModeHelpSweepEnum: 'Sweep enum: enum param の選択肢を上から順に1つずつ生成します。checkpoint や sampler_name の比較にどうぞ。',
    batchModeHelpSweepList: 'Sweep string/file: 文字列・ファイル系 param を「1行1値」で列挙した値へ順に差し替えて生成します。',
    batchModeHelpSweepBool: 'Sweep bool: bool param を ON → OFF の順に2回生成します。毎回現在の値で再 compile します (compile-per-run)。',
    batchModeHelpAuto: 'Auto-generate: Stop を押すまで、現在の入力 (seed は毎回新しい値) で生成し続けます。Interval は合間の待ち秒数、Max runs は安全上限です。',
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
  const compactBtn = document.getElementById('historyCompactBtn');
  if (compactBtn) {
    const label = historyCompact ? 'historyCompactOn' : 'historyCompactOff';
    compactBtn.textContent = compactBtn.title = t(label);
  }
  const sel = document.getElementById('uiLangSelect');
  if (sel) sel.value = uiLang;
  try { if (typeof updateBatchModeHelp === 'function') updateBatchModeHelp(); } catch (e) {}
  try { if (typeof updateGenerateButton === 'function') updateGenerateButton(); } catch (e) {}
  try { if (typeof renderGenQueue === 'function') renderGenQueue(); } catch (e) {}
}

function randomSeedValue() {
  try {
    const buf = new Uint32Array(2);
    crypto.getRandomValues(buf);
    return Number(((BigInt(buf[0]) << 32n) | BigInt(buf[1])) % (2n ** 48n));
  } catch (e) {
    return Math.floor(Math.random() * 2 ** 48);
  }
}
const SEED_MODULUS = 2 ** 48;
function nextSeedValue(value) {
  const n = Number.isSafeInteger(value) ? value : 0;
  return (n + 1) % SEED_MODULUS;
}
function paramByName(name) {
  return ((recipe && recipe.params) || []).find(p => p.name === name) || null;
}
function paramTypeOf(p) { return (p && p.type) || {}; }
// ---------- ユーザー定義ウィジェット (docs/en/agent/design/10-custom-widgets.md) ----------
// plugin は sidecar JS (`widgets/<id>.js`) が本ページ読み込み時に
// ComfycWidgets.register(id, mount) で登録する。本ページは script を遅延読み込みし、
// mount(el, ctx) の戻り値 { setValue, destroy } を実例ごとに保持する。
// 値は宣言型の recipe レベルの値そのもの (§3.1) で、取り込み前に kind で検証する。
function validWidgetPluginId(id) {
  return typeof id === 'string' && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(id);
}
window.ComfycWidgets = window.ComfycWidgets || {
  _entries: new Map(),
  // mount 関数そのもの、または { mount, ...extras } のエントリオブジェクト
  // (例: color-picker は openPicker を追加で持つ) を登録できる。
  register(id, mountOrEntry) {
    if (!validWidgetPluginId(id)) {
      console.warn('[comfyc-widget] invalid widget id (ignored): ' + id);
      return;
    }
    const entry = typeof mountOrEntry === 'function'
      ? { mount: mountOrEntry }
      : mountOrEntry;
    if (!entry || typeof entry.mount !== 'function') {
      console.warn('[comfyc-widget] mount for "' + id + '" is not a function (ignored)');
      return;
    }
    this._entries.set(id, entry);
  },
  get(id) { const e = this._entries.get(id); return e ? e.mount : null; },
  getEntry(id) { return this._entries.get(id) || null; },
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
// ホスト API bridge (10 §10): plugin がサーバ由来の情報 (入力ファイル一覧・
// combo 選択肢・プレビュー画像 URL) を必要とする場合の、ホスト経由の受け口。
// plugin は利用者が plugin directory へインストールした信頼済みコードであり、
// bridge は sandbox ではなく「サーバ URL を知らずに済む API 表面」である。
// 対応先は既存の comfyc-web プロキシに限る (任意オリジンへの fetch は提供しない)。
function makeHostApi() {
  const server = () => $('server').value.replace(/\/+$/, '');
  return {
    server,
    listInputFiles(kind) { return fetchInputFiles(kind || 'file'); },
    async comboOptions(className, inputName) {
      const resp = await fetch('/api/generate/combo-options?server=' + encodeURIComponent(server())
        + '&class=' + encodeURIComponent(className) + '&input=' + encodeURIComponent(inputName));
      const data = await resp.json().catch(() => null);
      if (!resp.ok || !data || !Array.isArray(data.options)) {
        throw new Error((data && data.error) || ('HTTP ' + resp.status + ' (no options)'));
      }
      return data.options.map(o => String(o));
    },
    viewUrl(filename, subfolder, type) {
      return '/api/view?server=' + encodeURIComponent(server())
        + '&filename=' + encodeURIComponent(filename)
        + '&subfolder=' + encodeURIComponent(subfolder || '')
        + '&type=' + encodeURIComponent(type || 'input');
    },
    notify(msg) { status(String(msg)); },
  };
}
function mountWidgetPlugin(p, hostEl, fallbackEl, pluginId) {
  const t = paramTypeOf(p);
  const id = pluginId || '';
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
      api: makeHostApi(),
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
function mountCustomWidget(p, hostEl, fallbackEl) {
  return mountWidgetPlugin(p, hostEl, fallbackEl, paramTypeOf(p).plugin || '');
}
function isCustomWidgetParam(p) { return paramTypeOf(p).widget === 'custom'; }
// 色見本 (list<color>) など、単一パラメータの mount とは別の場所から
// ポップオーバーを開くための委譲。color-picker plugin (同梱 plugin) が
// openPicker を提供していればそれを使い、無ければ読み込みを試みて、
// 失敗時はテキスト入力への誘導を status に出す。
function hostOpenColorPicker(anchor, value, onPick) {
  const entry = window.ComfycWidgets.getEntry && window.ComfycWidgets.getEntry('color-picker');
  if (entry && typeof entry.openPicker === 'function') {
    entry.openPicker(anchor, value, onPick);
    return;
  }
  ensureCustomWidgetScript('color-picker').then(() => {
    const e2 = window.ComfycWidgets.getEntry && window.ComfycWidgets.getEntry('color-picker');
    if (e2 && typeof e2.openPicker === 'function') e2.openPicker(anchor, value, onPick);
    else status(t('colorPickerNoOpenPicker'));
  }).catch(() => {
    status(t('colorPickerMissing'));
  });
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

function setColorSwatch(el, hex) {
  if (el) el.style.background = hex;
}

const sleep = (ms) => new Promise(r => setTimeout(r, ms));

const $ = (id) => document.getElementById(id);

// ---------- 下部 diagnostics bar (折りたたみ式ログ) ----------
// 大きな常時 status ボックスを廃し、底面の細い bar に最新メッセージを
// 1 行だけ見せ、必要なときに展開して全ログ (長いエラーを含む) を読む。
const DIAG_KEY = 'comfyc-generate-diag-open';
const genDiagLines = [];
function setGenDiagOpen(open) {
  const bar = $('genDiagBar');
  const body = $('genDiagBody');
  const toggle = $('genDiagToggle');
  if (!bar || !body || !toggle) return;
  bar.classList.toggle('open', !!open);
  body.classList.toggle('hidden', !open);
  toggle.setAttribute('aria-expanded', String(!!open));
  $('genDiagChevron').textContent = open ? '▾' : '▴';
  try { localStorage.setItem(DIAG_KEY, open ? '1' : '0'); } catch (e) {}
  if (open) renderGenDiagLog();
}
function renderGenDiagLog() {
  const log = $('genDiagLog');
  if (!log) return;
  log.innerHTML = '';
  for (const line of genDiagLines) {
    const div = document.createElement('div');
    div.className = 'genDiagLine' + (line.error ? ' error' : '');
    div.textContent = line.text;
    div.title = line.text;
    log.appendChild(div);
  }
  log.scrollTop = log.scrollHeight;
}
const DIAG_HEIGHT_KEY = 'comfyc-generate-diag-height';
function applyGenDiagHeight(px) {
  const h = Math.round(Math.max(60, Math.min(window.innerHeight * 0.7, px)));
  const bar = $('genDiagBar');
  if (bar) bar.style.setProperty('--diag-log-height', h + 'px');
  return h;
}
function initGenDiagResize() {
  const handle = $('genDiagResize');
  if (!handle) return;
  let saved = null;
  try { saved = parseInt(localStorage.getItem(DIAG_HEIGHT_KEY) || '', 10); } catch (e) {}
  if (Number.isFinite(saved)) applyGenDiagHeight(saved);
  let startY = 0, startH = 0, curH = 0;
  handle.addEventListener('pointerdown', (e) => {
    const log = $('genDiagLog');
    startY = e.clientY;
    startH = log ? log.getBoundingClientRect().height : 180;
    curH = startH;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('dragging');
    e.preventDefault();
  });
  handle.addEventListener('pointermove', (e) => {
    if (!handle.classList.contains('dragging')) return;
    // bar は下端固定なので、上へドラッグすると高くなる。
    curH = applyGenDiagHeight(startH + (startY - e.clientY));
  });
  const end = () => {
    if (!handle.classList.contains('dragging')) return;
    handle.classList.remove('dragging');
    try { localStorage.setItem(DIAG_HEIGHT_KEY, String(curH)); } catch (e) {}
  };
  handle.addEventListener('pointerup', end);
  handle.addEventListener('pointercancel', end);
  handle.addEventListener('keydown', (e) => {
    const log = $('genDiagLog');
    const cur = log ? log.getBoundingClientRect().height : 180;
    const step = e.shiftKey ? 48 : 16;
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
      curH = applyGenDiagHeight(cur + (e.key === 'ArrowUp' ? step : -step));
      try { localStorage.setItem(DIAG_HEIGHT_KEY, String(curH)); } catch (err) {}
      e.preventDefault();
    }
  });
}
function initGenDiag() {
  initGenDiagResize();
  let pref = '0';
  try { pref = localStorage.getItem(DIAG_KEY) || '0'; } catch (e) {}
  setGenDiagOpen(pref === '1');
  $('genDiagToggle').addEventListener('click', () => setGenDiagOpen(!$('genDiagBar').classList.contains('open')));
  $('genDiagClose').addEventListener('click', () => setGenDiagOpen(false));
  $('genDiagClear').addEventListener('click', () => {
    genDiagLines.length = 0;
    const peek = $('genDiagPeek');
    if (peek) peek.textContent = '';
    const badge = $('genDiagErrorBadge');
    if (badge) badge.classList.add('hidden');
    $('genDiagBar').classList.remove('hasError');
    renderGenDiagLog();
  });
}
const status = (msg) => {
  const text = msg || '';
  const isError = /^error:/i.test(text);
  const bar = $('genDiagBar');
  if (!bar) return;
  genDiagLines.push({ text, error: isError });
  if (genDiagLines.length > 200) genDiagLines.shift();
  const peek = $('genDiagPeek');
  if (peek) {
    peek.textContent = text.length > 160 ? text.slice(0, 159) + '…' : text;
    peek.title = text;
    peek.classList.toggle('error', isError);
  }
  const badge = $('genDiagErrorBadge');
  if (isError && badge) {
    const n = genDiagLines.filter(l => l.error).length;
    badge.textContent = n + ' error' + (n === 1 ? '' : 's');
    badge.classList.remove('hidden');
    bar.classList.add('hasError');
  }
  renderGenDiagLog();
  if (isError) setGenDiagOpen(true);
};
const fmtDate = (unixSecs) => {
  if (!unixSecs) return '';
  return new Date(unixSecs * 1000).toLocaleString();
};
// 処理時間 (ms) を読みやすい形にする (issue #10: 「どれぐらいで画像が生成されたか」)。
const fmtDuration = (ms) => {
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
};
const trunc = (s, n) => { s = String(s); return s.length > n ? s.slice(0, n) + '…' : s; };

// ---------- server URL (browser-facing / public) ----------
// ComfyUI のブラウザ用 URL はサーバ側設定 (COMFYUI_PUBLIC_URL) が唯一の情報源。
// 旧バージョンが localStorage に保存した内部用 URL は無視する。
async function loadComfyPublicUrl() {
  try {
    const resp = await fetch('/api/comfy-url');
    const data = await resp.json().catch(() => null);
    if (data && data.server) {
      $('server').value = data.server;
      pollBackendStatus();
      if (recipe) populateFileSelects();
    }
  } catch (e) {}
}
loadComfyPublicUrl();
$('server').addEventListener('change', () => {
  if (recipe) populateFileSelects();
});

// ---------- upload の永続化設定 (既定は temp 配置 = ephemeral) ----------
function persistUploadEnabled() {
  const el = $('persistUpload');
  return !!(el && el.checked);
}
try {
  if (localStorage.getItem('comfyc-generate-persist-upload') === '1' && $('persistUpload')) {
    $('persistUpload').checked = true;
  }
} catch (e) {}
if ($('persistUpload')) {
  $('persistUpload').addEventListener('change', () => {
    try { localStorage.setItem('comfyc-generate-persist-upload', $('persistUpload').checked ? '1' : '0'); } catch (e) {}
  });
}

// ---------- ComfyUI 向けカスタムヘッダ設定 (サーバ側 config.json に永続化) ----------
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
    status('error: custom headers invalid: ' + ((data && data.error) || ('HTTP ' + resp.status)));
    throw new Error('custom headers invalid');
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
    setText('genDirUser', data.userDir);
    setText('genDirData', data.dataDir);
    setText('genDirProjects', data.projectDir || data.projectsDir);
    setVal('genDirLibInput', data.libDir);
    setVal('genDirRecipesInput', data.recipesDir);
    setVal('genDirInputsInput', data.inputsDir);
    setVal('genDirOutputsInput', data.outputsDir);
  } catch (e) {}
}
async function saveDirs() {
  if (!lastDirs) return;
  const body = {};
  const put = (key, id, current) => {
    const v = $(id).value.trim();
    if (v !== (current || '')) body[key] = v;
  };
  put('inputsDir', 'genDirInputsInput', lastDirs.inputsDir);
  put('outputsDir', 'genDirOutputsInput', lastDirs.outputsDir);
  put('libDir', 'genDirLibInput', lastDirs.libDir);
  put('recipesDir', 'genDirRecipesInput', lastDirs.recipesDir);
  if (!Object.keys(body).length) return;
  const resp = await fetch('/api/dirs', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  const data = await resp.json().catch(() => null);
  if (!resp.ok) {
    status('error: directories invalid: ' + ((data && data.error) || ('HTTP ' + resp.status)));
    throw new Error('directories invalid');
  }
  lastDirs = data;
}
document.querySelectorAll('.openDirBtn').forEach((btn) => {
  btn.addEventListener('click', async () => {
    const kind = btn.getAttribute('data-kind');
    try {
      const resp = await fetch('/api/open-directory?kind=' + encodeURIComponent(kind));
      const data = await resp.json().catch(() => null);
      if (!resp.ok) status('error: ' + t('saveOutputFailed', { msg: (data && data.error) || ('HTTP ' + resp.status) }));
    } catch (e) {
      status('error: ' + t('saveOutputFailed', { msg: e.message }));
    }
  });
});
loadDirs();

// ---------- 入力アセット (固定 inputs ディレクトリ) ----------
let inputAssetsCache = null;
async function loadInputAssets() {
  if (inputAssetsCache) return inputAssetsCache;
  try {
    const resp = await fetch('/api/generate/input-assets');
    const data = await resp.json().catch(() => null);
    inputAssetsCache = (data && Array.isArray(data.assets)) ? data.assets : [];
  } catch (e) {
    inputAssetsCache = [];
  }
  fillAssetSelects();
  return inputAssetsCache;
}
function fillAssetSelects() {
  document.querySelectorAll('.assetSelect').forEach((sel) => {
    const kind = sel.dataset.assetKind || 'file';
    const cur = sel.value;
    sel.innerHTML = '';
    const head = document.createElement('option');
    head.value = '';
    head.textContent = inputAssetsCache && inputAssetsCache.length
      ? t('inputAssets') + '…'
      : t('noInputAssets');
    sel.appendChild(head);
    for (const a of (inputAssetsCache || [])) {
      const ak = mediaKindOfFilename(a.name);
      if (!ak || kind === 'file' || ak === kind) {
        const o = document.createElement('option');
        o.value = a.name; o.textContent = a.name;
        sel.appendChild(o);
      }
    }
    if (cur) sel.value = cur;
  });
}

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
  if (open) { loadDirs().catch(() => {}); $('server').focus(); }
}
$('genSettingsBtn').addEventListener('click', () => setGenSettingsOpen(true));
$('backendStatus').addEventListener('click', () => setGenSettingsOpen(true));
$('genSettingsClose').addEventListener('click', () => setGenSettingsOpen(false));
$('genSettingsDone').addEventListener('click', () => {
  Promise.all([
    saveComfyHeaders().catch(() => {}),
    saveDirs().catch(() => {}),
  ]).finally(() => setGenSettingsOpen(false));
});
$('genSettingsModal').addEventListener('click', (e) => {
  if (e.target === $('genSettingsModal')) setGenSettingsOpen(false);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !$('genSettingsModal').classList.contains('hidden')) setGenSettingsOpen(false);
});

// ---------- recipe loading (descriptor + compile-per-run target) ----------
function normalizeRecipe(obj) {
  if (obj && typeof obj === 'object' && !Array.isArray(obj) && Array.isArray(obj.params)) {
    // issue #40: descriptor = params + outputs + meta (graph は含まない)。
    return obj;
  }
  throw new Error('not a descriptor — expected {"params": [...], "outputs": [...], "meta": {...}}');
}

function activeTarget() {
  return {
    recipeId: currentEntryId || null,
    source: currentSource || null,
    graph: currentGraph || null,
    projectDir: currentProjectDir || null,
  };
}

function recipeValuesKey() {
  if (currentLibraryId) return 'preset:' + currentLibraryId;
  // transient な recipe は内容の簡易ハッシュでキーを作る (再読込時の値復元用)
  let h = 5381;
  // seed_mode は #40 以降の補助 UI metadata。除外して従来 localStorage の
  // descriptor hash を保ち、既存入力値を seed mode 追加だけで失わない。
  const stableRecipe = recipe && Array.isArray(recipe.params)
    ? { ...recipe, params: recipe.params.map(({ seed_mode, ...p }) => p) }
    : recipe;
  const s = JSON.stringify(stableRecipe || {});
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) >>> 0;
  return 'hash:' + h.toString(36);
}
function seedModesKey() { return 'comfyc-generate-seed-modes:' + recipeValuesKey(); }
function loadSeedModes() {
  try {
    const raw = localStorage.getItem(seedModesKey());
    const value = raw ? JSON.parse(raw) : {};
    return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
  } catch (e) { return {}; }
}
function storeSeedModes(modes) {
  try { localStorage.setItem(seedModesKey(), JSON.stringify(modes)); } catch (e) {}
}
function defaultSeedMode(p) {
  return ['random', 'fixed', 'increment'].includes(p && p.seed_mode)
    ? p.seed_mode
    : (p && p.control === 'randomize' ? 'random' : 'fixed');
}
function seedModeFor(name, param) {
  const el = $('param-' + name + '-mode');
  const mode = el ? el.value : defaultSeedMode(param || paramByName(name));
  return ['random', 'fixed', 'increment'].includes(mode) ? mode : 'fixed';
}
function updateSeedModeControl(name) {
  const mode = $('param-' + name + '-mode');
  const value = $('param-' + name);
  if (mode && value) value.readOnly = mode.value === 'random';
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
  persistTimer = setTimeout(() => {
    if (!recipe) return;
    storeValues(collectRawValues());
    storeSeedModes(collectCurrentSeedModes());
    storeLastSession();
  }, 300);
}

// 最後に使っていた recipe (tree / library preset / 貼り付けた source) と
// パラメータ・widget 状態を丸ごと記憶し、再読込時に復元する (issue #65)。
// 値そのものは recipe ごとの comfyc-generate-values:* にも入るが、
// transient な source recipe は再読込で消えていたためセッションとして残す。
const LAST_SESSION_KEY = 'comfyc-generate-last-session';
function storeLastSession() {
  if (!recipe) return;
  const t = activeTarget();
  if (!t.recipeId && !t.source && !currentLibraryId) return;
  try {
    localStorage.setItem(LAST_SESSION_KEY, JSON.stringify({
      recipeId: t.recipeId,
      source: t.source,
      graph: t.graph,
      projectDir: t.projectDir,
      libraryId: currentLibraryId,
      label: currentRecipeLabel,
      values: collectRawValues(),
      seedModes: collectCurrentSeedModes(),
    }));
  } catch (e) {}
  if (t.recipeId) {
    try { localStorage.setItem('comfyc-generate-last-recipe-id', t.recipeId); } catch (e) {}
  }
}
function loadStoredSession() {
  try {
    const raw = localStorage.getItem(LAST_SESSION_KEY);
    const v = raw ? JSON.parse(raw) : null;
    return v && typeof v === 'object' && !Array.isArray(v) ? v : null;
  } catch (e) { return null; }
}
function applyStoredSessionValues(session) {
  if (!session || !recipe) return;
  if (session.values && typeof session.values === 'object') applyValues(session.values);
  if (session.seedModes && typeof session.seedModes === 'object') {
    for (const [name, mode] of Object.entries(session.seedModes)) {
      const el = $('param-' + name + '-mode');
      if (el && ['random', 'fixed', 'increment'].includes(mode)) {
        el.value = mode;
        updateSeedModeControl(name);
      }
    }
  }
  scheduleStoreValues();
}
// debounce 中にページを閉じても最後の入力が残るよう、退場時にも即保存する。
function flushStoredValues() {
  if (!recipe || !persistTimer) return;
  clearTimeout(persistTimer);
  persistTimer = null;
  storeValues(collectRawValues());
  storeSeedModes(collectCurrentSeedModes());
  storeLastSession();
}
window.addEventListener('pagehide', flushStoredValues);
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'hidden') flushStoredValues();
});

function loadRecipeObject(obj, sourceLabel, presetId) {
  recipe = normalizeRecipe(obj);
  currentLibraryId = presetId || null;
  currentEntryId = null;
  currentSource = null;
  currentGraph = null;
  currentProjectDir = null;
  currentRecipeLabel = (recipe.meta && recipe.meta.name) || '';
  buildForm(loadStoredValues());
  updateGenerateButton();
  $('batchRun').disabled = false;
  $('resetParamsBtn').disabled = false;
  $('previewBtn').disabled = false;
  $('saveRecipeBtn').disabled = false;
  if (!currentRecipeLabel) currentRecipeLabel = sourceLabel;
  $('saveName').value = currentRecipeLabel;
  // バンドル済み preset は tree recipe 由来のときだけ残す。
  if (!String(sourceLabel).startsWith('recipe:')) clearRecipeExamples();
  // last-recipe-id / last-session の記録は、呼び出し元が currentEntryId /
  // currentSource を確定させた後に storeLastSession() で行う (issue #65)。
  $('promptPreview').hidden = true;
  updateBanner(sourceLabel);
  status('recipe loaded (' + sourceLabel + ')');
  // フォームの描画を先に終えてからファイル候補の取得 (サーバ往復) を始める。
  setTimeout(() => { if (recipe) populateFileSelects(); }, 0);
}

/// `/api/generate/run` へ渡す共通 body 断片 (tree recipe または handoff source)。
function targetBody() {
  const t = activeTarget();
  const body = {};
  if (t.recipeId) body.recipeId = t.recipeId;
  if (t.source) {
    body.source = t.source;
    if (t.projectDir) body.projectDir = t.projectDir;
    if (t.graph) body.graph = t.graph;
  }
  return body;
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

// ---------- 入力 / 出力ペインの境界ドラッグで比率調整 (issue #41) ----------
// 幅 (px) ではなく比率で保存し、ウィンドウサイズが変わっても比率が保たれる。
const SPLIT_KEY = 'comfyc-generate-split';
let storedSplit = null; // 0..1 の比率
function clampSplit(px) {
  const main = $('genMain');
  const total = main ? main.clientWidth : window.innerWidth;
  const min = 280;
  const max = Math.max(min, total - 10 - 280);
  return Math.round(Math.max(min, Math.min(max, px)));
}
function splitWidthToRatio(px) {
  const main = $('genMain');
  const total = main ? main.clientWidth : window.innerWidth;
  return total > 0 ? Math.max(0.1, Math.min(0.9, px / total)) : 0.5;
}
function splitRatioToPx(ratio) {
  const main = $('genMain');
  const total = main ? main.clientWidth : window.innerWidth;
  return clampSplit(Math.round(total * ratio));
}
function applySplit(px) {
  const main = $('genMain');
  const handle = $('splitHandle');
  if (!main) return;
  // モバイル幅 / 入力のみ・出力のみモードでは1カラムに戻す
  // (inline style が CSS の表示モード指定を上書きしないように: issue #36)。
  if (window.innerWidth <= 980 || document.body.classList.contains('outCollapsed') || document.body.classList.contains('outMax')) {
    main.style.gridTemplateColumns = '';
    return;
  }
  if (px === null || px === undefined) {
    main.style.gridTemplateColumns = '';
    if (handle) handle.removeAttribute('aria-valuenow');
    return;
  }
  const w = clampSplit(px);
  main.style.gridTemplateColumns = w + 'px 10px minmax(280px, 1fr)';
  if (handle) handle.setAttribute('aria-valuenow', String(w));
}
function applySplitRatio(ratio) {
  if (ratio === null || ratio === undefined) { applySplit(null); return; }
  storedSplit = Math.max(0.1, Math.min(0.9, ratio));
  applySplit(splitRatioToPx(storedSplit));
}
function saveSplit(ratio) {
  storedSplit = ratio;
  try {
    if (ratio === null || ratio === undefined) localStorage.removeItem(SPLIT_KEY);
    else localStorage.setItem(SPLIT_KEY, String(ratio));
  } catch (e) {}
}
function initSplitHandle() {
  const handle = $('splitHandle');
  const main = document.querySelector('.colMain');
  if (!handle || !main) return;
  try {
    const saved = parseFloat(localStorage.getItem(SPLIT_KEY) || '');
    if (Number.isFinite(saved)) {
      // 旧バージョンが px で保存した値も比率へ変換して引き継ぐ
      const ratio = saved > 1 ? splitWidthToRatio(saved) : Math.max(0.1, Math.min(0.9, saved));
      saveSplit(ratio);
      applySplitRatio(ratio);
    }
  } catch (e) {}
  window.addEventListener('resize', () => {
    if (storedSplit !== null) applySplitRatio(storedSplit);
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
    const ratio = splitWidthToRatio(w);
    storedSplit = ratio;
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
    const cur = splitRatioToPx(storedSplit !== null ? storedSplit : 0.5);
    const step = e.shiftKey ? 64 : 16;
    if (e.key === 'ArrowLeft') { saveSplit(splitWidthToRatio(clampSplit(cur - step))); applySplitRatio(storedSplit); e.preventDefault(); }
    else if (e.key === 'ArrowRight') { saveSplit(splitWidthToRatio(clampSplit(cur + step))); applySplitRatio(storedSplit); e.preventDefault(); }
  });
}

// ---------- Last output / History の境界ドラッグで比率調整 (issue #41) ----------
const OUTPUT_HISTORY_RATIO_KEY = 'comfyc-generate-output-history-ratio';
const DEFAULT_HISTORY_RATIO = 0.45;
let historyRatio = DEFAULT_HISTORY_RATIO;
function clampHistoryRatio(r) { return Math.max(0.12, Math.min(0.85, r)); }
function applyHistoryRatio(ratio, persist) {
  historyRatio = clampHistoryRatio(ratio);
  const pane = $('historyPane');
  const col = document.querySelector('.colOutput');
  const split = $('outputHistorySplit');
  if (pane && col) {
    if (window.innerWidth <= 980) {
      pane.style.removeProperty('--hist-height');
    } else {
      const avail = Math.max(1, col.getBoundingClientRect().height - (split ? split.offsetHeight : 0));
      const h = Math.max(120, Math.round(avail * historyRatio));
      pane.style.setProperty('--hist-height', h + 'px');
    }
  }
  if (split) split.setAttribute('aria-valuenow', String(Math.round(historyRatio * 100)));
  if (persist) {
    try { localStorage.setItem(OUTPUT_HISTORY_RATIO_KEY, String(historyRatio)); } catch (e) {}
  }
}
function initOutputHistorySplit() {
  const handle = $('outputHistorySplit');
  const pane = $('historyPane');
  const col = document.querySelector('.colOutput');
  if (!handle || !pane || !col) return;
  try {
    const saved = parseFloat(localStorage.getItem(OUTPUT_HISTORY_RATIO_KEY) || '');
    if (Number.isFinite(saved)) historyRatio = clampHistoryRatio(saved);
  } catch (e) {}
  window.addEventListener('resize', () => {
    if (!pane.classList.contains('hidden')) applyHistoryRatio(historyRatio, false);
  });
  let startY = 0, startH = 0;
  handle.addEventListener('pointerdown', (e) => {
    if (window.innerWidth <= 980) return;
    startY = e.clientY;
    startH = pane.getBoundingClientRect().height;
    handle.setPointerCapture(e.pointerId);
    handle.classList.add('dragging');
    e.preventDefault();
  });
  handle.addEventListener('pointermove', (e) => {
    if (!handle.classList.contains('dragging')) return;
    const colH = col.getBoundingClientRect().height;
    const splitH = handle.offsetHeight;
    const minH = 120;
    const maxH = Math.max(minH, colH - splitH - minH);
    const h = Math.max(minH, Math.min(maxH, startH - (e.clientY - startY)));
    applyHistoryRatio(h / Math.max(1, colH - splitH), false);
  });
  const endDrag = () => {
    if (!handle.classList.contains('dragging')) return;
    handle.classList.remove('dragging');
    applyHistoryRatio(historyRatio, true);
  };
  handle.addEventListener('pointerup', endDrag);
  handle.addEventListener('pointercancel', endDrag);
  handle.addEventListener('dblclick', () => applyHistoryRatio(DEFAULT_HISTORY_RATIO, true));
  handle.addEventListener('keydown', (e) => {
    const step = e.shiftKey ? 0.1 : 0.04;
    if (e.key === 'ArrowUp') { applyHistoryRatio(historyRatio + step, true); e.preventDefault(); }
    else if (e.key === 'ArrowDown') { applyHistoryRatio(historyRatio - step, true); e.preventDefault(); }
  });
}

// ---------- Output pane の展開 / 格納 / 最大化 (単一ボタンでサイクル, issue #55) ----------
// 1 つのボタンで「開く (dock) → 最大化 (max) → 閉じる (collapsed) → 開く …」
// をループする。状態に応じたアイコンと title で次の遷移を示す。
const OUT_STATE_KEY = 'comfyc-generate-out-state';
const OUT_STATE_ORDER = ['dock', 'max', 'collapsed'];
const OUT_STATE_ICONS = {
  // 次の遷移先を示すアイコンに合わせて状態ごとの見た目を変える。
  dock: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/></svg>',
  max: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M8 3H5a2 2 0 0 0-2 2v3m18 0V5a2 2 0 0 0-2-2h-3m0 18h3a2 2 0 0 0 2-2v-3M3 16v3a2 2 0 0 0 2 2h3"/></svg>',
  collapsed: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg>',
};
let outState = 'dock'; // 'dock' | 'collapsed' | 'max'
function refreshCommentableTextareas() {
  // 最大化などで input 側が display:none になった間は高さ計測ができない。
  // 再表示後に測り直す (issue #54: 再表示時に高さ 0 にならないように)。
  document.querySelectorAll('.commentableTextarea').forEach((host) => {
    if (host._refreshCommentable) host._refreshCommentable();
  });
}
function setOutState(state) {
  outState = OUT_STATE_ORDER.includes(state) ? state : 'dock';
  document.body.classList.toggle('outCollapsed', outState === 'collapsed');
  document.body.classList.toggle('outMax', outState === 'max');
  const btn = $('outputCycleBtn');
  if (btn) {
    btn.innerHTML = OUT_STATE_ICONS[outState];
    btn.setAttribute('aria-pressed', String(outState === 'max'));
    const titleKey = 'outputCycleTitle' + (outState === 'dock' ? 'Dock' : outState === 'max' ? 'Max' : 'Collapsed');
    btn.title = t(titleKey);
    btn.setAttribute('aria-label', t(titleKey));
  }
  try { localStorage.setItem(OUT_STATE_KEY, outState); } catch (e) {}
  if (typeof applySplitRatio === 'function') applySplitRatio(storedSplit);
  if (!$('historyPane').classList.contains('hidden') && typeof applyHistoryRatio === 'function') {
    applyHistoryRatio(historyRatio, false);
  }
  requestAnimationFrame(refreshCommentableTextareas);
}
function initViewMode() {
  let pref = 'dock';
  try { pref = localStorage.getItem(OUT_STATE_KEY) || 'dock'; } catch (e) {}
  setOutState(pref);
  $('outputCycleBtn').addEventListener('click', () => {
    const i = OUT_STATE_ORDER.indexOf(outState);
    setOutState(OUT_STATE_ORDER[(i + 1) % OUT_STATE_ORDER.length]);
  });
}

// 現在の recipe 名を sidebar 上部とタブタイトルにだけ表示する
// (editor 転送用の上部バナーは不要 — issue #36 コメント)。
function updateBanner(sourceLabel) {
  const displayName = currentRecipeLabel || (recipe && recipe.meta && recipe.meta.name) || '(unnamed recipe)';
  const saveBtn = $('saveRecipeBtn');
  if (saveBtn) saveBtn.textContent = currentLibraryId ? 'Update in library' : 'Save to library';
  document.title = displayName + ' — Generate';
  const sumName = $('recipeSummaryName');
  if (sumName) {
    sumName.textContent = '✓ ' + displayName;
    const desc = (recipe && recipe.meta && recipe.meta.description) || '';
    sumName.title = desc || displayName;
  }
  const sumMeta = $('recipeSummaryMeta');
  if (sumMeta) {
    const params = (recipe && recipe.params) || [];
    sumMeta.textContent = sourceLabel + (params.length ? ' · ' + params.length + ' params' : '');
  }
}

// issue #40: 毎回 compile するため、どの param が構造に効くかを UI は区別しない
// (`structural` フラグ不要の決定どおり)。

// メディアファイルが貼られた場合はファイルパラメータへのアップロードとして扱う。
// (issue #40: recipe JSON の読み込みは廃止。正本は .chanpuru のみ。)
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
});

// メディアファイルのドラッグ&ドロップ (ファイルパラメータへ)
window.addEventListener('dragover', (e) => e.preventDefault());
window.addEventListener('drop', async (e) => {
  e.preventDefault();
  // 拡大表示中のドラッグ/ドロップは背後の widget へのファイル drop として扱わない (issue #58)
  const lb = $('lightbox');
  if (lb && !lb.classList.contains('hidden')) return;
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
});

// ---------- user presets (store v2: {target, source?, values}) ----------
async function loadLibrary(selectId) {
  let data;
  try {
    const resp = await fetch('/api/generate/presets');
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    data = await resp.json();
  } catch (e) {
    status('error: failed to load presets: ' + e.message);
    return;
  }
  libraryCache = data.presets || [];
  renderSavedList(selectId);
}

// 保存済み preset をサイドバーに一覧表示する (クリックで target を開いて値を流し込む)。
function renderSavedList(selectId) {
  const box = $('savedList');
  if (!box) return;
  const activeId = selectId || selectedSavedId;
  box.innerHTML = '';
  if (!libraryCache.length) {
    box.innerHTML = '<div class="muted">No saved presets yet</div>';
    $('deleteRecipeBtn').disabled = true;
    return;
  }
  const q = recipeSearchQuery;
  const items = q ? libraryCache.filter(b => (b.name || '').toLowerCase().includes(q)) : libraryCache;
  if (q && !items.length) {
    box.innerHTML = '<div class="muted">No saved presets match "' + q + '"</div>';
    return;
  }
  for (const b of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'secondary savedItem' + (b.id === activeId ? ' active' : '');
    btn.textContent = b.name + (b.target ? ' · ' + b.target.split('/').pop() : '');
    btn.title = b.name + (b.updatedAt ? ' · ' + fmtDate(b.updatedAt) : '');
    btn.addEventListener('click', async () => {
      selectedSavedId = b.id;
      $('deleteRecipeBtn').disabled = false;
      renderSavedList(b.id);
      try {
        await loadLibraryRecipe(b.id);
      } catch (err) {
        status('error: failed to load preset: ' + err.message);
      }
    });
    box.appendChild(btn);
  }
  $('deleteRecipeBtn').disabled = !activeId;
}

async function loadLibraryRecipe(id) {
  const resp = await fetch('/api/generate/presets/' + encodeURIComponent(id));
  if (!resp.ok) throw new Error('HTTP ' + resp.status);
  const data = await resp.json();
  const target = data.target || '';
  if (data.source) {
    const desc = await compileSourceDescriptor(data.source, null, null);
    loadRecipeObject(desc, 'preset: ' + data.name, data.id);
    currentSource = data.source;
    currentRecipeLabel = data.name;
  } else if (target) {
    const dresp = await fetch('/api/generate/recipes/' + encodeURIComponent(target));
    if (!dresp.ok) throw new Error('target recipe not found: HTTP ' + dresp.status);
    const d = await dresp.json();
    loadRecipeObject(d.descriptor || d.recipe, 'recipe: ' + target, data.id);
    currentEntryId = target;
  } else {
    throw new Error('preset has no target');
  }
  applyValues(data.values || {});
  storeValues(collectRawValues());
  $('saveName').value = data.name;
  updateBanner('preset: ' + data.name);
  selectedSavedId = data.id;
  renderSavedList(data.id);
  $('deleteRecipeBtn').disabled = false;
  storeLastSession();
}

$('saveRecipeBtn').addEventListener('click', async () => {
  if (!recipe) return;
  const name = $('saveName').value.trim();
  const t = activeTarget();
  const body = {
    target: t.recipeId || ('source:' + currentRecipeLabel),
    source: t.source || null,
    values: collectValues(),
  };
  if (currentLibraryId) body.id = currentLibraryId;
  if (name) body.name = name;
  const btn = $('saveRecipeBtn');
  btn.disabled = true;
  try {
    const resp = await fetch('/api/generate/presets', {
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
    $('saveRecipeBtn').textContent = 'Update preset';
    updateBanner('preset: ' + currentRecipeLabel);
    $('deleteRecipeBtn').disabled = false;
    storeValues(collectRawValues());
    status('saved preset: ' + (data.name || data.id));
  } catch (err) {
    status('error: failed to save preset: ' + err.message);
  } finally {
    btn.disabled = false;
  }
});

$('deleteRecipeBtn').addEventListener('click', async () => {
  const id = selectedSavedId || currentLibraryId;
  if (!id) return;
  const entry = libraryCache.find(b => b.id === id);
  if (!confirm('Delete preset "' + (entry ? entry.name : id) + '"?')) return;
  try {
    const resp = await fetch('/api/generate/presets/' + encodeURIComponent(id), {method: 'DELETE'});
    const text = await resp.text();
    if (!resp.ok) throw new Error(text);
    if (currentLibraryId === id) currentLibraryId = null;
    selectedSavedId = null;
    await loadLibrary();
    status('deleted preset: ' + (entry ? entry.name : id));
  } catch (err) {
    status('error: failed to delete preset: ' + err.message);
  }
});

// ---------- recipes (directory tree + bundled presets) ----------
function clearRecipeExamples() {
  const box = $('recipeExamples');
  if (box) box.innerHTML = '';
}

function renderRecipeExamples(recipeEntry) {
  const box = $('recipeExamples');
  if (!box) return;
  box.innerHTML = '';
  const presets = (recipeEntry && (recipeEntry.presets || recipeEntry.examples)) || [];
  if (!presets.length) return;
  const head = document.createElement('div');
  head.className = 'muted';
  head.textContent = 'Bundled presets — click to apply values:';
  box.appendChild(head);
  const row = document.createElement('div');
  row.className = 'recipeExamplesRow';
  for (const ex of presets) {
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
    loadRecipeObject(data.descriptor || data.recipe, 'recipe: ' + data.id, null);
    currentEntryId = entry.id;
    storeLastSession();
    currentSource = null;
    currentGraph = null;
    currentProjectDir = null;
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
// ---------- メディア種別 (image / audio / video) とファイルパラメータ判定 ----------
// カスタムノードのファイル入力も対象にするため、クラス名・入力名・拡張子の
// いずれかから種別を推定する (LoadImage への接続だけが条件ではない)。
const MEDIA_EXTS = {
  image: ['png', 'jpg', 'jpeg', 'webp', 'gif', 'bmp', 'avif'],
  audio: ['wav', 'mp3', 'flac', 'ogg', 'm4a', 'aac'],
  video: ['mp4', 'webm', 'mov', 'mkv', 'avi', 'm4v'],
};
function mediaKindOfFilename(name) {
  const m = String(name || '').toLowerCase().replace(/\[(temp|input|output)\]\s*$/, '')
    .match(/\.([a-z0-9]+)$/);
  if (!m) return null;
  for (const kind of Object.keys(MEDIA_EXTS)) {
    if (MEDIA_EXTS[kind].includes(m[1])) return kind;
  }
  return null;
}
// "sub/name.png[temp]" / "name.png" のようなファイル参照を分解する。
function fileRefParts(v) {
  let s = String(v || '');
  let type = 'input';
  const m = s.match(/\[(temp|input|output)\]\s*$/);
  if (m) { type = m[1]; s = s.slice(0, m.index); }
  const slash = Math.max(s.lastIndexOf('/'), s.lastIndexOf('\\'));
  if (slash >= 0) {
    return { name: s.slice(slash + 1), subfolder: s.slice(0, slash), type };
  }
  return { name: s, subfolder: '', type };
}
function fileRefViewUrl(server, v) {
  const parts = fileRefParts(v);
  return '/api/view?server=' + encodeURIComponent(server)
    + '&filename=' + encodeURIComponent(parts.name)
    + '&subfolder=' + encodeURIComponent(parts.subfolder)
    + '&type=' + encodeURIComponent(parts.type);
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
    const vk = mediaKindOfFilename(fileRefParts(v).name);
    if (v && vk && (pk === 'file' || pk === vk) && thumbTagMatches(thumb, vk)) {
      const server = $('server').value.replace(/\/+$/, '');
      thumb.src = fileRefViewUrl(server, v);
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
  const storedSeedModes = loadSeedModes();
  const form = $('params');
  form.innerHTML = '';
  for (const p of recipe.params || []) {
    const wrap = document.createElement('div');
    wrap.className = 'paramCard';
    const ty = paramTypeOf(p);
    const seedMode = ty.kind === 'seed'
      ? (['random', 'fixed', 'increment'].includes(storedSeedModes[p.name])
        ? storedSeedModes[p.name] : defaultSeedMode(p))
      : null;
    const isFileList = isFileListParam(p);
    const isFile = isFileParam(p) || isFileList;
    if (isFile) wrap.classList.add('fileDropZone');
    const label = document.createElement('label');
    label.textContent = p.name;
    label.htmlFor = 'param-' + p.name;
    let input;
    const range = numericRangeOf(p);
    const isCustom = isCustomWidgetParam(p);
    if (isCustom) {
      // フォールバック入力: plugin が mount できたらホスト側で隠す (10 §3.3)。
      // 値は宣言型のまま保持し、collectValues / applyValues は従来経路のまま効く。
      if (ty.kind === 'bool') {
        input = document.createElement('input');
        input.type = 'checkbox';
        input.checked = !!p.default;
      } else if (ty.kind === 'list') {
        input = document.createElement('input');
        input.type = 'text';
        input.value = JSON.stringify(Array.isArray(p.default) ? p.default : []);
      } else {
        input = document.createElement('input');
        input.type = 'text';
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      }
    } else if (ty.kind === 'enum') {
      if (ty.widget === 'radio') {
        // 隠し入力 + ラジオ群 (buildRadioGroup)。値は従来通り hidden 経由。
        input = document.createElement('input');
        input.type = 'text'; input.hidden = true;
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      } else {
        input = document.createElement('select');
        for (const opt of ty.options || []) {
          const o = document.createElement('option');
          o.value = String(opt); o.textContent = String(opt);
          input.appendChild(o);
        }
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
        if (isFile) input.dataset.fileParam = '1';
      }
    } else if (ty.kind === 'bool') {
      input = document.createElement('input');
      input.type = 'checkbox';
      if (ty.widget === 'toggle') input.className = 'toggleSwitch';
      input.checked = !!p.default;
    } else if (ty.kind === 'str') {
      if (ty.widget === 'commentable_textarea') {
        // gutter で行ごとに有効/無効を切替えられる textarea (issue #32)。
        // 隠し入力には「有効行のみ」を改行連結して持つため、
        // collectValues / values 正規化は通常の str と同じ経路で動く。
        // type=hidden は改行を除去しないため、複数行文字列も保持できる。
        input = document.createElement('input');
        input.type = 'hidden';
        if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      } else if (ty.multiline || ty.widget === 'textarea') {
        input = document.createElement('textarea'); input.rows = /prompt|text/.test(p.name) ? 6 : 4;
      } else { input = document.createElement('input'); input.type = 'text'; }
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      if (!ty.multiline && isFile) input.dataset.fileParam = '1';
    } else if (ty.kind === 'color') {
      input = document.createElement('input');
      input.type = 'text';
      input.value = (p.default !== null && p.default !== undefined) ? String(p.default) : '#000000';
    } else if (ty.kind === 'int' || ty.kind === 'float' || ty.kind === 'seed') {
      input = document.createElement('input');
      input.type = 'number';
      input.step = (typeof ty.step === 'number' && ty.step > 0)
        ? String(ty.step) : (range ? String(range.step) : (ty.kind === 'float' ? 'any' : '1'));
      if (typeof ty.min === 'number' && ty.kind !== 'seed') input.min = String(ty.min);
      if (typeof ty.max === 'number' && ty.kind !== 'seed' && Math.abs(ty.max) < 1e15) input.max = String(ty.max);
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
      else if (ty.kind === 'seed') input.value = String(randomSeedValue());
    } else if (ty.kind === 'list') {
      input = document.createElement('input');
      input.type = 'text'; input.hidden = true;
      input.value = JSON.stringify(Array.isArray(p.default) ? p.default : []);
    } else {
      input = document.createElement('input');
      input.type = 'text';
      if (p.default !== null && p.default !== undefined) input.value = String(p.default);
    }
    input.id = 'param-' + p.name;
    input.dataset.kind = ty.kind || '';
    if (ty.kind === 'seed' && !isCustom) input.readOnly = seedMode === 'random';
    wrap.appendChild(label);
    if (!isCustom && (ty.kind === 'int' || ty.kind === 'float' || ty.kind === 'seed')) {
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
      if (ty.kind === 'seed') {
        const dice = document.createElement('button');
        dice.type = 'button';
        dice.className = 'miniBtn';
        dice.textContent = '🎲';
        dice.dataset.diceFor = p.name;
        dice.title = t('rollFixedSeed');
        row.appendChild(dice);
      }
      wrap.appendChild(row);
      if (ty.kind === 'seed' && !isCustom) {
        const modeRow = document.createElement('div');
        modeRow.className = 'seedModeRow';
        const modeLabel = document.createElement('label');
        modeLabel.htmlFor = 'param-' + p.name + '-mode';
        modeLabel.textContent = t('seedMode');
        const modeSelect = document.createElement('select');
        modeSelect.id = 'param-' + p.name + '-mode';
        modeSelect.dataset.seedModeFor = p.name;
        for (const [value, key] of [
          ['random', 'seedModeRandom'],
          ['fixed', 'seedModeFixed'],
          ['increment', 'seedModeIncrement'],
        ]) {
          const option = document.createElement('option');
          option.value = value;
          option.textContent = t(key);
          modeSelect.appendChild(option);
        }
        modeSelect.value = seedMode;
        modeRow.append(modeLabel, modeSelect);
        wrap.appendChild(modeRow);
      }
      if (range || typeof ty.step === 'number') {
        const hint = document.createElement('div');
        hint.className = 'rangeHint';
        const parts = [];
        if (range) parts.push(fmtRangeNum(range.min) + ' … ' + fmtRangeNum(range.max));
        if (typeof ty.step === 'number') parts.push('step ' + ty.step);
        if (ty.max_exclusive) parts.push('max exclusive');
        hint.textContent = parts.join(' · ');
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
    if (ty.kind === 'list' && !isCustom) {
      if (ty.widget === 'tags') wrap.appendChild(buildTagsEditor(p, input));
      else {
        wrap.appendChild(buildListEditor(p));
        syncListHidden(p.name);
      }
    }
    if (ty.kind === 'enum' && ty.widget === 'radio' && !isCustom) {
      wrap.appendChild(buildRadioGroup(p, input));
    }
    if (ty.kind === 'str' && ty.widget === 'commentable_textarea' && !isCustom) {
      wrap.appendChild(buildCommentableTextarea(p, input));
    }
    if (ty.kind === 'bool' && (ty.on || ty.off)) {
      const hint = document.createElement('div');
      hint.className = 'paramHint';
      hint.textContent = (ty.on || 'true') + ' / ' + (ty.off || 'false');
      wrap.appendChild(hint);
    }
    if (ty.kind === 'color' && !isCustom) {
      // 色ピッカーは同梱 plugin (widgets/color-picker.js) へ移行済み (10 §11)。
      // plugin が mount できたらフォールバックのテキスト入力を隠し、
      // 無ければテキスト入力のまま残る (スウォッチボタンは plugin の領分)。
      const host = document.createElement('div');
      host.className = 'customWidgetHost';
      host.dataset.customFor = p.name;
      wrap.appendChild(host);
      mountWidgetPlugin(p, host, input, 'color-picker');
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
    if (ty.tooltip) {
      const hint = document.createElement('div');
      hint.className = 'paramHint';
      hint.textContent = ty.tooltip;
      wrap.appendChild(hint);
    }
    form.appendChild(wrap);
    if (ty.kind === 'seed') updateSeedModeControl(p.name);
  }
  if (restoreValues) applyValues(restoreValues);
  applyVariantVisibility();
  $('promptPreview').hidden = true;
  fillBatchParamSelects();
  loadPresets();
}

// ---------- gutter で行ごとに on/off を切替える text area (@ui(commentable_textarea), issue #32) ----------
// 通常の複数行 <textarea> の左に、text editor の breakpoint のような操作領域
// (gutter) を置く。行番号をクリックするとその行の有効/無効が切替わり、
// 無効行は生成時の値から除去される。隠し入力 (param-<name>) には有効行だけを
// 改行連結して保持するため、collectValues / presets / history は従来経路のまま。
// テキスト自体は常に全行編集でき、複数行文字列もそのまま入力できる。
function buildCommentableTextarea(p, hiddenEl) {
  const host = document.createElement('div');
  host.className = 'commentableTextarea';
  host.dataset.commentFor = p.name;

  const row = document.createElement('div');
  row.className = 'commentEditorRow';
  const gutter = document.createElement('div');
  gutter.className = 'commentGutter';
  gutter.setAttribute('aria-label', t('commentGutterLabel'));
  const gutterInner = document.createElement('div');
  gutterInner.className = 'commentGutterInner';
  gutter.append(gutterInner);

  const editorWrap = document.createElement('div');
  editorWrap.className = 'commentEditorWrap';
  // 無効行の背景と打ち消し線だけを描く背面レイヤ。文字は textarea 自身が
  // 描画するので、フォント計量やスクロールで表示と入力がずれない。
  const marks = document.createElement('div');
  marks.className = 'commentLineMarks';
  marks.setAttribute('aria-hidden', 'true');
  const marksInner = document.createElement('div');
  marksInner.className = 'commentLineMarksInner';
  marks.append(marksInner);
  // word wrap 時に論理行ごとの折り返し後の高さを測るミラー (非表示)。
  const measure = document.createElement('div');
  measure.className = 'commentMeasure';
  measure.setAttribute('aria-hidden', 'true');
  const ta = document.createElement('textarea');
  ta.className = 'commentEditor';
  ta.rows = /prompt|text/.test(p.name) ? 6 : 4;
  ta.wrap = 'off'; // 既定は折り返さず gutter の論理行と 1:1 を保つ
  ta.spellcheck = false;
  ta.value = String(hiddenEl.value || '');
  editorWrap.append(marks, measure, ta);
  row.append(gutter, editorWrap);
  const wrapLabel = document.createElement('label');
  wrapLabel.className = 'commentWrapToggle';
  const wrapCb = document.createElement('input');
  wrapCb.type = 'checkbox';
  wrapLabel.append(wrapCb, document.createTextNode(' ' + t('commentWrapLabel')));
  host.append(row, wrapLabel);

  let lines = ta.value.split('\n');
  let active = lines.map(() => true); // 既定では全行有効
  let wrap = false;
  let manualHeight = null; // ユーザーが resize handle で決めた高さ (px)。null なら自動伸縮
  let lastAutoHeight = 0;

  const syncScroll = () => {
    const shift = 'translateY(' + (-ta.scrollTop) + 'px)';
    gutterInner.style.transform = shift;
    marksInner.style.transform = shift;
  };
  const measureLineHeights = (cs, lh) => {
    if (!wrap) return lines.map(() => lh);
    const padX = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
    const width = Math.max(20, ta.clientWidth - padX);
    measure.style.width = width + 'px';
    measure.style.fontFamily = cs.fontFamily;
    measure.style.fontSize = cs.fontSize;
    measure.style.fontWeight = cs.fontWeight;
    measure.style.fontStyle = cs.fontStyle;
    measure.style.letterSpacing = cs.letterSpacing;
    measure.style.lineHeight = cs.lineHeight;
    measure.style.tabSize = cs.tabSize;
    measure.replaceChildren();
    for (const text of lines) {
      const d = document.createElement('div');
      d.textContent = text.length ? text : '\u200b';
      measure.appendChild(d);
    }
    return Array.from(measure.children, (d) => d.getBoundingClientRect().height || lh);
  };
  const layoutLines = () => {
    if (!ta.isConnected) return;
    const cs = getComputedStyle(ta);
    const lh = parseFloat(cs.lineHeight) || 16;
    const padTop = parseFloat(cs.paddingTop) || 0;
    const heights = measureLineHeights(cs, lh);
    const tops = [];
    let y = padTop;
    for (let i = 0; i < lines.length; i++) {
      tops.push(y);
      y += heights[i] || lh;
    }
    const gutterRows = gutterInner.children;
    for (let i = 0; i < lines.length; i++) {
      if (gutterRows[i]) gutterRows[i].style.height = (heights[i] || lh) + 'px';
    }
    marksInner.querySelectorAll('.commentLineMark').forEach((mark) => {
      const idx = Number(mark.dataset.commentMark);
      if (!(idx >= 0 && idx < lines.length)) return;
      mark.style.top = tops[idx] + 'px';
      mark.style.height = (heights[idx] || lh) + 'px';
    });
    syncScroll();
  };
  const COMMENT_MAX_AUTO_ROWS = 10;
  const autoSize = () => {
    // 手動で高さを決めていないときは行数 (word wrap 時は折り返し後) に
    // 合わせて伸縮させる。ただし最大 COMMENT_MAX_AUTO_ROWS 行までとし、
    // 超えた分はスクロールで表示する (issue #54)。
    // 手動サイズ時はその高さを維持してスクロールさせる。
    if (!ta.isConnected) return;
    // output 最大化などで非表示の間は測れない。高さ 0 を記録しない (issue #54)。
    if (!ta.clientWidth || !ta.offsetHeight) return;
    if (manualHeight !== null && manualHeight > 0) {
      ta.style.height = manualHeight + 'px';
      layoutLines();
      return;
    }
    manualHeight = null;
    const cs = getComputedStyle(ta);
    const lh = parseFloat(cs.lineHeight) || 16;
    const padY = (parseFloat(cs.paddingTop) || 0) + (parseFloat(cs.paddingBottom) || 0);
    const minH = Math.max(1, ta.rows) * lh + padY;
    const maxH = COMMENT_MAX_AUTO_ROWS * lh + padY;
    ta.style.height = 'auto';
    const contentH = Math.min(maxH, Math.max(minH, ta.scrollHeight));
    ta.style.height = contentH + 'px';
    // 横スクロールバーが出るときはその分も高さに含める (最終行の欠け防止)。
    const extra = ta.offsetHeight - ta.clientHeight;
    if (extra > 0) ta.style.height = (contentH + extra) + 'px';
    lastAutoHeight = ta.offsetHeight;
    layoutLines();
  };
  const syncGutter = () => {
    while (active.length < lines.length) active.push(true);
    active.length = lines.length;
    gutterInner.innerHTML = '';
    marksInner.innerHTML = '';
    lines.forEach((text, idx) => {
      const row = document.createElement('button');
      row.type = 'button';
      row.className = 'commentGutterLine' + (active[idx] ? '' : ' inactive');
      row.dataset.commentLine = String(idx);
      row.title = t(active[idx] ? 'commentLineActive' : 'commentLineInactive');
      row.setAttribute('aria-label', t('commentLineToggle') + ' #' + (idx + 1));
      row.setAttribute('aria-pressed', active[idx] ? 'true' : 'false');
      const num = document.createElement('span');
      num.className = 'commentGutterNum';
      num.textContent = String(idx + 1);
      const dot = document.createElement('span');
      dot.className = 'commentGutterDot';
      row.append(num, dot);
      gutterInner.appendChild(row);

      if (!active[idx]) {
        const mark = document.createElement('div');
        mark.className = 'commentLineMark inactive';
        mark.dataset.commentMark = String(idx);
        marksInner.appendChild(mark);
      }
    });
    layoutLines();
  };
  const syncHidden = () => {
    // 無効行を除いた値だけを隠し入力へ書き戻す (run のときに消去される形)。
    hiddenEl.value = lines.filter((_, idx) => active[idx]).join('\n');
    hiddenEl.dispatchEvent(new Event('input', { bubbles: true }));
  };
  ta.addEventListener('input', () => {
    const next = ta.value.split('\n');
    if (next.length !== lines.length) {
      // 増減した行だけ有効として挿入し、それ以外の行の on/off はそのまま保つ。
      let pref = 0;
      while (pref < lines.length && pref < next.length && lines[pref] === next[pref]) pref++;
      let suf = 0;
      while (suf < lines.length - pref && suf < next.length - pref
             && lines[lines.length - 1 - suf] === next[next.length - 1 - suf]) suf++;
      active.splice(pref, lines.length - pref - suf, ...Array(next.length - pref - suf).fill(true));
    }
    lines = next;
    syncGutter();
    autoSize();
    syncHidden();
  });
  ta.addEventListener('scroll', syncScroll);
  wrapCb.addEventListener('change', () => {
    wrap = wrapCb.checked;
    ta.wrap = wrap ? 'soft' : 'off';
    ta.classList.toggle('wrapOn', wrap);
    if (wrap) ta.scrollLeft = 0;
    autoSize();
  });
  gutter.addEventListener('click', (e) => {
    const row = e.target.closest('[data-comment-line]');
    if (!row || !gutter.contains(row)) return;
    const idx = parseInt(row.dataset.commentLine, 10);
    if (!(idx >= 0 && idx < active.length)) return;
    // line toggle で表示位置が text cursor へ飛ばないように、今の
    // scroll・選択範囲を保持してから同期する (issue #54)。
    const scrollTop = ta.scrollTop;
    const scrollLeft = ta.scrollLeft;
    const wasFocused = document.activeElement === ta;
    const selStart = ta.selectionStart;
    const selEnd = ta.selectionEnd;
    active[idx] = !active[idx];
    syncGutter();
    syncHidden();
    if (wasFocused) {
      ta.focus({ preventScroll: true });
      try { ta.setSelectionRange(selStart, selEnd); } catch (err) {}
    } else {
      // gutter 操作後もそのままテキスト入力を続けられるようにする。
      // preventScroll で textarea 自身のスクロールを巻き込まない。
      ta.focus({ preventScroll: true });
    }
    ta.scrollTop = scrollTop;
    ta.scrollLeft = scrollLeft;
  });
  host._refreshCommentable = () => {
    // output 最大化などで隠れていた後に再表示されたときの再計測用 (issue #54)。
    if (manualHeight !== null && manualHeight <= 0) manualHeight = null;
    autoSize();
  };
  host._syncCommentable = () => {
    // applyValues などで隠し入力が外から書き換わったら全行有効として復元する。
    const next = String(hiddenEl.value || '');
    if (next === ta.value && active.every(Boolean)) return;
    ta.value = next;
    lines = next.split('\n');
    active = lines.map(() => true);
    syncGutter();
    autoSize();
  };
  const hint = document.createElement('div');
  hint.className = 'paramHint';
  hint.textContent = t('commentLineHint');
  host.append(hint);
  syncGutter();
  // 初期状態を隠し入力へ反映しておく。
  syncHidden();
  // DOM に挿入されてから行の高さを測る。textarea の幅・高さが変わったら
  // gutter / マーカーを追従させ、ユーザーによる resize handle 操作を検出する。
  requestAnimationFrame(() => {
    if (!ta.isConnected) return;
    autoSize();
    if (typeof ResizeObserver === 'function') {
      let lastW = ta.clientWidth;
      let lastH = ta.offsetHeight;
      const ro = new ResizeObserver(() => {
        if (!ta.isConnected) return;
        const w = ta.clientWidth;
        const h = ta.offsetHeight;
        // 非表示中 (output 最大化など) の 0 サイズは手動サイズとして
        // 記録しない。再表示時に高さ 0 で潰れるのを防ぐ (issue #54)。
        if (!w || !h) return;
        if (w === lastW && h === lastH) return;
        const widthChanged = w !== lastW;
        lastW = w;
        lastH = h;
        if (manualHeight === null && lastAutoHeight > 0 && Math.abs(h - lastAutoHeight) > 1) {
          // resize handle のドラッグで高さが変わった → 手動サイズとして固定。
          manualHeight = h;
          ta.style.height = manualHeight + 'px';
        } else if (manualHeight !== null && Math.abs(h - manualHeight) > 1) {
          // ドラッグ中の連続的な高さ変更を追従。
          manualHeight = h;
          ta.style.height = manualHeight + 'px';
        }
        layoutLines();
        if (widthChanged && manualHeight === null) autoSize();
      });
      ro.observe(ta);
    }
  });
  return host;
}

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
        hostOpenColorPicker(sw, inp.value, (hex) => {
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
  // 固定 inputs ディレクトリからのアセット選択 (よく使う画像等)。
  const assetSel = document.createElement('select');
  assetSel.className = 'assetSelect';
  assetSel.dataset.assetFor = p.name;
  assetSel.dataset.assetKind = kind;
  assetSel.title = t('inputsDirectory') + ' (' + t('openDirTitle') + ')';
  const assetHead = document.createElement('option');
  assetHead.value = '';
  assetHead.textContent = t('inputAssets') + '…';
  assetSel.appendChild(assetHead);
  tools.appendChild(assetSel);
  const assetBtn = document.createElement('button');
  assetBtn.type = 'button'; assetBtn.className = 'miniBtn';
  assetBtn.dataset.useAsset = p.name;
  assetBtn.textContent = t('useAsset');
  assetBtn.title = 'Upload an asset from the fixed inputs directory to ComfyUI and select it';
  assetBtn.addEventListener('click', async () => {
    const name = assetSel.value;
    if (!name) { status(t('noInputAssets')); return; }
    const server = $('server').value.replace(/\/+$/, '');
    assetBtn.disabled = true;
    try {
      const resp = await fetch('/api/generate/upload-asset', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ server, name, persist: persistUploadEnabled() }),
      });
      const data = await resp.json().catch(() => null);
      if (!resp.ok || !data || !data.value) {
        throw new Error((data && data.error) || ('HTTP ' + resp.status));
      }
      setFileParamValue(p.name, data.value);
      status('');
    } catch (e) {
      status('error: ' + t('saveOutputFailed', { msg: e.message }));
    } finally {
      assetBtn.disabled = false;
    }
  });
  tools.appendChild(assetBtn);
  if (inputAssetsCache) fillAssetSelects();
  else loadInputAssets().catch(() => {});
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
  const vk = mediaKindOfFilename(fileRefParts(v).name);
  if (v && vk && (pk === 'file' || pk === vk) && thumbTagMatches(thumb, vk)) {
    const server = $('server').value.replace(/\/+$/, '');
    thumb.src = fileRefViewUrl(server, v);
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
      btn.textContent = p.name
        + (p.name === lastFileParamName ? ' (last used)' : '')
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
  // 既定は temp 配置 (ephemeral)。"永続化する" 設定のときだけ input へ保存する。
  const placement = persistUploadEnabled() ? 'input' : 'temp';
  const resp = await fetch('/api/generate/upload-image?server=' + encodeURIComponent(server)
    + '&type=' + placement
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
  status('uploading ' + (file.name || 'image') + '…');
  try {
    const value = await uploadImageRaw(file);
    setFileParamValue(name, value);
    refreshAllFileCandidates();
    status('uploaded → ' + value + ' (' + (sourceLabel || file.name) + ')');
  } catch (e) {
    status('error: upload failed: ' + e.message);
  }
}
// 画像リストの要素 (index 指定) または末尾へアップロード結果を入れる。
async function uploadImageFileToList(name, file, sourceLabel, index) {
  status('uploading ' + (file.name || 'image') + '…');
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
    status('uploaded → ' + value + ' (' + (sourceLabel || file.name) + ')');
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
// 出力画像→入力チェーンは file param の「Use latest output」に集約したため、
// 履歴カード / 拡大表示からの画像 input チェーンは廃止 (投入先が分かりにくかった)。

// ---------- values <-> controls ----------
function syncParamControl(p) {
  if (!p) return;
  const el = $('param-' + p.name);
  if (!el) return;
  const t = paramTypeOf(p);
  // plugin が mount 済みのパラメータ (custom / 同梱 color-picker 等) は
  // 隠し入力の値をプラグインへ渡して同期する。以後はホスト側コントロールの同期は行わない。
  const rec = customWidgetInstances.get(p.name);
  if (t.widget === 'custom' || rec) {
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
  if (kind === 'str' && t.widget === 'commentable_textarea') {
    const host = document.querySelector('[data-comment-for="' + p.name + '"]');
    if (host && host._syncCommentable) host._syncCommentable(true);
  }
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
    if (!['int', 'float', 'seed'].includes(t.kind)) continue;
    const v = values[p.name];
    if (v === undefined) continue;
    let bad = null;
    if (t.kind === 'seed' && (!Number.isSafeInteger(v) || v < 0 || v >= SEED_MODULUS)) {
      bad = p.name + ': seed must be an integer from 0 through ' + (SEED_MODULUS - 1);
    } else if (t.kind === 'int' && !Number.isInteger(v)) bad = p.name + ': ' + v + ' is not an integer';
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

// 実際に投げる値。seed mode は widget から選択し、Run ごとに実値化する。
function collectValues() {
  const values = {};
  for (const p of recipe.params || []) {
    const el = $('param-' + p.name);
    if (!el) continue;
    const kind = el.dataset.kind;
    if (kind === 'bool') { values[p.name] = el.checked; continue; }
    if (kind === 'list') { values[p.name] = collectListValue(el); continue; }
    if (kind === 'seed') {
      if (seedModeFor(p.name, p) === 'random') {
        values[p.name] = randomSeedValue();
        continue;
      }
      if (el.value === '') { values[p.name] = Number.NaN; continue; }
      values[p.name] = parseInt(el.value, 10); continue;
    }
    if (kind === 'int') {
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

function collectCurrentSeedModes() {
  const modes = {};
  for (const p of (recipe && recipe.params) || []) {
    if (paramTypeOf(p).kind === 'seed') modes[p.name] = seedModeFor(p.name, p);
  }
  return modes;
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
// Run で使った seed を表示し、increment mode は次の実行値へ進める。
function writeBackSeedValues(values, overrides) {
  for (const p of (recipe && recipe.params) || []) {
    if (paramTypeOf(p).kind !== 'seed') continue;
    const el = $('param-' + p.name);
    if (!el || values[p.name] === undefined) continue;
    const mode = seedModeFor(p.name, p);
    if (mode === 'increment') {
      el.value = String(nextSeedValue(values[p.name]));
    } else if (mode === 'random' || (overrides && Object.prototype.hasOwnProperty.call(overrides, p.name))) {
      el.value = String(values[p.name]);
    }
    updateSeedModeControl(p.name);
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
  if (t.dataset && t.dataset.seedModeFor) {
    updateSeedModeControl(t.dataset.seedModeFor);
    storeSeedModes(collectCurrentSeedModes());
    $('promptPreview').hidden = true;
  }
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
    const mode = $('param-' + ds.diceFor + '-mode');
    if (mode) {
      mode.value = 'fixed';
      updateSeedModeControl(ds.diceFor);
      storeSeedModes(collectCurrentSeedModes());
    }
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
  } else if (ds.useLatest) {
    const entry = latestOutputEntry;
    if (!entry) {
      status('error: no generated image yet — generate once, then “Use latest output” can chain it');
      return;
    }
    useAsInputForParam(ds.useLatest, { historyId: entry.id, imageIndex: 0 });
  }
});

$('resetParamsBtn').addEventListener('click', () => {
  if (!confirm(t('resetConfirm'))) return;
  try { localStorage.removeItem('comfyc-generate-values:' + recipeValuesKey()); } catch (e) {}
  try { localStorage.removeItem(seedModesKey()); } catch (e) {}
  buildForm(null);
  storeLastSession();
  status('params reset to recipe defaults');
});

// ---------- generate ----------
function setProgress(pct, show) {
  const clamped = Math.max(0, Math.min(100, Math.round(pct || 0)));
  const wrap = $('progressWrap');
  // display ではなく visibility で切り替え、進捗バーの有無でフォームがズレないようにする (issue #27)
  wrap.classList.toggle('active', !!show);
  wrap.setAttribute('aria-valuenow', String(clamped));
  $('progressBar').style.width = clamped + '%';
  const pctEl = $('progressPct');
  if (pctEl) pctEl.textContent = show ? clamped + '%' : '';
}

// issue #40: 全経路が .chanpuru の値つき再 compile (`/api/generate/run`) を使う。
function compileRunTarget(snapshot) {
  return snapshot ? (snapshot.target || {}) : activeTarget();
}

function compileError(respText) {
  let detail = respText;
  try {
    detail = (JSON.parse(respText).diagnostics || []).map(d => d.code + ': ' + d.message).join('\n') || detail;
  } catch (e) {}
  return new Error('compile failed: ' + detail);
}

async function compileSourceDescriptor(source, graph, projectDir, values) {
  const server = $('server').value.replace(/\/+$/, '');
  const body = { source, values: values || {}, server, preview: true };
  if (graph) body.graph = graph;
  if (projectDir) body.projectDir = projectDir;
  const resp = await fetch('/api/generate/run', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify(body),
  });
  if (!resp.ok) throw compileError(await resp.text());
  const data = await resp.json();
  return data.descriptor;
}

async function loadChanpuruSource() {
  const source = $('chanpuruSource').value;
  if (!source.trim()) {
    status('error: paste or choose a .chanpuru source first');
    $('chanpuruSource').focus();
    return;
  }
  const graph = $('sourceGraphInput').value.trim() || null;
  const projectDir = $('sourceProjectDirInput').value.trim() || null;
  const button = $('loadChanpuruBtn');
  button.disabled = true;
  status('compiling .chanpuru source…');
  try {
    const descriptor = await compileSourceDescriptor(source, graph, projectDir, {});
    const name = (descriptor.meta && descriptor.meta.name) || graph || 'source';
    loadRecipeObject(descriptor, 'source: ' + name, null);
    currentSource = source;
    currentGraph = graph;
    currentProjectDir = projectDir;
    currentRecipeLabel = name;
    $('saveName').value = name;
    updateBanner('source: ' + name);
    storeLastSession();
    status('loaded .chanpuru (' + name + ')');
  } catch (e) {
    status('error loading .chanpuru: ' + e.message);
  } finally {
    button.disabled = false;
  }
}

$('loadChanpuruBtn').addEventListener('click', loadChanpuruSource);
$('sourceFileInput').addEventListener('change', async (e) => {
  const file = e.target.files && e.target.files[0];
  if (!file) return;
  try {
    $('chanpuruSource').value = await file.text();
    status('loaded source text from ' + file.name + ' — click Load source into Generate to compile it');
  } catch (err) {
    status('error reading .chanpuru file: ' + err.message);
  } finally {
    e.target.value = '';
  }
});

// ---------- 画像を topbar / recipe 領域へドロップして metadata から recipe を読む ----------
// PNG の tEXt/zTXt/iTXt チャンク (ComfyUI は "workflow"/"prompt" キー) から workflow JSON を取り出し、
// Rust 側 extract_embedded_source と同じ優先順位で同梱ソース (comfyc-source/1) を抽出する。
async function inflatePngBytes(bytes) {
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('deflate'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}
function pngChunkText(keyword, payload, isCompressed) {
  return isCompressed ? inflatePngBytes(payload) : Promise.resolve(payload);
}
async function parsePngTexts(buf) {
  const bytes = new Uint8Array(buf);
  const sig = [137, 80, 78, 71, 13, 10, 26, 10];
  if (bytes.length < 8 || !sig.every((b, i) => bytes[i] === b)) return null;
  const dec = new TextDecoder('utf-8');
  const texts = {};
  let off = 8;
  while (off + 8 <= bytes.length) {
    const len = (bytes[off] << 24) | (bytes[off + 1] << 16) | (bytes[off + 2] << 8) | bytes[off + 3];
    const type = dec.decode(bytes.slice(off + 4, off + 8));
    const dataStart = off + 8;
    const data = bytes.slice(dataStart, dataStart + len);
    if (type === 'IEND') break;
    if (type === 'tEXt' || type === 'zTXt' || type === 'iTXt') {
      const nul = data.indexOf(0);
      if (nul > 0) {
        const keyword = dec.decode(data.slice(0, nul));
        let payload = data.slice(nul + 1);
        let compressed = false;
        if (type === 'zTXt') { compressed = payload[0] === 0; payload = payload.slice(1); }
        if (type === 'iTXt') {
          compressed = payload[0] === 1;
          payload = payload.slice(2);
          const langEnd = payload.indexOf(0);
          if (langEnd >= 0) {
            const rest = payload.slice(langEnd + 1);
            const transEnd = rest.indexOf(0);
            payload = transEnd >= 0 ? rest.slice(transEnd + 1) : rest;
          }
        }
        texts[keyword] = dec.decode(await pngChunkText(keyword, payload, compressed));
      }
    }
    off = dataStart + len + 4;
  }
  return texts;
}
// Rust extract_embedded_source (comfyc-emit) と同じ優先順位・条件で {text, graph, filename} を返す。
function extractEmbeddedSourceFromWorkflow(root) {
  if (!root || typeof root !== 'object') return null;
  const isSourceText = (v) => typeof v === 'string' && v.trim();
  const pick = (obj) => {
    if (!obj || typeof obj !== 'object') return null;
    const text = isSourceText(obj.text);
    if (!text) return null;
    return {text, graph: obj.graph || null, filename: obj.filename || null};
  };
  const extra = pick((((root.extra || {}).comfyc || {}).source));
  if (extra && ((root.extra.comfyc.source.format || '') === 'comfyc-source/1')) return extra;
  const nodes = Array.isArray(root.nodes) ? root.nodes : [];
  const noteText = (node) => {
    if (!node || (node.type !== 'Note' && node.type !== 'MarkdownNote')) return null;
    const v = node.widgets_values && node.widgets_values[0];
    return isSourceText(v) ? v : null;
  };
  for (const node of nodes) {
    const text = noteText(node);
    if (!text) continue;
    const meta = node.properties && node.properties.comfyc_source;
    if (meta && (meta.format || '') === 'comfyc-source/1') {
      return {text, graph: meta.graph || null, filename: meta.filename || null};
    }
  }
  const chanpuruNotes = nodes.map(noteText).filter((t) => t && t.includes('pub graph'));
  if (chanpuruNotes.length === 1) return {text: chanpuruNotes[0], graph: null, filename: null};
  return null;
}
async function extractChanpuruFromImageFile(file) {
  const buf = await file.arrayBuffer();
  let texts = await parsePngTexts(buf);
  if (!texts && /\.(json)$/i.test(file.name || '')) {
    texts = {workflow: new TextDecoder('utf-8').decode(buf)};
  }
  if (!texts) return null;
  for (const key of ['workflow', 'prompt']) {
    if (!texts[key]) continue;
    try {
      const found = extractEmbeddedSourceFromWorkflow(JSON.parse(texts[key]));
      if (found) return found;
    } catch (e) { /* 次のキーへ */ }
  }
  return null;
}
async function fileFromDataTransfer(dt) {
  if (!dt) return null;
  if (dt.files && dt.files.length) return dt.files[0];
  // ページ内画像 (サムネイル等) のドラッグでは File が無く URI が渡るので、同一オリジンなら取得する。
  let uri = '';
  try { uri = (dt.getData('text/uri-list') || dt.getData('text/plain') || '').trim(); } catch (e) {}
  if (!uri) return null;
  uri = uri.split(/\r?\n/).filter((l) => l && !l.startsWith('#'))[0] || '';
  if (!uri) return null;
  try {
    const url = new URL(uri, location.href);
    if (url.origin !== location.origin) return null;
    const resp = await fetch(url.href);
    if (!resp.ok) return null;
    const name = decodeURIComponent(url.pathname.split('/').pop() || 'dropped.png');
    return new File([await resp.blob()], name);
  } catch (e) { return null; }
}
async function loadRecipeFromDroppedImage(dt) {
  const file = await fileFromDataTransfer(dt);
  if (!file) { status(t('dropImageRecipeNone')); return; }
  try {
    const found = await extractChanpuruFromImageFile(file);
    if (!found) { status(t('dropImageRecipeNone')); return; }
    $('chanpuruSource').value = found.text;
    $('sourceGraphInput').value = found.graph || '';
    setSidebarFolded(false);
    await loadChanpuruSource();
    if (currentSource === found.text) {
      status(t('dropImageRecipeLoaded', {name: found.filename || found.graph || file.name}));
    }
  } catch (e) {
    status(t('dropImageRecipeFailed', {msg: e.message}));
  }
}
(function initRecipeImageDropZones() {
  const zones = [document.querySelector('.topbar'), $('recipeSidebar')].filter(Boolean);
  const clearHover = () => zones.forEach((z) => z.classList.remove('dropRecipeHover'));
  for (const zone of zones) {
    zone.addEventListener('dragenter', (e) => { e.preventDefault(); zone.classList.add('dropRecipeHover'); });
    zone.addEventListener('dragover', (e) => { e.preventDefault(); zone.classList.add('dropRecipeHover'); });
    zone.addEventListener('dragleave', (e) => {
      if (!e.relatedTarget || !zone.contains(e.relatedTarget)) zone.classList.remove('dropRecipeHover');
    });
    zone.addEventListener('drop', (e) => {
      e.preventDefault();
      e.stopPropagation();
      clearHover();
      loadRecipeFromDroppedImage(e.dataTransfer);
    });
  }
})();

async function compilePrompt(values, snapshot) {
  const target = compileRunTarget(snapshot);
  const server = $('server').value.replace(/\/+$/, '');
  const body = { ...target, values, server, preview: true };
  const resp = await fetch('/api/generate/run', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify(body),
  });
  if (!resp.ok) throw compileError(await resp.text());
  const data = await resp.json();
  return data.prompt;
}

$('previewBtn').addEventListener('click', async () => {
  if (!recipe) return;
  try {
    const prompt = await compilePrompt(collectValues(), null);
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
    status(prefix + 'done in ' + fmtDuration(job.durationMs) + (job.promptId ? ' — prompt ' + job.promptId : ''));
    return job;
  }
}

async function waitForJob(jobId, labelPrefix) {
  const prefix = labelPrefix ? labelPrefix + ' — ' : '';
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
    if (job.status === 'cancelled') {
      throw new Error('cancelled');
    }
    if (job.status !== 'succeeded') {
      throw new Error('execution failed: ' + (job.error || JSON.stringify(job.entry)));
    }
    setProgress(100, true);
    status(prefix + 'done in ' + fmtDuration(job.durationMs) + (job.promptId ? ' — prompt ' + job.promptId : ''));
    return job;
  }
}

// 値つき再 compile → job 投入 → 完了待ち (issue #40)。
async function compileAndWait(values, meta, labelPrefix, snapshot) {
  const target = compileRunTarget(snapshot);
  const server = $('server').value.replace(/\/+$/, '');
  const prefix = labelPrefix ? labelPrefix + ' — ' : '';
  status(prefix + 'compiling with values...');
  const resp = await fetch('/api/generate/run', {
    method: 'POST',
    headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({
      ...target,
      values,
      server,
      timeoutSecs: 600,
      meta,
    }),
  });
  if (!resp.ok) throw compileError(await resp.text());
  const data = await resp.json();
  // 実行中リクエストへ jobId を登録し、キュー一覧からのキャンセルを可能にする (issue #64)。
  const runningReq = snapshot || runningGenRequest;
  if (runningReq) {
    runningReq.jobId = data.jobId;
    renderGenQueue();
  }
  // compile 中にキャンセルされていた場合は、投入直後に取り消す。
  if (runningReq && runningReq.cancelRequested) {
    try { await fetch('/api/jobs/' + encodeURIComponent(data.jobId) + '/cancel', { method: 'POST' }); } catch (e) {}
  }
  return { ...(await waitForJob(data.jobId, labelPrefix)), prompt: data.prompt };
}

// 1回分の生成 (compile-per-run → 履歴反映)。batch / enqueue の各回もこれを使う。
// snapshot を渡すと、キューに入れた時点の values で実行する (issue #22)。
// batch 等 snapshot 無しの回も実行中リクエストとして一覧に出し、キャンセルできる (issue #64)。
async function runOne(overrides, metaExtra, runLabel, snapshot) {
  const synthetic = snapshot ? null : {
    id: ++genSeq,
    name: currentRecipeLabel || '(recipe)',
    time: new Date().toLocaleTimeString(),
    values: collectValues(), target: activeTarget(), label: currentRecipeLabel,
    syncSeedWidget: true,
  };
  if (synthetic) { runningGenRequest = synthetic; renderGenQueue(); }
  try {
    return await runOneInner(overrides, metaExtra, runLabel, synthetic || snapshot);
  } finally {
    if (synthetic && runningGenRequest === synthetic) {
      runningGenRequest = null;
      renderGenQueue();
    }
  }
}
async function runOneInner(overrides, metaExtra, runLabel, snapshot) {
  const values = { ...(snapshot ? snapshot.values : collectValues()), ...(overrides || {}) };
  const invalid = validateValues(values);
  if (invalid) throw new Error(invalid);
  status((runLabel ? runLabel + ' — ' : '') + 'compiling params...');
  const target = compileRunTarget(snapshot);
  const recipeName = snapshot ? snapshot.label : currentRecipeLabel;
  const recipeId = target.recipeId || null;
  const meta = {
    recipeName,
    recipeId,
    target: target.recipeId || (target.source ? 'source:' + recipeName : null),
    source: target.source || null,
    projectDir: target.projectDir || null,
    label: recipeName,
    values,
    primaryNode: primaryOutputNode(null, recipe),
    ...(metaExtra || {}),
  };
  const result = await compileAndWait(values, meta, runLabel, snapshot);
  const job = result;
  if (!snapshot || snapshot.syncSeedWidget) {
    writeBackSeedValues(values, overrides);
    storeValues(collectRawValues());
    storeSeedModes(collectCurrentSeedModes());
  }
  // サーバ側で履歴に記録済みのはず。取り直してギャラリーへ反映する。
  const refreshed = await refreshHistory();
  if (!refreshed) {
    // 履歴 API が届かない場合はジョブ結果からローカルに仮表示する
    historyEntries.unshift({
      id: 'local-' + job.id,
      createdAt: Math.floor(Date.now() / 1000),
      server: $('server').value.replace(/\/+$/, ''),
      promptId: job.promptId || null,
      target: meta.target,
      source: meta.source,
      recipeName,
      label: recipeName,
      values,
      primaryNode: meta.primaryNode,
      durationMs: job.durationMs || null,
      batch: (metaExtra && metaExtra.batch) || null,
      outputs: (job.images || []).map(img => ({...img})),
    });
    latestOutputEntry = historyEntries[0];
    historyTotal = historyEntries.length;
    historyPage = 1;
    historyTotalPages = 1;
    renderHistory();
  }
  return job;
}

// enqueue した時点のフォーム値と compile 対象をスナップショットとして残す。
// 実行中にフォームを書き換えても、積んだ順にその時点の入力が走る。
function captureGenRequest() {
  return {
    id: ++genSeq,
    name: currentRecipeLabel || '(recipe)',
    time: new Date().toLocaleTimeString(),
    values: collectValues(),
    target: activeTarget(),
    label: currentRecipeLabel,
    syncSeedWidget: false,
  };
}

function updateGenerateButton() {
  // Generate ボタンは top bar の 1 つだけ (Parameters 内の重複ボタンは削除)。
  const top = $('topGenerateBtn');
  if (!top) return;
  const pending = genQueue.length;
  const text = generating
    ? (pending ? t('genEnqueueCount', { count: pending }) : t('genRunning'))
    : t('generateBtn');
  const title = generating ? t('genEnqueueTitle') : '';
  top.disabled = !recipe || batchRunning;
  top.textContent = text;
  top.title = title || t('topGenerateTitle');
  top.setAttribute('aria-label', title || t('generateBtn'));
}

// 生成待ちの一覧を描画する。実行中の 1 件も先頭に含め (issue #64)、
// 待ち・実行中のどちらも各行から個別にキャンセルできる。
// パネルは既定で閉じ、トグルで必要なときだけ開く (issue #27: 先頭 widget を隠さない)。
let queuePanelOpen = false;
let genQueueDetailId = null;
function genQueueItems() {
  return [...(runningGenRequest ? [runningGenRequest] : []), ...genQueue];
}
function genQueueVisibleCount() { return genQueueItems().length; }
function openGenQueueDetail(id) {
  const req = genQueueItems().find(r => r.id === id);
  if (!req) return;
  const isRunning = runningGenRequest === req;
  genQueueDetailId = id;
  const overlay = $('genQueueDetail');
  if (!overlay) return;
  $('genQueueDetailMeta').textContent = t(isRunning ? 'genRunningItem' : 'genQueueItem', { id: req.id, name: req.name, time: req.time });
  $('genQueueDetailValues').textContent = JSON.stringify(req.values || {}, null, 2);
  const cancel = $('genQueueDetailCancel');
  cancel.textContent = req.cancelRequested ? t('genRunningCancelling', { id: req.id }) : t('genQueueCancel');
  cancel.disabled = !!req.cancelRequested;
  cancel.title = t(isRunning ? 'genRunningCancelTitle' : 'genQueueCancelTitle', { id: req.id });
  cancel.setAttribute('aria-label', cancel.title);
  cancel.onclick = () => { if (isRunning) cancelRunningGen(req.id); else cancelQueuedGen(req.id); };
  overlay.classList.remove('hidden');
}
function closeGenQueueDetail() {
  genQueueDetailId = null;
  const overlay = $('genQueueDetail');
  if (overlay) overlay.classList.add('hidden');
}
$('genQueueDetailClose').addEventListener('click', closeGenQueueDetail);
$('genQueueDetail').addEventListener('click', (e) => {
  if (e.target === $('genQueueDetail')) closeGenQueueDetail();
});
function renderGenQueue() {
  const panel = $('genQueuePanel');
  if (!panel) return;
  if (genQueueVisibleCount() === 0) queuePanelOpen = false;
  // 詳細表示中の項目が終了 / キャンセルされたら詳細も閉じる (issue #57)。
  if (genQueueDetailId !== null && !genQueueItems().some(r => r.id === genQueueDetailId)) {
    closeGenQueueDetail();
  }
  panel.classList.toggle('hidden', !queuePanelOpen || genQueueVisibleCount() === 0);
  const toggle = $('genQueueToggle');
  if (toggle) {
    toggle.classList.toggle('hidden', genQueueVisibleCount() === 0);
    toggle.setAttribute('aria-expanded', String(queuePanelOpen && genQueueVisibleCount() > 0));
    toggle.title = t('genQueueToggleTitle');
    const countEl = $('genQueueToggleCount');
    if (countEl) countEl.textContent = String(genQueueVisibleCount());
  }
  const list = $('genQueueList');
  if (!list) return;
  list.innerHTML = '';
  for (const req of genQueueItems()) {
    const isRunning = runningGenRequest === req;
    const row = document.createElement('div');
    row.className = 'genQueueItem';
    // ラベルをクリックすると積んだ時点の入力値の詳細が開く (issue #57)。
    const label = document.createElement('button');
    label.type = 'button';
    label.className = 'genQueueLabel genQueueLabelBtn';
    label.textContent = t(isRunning ? 'genRunningItem' : 'genQueueItem', { id: req.id, name: req.name, time: req.time });
    label.title = t('genQueueDetailOpen', { id: req.id });
    label.setAttribute('aria-label', label.title);
    label.addEventListener('click', () => openGenQueueDetail(req.id));
    const cancel = document.createElement('button');
    cancel.type = 'button';
    cancel.className = 'secondary small genQueueCancel';
    cancel.textContent = req.cancelRequested ? t('genRunningCancelling', { id: req.id }) : t('genQueueCancel');
    cancel.disabled = !!req.cancelRequested;
    cancel.title = t(isRunning ? 'genRunningCancelTitle' : 'genQueueCancelTitle', { id: req.id });
    cancel.setAttribute('aria-label', cancel.title);
    if (isRunning) {
      cancel.addEventListener('click', () => cancelRunningGen(req.id));
    } else {
      cancel.addEventListener('click', () => cancelQueuedGen(req.id));
    }
    row.appendChild(label);
    row.appendChild(cancel);
    list.appendChild(row);
  }
  const count = $('genQueueCount');
  if (count) count.textContent = String(genQueueVisibleCount());
}

$('genQueueToggle').addEventListener('click', () => {
  queuePanelOpen = !queuePanelOpen && genQueueVisibleCount() > 0;
  renderGenQueue();
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && genQueueDetailId !== null) {
    closeGenQueueDetail();
    return;
  }
  if (e.key === 'Escape' && queuePanelOpen) {
    queuePanelOpen = false;
    renderGenQueue();
  }
});

function cancelQueuedGen(id) {
  const i = genQueue.findIndex(r => r.id === id);
  if (i < 0) return;
  const [removed] = genQueue.splice(i, 1);
  updateGenerateButton();
  renderGenQueue();
  status(t('genQueueCancelled', { id: removed.id }));
}

// 実行中の生成をキャンセルする (issue #64): サーバへ /interrupt を要求し、
// ポーリング側が cancelled を検知して次へ進む。jobId がまだ無ければ
// compileAndWait が投入直後にキャンセル要求を送るよう印だけ付けておく。
async function cancelRunningGen(id) {
  const req = runningGenRequest;
  if (!req || req.id !== id || req.cancelRequested) return;
  req.cancelRequested = true;
  renderGenQueue();
  status(t('genRunningCancelling', { id: req.id }));
  if (req.jobId) {
    try {
      const resp = await fetch('/api/jobs/' + encodeURIComponent(req.jobId) + '/cancel', { method: 'POST' });
      if (!resp.ok && resp.status !== 409) throw new Error('HTTP ' + resp.status + ' ' + (await resp.text()));
    } catch (e) {
      status(t('genRunningCancelling', { id: req.id }) + ' (' + e.message + ')');
    }
  }
  renderGenQueue();
}

// キューを FIFO で 1 件ずつ捌く (issue #22)。
async function generateNext(req) {
  generating = true;
  runningGenRequest = req;
  setProgress(2, true);
  updateGenerateButton();
  renderGenQueue();
  try {
    await runOne({}, null, null, req);
  } catch (e) {
    status(e.message === 'cancelled' ? t('genRunningCancelled', { id: req.id }) : 'error: ' + e.message);
  } finally {
    if (runningGenRequest === req) runningGenRequest = null;
    if (genQueue.length) {
      const next = genQueue.shift();
      updateGenerateButton();
      renderGenQueue();
      generateNext(next);
    } else {
      generating = false;
      updateGenerateButton();
      renderGenQueue();
      setTimeout(() => setProgress(0, false), 1200);
    }
  }
}

function generate() {
  if (batchRunning || !recipe) return;
  const req = captureGenRequest();
  if (generating) {
    genQueue.push(req);
    updateGenerateButton();
    renderGenQueue();
    status(t('genQueued', { count: genQueue.length }));
    return;
  }
  req.syncSeedWidget = true;
  generateNext(req);
}
$('topGenerateBtn').addEventListener('click', generate);
document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && e.target === $('chanpuruSource')) {
    e.preventDefault();
    loadChanpuruSource();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !batchRunning) {
    e.preventDefault();
    generate();
  }
});

// ---------- batch / sweep / auto ----------
function setBatchRunning(on) {
  batchRunning = on;
  $('batchRun').disabled = on || !recipe;
  $('batchStop').disabled = !on;
  updateGenerateButton();
}
function seedOverrides(incrementOffset) {
  const overrides = {};
  for (const p of recipe.params || []) {
    if (paramTypeOf(p).kind !== 'seed') continue;
    if (Number.isInteger(incrementOffset) && seedModeFor(p.name, p) === 'increment') {
      const el = $('param-' + p.name);
      const start = el && Number.isSafeInteger(parseInt(el.value, 10)) ? parseInt(el.value, 10) : 0;
      overrides[p.name] = (start + incrementOffset) % SEED_MODULUS;
    } else {
      overrides[p.name] = randomSeedValue();
    }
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
      runs.push({ label: 'run ' + (i + 1), overrides: vary ? seedOverrides(i) : {} });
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
  repeat: 'batchModeHelpRepeat',
  sweepNumeric: 'batchModeHelpSweepNumeric',
  sweepEnum: 'batchModeHelpSweepEnum',
  sweepList: 'batchModeHelpSweepList',
  sweepBool: 'batchModeHelpSweepBool',
  auto: 'batchModeHelpAuto',
};
function updateBatchModeHelp() {
  const el = $('batchModeHelp');
  if (el) el.textContent = BATCH_MODE_HELP[$('batchMode').value] ? t(BATCH_MODE_HELP[$('batchMode').value]) : '';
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
  const images = detail.outputs || entry.outputs || [];
  const recipeId = detail.recipeId || entry.recipeId || null;
  const recipeName = detail.recipeName || entry.recipeName || '';
  $('histDetailTitle').textContent = recipeName || detail.label || entry.label || '(generation)';
  $('histDetailMeta').textContent = [
    fmtDate(detail.createdAt || entry.createdAt),
    fmtDuration(detail.durationMs || entry.durationMs),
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
  const actionEntry = Object.assign({}, entry, { values });
  actions.appendChild(mkDetailBtn('Reuse inputs', () => reuseEntryInputs(actionEntry), {
    title: 'Restore the target .chanpuru and inputs of this generation (recompiled on Run)',
  }));
  actions.appendChild(mkDetailBtn('Save as preset', () => saveHistoryAsPreset(actionEntry), {
    title: 'Save these values as a preset for the target recipe',
  }));
  actions.appendChild(mkDetailBtn('Delete', () => deleteEntry(entry), {danger: true}));

  const promptHost = $('histDetailPrompt');
  promptHost.innerHTML = '';
  const note = document.createElement('div');
  note.className = 'muted';
  note.style.marginTop = '.5rem';
  note.textContent = 'Run recompiles .chanpuru from the recorded target + values (prompt JSON is not stored).';
  promptHost.appendChild(note);
}

// history エントリ共通の操作 (カードと詳細ビューから使う)
// 復元 = target (tree recipe id または handoff source) + values の再 compile。
async function loadEntryTarget(entry) {
  const target = entry.target || entry.recipeId || '';
  if (entry.source) {
    const desc = await compileSourceDescriptor(entry.source, null, entry.projectDir || null, {});
    loadRecipeObject(desc, 'history: ' + (entry.recipeName || 'generation'), null);
    currentSource = entry.source;
    currentProjectDir = entry.projectDir || null;
    currentRecipeLabel = entry.recipeName || currentRecipeLabel;
    return;
  }
  if (!target) throw new Error('this history entry has no target to recompile');
  const resp = await fetch('/api/generate/recipes/' + encodeURIComponent(target));
  if (!resp.ok) throw new Error('target recipe not found: HTTP ' + resp.status);
  const d = await resp.json();
  loadRecipeObject(d.descriptor || d.recipe, 'recipe: ' + target, null);
  currentEntryId = target;
}

async function reuseEntryInputs(entry) {
  closeHistoryDetail();
  try {
    await loadEntryTarget(entry);
    applyValues(entry.values || {});
    storeValues(collectRawValues());
    status('restored inputs from ' + fmtDate(entry.createdAt) + ' (' + (entry.recipeName || 'generation') + ')');
    window.scrollTo({top: 0, behavior: 'smooth'});
  } catch (e) {
    status('error: failed to reuse inputs: ' + e.message);
  }
}

async function saveHistoryAsPreset(entry) {
  closeHistoryDetail();
  try {
    const target = entry.target || entry.recipeId || ('source:' + (entry.recipeName || 'preset'));
    const resp = await fetch('/api/generate/presets', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: JSON.stringify({
        name: (entry.recipeName || 'preset') + ' · ' + fmtDate(entry.createdAt),
        target,
        source: entry.source || null,
        values: entry.values || {},
      }),
    });
    if (!resp.ok) throw new Error(await resp.text());
    await loadLibrary();
    status('saved history values as preset');
  } catch (e) {
    status('error: failed to save preset: ' + e.message);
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
    await refreshHistory(historyPage);
  } catch (e) {
    status('error: failed to delete history entry: ' + e.message);
  }
}

// 代表出力: graph の return value から合成された sink (PreviewImage / PreviewAudio) を優先する。
// 明示的な output node だけの場合は最初の output を使う。
function primaryOutputNode(prompt, rec) {
  const r = rec || recipe;
  const outs = (r && r.outputs) || [];
  if (!outs.length) return null;
  const isReturnSink = o => {
    const node = prompt && prompt[o.node || o.json_id];
    const cls = node && node.class_type;
    return cls === 'PreviewImage' || cls === 'PreviewAudio';
  };
  const primary = outs.find(isReturnSink) || outs[0];
  return primary ? (primary.node || primary.json_id || null) : null;
}

// 履歴エントリの代表画像 index (primaryNode が無い / 見つからない場合は先頭)。
function representativeImageIndex(entry) {
  const imgs = (entry && entry.outputs) || [];
  if (!imgs.length) return -1;
  const primary = entry.primaryNode;
  if (primary) {
    const i = imgs.findIndex(im => im.node === primary);
    if (i >= 0) return i;
  }
  return 0;
}

function setHistoryCompact(on) {
  historyCompact = !!on;
  const pane = $('historyPane');
  if (pane) pane.classList.toggle('histCompact', historyCompact);
  const btn = $('historyCompactBtn');
  if (btn) {
    btn.textContent = t(historyCompact ? 'historyCompactOn' : 'historyCompactOff');
    btn.title = t(historyCompact ? 'historyCompactOn' : 'historyCompactOff');
  }
  try { localStorage.setItem('comfyc-generate-history-compact', historyCompact ? '1' : '0'); } catch (e) {}
  renderHistory();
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
      (entry.outputs || []).map(i => i.filename).join(' '),
    ].join(' ').toLowerCase();
    return tokens.every(t => hay.includes(t));
  });
  const empty = $('historyEmpty');
  if (!historyTotal) {
    empty.textContent = 'No generations yet — generated images and their inputs will appear here.';
  } else if (!filtered.length) {
    empty.textContent = 'No history entries match the filter.';
  } else {
    empty.textContent = '';
  }
  renderHistoryPager();

  for (const entry of filtered) {
    const card = document.createElement('div');
    card.className = 'histCard';

    const thumbs = document.createElement('div');
    thumbs.className = 'histThumbs';
    const imgs = entry.outputs || [];
    // compact: 代表 (return value 由来) だけを大きく表示。他は Details で参照する。
    const shown = historyCompact && imgs.length
      ? [representativeImageIndex(entry)] : imgs.map((_, i) => i);
    shown.forEach(imgIdx => {
      const img = imgs[imgIdx];
      if (!img) return;
      thumbs.appendChild(outputThumbElement(img, () => openLightbox(entry.id, imgIdx)));
    });
    if (!imgs.length) {
      const none = document.createElement('div');
      none.className = 'muted';
      none.textContent = '(no file outputs)';
      thumbs.appendChild(none);
    }
    card.appendChild(thumbs);
    if (historyCompact && imgs.length > 1) {
      const more = document.createElement('div');
      more.className = 'muted histMore';
      more.textContent = (imgs.length - 1) + ' ' + t('moreOutputs') + ' — Details';
      more.style.cursor = 'pointer';
      more.style.marginTop = '.3rem';
      more.style.fontSize = '.78rem';
      more.addEventListener('click', () => openHistoryDetail(entry));
      card.appendChild(more);
    }

    const title = document.createElement('div');
    title.className = 'histTitle';
    title.textContent = entry.recipeName || entry.label || '(generation)';
    title.title = 'Open detail — inputs and per-input copy buttons';
    title.style.cursor = 'pointer';
    title.addEventListener('click', () => openHistoryDetail(entry));
    card.appendChild(title);

    const sub = document.createElement('div');
    sub.className = 'histSub';
    sub.textContent = [fmtDate(entry.createdAt), fmtDuration(entry.durationMs),
      entry.promptId ? 'prompt ' + entry.promptId : '', entry.server || '',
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

    if ((entry.outputs || []).length) {
      // 拡大はサムネイルをクリックすれば lightbox が開くため専用ボタンは不要。
      // 出力→入力のチェーンは file param の「Use latest output」に集約する。
      const repIdx = Math.max(0, representativeImageIndex(entry));
      actions.appendChild(mkBtn('Download', () => {
        const img = entry.outputs[repIdx] || entry.outputs[0];
        const a = document.createElement('a');
        a.href = img.url;
        a.download = img.filename;
        document.body.appendChild(a);
        a.click();
        a.remove();
      }));
      const saveBtn = mkBtn(t('saveToOutputs'), async () => {
        saveBtn.disabled = true;
        try {
          const resp = await fetch('/api/outputs/save', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ historyId: entry.id, imageIndex: repIdx }),
          });
          const data = await resp.json().catch(() => null);
          if (!resp.ok) throw new Error((data && data.error) || ('HTTP ' + resp.status));
          saveBtn.textContent = 'Saved ✓';
          saveBtn.title = data.path || '';
          status(t('savedToOutputs', { path: data.path || '' }));
        } catch (e) {
          saveBtn.disabled = false;
          status('error: ' + t('saveOutputFailed', { msg: e.message }));
        }
      }, {title: 'Fetch this output from ComfyUI and save it into the fixed outputs directory on the server host'});
      actions.appendChild(saveBtn);
    }

    // 入力一覧とコピーは詳細ビューに集約する (カードには Details のみ置く)。
    const detailsBtn = mkBtn('Details', () => openHistoryDetail(entry), {
      title: 'Open detail — every input listed with its own copy button',
    });
    detailsBtn.classList.add('histDetailsBtn');
    actions.appendChild(detailsBtn);

    actions.appendChild(mkBtn('Reuse inputs', () => reuseEntryInputs(entry),
      {title: 'Restore the target .chanpuru and inputs of this generation'}));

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
  // ページ移動しても Last output は直近の生成結果を表示し続ける (issue #45)。
  const entry = latestOutputEntry;
  if (!entry) {
    host.className = 'muted';
    host.textContent = 'No output yet — generated images will appear here (they also land in History).';
    return;
  }
  host.className = '';
  host.innerHTML = '';
  const imgs = entry.outputs || [];
  const repIdx = representativeImageIndex(entry);
  // 代表出力 (graph の return value 由来) をペインいっぱいに大きく表示する (issue #16)。
  if (repIdx >= 0 && imgs[repIdx]) {
    const thumbs = document.createElement('div');
    thumbs.className = 'lastThumbs';
    thumbs.appendChild(outputThumbElement(imgs[repIdx], () => openLightbox(entry.id, repIdx)));
    host.appendChild(thumbs);
  }
  const others = imgs.map((_, i) => i).filter(i => i !== repIdx);
  if (!historyCompact && others.length) {
    const moreLabel = document.createElement('div');
    moreLabel.className = 'muted lastMoreLabel';
    moreLabel.textContent = others.length + ' ' + t('moreOutputs') + ' — Details';
    moreLabel.style.cursor = 'pointer';
    moreLabel.addEventListener('click', () => openHistoryDetail(entry));
    host.appendChild(moreLabel);
    const more = document.createElement('div');
    more.className = 'lastMore';
    others.forEach(imgIdx => {
      more.appendChild(outputThumbElement(imgs[imgIdx], () => openLightbox(entry.id, imgIdx)));
    });
    host.appendChild(more);
  }

  const meta = document.createElement('div');
  meta.className = 'lastMeta';
  meta.textContent = [entry.recipeName || entry.label || '(generation)', fmtDate(entry.createdAt),
    fmtDuration(entry.durationMs), entry.promptId ? 'prompt ' + entry.promptId : '']
    .filter(Boolean).join(' · ');
  host.appendChild(meta);

  const row = document.createElement('div');
  row.className = 'histActions';
  const detailsBtn = document.createElement('button');
  detailsBtn.type = 'button'; detailsBtn.className = 'secondary small histDetailsBtn'; detailsBtn.textContent = 'Details';
  detailsBtn.title = 'Open detail — every input listed with its own copy button';
  detailsBtn.addEventListener('click', () => openHistoryDetail(entry));
  row.appendChild(detailsBtn);
  host.appendChild(row);
}

function renderHistoryPager() {
  const pager = $('historyPager');
  if (!pager) return;
  pager.classList.toggle('hidden', historyTotalPages <= 1);
  $('historyPageInfo').textContent = t('historyPageInfo', {
    page: historyPage, totalPages: historyTotalPages, total: historyTotal,
  });
  $('historyPrevPage').disabled = historyPage <= 1;
  $('historyNextPage').disabled = historyPage >= historyTotalPages;
}

// issue #45: 直近 100 件を上限とし、page / perPage で分割取得する。
async function refreshHistory(page) {
  historyPage = Math.max(1, Number(page) || 1);
  try {
    const resp = await fetch('/api/generate/history?page=' + historyPage
      + '&perPage=' + HISTORY_PER_PAGE);
    if (!resp.ok) throw new Error('HTTP ' + resp.status);
    const data = await resp.json();
    historyEntries = data.entries || [];
    historyPage = data.page || historyPage;
    historyTotal = data.total !== undefined ? data.total : historyEntries.length;
    historyTotalPages = data.totalPages || 1;
    if (historyPage === 1) {
      latestOutputEntry = (historyEntries || []).find(e => (e.outputs || []).length) || null;
    }
    detailCache = {};
    renderHistory();
    return true;
  } catch (e) {
    $('historyEmpty').textContent = 'failed to load history: ' + e.message;
    return false;
  }
}

// ---------- 履歴ペイン (右 output 側に統合、折りたたみ + 高さ可変。状態は保存) ----------
function setHistoryPaneOpen(open) {
  const pane = $('historyPane');
  if (pane) pane.classList.toggle('hidden', !open);
  const split = $('outputHistorySplit');
  if (split) split.classList.toggle('hidden', !open);
  if (open && typeof applyHistoryRatio === 'function') applyHistoryRatio(historyRatio, false);
  // toggle は Last output 側の固定サイズ・アイコンボタンだけ (issue #55)。
  // 文字が変わるボタンは置かず、開閉状態は aria-pressed で示す。
  const btn = $('historyToggle');
  if (btn) {
    btn.setAttribute('aria-pressed', String(!!open));
    btn.title = t('historyToggleTitle');
    btn.setAttribute('aria-label', t('historyToggleTitle'));
  }
  try { localStorage.setItem('comfyc-generate-history-open', open ? '1' : '0'); } catch (e) {}
}
function historyPaneOpen() {
  // 既定は閉じて Last output を大きく見せる (保存されていればそれに従う)。
  try { return localStorage.getItem('comfyc-generate-history-open') === '1'; } catch (e) { return false; }
}
$('historyToggle').addEventListener('click', () => {
  const pane = $('historyPane');
  setHistoryPaneOpen(!!(pane && pane.classList.contains('hidden')));
});
$('historyCompactBtn').addEventListener('click', () => setHistoryCompact(!historyCompact));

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
$('historyPrevPage').addEventListener('click', () => refreshHistory(historyPage - 1));
$('historyNextPage').addEventListener('click', () => refreshHistory(historyPage + 1));
$('refreshHistoryBtn').addEventListener('click', () => refreshHistory(historyPage));
$('clearHistoryBtn').addEventListener('click', async () => {
  if (!confirm('Clear all generation history? (image files on the ComfyUI server are not touched)')) return;
  try {
    const resp = await fetch('/api/generate/history/clear', {method: 'POST'});
    const text = await resp.text();
    if (!resp.ok) throw new Error(text);
    await refreshHistory(1);
    status('history cleared');
  } catch (e) {
    status('error: failed to clear history: ' + e.message);
  }
});

// ---------- lightbox (出力の詳細表示: 端クリックでページ移動 / wheel で zoom) ----------
const LIGHTBOX_ZOOM_MIN = 0.25;
const LIGHTBOX_ZOOM_MAX = 8;
function clampLightboxZoom(z) { return Math.max(LIGHTBOX_ZOOM_MIN, Math.min(LIGHTBOX_ZOOM_MAX, z)); }
function renderLightboxMeta() {
  const suffix = lightboxZoom !== 1 ? ' · ' + Math.round(lightboxZoom * 100) + '%' : '';
  $('lightboxMeta').textContent = lightboxMetaBase + suffix;
}
// 既定 (zoom=1) は stage の残り領域へぴったり収め、scroll bar を出さない (issue #43)。
// zoom は transform で行う (issue #58): 画像の実寸を変えず中央を基準に拡大するので
// scroll 位置に依存せず anchor がズレない。pan (ドラッグ移動) は stage 中心からの px オフセット。
function clampLightboxPan() {
  const stage = $('lightboxStage');
  const img = $('lightboxImg');
  if (!stage || !img) return;
  if (lightboxZoom === 1) { lightboxPanX = 0; lightboxPanY = 0; return; }
  const limX = Math.max(stage.clientWidth, img.offsetWidth * lightboxZoom) / 2;
  const limY = Math.max(stage.clientHeight, img.offsetHeight * lightboxZoom) / 2;
  lightboxPanX = Math.max(-limX, Math.min(limX, lightboxPanX));
  lightboxPanY = Math.max(-limY, Math.min(limY, lightboxPanY));
}
function applyLightboxZoom() {
  const stage = $('lightboxStage');
  const img = $('lightboxImg');
  if (!stage || !img || $('lightbox').classList.contains('hidden')) return;
  clampLightboxPan();
  img.style.transform = lightboxZoom === 1 ? '' :
    'translate(' + lightboxPanX + 'px, ' + lightboxPanY + 'px) scale(' + lightboxZoom + ')';
  img.classList.toggle('zoomed', lightboxZoom !== 1);
  stage.classList.toggle('pannable', lightboxZoom > 1);
  renderLightboxMeta();
}
// anchorX/anchorY は client 座標 (省略時は stage 中央 = pan を比率でスケール)。
// カーソル下の画像点が画面上で動かないよう pan を補正する (issue #58)。
function setLightboxZoom(z, anchorX, anchorY) {
  const stage = $('lightboxStage');
  const next = clampLightboxZoom(z);
  const factor = lightboxZoom > 0 ? next / lightboxZoom : 1;
  if (stage && anchorX !== undefined && anchorY !== undefined) {
    const r = stage.getBoundingClientRect();
    const cx = anchorX - (r.left + r.width / 2);
    const cy = anchorY - (r.top + r.height / 2);
    lightboxPanX = cx - factor * (cx - lightboxPanX);
    lightboxPanY = cy - factor * (cy - lightboxPanY);
  } else {
    lightboxPanX *= factor;
    lightboxPanY *= factor;
  }
  lightboxZoom = next;
  if (lightboxZoom === 1) { lightboxPanX = 0; lightboxPanY = 0; }
  applyLightboxZoom();
}
function openLightbox(entryId, imgIdx) {
  flatImages = [];
  let start = -1;
  for (const e of historyEntries) {
    for (let i = 0; i < (e.outputs || []).length; i++) {
      if (e.id === entryId && start < 0) start = flatImages.length + imgIdx;
      flatImages.push({img: e.outputs[i], entry: e});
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
  lightboxZoom = 1;
  lightboxPanX = 0;
  lightboxPanY = 0;
  lightboxDragMoved = false;
  imageEl.style.transform = '';
  imageEl.draggable = false;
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
  lightboxMetaBase = [vs, fmtDuration(entry.durationMs), entry.promptId ? 'prompt ' + entry.promptId : '']
    .filter(Boolean).join(' · ');
  renderLightboxMeta();
  $('lbDownload').disabled = false;
  $('lightbox').classList.remove('hidden');
  applyLightboxZoom();
}

function closeLightbox() {
  $('lightbox').classList.add('hidden');
  $('lightboxImg').src = '';
  lightboxZoom = 1;
  lightboxPanX = 0;
  lightboxPanY = 0;
}

$('lbClose').addEventListener('click', closeLightbox);
$('lbPrev').addEventListener('click', () => showLightbox(lightboxIdx - 1));
$('lbNext').addEventListener('click', () => showLightbox(lightboxIdx + 1));
$('lbEdgePrev').addEventListener('click', (e) => { e.stopPropagation(); showLightbox(lightboxIdx - 1); });
$('lbEdgeNext').addEventListener('click', (e) => { e.stopPropagation(); showLightbox(lightboxIdx + 1); });
$('lightboxImg').addEventListener('load', applyLightboxZoom);
$('lightbox').addEventListener('wheel', (e) => {
  if ($('lightbox').classList.contains('hidden')) return;
  e.preventDefault();
  setLightboxZoom(lightboxZoom * (e.deltaY < 0 ? 1.2 : 1 / 1.2), e.clientX, e.clientY);
}, {passive: false});
// 拡大中はドラッグでパンする (issue #58)。移動量が小さいクリックは従来どおりトグル/閉じる。
let lightboxDrag = null;
$('lightboxStage').addEventListener('dragstart', (e) => e.preventDefault());
$('lightboxStage').addEventListener('pointerdown', (e) => {
  if ($('lightbox').classList.contains('hidden') || lightboxZoom <= 1 || e.button !== 0) return;
  lightboxDrag = {id: e.pointerId, startX: e.clientX, startY: e.clientY, panX: lightboxPanX, panY: lightboxPanY};
  lightboxDragMoved = false;
  $('lightboxStage').setPointerCapture(e.pointerId);
  $('lightboxStage').classList.add('dragging');
});
$('lightboxStage').addEventListener('pointermove', (e) => {
  if (!lightboxDrag || e.pointerId !== lightboxDrag.id) return;
  const dx = e.clientX - lightboxDrag.startX;
  const dy = e.clientY - lightboxDrag.startY;
  if (Math.abs(dx) + Math.abs(dy) > 4) lightboxDragMoved = true;
  lightboxPanX = lightboxDrag.panX + dx;
  lightboxPanY = lightboxDrag.panY + dy;
  applyLightboxZoom();
});
function endLightboxDrag(e) {
  if (!lightboxDrag || (e && e.pointerId !== lightboxDrag.id)) return;
  lightboxDrag = null;
  $('lightboxStage').classList.remove('dragging');
}
$('lightboxStage').addEventListener('pointerup', endLightboxDrag);
$('lightboxStage').addEventListener('pointercancel', endLightboxDrag);
window.addEventListener('resize', () => {
  if (!$('lightbox').classList.contains('hidden')) applyLightboxZoom();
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
  e.stopPropagation();
  if (lightboxDragMoved) { lightboxDragMoved = false; return; }
  setLightboxZoom(lightboxZoom > 1 ? 1 : 2, e.clientX, e.clientY);
});
$('lightbox').addEventListener('click', (e) => {
  if (lightboxDragMoved) { lightboxDragMoved = false; return; }
  // 画像でない位置 (stage を含む) のクリックで閉じる (issue #58)。
  if (e.target === $('lightbox') || e.target === $('lightboxStage')) closeLightbox();
});
document.addEventListener('keydown', (e) => {
  if ($('lightbox').classList.contains('hidden')) return;
  if (e.key === 'Escape') closeLightbox();
  else if (e.key === 'ArrowLeft') showLightbox(lightboxIdx - 1);
  else if (e.key === 'ArrowRight') showLightbox(lightboxIdx + 1);
  else if (e.key === '+' || e.key === '=') setLightboxZoom(lightboxZoom * 1.2);
  else if (e.key === '-') setLightboxZoom(lightboxZoom / 1.2);
  else if (e.key === '0') setLightboxZoom(1);
});

// ---------- init: handoff (?handoff=) / direct (?recipe=) / last tree recipe ----------
// handoff の `.chanpuru` を最優先する。preset / ツリー / 履歴の読み込みは
// フォーム表示をブロックしないよう裏で走らせる。
(async function init() {
  applyUiLang();
  const langSel = document.getElementById('uiLangSelect');
  if (langSel) langSel.addEventListener('change', () => applyUiLang(langSel.value));
  initSidebar();
  initSplitHandle();
  initOutputHistorySplit();
  initViewMode();
  initGenDiag();
  setHistoryPaneOpen(historyPaneOpen());
  setHistoryCompact(historyCompact);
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
        pollBackendStatus();
      }
      $('chanpuruSource').value = data.source || '';
      $('sourceGraphInput').value = data.graph || '';
      $('sourceProjectDirInput').value = data.projectDir || '';
      const descriptor = await compileSourceDescriptor(data.source, data.graph, data.projectDir, {});
      loadRecipeObject(descriptor, 'editor', null);
      currentSource = data.source;
      currentGraph = data.graph || null;
      currentProjectDir = data.projectDir || null;
      $('saveName').value = currentRecipeLabel;
      updateBanner('editor');
      storeLastSession();
    } catch (e) {
      status('error: failed to receive source from the editor: ' + e.message);
    }
    history.replaceState(null, '', location.pathname);
    await Promise.allSettled(bg);
    return;
  }
  const recipeId = params.get('recipe');
  let targetId = recipeId;
  const session = recipeId ? null : loadStoredSession();
  if (!targetId && !session) {
    try { targetId = localStorage.getItem('comfyc-generate-last-recipe-id'); } catch (e) {}
  }
  if (targetId) {
    await Promise.allSettled([loadRecipes(), loadLibrary()]);
    const entry = recipesCache.find(r => r.id === targetId);
    if (entry) {
      try { await loadRecipeEntry(entry); } catch (e) { /* fall through with an empty form */ }
    }
  } else if (session) {
    // 最後に使っていた recipe を復元する (issue #65): tree recipe / library preset /
    // 貼り付け・handoff された source のいずれか + 保存されていたパラメータ値。
    await Promise.allSettled([loadRecipes(), loadLibrary()]);
    try {
      if (session.libraryId && libraryCache.some(b => b.id === session.libraryId)) {
        await loadLibraryRecipe(session.libraryId);
        applyStoredSessionValues(session);
      } else if (session.recipeId) {
        const entry = recipesCache.find(r => r.id === session.recipeId);
        if (entry) {
          await loadRecipeEntry(entry);
          applyStoredSessionValues(session);
        }
      } else if (session.source) {
        $('chanpuruSource').value = session.source;
        $('sourceGraphInput').value = session.graph || '';
        $('sourceProjectDirInput').value = session.projectDir || '';
        await loadChanpuruSource();
        if (currentSource === session.source) applyStoredSessionValues(session);
      }
    } catch (e) { /* fall through with an empty form */ }
  }
  await Promise.allSettled(bg);
})();
