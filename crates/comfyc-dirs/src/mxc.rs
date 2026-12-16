//! Windows MXC (Microsoft Execution Containers) レイヤー (実験的)。
//!
//! `--mxc` 指定時に、プロセス自身を MXC コンテナとして再起動する
//! スーパーバイザ方式で使う。詳細は `docs/en/human/deployment.md` の
//! 「Experimental: MXC restriction layer」を参照。
//!
//! 設計上の原則 (MXC 公式の作法に合わせる):
//! - 起動前に `platform_support()` / `probe()` で確認し、強制できない
//!   ポリシーなら **黙って制限なしで起動せず Err を返す** (fail-closed)。
//!   フォールバックを許すのは呼び出し側 (`--mxc-fallback`) が明示したときだけ。
//! - 許可パスは完全修飾絶対パスのみ。ネットワークは CIDR + ポートのみで、
//!   既定 deny。loopback の ComfyUI は常時許可し、それ以外は
//!   ポリシーの許可サーバ (IP リテラル) のみ。

use super::{is_loopback_url, normalize_path, AccessPolicy};
use std::path::PathBuf;

/// MXC で包み直して実行し、子の終了コードでプロセスを終了する。
///
/// 既に MXC 配下 (`COMFYC_MXC_ACTIVE=1`) なら何もせず Ok(()) を返す
/// (呼び出し側は通常起動を続行する)。ホストが MXC 非対応
/// (対象 Windows ビルドでない / PSEC 無効 等) の場合は Err を返し、
/// 子は起動しない。
///
/// 成功時はこの関数は戻らない (子を待って `std::process::exit`)。
pub fn wrap_self_with_mxc(policy: &AccessPolicy, argv: &[String]) -> Result<(), String> {
    if std::env::var("COMFYC_MXC_ACTIVE").is_ok_and(|v| v == "1") {
        return Ok(());
    }
    #[cfg(windows)]
    {
        wrap_windows(policy, argv)
    }
    #[cfg(not(windows))]
    {
        let _ = (policy, argv);
        Err("mxc restriction layer is only available on Windows".to_owned())
    }
}

#[cfg(windows)]
fn wrap_windows(policy: &AccessPolicy, argv: &[String]) -> Result<(), String> {
    use mxc_sdk::v1::policy::{
        FilesystemPolicy, NetworkAction, NetworkEgressPolicy, NetworkIngressPolicy,
        NetworkPeerPolicy, NetworkPolicy, NetworkPortPolicy, NetworkProtocol, NetworkRulePolicy,
    };
    use mxc_sdk::v1::{
        platform_support, probe, spawn_with_extended_options, ContainerRequest, Containment,
        SpawnExtendedOptions, SpawnStdio, WaitResult,
    };

    if argv.is_empty() {
        return Err("mxc: empty argv".to_owned());
    }
    let support = platform_support();
    if !support.is_supported {
        return Err(format!(
            "mxc: host is not supported ({}). Requires a supported Windows 11 build \
             with the native PSEC contract (see docs/en/human/deployment.md)",
            support.reason.as_deref().unwrap_or("unknown reason")
        ));
    }

    let exe = PathBuf::from(&argv[0]);
    let exe_abs = normalize_path(&exe);
    let command = argv
        .iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ");

    let mut readonly: Vec<String> = policy
        .read_roots
        .iter()
        .map(|p| normalize_path(p).display().to_string())
        .collect();
    readonly.push(exe_abs.display().to_string());
    if let Some(parent) = exe_abs.parent() {
        readonly.push(parent.display().to_string());
    }
    let mut readwrite: Vec<String> = policy
        .write_roots
        .iter()
        .map(|p| normalize_path(p).display().to_string())
        .collect();
    // 一時ファイル置き場 (TLS や一時生成で必要なことがある)。
    let temp = std::env::temp_dir();
    if temp.is_dir() {
        readwrite.push(normalize_path(&temp).display().to_string());
    }
    readonly.sort();
    readonly.dedup();
    readwrite.sort();
    readwrite.dedup();

    let mut allow_rules: Vec<NetworkRulePolicy> = vec![NetworkRulePolicy {
        to: Some(vec![
            NetworkPeerPolicy::new("127.0.0.1/32"),
            NetworkPeerPolicy::new("::1/128"),
        ]),
        ports: Some(vec![NetworkPortPolicy {
            protocol: Some(NetworkProtocol::Tcp),
            port: None,
            end_port: None,
        }]),
    }];
    for origin in &policy.allowed_servers {
        if is_loopback_url(origin) {
            continue;
        }
        let authority = origin.split_once("://").map(|(_, a)| a).unwrap_or("");
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() => (h, p.parse::<u16>().unwrap()),
            _ => (authority, 8188u16),
        };
        if let Ok(ip) = host.parse::<std::net::IpAddr>() {
            let cidr = match ip {
                std::net::IpAddr::V4(_) => format!("{host}/32"),
                std::net::IpAddr::V6(_) => format!("{host}/128"),
            };
            allow_rules.push(NetworkRulePolicy {
                to: Some(vec![NetworkPeerPolicy::new(cidr)]),
                ports: Some(vec![NetworkPortPolicy {
                    protocol: Some(NetworkProtocol::Tcp),
                    port: Some(port),
                    end_port: None,
                }]),
            });
        }
        // ホスト名の許可サーバは MXC の直接接続モデルでは表現できない
        // (事前解決 + プロキシ構成が別途必要)。ここでは載せない。
    }

    let mut request = ContainerRequest::new(command);
    request.containment = Containment::Process;
    request.filesystem = Some(FilesystemPolicy {
        readonly_paths: readonly,
        readwrite_paths: readwrite,
        denied_paths: Vec::new(),
        clear_policy_on_exit: None,
    });
    request.network = Some(NetworkPolicy {
        egress: Some(NetworkEgressPolicy {
            default: Some(NetworkAction::Deny),
            allow: Some(allow_rules),
            deny: None,
        }),
        ingress: Some(NetworkIngressPolicy {
            default: Some(NetworkAction::Deny),
            host_loopback: Some(NetworkAction::Allow),
        }),
        runtime_config: None,
    });
    if let Ok(cwd) = std::env::current_dir() {
        request.working_directory = Some(cwd.display().to_string());
    }
    // 子には既定環境へマーカーだけを足して渡す (再起動ループ防止)。
    request.environment = Some(vec![("COMFYC_MXC_ACTIVE".to_owned(), "1".to_owned())]);
    request.inherit_default_environment = Some(true);

    let out = probe(Some(&request)).map_err(|e| format!("mxc probe failed: {e}"))?;
    if let Some(err) = &out.error {
        return Err(format!("mxc probe denied this policy: {err:?}"));
    }

    let mut spawn_options = SpawnExtendedOptions::default();
    spawn_options.stdio = SpawnStdio::Inherit;
    let mut process = spawn_with_extended_options(request, spawn_options)
        .map_err(|e| format!("mxc spawn failed: {e}"))?;
    match process.wait() {
        Ok(WaitResult::Exited(code)) => std::process::exit(code),
        Ok(WaitResult::TimedOut) => std::process::exit(124),
        Err(e) => Err(format!("mxc wait failed: {e}")),
    }
}

/// Windows のコマンドライン引用 (引数をクォートし内部の `"` をエスケープ)。
fn quote_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_owned();
    }
    if arg.contains([' ', '\t', '"']) {
        format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        arg.to_owned()
    }
}
