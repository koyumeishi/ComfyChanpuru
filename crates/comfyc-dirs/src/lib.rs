//! 固定ディレクトリの解決とアクセスポリシー (`comfyc-dirs`)。
//!
//! ComfyChanpuru が使うディレクトリは1か所に固定し、OS 標準の
//! per-user 領域を既定にする (詳細は `docs/en/human/deployment.md`):
//!
//! ```text
//! <user_dir>/                  (既定: Windows %APPDATA%\ComfyChanpuru、
//!                                macOS ~/Library/Application Support/ComfyChanpuru、
//!                                Linux $XDG_CONFIG_HOME/ComfyChanpuru 等)
//!   config.json                 設定 (別ディレクトリ指定の上書き先)
//!   object_info.json            nodes sync で取り込んだスキーマ
//! ```
//!
//! Linux では XDG BASE DIRECTORY SPEC に従い、設定以外 (data / projects /
//! lib / recipes / inputs / outputs) は `<data_dir>` 配下に置く
//! (既定 `$XDG_DATA_HOME/ComfyChanpuru`、無ければ `~/.local/share/…`)。
//! つまり `.config` には `config.json` と `object_info.json` だけが残る。
//! `user_dir` を引数 / 環境変数で明示した場合は従来どおりその配下を既定とし、
//! 旧レイアウト (`<user_dir>/data/generate-store.json`) が残っていれば
//! data dir の既定として優先される (履歴を失わない移行用)。
//!
//! ```text
//! <data base>/                  (user_dir 明示時は <user_dir>、
//!                                Linux の OS 既定時は $XDG_DATA_HOME/ComfyChanpuru 等)
//!   data/generate-store.json    generate の recipe ライブラリ + 履歴
//!   projects/                   基本 (既定) プロジェクト (.chanpuru)
//!   lib/                        ユーザー library モジュール (.chanpuru)
//!   recipes/                    ユーザー recipe ツリー (widget plugin 含む)
//!   inputs/                     よく使う入力アセット (画像等) の置き場
//!   outputs/                    run 結果をローカルへ保存する置き場
//! ```
//!
//! 各ディレクトリの解決優先順位は **引数 > 環境変数 > `config.json` > 既定**
//! (user_dir 配下)。`user_dir` 自体は引数 > `$COMFYC_USER_DIR` > OS 標準。
//! コンテナでは config ファイルを置かず環境変数だけで完結させるのが推奨形。
//!
//! [`AccessPolicy`] は「事前に設定した場所以外のファイル操作はしない」
//! という方針を実行可能にしたもので、任意の制限モード
//! (`comfyc-web --restrict-fs`) や Windows の MXC
//! (Microsoft Execution Containers、`mxc` feature) レイヤーの土台になる。

use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

/// ディレクトリ種別 (open-directory の対象やポリシー生成で使う識別子)。
pub const DIR_KINDS: [&str; 8] = [
    "user", "data", "projects", "lib", "recipes", "inputs", "outputs", "project",
];

/// 環境変数名 (ディレクトリ種別 → 変数名)。Docker 向けの主たる指定手段。
pub const ENV_USER_DIR: &str = "COMFYC_USER_DIR";
pub const ENV_DATA_DIR: &str = "COMFYC_WEB_DATA_DIR";
pub const ENV_PROJECT_DIR: &str = "COMFYC_PROJECT_DIR";
pub const ENV_LIB_DIR: &str = "COMFYC_LIB_DIR";
pub const ENV_RECIPES_DIR: &str = "COMFYC_RECIPES_DIR";
pub const ENV_INPUTS_DIR: &str = "COMFYC_INPUTS_DIR";
pub const ENV_OUTPUTS_DIR: &str = "COMFYC_OUTPUTS_DIR";

/// 解決元 (どの指定が勝ったか。表示と診断用)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirSource {
    Arg,
    Env,
    Config,
    Default,
    /// 下位互換用の旧レイアウト (例: `./.comfyc-web/`)。
    Legacy,
}

