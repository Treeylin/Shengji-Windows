use shengji_domain::{codes, Fault};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub struct Resources {
    dir: PathBuf,
}

impl Resources {
    pub fn discover(explicit: Option<&Path>, exe: &Path) -> Self {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(p) = explicit {
            candidates.push(p.to_path_buf());
        }
        if let Ok(p) = std::env::var("SHENGJI_RESOURCES") {
            if !p.is_empty() {
                candidates.push(PathBuf::from(p));
            }
        }
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("resources"));
            candidates.push(parent.join("Resources"));
            candidates.push(parent.join("..").join("resources"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("resources"));
        }
        if cfg!(debug_assertions) {
            candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources"));
        }
        let found = candidates
            .into_iter()
            .find(|c| c.join("models").join("SenseVoice").join("model.int8.onnx").exists())
            .unwrap_or_else(|| {
                exe.parent()
                    .map(|p| p.join("resources"))
                    .unwrap_or_else(|| PathBuf::from("resources"))
            });
        Self { dir: found }
    }

    pub fn root(&self) -> &Path {
        &self.dir
    }
    pub fn has_bundled_sense_voice(&self) -> bool {
        self.dir.join("models/SenseVoice/model.int8.onnx").exists()
    }
    pub fn sense_voice_model(&self) -> PathBuf {
        self.dir.join("models/SenseVoice/model.int8.onnx")
    }
    pub fn sense_voice_tokens(&self) -> PathBuf {
        self.dir.join("models/SenseVoice/tokens.txt")
    }
    pub fn silero_vad(&self) -> PathBuf {
        self.dir.join("models/SenseVoice/silero_vad.onnx")
    }
    pub fn punctuation_model(&self) -> PathBuf {
        self.dir.join("models/Punctuation/model.int8.onnx")
    }
    pub fn speaker_segmentation(&self) -> PathBuf {
        self.dir.join("models/Speaker/segmentation.onnx")
    }
    pub fn speaker_embedding(&self) -> PathBuf {
        self.dir.join("models/Speaker/embedding.onnx")
    }
    pub fn sherpa_bin(&self, exe: &str) -> PathBuf {
        self.dir.join("sherpa/bin").join(exe)
    }
    pub fn sherpa_lib_dir(&self) -> PathBuf {
        self.dir.join("sherpa/lib")
    }
    pub fn llama_dir(&self) -> PathBuf {
        self.dir.join("llama")
    }
    pub fn llama_server(&self) -> PathBuf {
        self.llama_dir().join("llama-server.exe")
    }
    pub fn licenses_dir(&self) -> PathBuf {
        self.dir.join("licenses")
    }
}

pub struct ModelFileDef {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub urls: &'static [&'static str],
}

pub struct ModelAssetDef {
    pub id: &'static str,
    pub title: &'static str,
    pub files: &'static [ModelFileDef],
}

pub const FILES_TEXT: &[ModelFileDef] = &[ModelFileDef {
    name: "Qwen3VL-2B-Instruct-Q4_K_M.gguf",
    size: 1_107_409_952,
    sha256: "089d75c52f4b7ffc56ba998ffc50aae89fcafc755f9e7208aacca281dca6c2ae",
    urls: &[
        "https://www.modelscope.cn/models/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/master/Qwen3VL-2B-Instruct-Q4_K_M.gguf",
        "https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/main/Qwen3VL-2B-Instruct-Q4_K_M.gguf",
    ],
}];

pub const FILES_VISION: &[ModelFileDef] = &[ModelFileDef {
    name: "mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf",
    size: 445_053_216,
    sha256: "f9a68fabba69c3b81e153367b2c7521030b0fa8bb0de400c9599c8e6725f9c82",
    urls: &[
        "https://www.modelscope.cn/models/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/master/mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf",
        "https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/main/mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf",
    ],
}];

pub const FILES_FIRE_RED: &[ModelFileDef] = &[
    ModelFileDef {
        name: "tokens.txt",
        size: 79_172,
        sha256: "1bc613de2112d257e61a349c3e72d1b1a9cf19c33d3ca954197ad2171e5ea07b",
        urls: &[
            "https://huggingface.co/csukuangfj2/sherpa-onnx-fire-red-asr2-zh_en-int8-2026-02-26/resolve/main/tokens.txt",
        ],
    },
    ModelFileDef {
        name: "decoder.int8.onnx",
        size: 417_291_928,
        sha256: "b840ce7196ae4a14d05ae84bbf56082b6b61ccec5610fda907dddbcea37354ff",
        urls: &[
            "https://huggingface.co/csukuangfj2/sherpa-onnx-fire-red-asr2-zh_en-int8-2026-02-26/resolve/main/decoder.int8.onnx",
        ],
    },
    ModelFileDef {
        name: "encoder.int8.onnx",
        size: 817_286_833,
        sha256: "54048d66b6e8f3c80ea7ce95efe794587b0fd81d7271651d0decd3803852ae82",
        urls: &[
            "https://huggingface.co/csukuangfj2/sherpa-onnx-fire-red-asr2-zh_en-int8-2026-02-26/resolve/main/encoder.int8.onnx",
        ],
    },
];

