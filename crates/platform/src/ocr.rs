use shengji_domain::{codes, Fault};

#[cfg(windows)]
pub fn ocr_image_bytes(bytes: &[u8]) -> Result<String, Fault> {
    use windows::Graphics::Imaging::BitmapDecoder;
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let stream = InMemoryRandomAccessStream::new()
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建 OCR 图像流：{e}")))?;
    let writer = DataWriter::CreateDataWriter(&stream)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建 OCR 写入器：{e}")))?;
    writer
        .WriteBytes(bytes)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入 OCR 图像：{e}")))?;
    let _ = writer
        .StoreAsync()
        .and_then(|op| {
            let _ = op.join()?;
            Ok(())
        });
    writer
        .FlushAsync()
        .and_then(|op| op.join())
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法刷新 OCR 图像：{e}")))?;
    // DataWriter closes its underlying stream when dropped unless detached.
    let _ = writer.DetachStream();
    drop(writer);
    stream
        .Seek(0)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法定位 OCR 图像：{e}")))?;
    let decoder = BitmapDecoder::CreateAsync(&stream)
        .and_then(|op| op.join())
        .map_err(|e| Fault::new(codes::UNSUPPORTED_MEDIA, format!("无法解码截图：{e}")))?;
    let bitmap = decoder
        .GetSoftwareBitmapAsync()
        .and_then(|op| op.join())
        .map_err(|e| Fault::new(codes::UNSUPPORTED_MEDIA, format!("无法读取截图像素：{e}")))?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|e| Fault::new(codes::MODEL_MISSING, format!("系统没有可用的 OCR 语言：{e}")))?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|op| op.join())
        .map_err(|e| Fault::new(codes::INTERNAL, format!("系统 OCR 失败：{e}")))?;
    let lines = result
        .Lines()
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法读取 OCR 结果：{e}")))?;
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if let Ok(text) = line.Text() {
            let s = normalize_ocr_line(&text.to_string());
            if !s.trim().is_empty() {
                out.push(s);
            }
        }
    }
    Ok(out.join("\n"))
}

/// Windows OCR (especially the Chinese recognizer) returns one word per CJK
/// glyph. Collapse the artificial spaces between CJK characters and around
/// fullwidth punctuation, and re-join spaced-out ASCII glyph runs, while
/// preserving normal spaces between Latin words and numbers.
pub fn normalize_ocr_line(line: &str) -> String {
    fn is_cjk(c: char) -> bool {
        matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
    }
    fn is_fullwidth_punct(c: char) -> bool {
        matches!(c, '，' | '。' | '！' | '？' | '：' | '；' | '、' | '（' | '）' | '“' | '”' | '‘' | '’' | '《' | '》' | '…' | '—')
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ' ' || c == '\u{3000}' {
            let prev = out.last().copied();
            let next = chars.get(i + 1).copied();
            let drop = match (prev, next) {
                (Some(p), Some(n)) => {
                    (is_cjk(p) && is_cjk(n))
                        || is_fullwidth_punct(p)
                        || is_fullwidth_punct(n)
                        || (p.is_ascii_digit() && n == ':')
                        || (p == ':' && n.is_ascii_digit())
                }
                _ => true,
            };
            if !drop {
                if out.last() != Some(&' ') {
                    out.push(' ');
                }
            }
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    let joined: String = out.into_iter().collect();
    let trimmed = joined.trim();
    // Windows OCR often emits "A U R A" / "S 0 U N D"; join runs of
    // single-character ASCII tokens while keeping ordinary words separate.
    let tokens: Vec<&str> = trimmed.split(' ').collect();
    if tokens.len() >= 2
        && tokens
            .iter()
            .all(|t| t.chars().count() == 1 && t.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        return tokens.concat();
    }
    trimmed.to_string()
}

#[cfg(not(windows))]
pub fn ocr_image_bytes(_bytes: &[u8]) -> Result<String, Fault> {
    Err(Fault::new(codes::UNSUPPORTED, "OCR 仅支持 Windows。"))
}
