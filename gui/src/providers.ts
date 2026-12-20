/**
 * 内置的模型提供商：选它 → 只贴 Key、选模型，接口地址由应用维护，用户不用填。
 *
 * 表在 Rust（`crates/core/src/providers.rs`），全应用只有那一份，这里不存副本。
 * 设置页通过 `api.listProviders()` 读。
 * 「自定义」不在表里：它没有固定地址，由用户自己填。
 */
import type { ModelConfig, ProviderInfo } from './api';

/** 下拉里的「自定义」。 */
export const CUSTOM = 'custom';

/** 这张卡对应的内置提供商；自定义（或 id 认不得）返回 null。 */
export function providerOf(m: ModelConfig, providers: ProviderInfo[]): ProviderInfo | null {
  return providers.find((p) => p.id === m.provider) ?? null;
}
