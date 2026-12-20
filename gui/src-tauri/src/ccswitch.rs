//! 从 cc-switch 导入模型配置。
//!
//! cc-switch 把各家供应商存在 `~/.cc-switch/cc-switch.db` 的 `providers` 表里，
//! `settings_config` 是一段 Claude Code 风格的 JSON：
//! `{"env": {"ANTHROPIC_BASE_URL": ..., "ANTHROPIC_AUTH_TOKEN": ..., "ANTHROPIC_MODEL": ...}}`。
//!
//! 那是 **Anthropic 协议**的地址，Glean 走的是 OpenAI 协议，所以要换算；
//! 好在同一把 key 在两边通用。换算是启发式的（见 `classify_base`）：认得出内置提供商的
//! 只记提供商的 id，地址由应用维护；别的算自定义，地址给用户核对。

use glean_core::ModelConfig;
use serde_json::Value;

/// 只读打开 cc-switch 的库（它自己可能正开着，别去写它）。
fn open_db() -> Result<rusqlite::Connection, String> {
    let path = dirs::home_dir()
        .ok_or("找不到 home 目录")?
        .join(".cc-switch/cc-switch.db");
    if !path.exists() {
        return Err("没找到 ~/.cc-switch/cc-switch.db，确认装了 cc-switch".into());
    }
    rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| format!("打开 cc-switch 配置库失败：{e}"))
}

/// Anthropic 协议端点 → （内置提供商的 id，自定义时才有的 OpenAI 兼容端点）。
///
/// 各家的 OpenAI 端点路径不统一，这里只覆盖常见几家，其余按「去掉 /anthropic 后缀、
/// 补上 /v1」处理。换算出来的地址正好是某个内置提供商的，就归到它名下：地址归应用
/// 维护，不写进配置，以后应用改了地址也跟得上。别的算自定义，让用户在设置页里核对。
fn classify_base(base: &str) -> (Option<&'static str>, String) {
    let base = base.trim().trim_end_matches('/');
    if base.contains("open.bigmodel.cn") {
        // 智谱：cc-switch 里存的 /api/anthropic 是套餐端点（Claude Code 扣 GLM Coding Plan
        // 额度），对应的 OpenAI 协议提供商是 zhipu-coding。别用标准的 zhipu：那边只扣
        // 账户余额/普通资源包，套餐 key 打过去会 429 + code 1113（余额不足或无可用资源包）。
        return (Some("zhipu-coding"), String::new());
    }
    let stripped = base.strip_suffix("/anthropic").unwrap_or(base);
    let endpoint = if stripped.ends_with("/v1") {
        stripped.to_string()
    } else {
        format!("{stripped}/v1")
    };
    match glean_core::provider_for_endpoint(&endpoint) {
        Some(p) => (Some(p.id), String::new()),
        None => (None, endpoint),
    }
}

/// 去掉模型名尾部的方括号标记。
///
/// cc-switch 里会写成 `glm-5.3[1M]`、`claude-opus-4-8[1m]` —— 方括号是它自己标上下文
/// 长度的约定，不是模型 id 的一部分，原样发给 OpenAI 端点会 400。
fn strip_variant(model: &str) -> String {
    let model = model.trim();
    match model.rfind('[') {
        Some(i) if model.ends_with(']') => model[..i].trim().to_string(),
        _ => model.to_string(),
    }
}

/// 读出所有可用的供应商，转成 Glean 的模型配置候选。
///
/// 返回的条目 `enabled: false`、`primary: false`，由用户在设置页里挑了再启用。
#[tauri::command]
pub fn import_cc_switch() -> Result<Vec<ModelConfig>, String> {
    let conn = open_db()?;
    // 同一个供应商在 claude / claude-desktop 下各有一行，只取 claude 那份免得重复。
    let mut stmt = conn
        .prepare("SELECT id, name, settings_config FROM providers WHERE app_type = 'claude' ORDER BY sort_index")
        .map_err(|e| format!("查询失败：{e}"))?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| format!("查询失败：{e}"))?;

    let mut out = Vec::new();
    for row in rows {
        let (id, name, raw) = row.map_err(|e| format!("读取失败：{e}"))?;
        let Ok(cfg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let env = &cfg["env"];

        let token = env["ANTHROPIC_AUTH_TOKEN"]
            .as_str()
            .or_else(|| env["ANTHROPIC_API_KEY"].as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let base = env["ANTHROPIC_BASE_URL"].as_str().unwrap_or("").trim();
        // 官方登录态那种没 token 也没自定义地址的条目跳过。
        if token.is_empty() && base.is_empty() {
            continue;
        }

        let model = strip_variant(
            env["ANTHROPIC_MODEL"]
                .as_str()
                .or_else(|| cfg["model"].as_str())
                .unwrap_or(""),
        );

        let (provider, endpoint) = classify_base(base);

        out.push(ModelConfig {
            // 带上前缀，避免和手工加的模型撞 id。
            id: format!("cc-{}", id.chars().take(8).collect::<String>()),
            name,
            endpoint,
            provider: provider.map(str::to_string),
            model,
            api_key: token,
            enabled: false,
            primary: false,
            // 思考参数各家写法不一，导入时一律不发，由用户在设置页里按模型选。
            thinking: glean_core::Thinking::Auto,
        });
    }

    if out.is_empty() {
        return Err("cc-switch 里没有可导入的供应商".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{classify_base, strip_variant};

    #[test]
    fn maps_known_and_generic_endpoints() {
        // 智谱归到套餐提供商：地址由应用维护，配置里不存
        assert_eq!(
            classify_base("https://open.bigmodel.cn/api/anthropic"),
            (Some("zhipu-coding"), String::new())
        );
        // 换算出来的地址正好是内置提供商的，也归到它名下
        assert_eq!(
            classify_base("https://api.deepseek.com/anthropic"),
            (Some("deepseek"), String::new())
        );
        assert_eq!(
            classify_base("http://localhost:8080/v1/"),
            (Some("llamacpp"), String::new())
        );
        assert_eq!(
            classify_base("http://localhost:11434"),
            (Some("ollama"), String::new())
        );
        // 别的是自定义：地址归用户。已经是 OpenAI 端点的原样保留，光秃秃的地址补 /v1
        assert_eq!(
            classify_base("https://my.proxy.example/v1/"),
            (None, "https://my.proxy.example/v1".to_string())
        );
        assert_eq!(
            classify_base("https://my.proxy.example/anthropic"),
            (None, "https://my.proxy.example/v1".to_string())
        );
    }

    #[test]
    fn strips_context_length_marker() {
        assert_eq!(strip_variant("glm-5.3[1M]"), "glm-5.3");
        assert_eq!(strip_variant("claude-opus-4-8[1m]"), "claude-opus-4-8");
        // 没有标记的原样返回
        assert_eq!(strip_variant("qwen2.5:7b"), "qwen2.5:7b");
        // 方括号不在结尾的不动（避免误伤奇怪的模型名）
        assert_eq!(strip_variant("a[1]b"), "a[1]b");
    }
}
