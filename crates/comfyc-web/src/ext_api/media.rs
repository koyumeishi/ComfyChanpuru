//! 乱数 ID・SHA-256・メディア種別の sniff とサイズ/ピクセル検証。

use super::*;

// ---------------------------------------------------------------------------
// 乱数ID・メディア検証
// ---------------------------------------------------------------------------

pub(super) static RAND_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) fn random_hex(bytes: usize) -> String {
    let seq = RAND_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "{}:{nanos}:{seq}:{}",
            std::process::id(),
            BASE64.encode([0u8; 8])
        )
        .as_bytes(),
    );
    hasher.update(nanos.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .take(bytes)
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Clone)]
pub(super) struct MediaInfo {
    pub(super) ext: String,
    pub(super) media_type: String,
    pub(super) width: u64,
    pub(super) height: u64,
}

pub(super) fn be16(b: &[u8], off: usize) -> u64 {
    u16::from_be_bytes([b[off], b[off + 1]]) as u64
}
pub(super) fn be32(b: &[u8], off: usize) -> u64 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]) as u64
}
pub(super) fn le16(b: &[u8], off: usize) -> u64 {
    u16::from_le_bytes([b[off], b[off + 1]]) as u64
}

/// マジックバイトでメディア種別と寸法 (読める範囲) を判定する。
pub(super) fn sniff_media(bytes: &[u8]) -> Option<MediaInfo> {
    if bytes.len() >= 24 && bytes[..8] == [0x89, b'P', b'N', b'G', b'\r', 0x0A, 0x1A, 0x0A] {
        return Some(MediaInfo {
            ext: "png".into(),
            media_type: "image/png".into(),
            width: be32(bytes, 16),
            height: be32(bytes, 20),
        });
    }
    if bytes.len() >= 10 && &bytes[..6] == b"GIF87a"
        || bytes.len() >= 10 && &bytes[..6] == b"GIF89a"
    {
        return Some(MediaInfo {
            ext: "gif".into(),
            media_type: "image/gif".into(),
            width: le16(bytes, 6),
            height: le16(bytes, 8),
        });
    }
    if bytes.len() >= 26 && &bytes[..2] == b"BM" {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        return Some(MediaInfo {
            ext: "bmp".into(),
            media_type: "image/bmp".into(),
            width: w.unsigned_abs() as u64,
            height: h.unsigned_abs() as u64,
        });
    }
    if bytes.len() >= 16 && bytes[..2] == [0xFF, 0xD8] {
        // JPEG SOF セグメントを走査して寸法を取る。
        let (mut i, mut dims) = (2usize, (0u64, 0u64));
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                break;
            }
            let marker = bytes[i + 1];
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                dims = (be16(bytes, i + 7), be16(bytes, i + 5));
                break;
            }
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            let seg_len = be16(bytes, i + 2) as usize;
            if seg_len < 2 {
                break;
            }
            i += 2 + seg_len;
        }
        return Some(MediaInfo {
            ext: "jpg".into(),
            media_type: "image/jpeg".into(),
            width: dims.0,
            height: dims.1,
        });
    }
    if bytes.len() >= 30 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let (w, h) = if &bytes[12..16] == b"VP8X" {
            (
                (bytes[24] as u64) | ((bytes[25] as u64) << 8) | ((bytes[26] as u64) << 16),
                (bytes[27] as u64) | ((bytes[28] as u64) << 8) | ((bytes[29] as u64) << 16),
            )
        } else {
            (0, 0)
        };
        return Some(MediaInfo {
            ext: "webp".into(),
            media_type: "image/webp".into(),
            width: w,
            height: h,
        });
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        let avif = brand == b"avif" || brand == b"avis";
        return Some(MediaInfo {
            ext: if avif { "avif".into() } else { "mp4".into() },
            media_type: if avif {
                "image/avif".into()
            } else {
                "video/mp4".into()
            },
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some(MediaInfo {
            ext: "wav".into(),
            media_type: "audio/wav".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 4 && &bytes[..4] == b"fLaC" {
        return Some(MediaInfo {
            ext: "flac".into(),
            media_type: "audio/flac".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 4 && &bytes[..4] == b"OggS" {
        return Some(MediaInfo {
            ext: "ogg".into(),
            media_type: "audio/ogg".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 3 && (&bytes[..3] == b"ID3" || (bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0))
    {
        return Some(MediaInfo {
            ext: "mp3".into(),
            media_type: "audio/mpeg".into(),
            width: 0,
            height: 0,
        });
    }
    if bytes.len() >= 4 && bytes[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some(MediaInfo {
            ext: "webm".into(),
            media_type: "video/webm".into(),
            width: 0,
            height: 0,
        });
    }
    None
}

/// Content-Type のヒントとマジックバイトの整合を検証する。
pub(super) fn validate_media(
    bytes: &[u8],
    content_type_hint: &str,
) -> Result<MediaInfo, ProblemTuple> {
    let hint = content_type_hint
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if let Some(info) = sniff_media(bytes) {
        let hint_family = hint.split('/').next().unwrap_or("");
        let info_family = info.media_type.split('/').next().unwrap_or("");
        if !hint.is_empty() && hint != "application/octet-stream" && hint_family != info_family {
            return Err(problem_tuple(
                415,
                "unsupported_media_type",
                "media type does not match content",
            ));
        }
        // 同一ファミリ内でも image の具体種別がヒントと大きく違う場合は拒否する
        // (例: image/png と申告して JPEG 本体)。
        if hint_family == "image" && hint != info.media_type {
            return Err(problem_tuple(
                415,
                "unsupported_media_type",
                "image format does not match Content-Type",
            ));
        }
        return Ok(info);
    }
    if hint.starts_with("text/") || hint == "application/json" {
        if std::str::from_utf8(bytes).is_err() {
            return Err(problem_tuple(
                400,
                "bad_request",
                "text body is not valid UTF-8",
            ));
        }
        let ext = match hint.as_str() {
            "text/plain" => "txt",
            "text/markdown" => "md",
            "text/csv" => "csv",
            "application/json" => "json",
            _ => "txt",
        };
        return Ok(MediaInfo {
            ext: ext.into(),
            media_type: if hint.is_empty() {
                "text/plain".into()
            } else {
                hint
            },
            width: 0,
            height: 0,
        });
    }
    Err(problem_tuple(
        415,
        "unsupported_media_type",
        "unrecognized media content",
    ))
}

pub(super) const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
pub(super) const MAX_IMAGE_DIMENSION: u64 = 16384;

pub(super) fn check_pixel_limits(info: &MediaInfo) -> Result<(), ProblemTuple> {
    if info.width > MAX_IMAGE_DIMENSION || info.height > MAX_IMAGE_DIMENSION {
        return Err(problem_tuple(
            413,
            "payload_too_large",
            "image dimension exceeds limit",
        ));
    }
    if info.width.checked_mul(info.height).unwrap_or(u64::MAX) > MAX_IMAGE_PIXELS {
        return Err(problem_tuple(
            413,
            "payload_too_large",
            "image pixel count exceeds limit",
        ));
    }
    Ok(())
}
