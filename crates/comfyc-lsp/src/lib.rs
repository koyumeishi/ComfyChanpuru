//! `comfyc-lsp` ライブラリ: LSP 機能の純粋ロジック (`features`) を公開する。
//!
//! バイナリ (`main.rs` の言語サーバ) だけでなく、同じ補完・hover 等の
//! ロジックを HTTP 経由で再利用するクライアント (例: `comfyc-web` の
//! Web エディタ) からも使えるようにするための入り口。

pub mod features;
