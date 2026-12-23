//! LSP 機能の純粋ロジック (補完・hover・位置変換)。
//!
//! テキストとスキーマだけから結果を計算する (I/O なし) ため単体テスト可能。
//! 文脈判定は CST の祖先関係で行い、カーソル直前の単語も併用する。
//!
//! 機能ごとにサブモジュールへ分割し、公開 API だけをこのモジュールから再公開する。

mod analysis;
mod completion;
mod cst;
mod definition;
mod display;
mod hover;
mod position;
mod schema_info;
mod signature;
mod symbols;
mod text;

pub use completion::completion_items;
pub use definition::definition_at;
pub use hover::hover_at;
pub use position::{offset_at, position_at};
pub use signature::signature_help;
pub use symbols::document_symbols;

#[cfg(test)]
mod tests;
