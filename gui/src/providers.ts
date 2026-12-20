/**
 * 内置模型提供商预设：选它 → 只贴个 Key，端点和模型都给好。
 * 模型清单是「拉不到时」的兜底；有 Key 时设置页会从服务的 /models 实时拉。
 */
import type { Thinking } from './api';

export interface ProviderPreset {
  id: string;
  label: string;
  /** OpenAI 兼容端点，填到 /v1（或等价路径）为止 */
  endpoint: string;
  /** 兜底模型清单（「自定义」为空，靠手填或实时拉取） */
  models: string[];
  /** 是否需要 API Key（本地推理服务不需要） */
  needsKey: boolean;
  /** 建议的思考档位；不填则不动用户的设置 */
  thinking?: Thinking;
}

export const PROVIDERS: ProviderPreset[] = [
  // 智谱要分两个预设：同一个域名下有两条计费通道，用哪把 key 决定走哪条。
  // Coding Plan 套餐 key 打标准端点会 429 + code 1113（余额不足或无可用资源包），
  // 必须走套餐端点；标准 key 走原来的 zhipu。
  {
    id: 'zhipu',
    label: '智谱 GLM',
    endpoint: 'https://open.bigmodel.cn/api/paas/v4',
    models: ['glm-5.3', 'glm-5.1', 'glm-4.7'],
    needsKey: true,
    // GLM-5.3 起始终思考且默认最高档（最慢），低档快很多
    thinking: 'low',
  },
  {
    id: 'zhipu-coding',
    label: '智谱 GLM（Coding 套餐）',
    endpoint: 'https://open.bigmodel.cn/api/coding/paas/v4',
    // 套餐官方支持的三个模型；flash 排第一当默认——划词是小任务，套餐积分按模型扣
    models: ['glm-5.3-flash', 'glm-5.3', 'glm-5.4'],
    needsKey: true,
    thinking: 'low',
  },
  {
    id: 'deepseek',
    label: 'DeepSeek',
    endpoint: 'https://api.deepseek.com/v1',
    models: ['deepseek-v4-flash', 'deepseek-chat', 'deepseek-reasoner'],
    needsKey: true,
  },
  {
    id: 'minimax',
    label: 'MiniMax',
    endpoint: 'https://api.minimaxi.com/v1',
    models: ['MiniMax-M2.7'],
    needsKey: true,
  },
  {
    id: 'moonshot',
    label: '月之暗面 Kimi',
    endpoint: 'https://api.moonshot.cn/v1',
    // 兜底清单；贴上 Key 点「刷新」会拉到全量（kimi 系/长文本系）
    models: ['kimi-k2-0905-preview', 'kimi-k2-0711-preview', 'moonshot-v1-8k'],
    needsKey: true,
  },
  {
    id: 'qwen',
    label: '通义千问',
    endpoint: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    models: ['qwen-max', 'qwen-plus', 'qwen-turbo'],
    needsKey: true,
  },
  {
    id: 'ollama',
    label: 'Ollama（本地）',
    endpoint: 'http://localhost:11434/v1',
    models: [],
    needsKey: false,
  },
  {
    id: 'llamacpp',
    label: 'llama.cpp（本地）',
    endpoint: 'http://localhost:8080/v1',
    models: [],
    needsKey: false,
  },
  { id: 'custom', label: '自定义', endpoint: '', models: [], needsKey: true },
];

/** 按端点反推提供商（去掉尾部斜杠后精确匹配）；匹配不上 = 自定义。 */
export function inferProvider(endpoint: string): ProviderPreset {
  const ep = endpoint.trim().replace(/\/+$/, '');
  const hit = PROVIDERS.find(
    (p) => p.id !== 'custom' && ep === p.endpoint.replace(/\/+$/, ''),
  );
  // cc-switch 导入等路径来的端点可能带尾斜杠或大小写差异，这里给回一个可写的副本
  return hit ?? PROVIDERS[PROVIDERS.length - 1];
}