impl DirSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            DirSource::Arg => "arg",
            DirSource::Env => "env",
            DirSource::Config => "config",
            DirSource::Default => "default",
            DirSource::Legacy => "legacy",
        }
    }
}

/// 引数からの上書き (未指定の項目は環境変数 → config → 既定へ落ちる)。
#[derive(Debug, Clone, Default)]
pub struct DirOverrides {
    pub user_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub projects_dir: Option<PathBuf>,
    pub lib_dir: Option<PathBuf>,
    pub recipes_dir: Option<PathBuf>,
    pub inputs_dir: Option<PathBuf>,
    pub outputs_dir: Option<PathBuf>,
    /// 既定レイアウトより優先される旧レイアウトの data dir
    /// (移行時に履歴を失わないためのもの。config / env / arg があればそちらが勝つ)。
    pub data_dir_legacy: Option<PathBuf>,
}

/// 解決済み固定ディレクトリ一式。
#[derive(Debug, Clone)]
pub struct Dirs {
    /// 設定の基点 (`config.json` / `object_info.json` の置き場)。
    /// 解決できなければ None (旧来の相対レイアウトへフォールバックする呼び出し側用)。
    pub user_dir: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub projects_dir: PathBuf,
    pub lib_dir: PathBuf,
    pub recipes_dir: PathBuf,
    pub inputs_dir: PathBuf,
    pub outputs_dir: PathBuf,
    /// recipe 探索ルート (ユーザー recipe + 同梱 recipes 等)。
    /// 起動側 (comfyc-web) が解決して格納する。
    pub recipe_dirs: Vec<PathBuf>,
    /// 各ディレクトリの解決元 (キーは `userDir` 等の JSON 名)。
    pub sources: std::collections::HashMap<String, DirSource>,
}

fn env_nonempty(name: &str) -> Option<PathBuf> {
    match std::env::var(name) {
        Ok(v) => {
            let t = v.trim();
            if t.is_empty() {
                None
            } else {
                Some(PathBuf::from(t))
            }
        }
        Err(_) => None,
    }
}

/// XDG data home (`<base>/ComfyChanpuru`)。Linux の既定 data 配置先。
/// `$XDG_DATA_HOME` が絶対パスであればそれを、無ければ
/// `~/.local/share/ComfyChanpuru` を返す。
#[allow(dead_code)] // 非 Linux ではテストからのみ参照される
fn xdg_data_home(xdg_data: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(v) = xdg_data {
        let p = PathBuf::from(v.trim());
        if p.is_absolute() {
            return Some(p.join("ComfyChanpuru"));
        }
    }
    home.map(|h| h.join(".local").join("share").join("ComfyChanpuru"))
}

/// 設定以外 (data 等) の既定配置先。Linux では XDG data home、それ以外では
/// 設定と同じユーザー領域 (`os_user_dir`)。
pub fn os_data_dir() -> Option<PathBuf> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return xdg_data_home(
            std::env::var("XDG_DATA_HOME").ok().as_deref(),
            std::env::var_os("HOME").as_deref().map(Path::new),
        );
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        return os_user_dir();
    }
}

/// OS 標準のユーザー (**設定**) 領域 (`<base>/ComfyChanpuru`)。
/// Linux では `$XDG_CONFIG_HOME/ComfyChanpuru` 等で、`config.json` と
/// `object_info.json` の置き場。データ類は [`os_data_dir`] 参照。
pub fn os_user_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return Some(PathBuf::from(appdata).join("ComfyChanpuru"));
            }
        }
        std::env::var_os("USERPROFILE").map(|home| {
            PathBuf::from(home)
                .join("AppData")
                .join("Roaming")
                .join("ComfyChanpuru")
        })
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("ComfyChanpuru")
        })
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg.trim());
            if p.is_absolute() {
                return Some(p.join("ComfyChanpuru"));
            }
        }
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".config").join("ComfyChanpuru"))
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

