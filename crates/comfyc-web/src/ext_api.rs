//! 外部ソフト向け REST API (`/api/ext/v1/*`, docs/en/agent/design/11-external-rest-api.md)。
//!
//! - 入力は ephemeral を既定とする: ComfyUI の temp 領域へ配置し、
//!   `<subfolder>/<name>[temp]` 注釈形で LoadImage 系に読ませる (永続 input へ書かない)。
//! - 実行は非同期 202 + ポーリングを正規形とし、`?wait=<秒>` の同期ショートカットを併設する。
//! - エラーは RFC 9457 Problem Details 形式 (`application/problem+json`)。
//! - ComfyUI サーバは設定に固定し、リクエスト指定は allowlist 一致時のみ受理する (SSRF 対策)。
//!
//! モジュール構成:
//! - [`config`] / [`auth`]: 設定・トークン / Problem Details・Host/Origin/Bearer 認証
//! - [`media`]: 乱数 ID・メディア sniff とサイズ検証
//! - [`descriptor`] / [`handlers`]: descriptor 投影と recipe 解決 / health・recipes・uploads
//! - [`params`] / [`create`]: 入力検証と束縛 / generations 作成
//! - [`lifecycle`] / [`outputs`]: ジョブ待機と temp 後片付け / ジョブ取得・出力・キャンセル

use super::*;
use crate::compile::{compile_source, current_schema, ProjectContext};
use crate::generate_api::invalidate_object_info;
use crate::http::{
    content_type_for, percent_decode, read_bytes, request_header, respond_empty, respond_json,
    respond_json_headers,
};
use crate::jobs::{images_from_entry, prune_jobs, spawn_run_job};
use crate::recipes::{
    compile_recipe_entry, discover_recipes, find_recipe_dir, recipe_lib_paths,
    sanitize_recipe_segment,
};
use crate::store::validate_recipe;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response};

mod auth;
mod config;
mod create;
mod descriptor;
mod handlers;
mod lifecycle;
mod media;
mod outputs;
mod params;

use auth::*;
use config::*;
use descriptor::*;
use handlers::*;
use lifecycle::*;
use media::*;
use outputs::*;
use params::*;

pub(crate) use config::{
    env_nonempty, host_part, is_loopback_host, ExtConfig, ExtJobMeta, UploadReg,
};
pub(crate) use create::handle_create;
pub(crate) use handlers::{
    handle_descriptor_library, handle_descriptor_tree, handle_health, handle_recipes, handle_upload,
};
pub(crate) use outputs::{handle_cancel, handle_get_generation};

#[cfg(test)]
mod tests;