pub const ASSET_DEFS: &[ModelAssetDef] = &[
    ModelAssetDef {
        id: "text",
        title: "Qwen3-VL 离线纪要",
        files: FILES_TEXT,
    },
    ModelAssetDef {
        id: "vision",
        title: "Qwen3-VL 截图理解",
        files: FILES_VISION,
    },
    ModelAssetDef {
        id: "fireRed",
        title: "FireRedASR2 普通话",
        files: FILES_FIRE_RED,
    },
];

pub fn asset_def(id: &str) -> Option<&'static ModelAssetDef> {
    ASSET_DEFS.iter().find(|d| d.id == id)
}

/// Resolves the source URLs used by the asset downloader for one file.
///
/// QA test hook (debug builds only): when `SHENGJI_QA_ASSET_ORIGIN` is a
/// loopback origin such as `http://127.0.0.1:18080`, the scheme and authority
/// of each canonical asset URL are replaced with that origin while the path is
/// preserved. This lets QA exercise the real downloader, resume and hash
/// verification against a local mirror without touching HuggingFace.
///
/// Release builds compile the hook out completely (`#[cfg(debug_assertions)]`),
/// so they always use the canonical HTTPS URLs declared above. This helper does
/// not change size/SHA-256 verification; callers still validate both.
pub fn asset_download_urls(file: &ModelFileDef) -> Vec<String> {
    #[cfg(debug_assertions)]
    {
        if let Some(origin) = qa_asset_origin() {
            let mut rewritten = Vec::with_capacity(file.urls.len());
            let mut all_rewritten = true;
            for url in file.urls {
                match rewrite_asset_url(url, &origin) {
                    Some(mirrored) => rewritten.push(mirrored),
                    None => {
                        all_rewritten = false;
                        break;
                    }
                }
            }
            if all_rewritten && !rewritten.is_empty() {
                return rewritten;
            }
            eprintln!(
                "[assets] SHENGJI_QA_ASSET_ORIGIN skipped: every source URL must be a canonical HTTPS asset URL"
            );
        }
    }
    file.urls.iter().map(|url| (*url).to_string()).collect()
}

/// Reads the debug-only QA mirror origin from the environment.
#[cfg(debug_assertions)]
fn qa_asset_origin() -> Option<url::Url> {
    let raw = std::env::var("SHENGJI_QA_ASSET_ORIGIN").ok()?;
    qa_asset_origin_from(&raw)
}

/// Accepts only a credential-free loopback HTTP(S) origin with no path, query
/// or fragment, so the test hook cannot silently become a general mirror switch.
#[cfg(debug_assertions)]
fn qa_asset_origin_from(raw: &str) -> Option<url::Url> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let Ok(origin) = url::Url::parse(raw) else {
        eprintln!("[assets] SHENGJI_QA_ASSET_ORIGIN ignored: not a valid URL");
        return None;
    };
    if !matches!(origin.scheme(), "http" | "https") {
        eprintln!("[assets] SHENGJI_QA_ASSET_ORIGIN ignored: scheme must be http or https");
        return None;
    }
    if !origin.username().is_empty() || origin.password().is_some() {
        eprintln!("[assets] SHENGJI_QA_ASSET_ORIGIN ignored: credentials are not allowed");
        return None;
    }
    if !matches!(origin.path(), "" | "/") || origin.query().is_some() || origin.fragment().is_some() {
        eprintln!(
            "[assets] SHENGJI_QA_ASSET_ORIGIN ignored: value must be an origin without path, query or fragment"
        );
        return None;
    }
    match origin.host_str() {
        Some("127.0.0.1") | Some("localhost") | Some("::1") => Some(origin),
        _ => {
            eprintln!("[assets] SHENGJI_QA_ASSET_ORIGIN ignored: only loopback hosts are allowed");
            None
        }
    }
}

/// Replaces scheme+authority of an HTTPS asset URL with the QA origin while
/// keeping the path (and query, if any) untouched.
#[cfg(debug_assertions)]
fn rewrite_asset_url(original: &str, origin: &url::Url) -> Option<String> {
    let parsed = url::Url::parse(original).ok()?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return None;
    }
    let base = origin.as_str().trim_end_matches('/');
    let mut target = format!("{base}{}", parsed.path());
    if let Some(query) = parsed.query() {
        target.push('?');
        target.push_str(query);
    }
    let checked = url::Url::parse(&target).ok()?;
    if checked.scheme() != origin.scheme() || checked.host_str() != origin.host_str() {
        return None;
    }
    Some(target)
}