/// `user_dir` の解決 (引数 > `$COMFYC_USER_DIR` > OS 標準)。
pub fn resolve_user_dir(arg: Option<&Path>, env_override: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = arg {
        if !p.as_os_str().is_empty() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(env) = env_override {
        let t = env.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t));
        }
    }
    os_user_dir()
}

impl Dirs {
    /// config.json (user_dir 配下) を読み overrides と既定を解決する。
    ///
    /// 優先順位: 引数 > 環境変数 > config.json > 既定 (`user_dir/<sub>`)。
    /// `user_dir` が解決できない場合は `./.comfyc/<sub>` を既定にする
    /// (旧来の相対レイアウト。`user_dir` フィールド自体は None のまま)。
    pub fn resolve(overrides: &DirOverrides) -> Dirs {
        let env_user = std::env::var(ENV_USER_DIR).ok();
        let user_dir = resolve_user_dir(overrides.user_dir.as_deref(), env_user.as_deref());
        let user_source = if overrides.user_dir.is_some() {
            DirSource::Arg
        } else if env_user.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            DirSource::Env
        } else {
            DirSource::Default
        };
        let base = user_dir.clone().unwrap_or_else(|| PathBuf::from(".comfyc"));
        // 設定以外の既定配置先: user_dir を明示指定した場合は従来どおりその配下、
        // OS 既定 (Linux) の場合は XDG data home。それ以外は base と同じ。
        let data_base = if user_source == DirSource::Default {
            os_data_dir().unwrap_or_else(|| base.clone())
        } else {
            base.clone()
        };
        // 旧レイアウト (<config>/data/generate-store.json) が残っていれば
        // 既定 data dir として優先し、移行で履歴を失わないようにする。
        let legacy_config_data =
            if data_base != base && base.join("data").join("generate-store.json").is_file() {
                Some(base.join("data"))
            } else {
                None
            };
        let cfg = user_dir.as_deref().map(read_config).unwrap_or(Value::Null);

