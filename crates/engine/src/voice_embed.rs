use crate::resources::Resources;
use shengji_domain::{codes, Fault};
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::Arc;

#[repr(C)]
struct ExtractorConfig {
    model: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
}

type CreateExtractor = unsafe extern "C" fn(*const ExtractorConfig) -> *const c_void;
type DestroyExtractor = unsafe extern "C" fn(*const c_void);
type ExtractorDim = unsafe extern "C" fn(*const c_void) -> i32;
type CreateStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type IsReady = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;
type ComputeEmbedding = unsafe extern "C" fn(*const c_void, *const c_void) -> *const f32;
type DestroyEmbedding = unsafe extern "C" fn(*const f32);
type AcceptWaveform = unsafe extern "C" fn(*const c_void, i32, *const f32, i32);
type DestroyStream = unsafe extern "C" fn(*const c_void);

pub struct VoiceEmbedder {
    _ort: libloading::Library,
    _ort_shared: Option<libloading::Library>,
    sherpa: libloading::Library,
    extractor: *const c_void,
    dim: usize,
    destroy_extractor: DestroyExtractor,
    create_stream: CreateStream,
    is_ready: IsReady,
    compute: ComputeEmbedding,
    destroy_embedding: DestroyEmbedding,
    accept: AcceptWaveform,
    destroy_stream: DestroyStream,
}

unsafe impl Send for VoiceEmbedder {}
unsafe impl Sync for VoiceEmbedder {}

impl VoiceEmbedder {
    pub fn load(resources: &Resources) -> Result<Arc<Self>, Fault> {
        let model = resources.speaker_embedding();
        if !model.exists() {
            return Err(Fault::new(codes::MODEL_MISSING, "本机声纹模型缺失，请重新安装声迹。"));
        }
        let lib_dir: PathBuf = resources.sherpa_lib_dir();
        let ort = unsafe { libloading::Library::new(lib_dir.join("onnxruntime.dll")) }
            .map_err(|e| Fault::new(codes::MODEL_MISSING, format!("无法加载 ONNX Runtime：{e}")))?;
        let ort_shared = unsafe {
            libloading::Library::new(lib_dir.join("onnxruntime_providers_shared.dll"))
        }
        .ok();
        let sherpa = unsafe {
            libloading::Library::new(lib_dir.join("sherpa-onnx-c-api.dll"))
        }
        .map_err(|e| Fault::new(codes::MODEL_MISSING, format!("无法加载声纹运行库：{e}")))?;
        unsafe {
            macro_rules! sym {
                ($name:literal, $ty:ty) => {
                    *sherpa
                        .get::<$ty>(concat!($name, "\0").as_bytes())
                        .map_err(|e| {
                            Fault::new(
                                codes::MODEL_MISSING,
                                format!("声纹运行库缺少接口 {}：{e}", $name),
                            )
                        })?
                };
            }
            let create: CreateExtractor = sym!(
                "SherpaOnnxCreateSpeakerEmbeddingExtractor",
                CreateExtractor
            );
            let destroy_extractor: DestroyExtractor = sym!(
                "SherpaOnnxDestroySpeakerEmbeddingExtractor",
                DestroyExtractor
            );
            let dim_fn: ExtractorDim =
                sym!("SherpaOnnxSpeakerEmbeddingExtractorDim", ExtractorDim);
            let create_stream: CreateStream = sym!(
                "SherpaOnnxSpeakerEmbeddingExtractorCreateStream",
                CreateStream
            );
            let is_ready: IsReady =
                sym!("SherpaOnnxSpeakerEmbeddingExtractorIsReady", IsReady);
            let compute: ComputeEmbedding = sym!(
                "SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding",
                ComputeEmbedding
            );
            let destroy_embedding: DestroyEmbedding = sym!(
                "SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding",
                DestroyEmbedding
            );
            let accept: AcceptWaveform =
                sym!("SherpaOnnxOnlineStreamAcceptWaveform", AcceptWaveform);
            let destroy_stream: DestroyStream =
                sym!("SherpaOnnxDestroyOnlineStream", DestroyStream);
            let model_c = CString::new(model.to_string_lossy().as_bytes())
                .map_err(|_| Fault::new(codes::MODEL_MISSING, "模型路径包含非法字符。"))?;
            let provider_c = CString::new("cpu").unwrap();
            let config = ExtractorConfig {
                model: model_c.as_ptr(),
                num_threads: 2,
                debug: 0,
                provider: provider_c.as_ptr(),
            };
            let extractor = create(&config);
            if extractor.is_null() {
                return Err(Fault::new(codes::MODEL_MISSING, "无法初始化本机声纹模型。"));
            }
            let dim = dim_fn(extractor);
            if dim <= 0 {
                destroy_extractor(extractor);
                return Err(Fault::new(codes::INTERNAL, "声纹模型维数无效。"));
            }
            Ok(Arc::new(Self {
                _ort: ort,
                _ort_shared: ort_shared,
                sherpa,
                extractor,
                dim: dim as usize,
                destroy_extractor,
                create_stream,
                is_ready,
                compute,
                destroy_embedding,
                accept,
                destroy_stream,
            }))
        }
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Computes an embedding from 48 kHz mono s16 samples. The clip is box
    /// filtered to 16 kHz before entering the extractor.
    pub fn embed_pcm48(&self, samples: &[i16]) -> Result<Vec<f32>, Fault> {
        let mut mono16: Vec<f32> = Vec::with_capacity(samples.len() / 3 + 1);
        let mut i = 0;
        while i + 2 < samples.len() {
            let sum = samples[i] as i32 + samples[i + 1] as i32 + samples[i + 2] as i32;
            mono16.push(sum as f32 / 3.0 / 32768.0);
            i += 3;
        }
        unsafe {
            let stream = (self.create_stream)(self.extractor);
            if stream.is_null() {
                return Err(Fault::new(codes::INTERNAL, "无法创建声纹特征流。"));
            }
            (self.accept)(stream, 16_000, mono16.as_ptr(), mono16.len() as i32);
            if (self.is_ready)(self.extractor, stream) == 0 {
                (self.destroy_stream)(stream);
                return Err(Fault::new(codes::NO_SPEECH, "声纹片段太短，无法提取声音特征。"));
            }
            let ptr = (self.compute)(self.extractor, stream);
            if ptr.is_null() {
                (self.destroy_stream)(stream);
                return Err(Fault::new(codes::NO_SPEECH, "无法提取声音特征。"));
            }
            let vector = std::slice::from_raw_parts(ptr, self.dim).to_vec();
            (self.destroy_embedding)(ptr);
            (self.destroy_stream)(stream);
            if vector.iter().any(|v| !v.is_finite()) {
                return Err(Fault::new(codes::NO_SPEECH, "声纹特征无效。"));
            }
            Ok(normalize(vector))
        }
    }
}

impl Drop for VoiceEmbedder {
    fn drop(&mut self) {
        unsafe {
            if !self.extractor.is_null() {
                (self.destroy_extractor)(self.extractor);
            }
        }
        let _ = &self.sherpa;
    }
}

pub fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut v {
            *x /= norm;
        }
    }
    v
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}
