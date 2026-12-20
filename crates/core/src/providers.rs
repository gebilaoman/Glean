//! 内置的模型提供商表：全应用只有这一份。
//!
//! 内置提供商的地址归应用所有，用户的配置里不存它。`ModelConfig.provider` 只记 id，
//! 用的时候到这里查（`ModelConfig::endpoint`）。这样应用更新了地址，用户更新应用
//! 就自动跟上，不用再手动改每一张卡片。
//! 自定义服务商（`provider` 为空）才由用户自己填地址。

use serde::Serialize;

use crate::config::Thinking;

/// 一个内置提供商。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Provider {
    pub id: &'static str,
    pub label: &'static str,
    /// OpenAI 兼容端点，填到 /v1（或等价路径）为止。
    pub endpoint: &'static str,
    /// 兜底模型清单：拉不到 /models 时用。
    pub models: &'static [&'static str],
    /// 是否需要 API Key（本地推理服务不需要）。
    #[serde(rename = "needsKey")]
    pub needs_key: bool,
    /// 建议的思考档位。
    pub thinking: Option<Thinking>,
}

/// 内置提供商。顺序就是设置页下拉里的顺序。「自定义」不在表里：它没有固定地址。
pub const PROVIDERS: &[Provider] = &[
    // 智谱要分两个：同一个域名下有两条计费通道，用哪把 key 决定走哪条。
    // Coding Plan 套餐 key 打标准端点会 429 + code 1113（余额不足或无可用资源包），
    // 必须走套餐端点；标准 key 走 zhipu。
    Provider {
        id: "zhipu",
        label: "智谱 GLM",
        endpoint: "https://open.bigmodel.cn/api/paas/v4",
        models: &["glm-5.3", "glm-5.1", "glm-4.7"],
        needs_key: true,
        // GLM-5.3 起始终思考且默认最高档（最慢），低档快很多
        thinking: Some(Thinking::Low),
    },
    Provider {
        id: "zhipu-coding",
        label: "智谱 GLM（Coding 套餐）",
        endpoint: "https://open.bigmodel.cn/api/coding/paas/v4",
        // 套餐官方支持的三个模型；flash 排第一当默认——划词是小任务，套餐积分按模型扣
        models: &["glm-5.3-flash", "glm-5.3", "glm-5.4"],
        needs_key: true,
        thinking: Some(Thinking::Low),
    },
    Provider {
        id: "deepseek",
        label: "DeepSeek",
        endpoint: "https://api.deepseek.com/v1",
        models: &["deepseek-v4-flash", "deepseek-chat", "deepseek-reasoner"],
        needs_key: true,
        thinking: None,
    },
    Provider {
        id: "minimax",
        label: "MiniMax",
        endpoint: "https://api.minimaxi.com/v1",
        models: &["MiniMax-M2.7"],
        needs_key: true,
        thinking: None,
    },
    Provider {
        id: "moonshot",
        label: "月之暗面 Kimi",
        endpoint: "https://api.moonshot.cn/v1",
        // 兜底清单；贴上 Key 点「刷新」会拉到全量（kimi 系/长文本系）
        models: &["kimi-k2-0905-preview", "kimi-k2-0711-preview", "moonshot-v1-8k"],
        needs_key: true,
        thinking: None,
    },
    Provider {
        id: "qwen",
        label: "通义千问",
        endpoint: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        models: &["qwen-max", "qwen-plus", "qwen-turbo"],
        needs_key: true,
        thinking: None,
    },
    Provider {
        id: "ollama",
        label: "Ollama（本地）",
        endpoint: "http://localhost:11434/v1",
        models: &[],
        needs_key: false,
        thinking: None,
    },
    Provider {
        id: "llamacpp",
        label: "llama.cpp（本地）",
        endpoint: "http://localhost:8080/v1",
        models: &[],
        needs_key: false,
        thinking: None,
    },
];

/// 按 id 查内置提供商。
pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// 地址和哪个内置提供商一样（忽略首尾空白和末尾的斜杠）。
/// 老配置里没有 `provider` 字段，启动时靠它认出提供商。
pub fn provider_for_endpoint(endpoint: &str) -> Option<&'static Provider> {
    let endpoint = normalize(endpoint);
    PROVIDERS.iter().find(|p| normalize(p.endpoint) == endpoint)
}

/// 实际该用的端点：内置提供商用表里的，自定义用用户填的。
pub fn resolve_endpoint<'a>(provider_id: Option<&str>, custom_endpoint: &'a str) -> &'a str {
    provider_id
        .and_then(provider)
        .map(|p| p.endpoint)
        .unwrap_or(custom_endpoint)
}

fn normalize(endpoint: &str) -> &str {
    endpoint.trim().trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// id 和地址都不能重复：配置靠 id 找提供商，老配置靠地址认提供商。
    #[test]
    fn ids_and_endpoints_are_unique() {
        for (i, a) in PROVIDERS.iter().enumerate() {
            for b in &PROVIDERS[..i] {
                assert_ne!(a.id, b.id, "id 重复：{}", a.id);
                assert_ne!(a.endpoint, b.endpoint, "地址重复：{}", a.id);
            }
        }
    }

    #[test]
    fn looks_up_by_id_and_by_endpoint() {
        assert_eq!(provider("zhipu-coding").unwrap().label, "智谱 GLM（Coding 套餐）");
        assert_eq!(provider("custom"), None);
        // 首尾空白和末尾斜杠不影响按地址认提供商
        assert_eq!(provider_for_endpoint(" https://api.deepseek.com/v1/ ").unwrap().id, "deepseek");
        assert_eq!(provider_for_endpoint("http://localhost:1234/v1"), None);
        assert_eq!(provider_for_endpoint(""), None);
    }

    /// 内置提供商用表里的地址，哪怕配置里残留了别的；自定义用自己填的。
    #[test]
    fn resolves_endpoint_from_the_builtin_table() {
        assert_eq!(resolve_endpoint(Some("minimax"), ""), "https://api.minimaxi.com/v1");
        assert_eq!(resolve_endpoint(Some("minimax"), "http://stale"), "https://api.minimaxi.com/v1");
        assert_eq!(resolve_endpoint(None, "http://mine:8080/v1"), "http://mine:8080/v1");
        // 认不得的 id 只能退回配置里的地址
        assert_eq!(resolve_endpoint(Some("nope"), "http://mine:8080/v1"), "http://mine:8080/v1");
    }

    /// 设置页拿到的就是这张表，字段名要和前端对得上。
    #[test]
    fn serializes_for_the_settings_page() {
        let p = provider("ollama").unwrap();
        assert_eq!(
            serde_json::to_value(p).unwrap(),
            serde_json::json!({
                "id": "ollama", "label": "Ollama（本地）", "endpoint": "http://localhost:11434/v1",
                "models": [], "needsKey": false, "thinking": null,
            })
        );
    }
}