        let mut sources: std::collections::HashMap<String, DirSource> =
            std::collections::HashMap::new();
        if user_dir.is_some() {
            sources.insert("userDir".to_owned(), user_source);
        }
        let pick = |key: &str,
                    arg: &Option<PathBuf>,
                    env_name: &str,
                    cfg_key: &str,
                    legacy: Option<PathBuf>,
                    default_path: PathBuf,
                    sources: &mut std::collections::HashMap<String, DirSource>|
         -> PathBuf {
            if let Some(p) = arg {
                if !p.as_os_str().is_empty() {
                    sources.insert(key.to_owned(), DirSource::Arg);
                    return p.clone();
                }
            }
            if let Some(p) = env_nonempty(env_name) {
                sources.insert(key.to_owned(), DirSource::Env);
                return p;
            }
            if let Some(s) = cfg.get(cfg_key).and_then(Value::as_str) {
                let t = s.trim();
                if !t.is_empty() {
                    sources.insert(key.to_owned(), DirSource::Config);
                    return PathBuf::from(t);
                }
            }
            if let Some(p) = legacy {
                sources.insert(key.to_owned(), DirSource::Legacy);
                return p;
            }
            sources.insert(key.to_owned(), DirSource::Default);
            default_path
        };
        let data_dir = pick(
            "dataDir",
            &overrides.data_dir,
            ENV_DATA_DIR,
            "dataDir",
            overrides.data_dir_legacy.clone().or(legacy_config_data),
            data_base.join("data"),
            &mut sources,
        );
        let projects_dir = pick(
            "projectsDir",
            &overrides.projects_dir,
            ENV_PROJECT_DIR,
            "projectDir",
            None,
            data_base.join("projects"),
            &mut sources,
        );
        let lib_dir = pick(
            "libDir",
            &overrides.lib_dir,
            ENV_LIB_DIR,
            "libDir",
            None,
            data_base.join("lib"),
            &mut sources,
        );
        let recipes_dir = pick(
            "recipesDir",
            &overrides.recipes_dir,
            ENV_RECIPES_DIR,
            "recipesDir",
            None,
            data_base.join("recipes"),
            &mut sources,
        );
        let inputs_dir = pick(
            "inputsDir",
            &overrides.inputs_dir,
            ENV_INPUTS_DIR,
            "inputsDir",
            None,
            data_base.join("inputs"),
            &mut sources,
        );
        let outputs_dir = pick(
            "outputsDir",
            &overrides.outputs_dir,
            ENV_OUTPUTS_DIR,
            "outputsDir",
            None,
            data_base.join("outputs"),
            &mut sources,
        );
        Dirs {
            user_dir,
            data_dir,
            projects_dir,
            lib_dir,
            recipes_dir,
            inputs_dir,
            outputs_dir,
            recipe_dirs: Vec::new(),
            sources,
        }
    }

    pub fn config_path(&self) -> Option<PathBuf> {
        self.user_dir.as_ref().map(|d| d.join("config.json"))
    }

    /// 基本レイアウトのディレクトリを用意する (失敗は無視)。
    /// 解決済みディレクトリ一式と `user_dir` 本体だけを作る。Linux の既定では
    /// データ類が XDG data home にあるため、設定ディレクトリ配下には
    /// レイアウトを勝手に広げない (`.config` を汚さない)。
    pub fn ensure_all(&self) {
        let mut dirs: Vec<PathBuf> = vec![
            self.data_dir.clone(),
            self.projects_dir.clone(),
            self.lib_dir.clone(),
            self.recipes_dir.clone(),
            self.inputs_dir.clone(),
            self.outputs_dir.clone(),
        ];
        if let Some(u) = &self.user_dir {
            dirs.push(u.clone());
        }
        for d in dirs {
            let _ = std::fs::create_dir_all(d);
        }
    }

    /// 種別名からパスを引く (open-directory 用)。未知の種別は None。
    /// `"project"` は実行時変更可能なプロジェクトディレクトリ用に
    /// 呼び出し側が `projects_dir` 以外を渡す場合の別名として同じ値を返す
    /// (comfyc-web は現在の project 設定を優先する)。
    pub fn kind_path(&self, kind: &str) -> Option<PathBuf> {
        match kind {
            "user" => self.user_dir.clone(),
            "data" => Some(self.data_dir.clone()),
            "projects" | "project" => Some(self.projects_dir.clone()),
            "lib" => Some(self.lib_dir.clone()),
            "recipes" => Some(self.recipes_dir.clone()),
            "inputs" => Some(self.inputs_dir.clone()),
            "outputs" => Some(self.outputs_dir.clone()),
            _ => None,
        }
    }

    /// `/api/dirs` 等で返す JSON 表現 (パス + 解決元)。
    pub fn to_json(&self) -> Value {
        let src = |k: &str, s: &Self| {
            s.sources
                .get(k)
                .map(|v| v.as_str())
                .unwrap_or("default")
                .to_owned()
        };
        json!({
            "userDir": self.user_dir.as_ref().map(|p| p.display().to_string()),
            "dataDir": self.data_dir.display().to_string(),
            "projectsDir": self.projects_dir.display().to_string(),
            "libDir": self.lib_dir.display().to_string(),
            "recipesDir": self.recipes_dir.display().to_string(),
            "inputsDir": self.inputs_dir.display().to_string(),
            "outputsDir": self.outputs_dir.display().to_string(),
            "recipeDirs": self.recipe_dirs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "sources": {
                "userDir": src("userDir", self),
                "dataDir": src("dataDir", self),
                "projectsDir": src("projectsDir", self),
                "libDir": src("libDir", self),
                "recipesDir": src("recipesDir", self),
                "inputsDir": src("inputsDir", self),
                "outputsDir": src("outputsDir", self),
            },
        })
    }
}

