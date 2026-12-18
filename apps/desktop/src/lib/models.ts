import type { Asset } from '@/api/contracts';
import { formatBytes, hostOf } from './format';

export interface ModelSourceFile {
  name: string;
  size: number;
  urls: string[];
}

export interface ModelAssetMeta {
  id: string;
  name: string;
  description: string;
  note?: string;
  sources: ModelSourceFile[];
}

const HF_QWEN = 'https://huggingface.co/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/main/';
const MS_QWEN = 'https://www.modelscope.cn/models/Qwen/Qwen3-VL-2B-Instruct-GGUF/resolve/master/';
const HF_FIRE = 'https://huggingface.co/csukuangfj2/sherpa-onnx-fire-red-asr2-zh_en-int8-2026-02-26/resolve/main/';

/** 模型展示元数据与来源清单（与 08-ai/models.json 对齐；仅用于界面与复制下载地址）。 */
export const MODEL_ASSETS: Record<string, ModelAssetMeta> = {
  fireRed: {
    id: 'fireRed',
    name: 'FireRedASR2 · 普通话',
    description: '普通话识别可选模型，按需下载。',
    sources: [
      { name: 'tokens.txt', size: 79172, urls: [`${HF_FIRE}tokens.txt`] },
      { name: 'decoder.int8.onnx', size: 417291928, urls: [`${HF_FIRE}decoder.int8.onnx`] },
      { name: 'encoder.int8.onnx', size: 817286833, urls: [`${HF_FIRE}encoder.int8.onnx`] },
    ],
  },
  qwen3vl: {
    id: 'qwen3vl',
    name: 'Qwen3-VL · 离线纪要',
    description: '在本机生成标题、结论和待办，无需 API Key。',
    note: '可选。安装后能同时分析文字和画面。',
    sources: [
      {
        name: 'Qwen3VL-2B-Instruct-Q4_K_M.gguf',
        size: 1107409952,
        urls: [`${MS_QWEN}Qwen3VL-2B-Instruct-Q4_K_M.gguf`, `${HF_QWEN}Qwen3VL-2B-Instruct-Q4_K_M.gguf`],
      },
    ],
  },
  vision: {
    id: 'vision',
    name: '截图理解',
    description: '结合截图文字、图表和界面状态整理纪要。',
    note: '可选。包含上方纪要模型，两个一起下载即可读图。',
    sources: [
      {
        name: 'mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf',
        size: 445053216,
        urls: [`${MS_QWEN}mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf`, `${HF_QWEN}mmproj-Qwen3VL-2B-Instruct-Q8_0.gguf`],
      },
    ],
  },
};

export function assetMeta(id: string): ModelAssetMeta {
  return (
    MODEL_ASSETS[id] ?? {
      id,
      name: id,
      description: '',
      sources: [],
    }
  );
}

export function findAsset(assets: Asset[], id: string): Asset | null {
  return assets.find((a) => a.id === id) ?? null;
}

export function isAssetInstalled(assets: Asset[], id: string): boolean {
  return findAsset(assets, id)?.state === 'installed';
}

export function assetStatusText(asset: Asset | null): string {
  if (!asset) return '未安装';
  switch (asset.state) {
    case 'installed':
      return '已安装';
    case 'downloading':
      return asset.total > 0 && asset.bytes / asset.total >= 0.999 ? '校验中' : '下载中';
    case 'verifying':
      return '校验中';
    case 'failed':
      return asset.reason || '下载失败';
    case 'cancelled':
      return '已取消';
    default:
      return '未安装';
  }
}

export function assetSize(asset: Asset | null, meta: ModelAssetMeta): string {
  if (asset && asset.total > 0) return formatBytes(asset.total);
  const total = meta.sources.reduce((sum, file) => sum + file.size, 0);
  return formatBytes(total);
}

export function assetDownloadFraction(asset: Asset | null): number {
  if (!asset || asset.total <= 0) return 0;
  return Math.max(0, Math.min(1, asset.bytes / asset.total));
}

export interface ModelSourceMenuItem {
  id: string;
  label: string;
  description: string;
  url: string;
}

export function modelSourceMenuItems(meta: ModelAssetMeta): ModelSourceMenuItem[] {
  const items: ModelSourceMenuItem[] = [];
  for (const file of meta.sources) {
    for (const url of file.urls) {
      items.push({
        id: `${file.name}:${url}`,
        label: `复制地址 · ${hostOf(url)} / ${file.name}`,
        description: file.name,
        url,
      });
    }
  }
  return items;
}
