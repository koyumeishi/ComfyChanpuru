//! ジョブのマニフェスト表示・待機・一時ファイル後片付け。

use super::*;

// ---------------------------------------------------------------------------
// ジョブ表示・待機
// ---------------------------------------------------------------------------

pub(super) fn ext_job_manifest(job_id: &str, job: &Job, meta: Option<&ExtJobMeta>) -> Value {
    let mut outputs: Vec<Value> = Vec::new();
    if let Some(entry) = &job.entry {
        for (index, image) in images_from_entry(entry).into_iter().enumerate() {
            let filename = image
                .get("filename")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let node = image.get("node").cloned().unwrap_or(Value::Null);
            let (sink, persistent) = meta
                .and_then(|m| {
                    // node id が一致すればそれを、単一出力ならその唯一の投影をフォールバックする
                    // (history の outputs キーはノード id とは限らないため)。
                    m.outputs_proj
                        .iter()
                        .find(|o| o.get("node").cloned().unwrap_or(Value::Null) == node)
                        .or_else(|| {
                            if m.outputs_proj.len() == 1 {
                                m.outputs_proj.first()
                            } else {
                                None
                            }
                        })
                })
                .map(|o| {
                    (
                        o.get("sink")
                            .and_then(Value::as_str)
                            .unwrap_or("other")
                            .to_owned(),
                        o.get("persistent")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    )
                })
                .unwrap_or_else(|| ("other".to_owned(), false));
            outputs.push(json!({
                "index": index,
                "kind": image.get("kind").cloned().unwrap_or(json!("image")),
                "filename": filename.clone(),
                "subfolder": image.get("subfolder").cloned().unwrap_or(json!("")),
                "type": image.get("type").cloned().unwrap_or(json!("output")),
                "node": node,
                "mediaType": content_type_for(&filename),
                "sink": sink,
                "persistent": persistent,
                "url": format!("/api/ext/v1/generations/{job_id}/outputs/{index}"),
            }));
        }
    }
    json!({
        "id": job_id,
        "status": job.status,
        "message": job.message,
        "promptId": job.prompt_id,
        "progress": job.progress,
        "error": job.error,
        "recipeRef": meta.map(|m| m.recipe_ref.clone()),
        "queued": meta.map(|m| m.queued).unwrap_or(false),
        "createdAt": job.created_at,
        "finishedAt": job.finished_at,
        "outputs": outputs,
    })
}

pub(super) fn get_job(
    state: &State,
    job_id: &str,
) -> Option<std::sync::Arc<std::sync::Mutex<Job>>> {
    state.jobs.lock().unwrap().get(job_id).cloned()
}

pub(super) fn job_terminal(status: &str) -> bool {
    matches!(status, "succeeded" | "failed")
}

pub(super) fn wait_for_job(state: &State, job_id: &str, wait_secs: u64) -> bool {
    if wait_secs == 0 {
        return false;
    }
    let deadline = Instant::now() + Duration::from_secs(wait_secs);
    loop {
        match get_job(state, job_id) {
            Some(job) => {
                if job_terminal(job.lock().unwrap().status) {
                    return true;
                }
            }
            None => return false,
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// 同一FS運用時の temp 後片付け (ジョブ終端後に一度だけ)。
pub(super) fn maybe_cleanup_temp(state: &State, job_id: &str) {
    let Some(temp_dir) = state.ext.comfy_temp_dir.clone() else {
        return;
    };
    let subfolders = {
        let mut map = state.ext_jobs.lock().unwrap();
        let Some(meta) = map.get_mut(job_id) else {
            return;
        };
        if meta.cleaned {
            return;
        }
        meta.cleaned = true;
        meta.temp_subfolders.clone()
    };
    for sub in subfolders {
        let path = temp_dir.join(&sub);
        // 削除対象は comfyc-ext 配下に限る (誤削除防止)。
        // 文字列プレフィックスだけでなく、正規化後も temp_dir 配下に
        // 収まることを確認する (応答由来の subfolder に `..` が混ざっても
        // 領域外を消さない)。
        if sub.starts_with("comfyc-ext/")
            && comfyc_dirs::is_within(&path, &temp_dir)
            && comfyc_dirs::is_within(&path, &temp_dir.join("comfyc-ext"))
        {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

pub(super) fn respond_manifest(request: Request, state: &State, job_id: &str) {
    let Some(job) = get_job(state, job_id) else {
        return respond_problem(
            request,
            404,
            "not_found",
            "job not found",
            false,
            None,
            None,
        );
    };
    let (manifest, terminal) = {
        let j = job.lock().unwrap();
        let meta_map = state.ext_jobs.lock().unwrap();
        (
            ext_job_manifest(job_id, &j, meta_map.get(job_id)),
            job_terminal(j.status),
        )
    };
    if terminal {
        maybe_cleanup_temp(state, job_id);
    }
    respond_json(request, 200, manifest);
}