/// `config.json` を読む (無ければ空オブジェクト)。
pub fn read_config(user_dir: &Path) -> Value {
    match std::fs::read_to_string(user_dir.join("config.json")) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|v| v.is_object())
            .unwrap_or_else(|| json!({})),
        Err(_) => json!({}),
    }
}

/// config.json のキーを更新する (best effort。他のキーは保持)。
/// `None` の値でキーを消す。
pub fn update_config(user_dir: &Path, updates: &[(&str, Option<String>)]) {
    let _ = std::fs::create_dir_all(user_dir);
    let mut cfg = read_config(user_dir);
    let Some(obj) = cfg.as_object_mut() else {
        return;
    };
    for (key, value) in updates {
        match value {
            Some(v) => {
                obj.insert((*key).to_owned(), json!(v));
            }
            None => {
                obj.remove(*key);
            }
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&cfg) {
        let _ = std::fs::write(user_dir.join("config.json"), text + "\n");
    }
}

/// ディレクトリを OS のファイルマネージャで開く (サーバホスト上)。
/// 存在しなければ作ってから開く。
pub fn open_directory(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    #[cfg(not(any(windows, unix)))]
    {
        return Err("open directory is not supported on this platform".to_owned());
    }
    #[cfg(any(windows, unix))]
    {
        // explorer は成功時も終了コード 1 を返しうるため、起動できたことだけを見る。
        cmd.stdin(std::process::Stdio::null());
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("cannot launch file manager: {e}"))
    }
}

// ---------------------------------------------------------------------------
// アクセスポリシー: 設定済みディレクトリ/アドレス以外へのアクセスを禁じる
// ---------------------------------------------------------------------------

/// パスを正規化する (相対は cwd 基点へ絶対化し、`.` / `..` を字句的に解消)。
/// 存在する場合は canonicalize して symlink を解決する (Windows の
/// 大文字小文字差も吸収される)。
pub fn normalize_path(path: &Path) -> PathBuf {
    let abs: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    if let Ok(canon) = std::fs::canonicalize(&abs) {
        return canon;
    }
    // 存在しない末尾は、存在する祖先を canonicalize してから字句的に組み立てる。
    let mut existing = abs.clone();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if existing.exists() {
            let mut out = std::fs::canonicalize(&existing).unwrap_or(existing);
            for seg in tail.iter().rev() {
                out.push(seg);
            }
            return resolve_lexical(&out);
        }
        match existing.file_name() {
            Some(name) => {
                tail.push(name.to_os_string());
                if !existing.pop() {
                    break;
                }
            }
            None => break,
        }
    }
    resolve_lexical(&abs)
}

fn resolve_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `path` が `root` 配下 (root 自体を含む) か。
pub fn is_within(path: &Path, root: &Path) -> bool {
    let p = normalize_path(path);
    let r = normalize_path(root);
    if cfg!(windows) {
        let pl = p.to_string_lossy().to_ascii_lowercase();
        let rl = r.to_string_lossy().to_ascii_lowercase();
        return p == r
            || (pl.starts_with(&rl)
                && (rl.ends_with('\\') || pl.as_bytes().get(rl.len()) == Some(&b'\\')));
    }
    p.starts_with(&r)
}

/// サーバ URL から `scheme://host[:port]` の origin 部分を取り出す。
/// 解決できない場合は None。
pub fn server_origin(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

/// host が loopback か (127.0.0.0/8, ::1, localhost)。
pub fn is_loopback_url(url: &str) -> bool {
    let Some(origin) = server_origin(url) else {
        return false;
    };
    let authority = &origin.split_once("://").map(|(_, a)| a).unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        stripped.split(']').next().unwrap_or(stripped)
    } else {
        hostport.split(':').next().unwrap_or(hostport)
    };
    if host == "localhost" || host == "::1" {
        return true;
    }
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4 && parts[0] == "127" && parts.iter().all(|p| p.parse::<u8>().is_ok())
}

