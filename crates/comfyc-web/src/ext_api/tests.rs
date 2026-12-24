//! ユニットテスト。

use super::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_server_rejects_userinfo_and_paths() {
        assert_eq!(
            normalize_server("http://127.0.0.1:8188/"),
            Some("http://127.0.0.1:8188".to_owned())
        );
        assert!(normalize_server("http://user@127.0.0.1:8188").is_none());
        assert!(normalize_server("http://127.0.0.1:8188/api").is_none());
        assert!(normalize_server("http://127.0.0.1:8188?x=1").is_none());
        assert!(normalize_server("ftp://127.0.0.1:8188").is_none());
    }

    #[test]
    fn sniff_png_dimensions_and_limits() {
        // 1x1 PNG の最小ヘッダ。
        let mut png = vec![0x89, b'P', b'N', b'G', b'\r', 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&1u32.to_be_bytes());
        png.extend_from_slice(&1u32.to_be_bytes());
        let info = sniff_media(&png).expect("png sniffed");
        assert_eq!((info.width, info.height, info.ext.as_str()), (1, 1, "png"));
        assert!(validate_media(&png, "image/png").is_ok());
        assert!(validate_media(&png, "image/jpeg").is_err());
    }
}
