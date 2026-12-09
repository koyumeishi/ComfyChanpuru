# 調査メモ: Rust スタック (crates 実バージョン)

> 取得: 2026-11-20 / 出典: crates.io API + GitHub API。

---

## 1. 実バージョン一覧

| crate | 最新 (日付) | 状態 | 備考 |
|---|---|---|---|
| `rowan` | **0.17.0** (2026-08-02) / 0.18.0-alpha.2 | stable, 維持 | 移管: ChayimFriedman2 (repo は rust-analyzer/rowan)。edition 2021 |
| `salsa` | **0.28.5** (2026-09-24) | active だが pre-1.0「experimental」 | 0.28 系 = salsa-2022 の後継 |
| `tower-lsp` | 0.20.0 (2023-08-11) | **stale** (最終 commit 2023-03-15) | ダウンロードは多い (3.29M recent) が死んだコード |
| `tower-lsp-server` | **0.23.0** (2025-12-07) / 0.24.0-rc.1 | 活発 (2026-09-11 push) | コミュニティ fork。Biome/Oxc/Harper/ast-grep/Veryl が使用 |
| `async-lsp` | 0.2.4 (2026-04-24) | 維持 | 設計は良い (ordered notifications, `&mut self`) が配管が多い |
| `lsp-types` | 0.97.0 (2024-06-04) | 事実上 **放棄** | 上流 2024-07-09 で停止 |
| `lsp-server` | 0.10.0 (2026-10-08) | active | rust-analyzer 自身の同期版 |
| `logos` | 0.16.1 (2026-01-30) | stable | `#[derive(Logos)]` |
| `chumsky` | 0.14.2 (2026-11-17) | active (repo は codeberg へ移転) | combinator |
| `ariadne` | 0.6.0 (2025-10-28) | stable | char-span |
| `codespan-reporting` | 0.13.1 (2025-10-22) | stable | byte-index |
| `insta` | 1.49.0 (2026-10-03) | active | `.snap` |
| `expect-test` | 1.5.1 (2026-11-10) | active | インライン更新 |
| `serde_json` | 1.0.154 (2026-10-11) | active | |
| `bincode` | 3.0.0 (2025-12-16) | active | 3.0 で破壊的再設計 |
| `postcard` | 1.1.3 (2025-07-24) | active | no_std serde |
| `wasm-bindgen` | 0.2.130 (2026-10-30) | active | |
| `wasm-pack` | 0.15.1 (2026-10-30) | active | host tool |
| `wasm-opt` | 0.116.1 (2024-03-31) | **stale** | Binaryen CLI を直接使う方が良い |
| `notify` | 8.2.2 (2026-11-15) | active | |
| `watchexec` | 8.4.4 (2026-10-06) | active | |
| `anyhow` | 1.0.104 | active | |
| `thiserror` | 2.0.21 | active | |
| `clap` | 4.6.9 (2026-11-20) | active | |

---

## 2. 設計上の結論

### A. salsa は rust-analyzer 外でも使える。ただし「experimental」

- crates.io の `salsa` 0.28.x は **salsa-2022 (新設計)**。
  旧 `#[salsa::query_group]` は 0.16+ の書き換えで消えた。
- 現行マクロ名 (examples/calc で確認):
  `#[salsa::input]` / `#[salsa::tracked]` / `#[salsa::interned]` /
  `#[salsa::accumulator]` / `#[salsa::db]`、derive `salsa::SalsaValue`。
- フィールド属性は `#[returns(deref)]` / `#[returns(copy)]` / `#[tracked]`。
  旧 `#[return_ref]` / `#[id]` は **廃止**。
- 最小例:

```rust
#[salsa::input(debug)]
pub struct SourceFile { #[returns(deref)] pub text: String }

#[salsa::tracked]
pub fn parse(db: &dyn salsa::Database, f: SourceFile) -> Ast { .. }

#[salsa::db]
#[derive(Default, Clone)]
struct Db { storage: salsa::Storage<Self> }
#[salsa::db] impl salsa::Database for Db {}

// let f = SourceFile::new(&db, src);
// parse(&db, f);
// f.set_text(&mut db).to(new);
// parse::accumulated::<Diagnostic>(&db, f)
```

- tracked/interned 構造体は `<'db>` を持つ。
- 診断は `accumulator` で集める (`::accumulated::<T>()`)。

### B. LSP フレームワークは **tower-lsp-server 0.23.0**

- 本家 `tower-lsp` は 2023-08-11 以降リリースゼロ (最終 commit 2023-03-15)。
  ダウンロード数は未だ多いが、**メンテされていない**。