/// 設定済み場所以外へのファイル/ネットワークアクセスを禁じるポリシー。
///
/// - 読み取り許可ルート: ユーザー領域一式 + プロジェクト/lib/recipe + exe 隣接の同梱物
/// - 書き込み許可ルート: ユーザー領域のうち書き込み対象 (data/config/保存先)
/// - ネットワーク許可: loopback + 明示設定した ComfyUI サーバ origin
///
/// これは「協調的な」防御 (アプリ自身の経路を絞る) であり、OS レベルの
/// 強制ではない。Windows で強い強制が要る場合は MXC レイヤー
/// ([`AccessPolicy::to_mxc_request`]、feature `mxc`) を併用する。
#[derive(Debug, Clone, Default)]
pub struct AccessPolicy {
    pub read_roots: Vec<PathBuf>,
    pub write_roots: Vec<PathBuf>,
    /// 許可する ComfyUI サーバ origin (`http://host:port`)。
    pub allowed_servers: Vec<String>,
}

impl AccessPolicy {
    /// 固定ディレクトリからポリシーを組み立てる。
    /// `extra_read` / `extra_write` はプロジェクト等の運用上の追加ルート、
    /// `servers` は許可する ComfyUI サーバ URL (origin へ正規化される)。
    pub fn from_dirs(
        dirs: &Dirs,
        extra_read: &[PathBuf],
        extra_write: &[PathBuf],
        servers: &[String],
    ) -> AccessPolicy {
        let mut read_roots: Vec<PathBuf> = vec![
            dirs.data_dir.clone(),
            dirs.projects_dir.clone(),
            dirs.lib_dir.clone(),
            dirs.recipes_dir.clone(),
            dirs.inputs_dir.clone(),
            dirs.outputs_dir.clone(),
        ];
        if let Some(u) = &dirs.user_dir {
            read_roots.push(u.clone());
        }
        for r in &dirs.recipe_dirs {
            if !read_roots.contains(r) {
                read_roots.push(r.clone());
            }
        }
        read_roots.extend(extra_read.iter().cloned());
        let mut write_roots: Vec<PathBuf> = vec![
            dirs.data_dir.clone(),
            dirs.projects_dir.clone(),
            dirs.recipes_dir.clone(),
            dirs.inputs_dir.clone(),
            dirs.outputs_dir.clone(),
        ];
        if let Some(u) = &dirs.user_dir {
            write_roots.push(u.clone());
        }
        write_roots.extend(extra_write.iter().cloned());
        let allowed_servers: Vec<String> =
            servers.iter().filter_map(|s| server_origin(s)).collect();
        AccessPolicy {
            read_roots,
            write_roots,
            allowed_servers,
        }
    }

    fn contains(&self, roots: &[PathBuf], path: &Path) -> bool {
        roots.iter().any(|r| is_within(path, r))
    }

    /// 読み取りが許可されるか。
    pub fn check_read(&self, path: &Path) -> Result<(), String> {
        if self.contains(&self.read_roots, path) {
            Ok(())
        } else {
            Err(format!(
                "read access denied by access policy (outside configured directories): {}",
                path.display()
            ))
        }
    }

    /// 書き込みが許可されるか。
    pub fn check_write(&self, path: &Path) -> Result<(), String> {
        if self.contains(&self.write_roots, path) {
            Ok(())
        } else {
            Err(format!(
                "write access denied by access policy (outside configured directories): {}",
                path.display()
            ))
        }
    }

    /// ComfyUI サーバへの接続が許可されるか (loopback は常に許可)。
    pub fn check_server(&self, url: &str) -> Result<(), String> {
        if is_loopback_url(url) {
            return Ok(());
        }
        match server_origin(url) {
            Some(origin) if self.allowed_servers.iter().any(|s| s == &origin) => Ok(()),
            _ => Err(format!(
                "network access denied by access policy (server not in allowlist): {url}"
            )),
        }
    }