pub fn asset_total(def: &ModelAssetDef) -> u64 {
    def.files.iter().map(|f| f.size).sum()
}

/// Deterministic manifest digest used as the directory version for an asset.
pub fn manifest_digest(def: &ModelAssetDef) -> String {
    let mut hasher = Sha256::new();
    hasher.update(def.id.as_bytes());
    for f in def.files {
        hasher.update(f.name.as_bytes());
        hasher.update(f.sha256.as_bytes());
        hasher.update(f.size.to_le_bytes());
    }
    hex::encode(hasher.finalize())
}

pub fn asset_dir(models_root: &Path, def: &ModelAssetDef) -> PathBuf {
    models_root.join(def.id).join(manifest_digest(def))
}

pub fn asset_installed(models_root: &Path, def: &ModelAssetDef) -> Option<PathBuf> {
    let dir = asset_dir(models_root, def);
    let ok = def.files.iter().all(|f| {
        let p = dir.join(f.name);
        p.metadata().map(|m| m.len() == f.size).unwrap_or(false)
    });
    if ok {
        Some(dir)
    } else {
        None
    }
}

pub fn sha256_file(path: &Path) -> Result<String, Fault> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| Fault::new(codes::ASSET_MISSING, format!("无法读取模型文件 {}：{e}", path.display())))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)
        .map_err(|e| Fault::new(codes::INTERNAL, format!("读取模型文件失败：{e}")))?;
    Ok(hex::encode(hasher.finalize()))
}

pub fn verify_asset(models_root: &Path, def: &ModelAssetDef) -> bool {
    let Some(dir) = asset_installed(models_root, def) else {
        return false;
    };
    def.files.iter().all(|f| {
        sha256_file(&dir.join(f.name))
            .map(|h| h.eq_ignore_ascii_case(f.sha256))
            .unwrap_or(false)
    })
}

pub fn qwen_files(models_root: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let text = asset_def("text").and_then(|d| asset_installed(models_root, d))?;
    let text_file = text.join(FILES_TEXT[0].name);
    let vision_file = asset_def("vision")
        .and_then(|d| asset_installed(models_root, d))
        .map(|d| d.join(FILES_VISION[0].name));
    Some((text_file, vision_file))
}

pub fn fire_red_files(models_root: &Path) -> Option<PathBuf> {
    asset_def("fireRed").and_then(|d| asset_installed(models_root, d))
}

#[cfg(all(test, debug_assertions))]
mod qa_mirror_tests {
    use super::*;

    #[test]
    fn qa_origin_accepts_only_loopback_origins() {
        let origin = qa_asset_origin_from("http://127.0.0.1:18080").unwrap();
        assert_eq!(origin.port(), Some(18080));
        assert!(qa_asset_origin_from("http://localhost:8080").is_some());
        assert!(qa_asset_origin_from("https://127.0.0.1:8443").is_some());
        assert!(qa_asset_origin_from("http://example.com").is_none());
        assert!(qa_asset_origin_from("http://127.0.0.1:18080/prefix").is_none());
        assert!(qa_asset_origin_from("http://127.0.0.1:18080?x=1").is_none());
        assert!(qa_asset_origin_from("http://user:pass@127.0.0.1:18080").is_none());
        assert!(qa_asset_origin_from("ftp://127.0.0.1:2121").is_none());
        assert!(qa_asset_origin_from("").is_none());
    }

    #[test]
    fn qa_origin_rewrites_host_and_keeps_asset_path() {
        let origin = qa_asset_origin_from("http://127.0.0.1:18080").unwrap();
        for file in FILES_FIRE_RED {
            let real = url::Url::parse(file.urls[0]).unwrap();
            let mirrored = rewrite_asset_url(file.urls[0], &origin).unwrap();
            assert_eq!(mirrored, format!("http://127.0.0.1:18080{}", real.path()));
            assert_eq!(url::Url::parse(&mirrored).unwrap().path(), real.path());
        }
        let qwen = rewrite_asset_url(FILES_TEXT[0].urls[0], &origin).unwrap();
        assert!(qwen.starts_with("http://127.0.0.1:18080/models/Qwen/"));
        assert!(qwen.ends_with("/Qwen3VL-2B-Instruct-Q4_K_M.gguf"));
    }

    #[test]
    fn qa_origin_never_rewrites_non_https_sources() {
        let origin = qa_asset_origin_from("http://127.0.0.1:18080").unwrap();
        assert!(rewrite_asset_url("http://huggingface.co/x/tokens.txt", &origin).is_none());
        assert!(rewrite_asset_url("file:///C:/models/tokens.txt", &origin).is_none());
        assert!(rewrite_asset_url("not a url", &origin).is_none());
    }
}