- `tower-lsp-server` は fork で活発。0.23.0 (2025-12-07)、0.24.0-rc.1 (2026-09-11)。
- **0.23.0 に固定**する。0.24.0-rc.1 は型クレートを
  `ls-types` → `gen-lsp-types` に切り替える破壊的変更。
- `async-lsp` 0.2.4 は設計は優れるが、生態系が小さく配管が多い。
- **LSP 型は薄いアダプタモジュール越しに使う** (次の stable で import が壊れるため)。

### C. MSRV

- salsa 0.28.5 は `rust-version = "1.88"`, edition **2024**。
  リポジトリの CI は 1.95 を下限にしている。
- rowan 0.17.0 は edition 2021、`rust_version` 指定なし。
- **手元の Rust 1.100 で両方満たす**。実用下限は **1.95** (salsa 起因)。

### D. wasm32-unknown-unknown は現実的。ただし罠が 1 つ

- rowan / logos / chumsky / serde_json / codespan-reporting / anyhow / thiserror は
  すべて wasm32-unknown-unknown でビルド可 (純計算、fs・thread 無し)。
- **salsa が罠**: 既定 feature が
  `salsa_unstable, rayon, macros, inventory, accumulator`。
  `inventory` は linker constructor section で ingredient を登録するが、
  wasm32-unknown-unknown はこれをサポートしない。`rayon` も thread を要求。
  → `default-features = false, features = ["macros", "accumulator"]` にして
  **手動登録パス** を使う (salsa の CI に "Manual Registration" ジョブがある)。
- wasm 成果物に入れてはいけないもの:
  `notify`/`watchexec` (OS watcher)、`tower-lsp-server`/`lsp-server`/`async-lsp`
  (tokio の `rt-multi-thread`/`io-std`/stdio)、`wasm-pack`/`wasm-opt` (host tool)。
- サイズ見積り: `-Oz` + `wasm-opt -Oz` で
  最小 `wasm-bindgen` + `serde_json` ≈ 100–150 KB。
  rowan CST + parser + 名前解決 + 小さな型検査器で **≈ 300–600 KB .wasm
  (gzip で 120–250 KB)**。
- **LSP サーバは別ネイティブバイナリのまま**、コア crate を共有する。

---

## 3. 固定する依存 (Cargo.toml)

```toml
rowan = "0.17.0"            # 0.18.0-alpha.2 は取らない
salsa = { version = "0.28.5", default-features = false, features = ["macros", "accumulator"] }
tower-lsp-server = "0.23.0" # ls-types 0.0.6 同梱。0.24.0-rc.1 は避ける
tokio = { version = "1", features = ["rt-multi-thread", "macros", "io-std", "io-util", "sync"] }
serde = { version = "1.0", features = ["derive"] }
serde_json = { version = "1.0.154", features = ["preserve_order"] }  # ← 必須
logos = "0.16.1"
chumsky = "0.14.2"
codespan-reporting = "0.13.1"   # 好みで ariadne 0.6.0
insta = "1.49.0"                # + expect-test 1.5.1
postcard = { version = "1.1.3", features = ["use-std"] }  # bincode 3.0 より安定
notify = "8.2.2"                # native のみ
anyhow = "1.0.104"
thiserror = "2.0.21"
clap = { version = "4.6.9", features = ["derive"] }
wasm-bindgen = "0.2.130"        # wasm ビルドのみ
```

host tool (依存ではなくコマンド): wasm-pack 0.15.1、wasm-opt は Binaryen CLI を直接。

### `serde_json` の `preserve_order` は必須

`/object_info` の入力宣言順が `widgets_values` の順序を決める。
`BTreeMap` にすると UI 形式出力が壊れる (03 §3.2)。

---

## 4. 最もリスクの高い依存 2 つ

1. **salsa 0.28.5**
   - pre-1.0、書き換え履歴あり、自称 "experimental"。
   - マクロ/属性の入れ替わりが激しい
     (`#[return_ref]` → `#[returns(deref)]`、`SalsaValue` derive、`<'db>`)。
   - MSRV が速く動く (1.85 → 1.88 → 1.95)。
   - 対策: **1 クレート (`comfyc-db`) の裏に隔離**し、bump を小さな diff に保つ。
     最悪、手書きメモ化に差し替えられる構造にする。
2. **tower-lsp-server 0.23.0**
   - 0.x。型クレートを 0.24.0-rc.1 で差し替える予定 → 次の stable で import が壊れる。
   - 対策: **LSP 型を薄いアダプタモジュールに閉じ込める**。

(次点: `wasm-opt` crate は 2024-03-31 から未更新。Binaryen CLI を直接呼ぶ。)