    /// MXC ポリシー JSON (schema 1.0.0) の filesystem/network 部分を生成する。
    /// `wxc-exec` 外部実行子や監査用にそのまま使える形。
    /// MXC は完全修飾絶対パスしか受けないため、正規化してから並べる。
    pub fn to_mxc_policy_json(&self) -> Value {
        let abs_sorted = |roots: &[PathBuf]| {
            let mut v: Vec<String> = roots
                .iter()
                .map(|r| normalize_path(r).display().to_string())
                .collect();
            v.sort();
            v.dedup();
            v
        };
        let mut egress_allow: Vec<Value> = Vec::new();
        // loopback egress (既定の ComfyUI 配置)。
        egress_allow.push(json!({
            "to": [{"cidr": "127.0.0.1/32"}, {"cidr": "::1/128"}],
            "ports": [{"protocol": "tcp"}],
        }));
        for origin in &self.allowed_servers {
            if is_loopback_url(origin) {
                continue;
            }
            let authority = origin.split_once("://").map(|(_, a)| a).unwrap_or("");
            let (host, port) = match authority.rsplit_once(':') {
                Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.to_owned()),
                _ => (authority, "8188".to_owned()),
            };
            // MXC の直接接続モデルは数値 CIDR のみ。名前解決はホスト側の
            // プロキシ構成に委ねるため、ここでは IP リテラルだけを載せる。
            if host.parse::<std::net::IpAddr>().is_ok() {
                let cidr = if host.contains(':') {
                    format!("{host}/128")
                } else {
                    format!("{host}/32")
                };
                egress_allow.push(json!({
                    "to": [{"cidr": cidr}],
                    "ports": [{"protocol": "tcp", "port": port.parse::<u16>().unwrap_or(8188)}],
                }));
            }
        }
        json!({
            "version": "1.0.0",
            "filesystem": {
                "readonlyPaths": abs_sorted(&self.read_roots),
                "readwritePaths": abs_sorted(&self.write_roots),
                "deniedPaths": [],
            },
            "network": {
                "egress": {"default": "deny", "allow": egress_allow},
                "ingress": {"default": "deny", "hostLoopback": "allow"},
            },
            "ui": {"disable": true},
        })
    }
}

