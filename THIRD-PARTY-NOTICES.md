# 声迹 Windows 第三方组件与许可

版本：2026-12-15（Windows 候选版 1.0.0）

本文件列出当前源码与安装包中使用的主要第三方组件。完整 Rust 依赖及版本见
`Cargo.lock`，前端依赖见 `pnpm-lock.yaml`。许可能力以各项目原始仓库/模型卡片为准；
对外分发前请由发布负责人复核模型权重条款。

## 应用运行时（随安装包）

| 组件 | 版本/来源 | 许可 | 备注 |
|---|---|---|---|
| Tauri / Wry / tao | 2.x | MIT / Apache-2.0 | 桌面壳与 WebView2 绑定 |
| tauri-plugin-notification | 2.8.1 | MIT / Apache-2.0 | Windows 原生 Toast 与点击回调 |
| notify-rust | 4.19.0（Tauri 通知插件依赖） | MIT / Apache-2.0 | 通知后端传递依赖 |
| tauri-winrt-notification | 0.8.1（Tauri 通知插件依赖） | MIT / Apache-2.0 | Windows WinRT Toast |
| Microsoft Edge WebView2 Runtime | 系统运行时（本机 149.0.4022.98） | Microsoft 分发条款 | 安装器可引导安装；不随源码分发 |
| React / React DOM | 18.3.1 | MIT | 界面 |
| Zustand | 5.x | MIT | 状态管理 |
| Vite / TypeScript / Vitest | 构建期工具 | MIT / Apache-2.0 | 不进入最终运行包 |
| sherpa-onnx | 1.13.8（win-x64-shared-MD-Release） | Apache-2.0 | VAD+ASR、分人 CLI、声纹 C API |
| ONNX Runtime | 随 sherpa-onnx 发布包 | MIT | `onnxruntime.dll` |
| llama.cpp | b13146 CPU 构建 | MIT | 本机 Qwen3-VL 推理；`libomp.dll` 为 LLVM OpenMP（Apache-2.0 with LLVM exceptions，许可证见 `resources/llama/LICENSE-LLVM-OpenMP`） |
| Silero VAD | 随 SenseVoice 目录 | MIT | 许可证原文见 `licenses/SILERO-VAD-MIT.txt` |
| pyannote segmentation-3.0（ONNX） | sherpa-onnx 转换 | MIT | 许可证原文见 `licenses/PYANNOTE-SEGMENTATION-3.0-MIT.txt` |
| 3D-Speaker ERes2Net（zh-ch16k512dim） | ModelScope / 3D-Speaker，ONNX 转换 | Apache-2.0 | 声纹嵌入模型；随 `resources/models/Speaker/embedding.onnx` |
| SenseVoiceSmall（int8） | FunAudioLLM/SenseVoice，ModelScope `iic/SenseVoiceSmall` | Apache-2.0 | 内置离线转写；随 `resources/models/SenseVoice` |
| 标点恢复模型（CT-Transformer zh/en int8） | sherpa-onnx punctuation model zoo | Apache-2.0 | 当前版本随包但未启用 |

## 用户按需下载的模型（不随安装包）

| 组件 | 版本/来源 | 许可 | 校验 |
|---|---|---|---|
| Qwen3-VL-2B-Instruct GGUF Q4_K_M | Qwen 官方 GGUF（ModelScope / Hugging Face） | Apache-2.0（上游模型卡标注） | 见 `crates/engine/src/resources.rs` 中 SHA-256 与字节数 |
| Qwen3-VL-2B mmproj Q8_0 | 同上 | Apache-2.0 | 同上 |
| FireRedASR2S（encoder/decoder/tokens int8） | FireRedTeam / Hugging Face | Apache-2.0（上游模型卡标注） | 同上 |

模型下载由应用内资产安装器完成，安装后校验 SHA-256；本机验收以本机 HTTP 镜像验证了下载器
的断点续传、取消/重试与真实哈希，真实 Hugging Face 外网下载未完整验收。

## 开发与测试使用、未随包分发的参考材料

- 规范包、Mac 样例与截图（`fixtures/`、`docs/specs/`）仅用于开发验收，不属于产品运行时。
- `llama.cpp` 发布目录中未使用的命令行工具仍随资源目录保留；正式瘦身前可裁剪。

## 许可文本

- Apache License 2.0：`licenses/APACHE-2.0.txt`
- MIT（llama.cpp）：`licenses/LLAMA-CPP-MIT.txt`
- MIT（Silero VAD）：`licenses/SILERO-VAD-MIT.txt`
- MIT（pyannote segmentation-3.0）：`licenses/PYANNOTE-SEGMENTATION-3.0-MIT.txt`
- LLVM OpenMP 例外文本：`resources/llama/LICENSE-LLVM-OpenMP`
- 其它 Rust/Node 依赖的许可证保留在各包源码或分发目录中。

## 尚需发布前确认

1. 模型权重是否允许在当前组织/分发范围内再分发（尤其 Qwen3-VL、FireRedASR2、SenseVoice、3D-Speaker 与 pyannote 转换权重）。
2. 是否有需要随包附带的 NOTICE 文件或专利声明。
3. 安装包若上架或对外分发，需补充代码签名、发布者信息与最终许可清单。