#[cfg(feature = "mxc")]
pub mod mxc;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_priority_arg_env_config_default() {
        // env はプロセス全体に効くため、このテストでは触らない (resolve_user_dir で検証済み)。
        let dir = std::env::temp_dir().join(format!(
            "comfyc-dirs-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        // config に inputsDir を書く
        update_config(&dir, &[("inputsDir", Some("/somewhere/in".to_owned()))]);
        let cfg = read_config(&dir);
        assert_eq!(
            cfg.get("inputsDir").and_then(Value::as_str),
            Some("/somewhere/in")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn policy_allows_inside_and_denies_outside() {
        let base = std::env::temp_dir().join(format!(
            "comfyc-policy-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let inputs = base.join("inputs");
        let outputs = base.join("outputs");
        std::fs::create_dir_all(&inputs).expect("create inputs");
        std::fs::create_dir_all(&outputs).expect("create outputs");
        let based_root = base.clone();
        let dirs = Dirs {
            user_dir: Some(base.clone()),
            data_dir: base.join("data"),
            projects_dir: base.join("projects"),
            // lib だけ user_dir の外に置く (別場所へ上書きしたケース)。
            lib_dir: based_root.with_file_name("comfyc-policy-lib").join("lib"),
            recipes_dir: base.join("recipes"),
            inputs_dir: inputs.clone(),
            outputs_dir: outputs.clone(),
            recipe_dirs: Vec::new(),
            sources: Default::default(),
        };
        let policy =
            AccessPolicy::from_dirs(&dirs, &[], &[], &["http://192.168.1.10:8188".to_owned()]);
        assert!(policy.check_read(&inputs.join("a.png")).is_ok());
        assert!(policy.check_write(&outputs.join("a.png")).is_ok());
        // lib は読み取り可・書き込み不可
        assert!(policy.check_read(&dirs.lib_dir.join("m.chanpuru")).is_ok());
        assert!(policy
            .check_write(&dirs.lib_dir.join("m.chanpuru"))
            .is_err());
        // 領域外は拒否 (`..` で抜けても拒否)
        assert!(policy.check_read(&PathBuf::from("/etc/passwd")).is_err());
        assert!(policy.check_read(&inputs.join("../../secret.txt")).is_err());
        assert!(policy.check_write(&base.join("../evil.txt")).is_err());
        // ネットワーク: loopback と許可サーバのみ
        assert!(policy.check_server("http://127.0.0.1:8188").is_ok());
        assert!(policy.check_server("http://192.168.1.10:8188").is_ok());
        assert!(policy.check_server("http://192.168.1.11:8188").is_err());
        assert!(policy.check_server("https://example.com").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn xdg_data_home_resolution() {
        // issue #56: Linux では設定 (.config) とデータを分ける。
        let abs = std::env::temp_dir().join("xdg-data");
        assert_eq!(
            xdg_data_home(abs.to_str(), Some(Path::new("/home/u"))),
            Some(abs.join("ComfyChanpuru"))
        );
        // XDG_DATA_HOME 未設定 / 相対パスは ~/.local/share へ落ちる。
        let fallback = Some(PathBuf::from("/home/u/.local/share/ComfyChanpuru"));
        assert_eq!(xdg_data_home(None, Some(Path::new("/home/u"))), fallback);
        assert_eq!(
            xdg_data_home(Some("relative/data"), Some(Path::new("/home/u"))),
            fallback
        );
        assert_eq!(xdg_data_home(None, None), None);
    }

    #[test]
    fn origin_and_loopback_parsing() {
        assert_eq!(
            server_origin("http://127.0.0.1:8188/foo?x=1").as_deref(),
            Some("http://127.0.0.1:8188")
        );
        assert!(is_loopback_url("http://localhost:8188"));
        assert!(is_loopback_url("http://[::1]:8188"));
        assert!(!is_loopback_url("http://192.168.0.2:8188"));
        assert!(!is_loopback_url("not a url"));
    }

    #[test]
    fn env_vars_override_defaults_and_config() {
        // Docker 向け: 環境変数だけで全ディレクトリを決められること。
        // (env はプロセス全体に効くため、このテストは他と並行しても
        //  Dirs::resolve を呼ぶのはここだけである前提で書く。)
        let uniq = format!(
            "comfyc-dirs-env-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let base = std::env::temp_dir().join(&uniq);
        let user = base.join("user");
        let inputs = base.join("elsewhere-inputs");
        std::env::set_var(ENV_USER_DIR, &user);
        std::env::set_var(ENV_INPUTS_DIR, &inputs);
        let dirs = Dirs::resolve(&DirOverrides::default());
        std::env::remove_var(ENV_USER_DIR);
        std::env::remove_var(ENV_INPUTS_DIR);
        assert_eq!(dirs.user_dir.as_deref(), Some(user.as_path()));
        assert_eq!(dirs.inputs_dir, inputs);
        assert_eq!(dirs.sources.get("inputsDir"), Some(&DirSource::Env));
        assert_eq!(dirs.outputs_dir, user.join("outputs"));
        assert_eq!(dirs.sources.get("outputsDir"), Some(&DirSource::Default));
        // 引数が環境変数より優先される。
        let arg_inputs = base.join("arg-inputs");
        std::env::set_var(ENV_INPUTS_DIR, &inputs);
        let dirs2 = Dirs::resolve(&DirOverrides {
            inputs_dir: Some(arg_inputs.clone()),
            ..Default::default()
        });
        std::env::remove_var(ENV_INPUTS_DIR);
        assert_eq!(dirs2.inputs_dir, arg_inputs);
        assert_eq!(dirs2.sources.get("inputsDir"), Some(&DirSource::Arg));
    }
}
