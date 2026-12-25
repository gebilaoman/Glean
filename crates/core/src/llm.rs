//! OpenAI 兼容的流式对话客户端。
//!
//! 只依赖 `/chat/completions` + `stream: true`，因此 llama.cpp / Ollama / vLLM /
//! 智谱 / DeepSeek / OpenRouter 都能直接接。调用方拿到的是一串 `StreamEvent`，
//! 由 GUI 侧转成 Tauri event 推给前端逐字渲染。

use futures::StreamExt;
use serde::Serialize;

use crate::config::{ModelConfig, Thinking};
use crate::think::ThinkFilter;

/// 流式回调收到的事件。
#[derive(Debug, Clone, Serialize)]
pub enum StreamEvent {
    /// 新的一段文本增量。
    Delta(String),
    /// 正常结束。
    Done,
    /// 出错（网络、鉴权、模型名不对等），附人类可读原因。
    Error(String),
}

/// 拼请求体。抽出来单独放是为了能单测——思考参数各家写法不一，很容易写错。
///
/// `retry` 时把温度从 0.2 抬到 0.7：重试的意义就是「这次翻得不准、换一个译法」，
/// 温度不变的话大概率抽到几乎一样的结果，重试等于没试。
fn build_body(model: &ModelConfig, system: &str, user: &str, retry: bool) -> serde_json::Value {
    let mut body = serde_json::json!({
        "model": model.model,
        "stream": true,
        "temperature": if retry { 0.7 } else { 0.2 },
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
    });

    // 思考参数不能瞎猜着发：GLM-5.3 起「始终思考」，收到 disabled 会 400（code 1210）；
    // 而不发 reasoning_effort 时它默认走 max，划词这种小任务会慢得没法用。
    // 所以交给用户按模型选，默认 Auto = 什么都不发。
    match model.thinking {
        Thinking::Auto => {}
        Thinking::Off => {
            body["thinking"] = serde_json::json!({ "type": "disabled" });
        }
        level => {
            body["thinking"] = serde_json::json!({ "type": "enabled" });
            if let Some(effort) = level.effort() {
                body["reasoning_effort"] = serde_json::json!(effort);
            }
        }
    }

    body
}

/// 服务端报错时给用户看的话：状态码加原文（截断），认得出原因的再补一行提示，
/// 说明去哪里修。原文照留，方便排查。
fn explain(model: &ModelConfig, status: reqwest::StatusCode, detail: &str) -> String {
    let preview: String = detail.chars().take(300).collect();
    let hint = match (model.provider.as_deref(), status.as_u16()) {
        // 套餐 key 打标准端点就是这个错；余额真用完了也报它，所以两种可能都说
        (Some("zhipu"), 429) if detail.contains("1113") => {
            "提示：账户余额可能用完了。如果这把 key 是 GLM Coding Plan 的，\
             请到设置里把提供商换成「智谱 GLM（Coding 套餐）」。"
        }
        (_, 401 | 403) => "提示：到设置里检查这个模型的 API Key。",
        (_, 404) => "提示：模型名可能不对，到设置里重新选模型。",
        _ => "",
    };
    if hint.is_empty() {
        format!("{status}：{preview}")
    } else {
        format!("{status}：{preview}\n{hint}")
    }
}

/// 发一次流式请求，每拿到一段增量就回调一次 `on_event`。
///
/// 函数自身不返回错误：失败也走 `StreamEvent::Error` 回调，这样多模型并发时
/// 一路挂掉不会影响其它列，前端也能就地把错误显示在对应的列里。
pub async fn stream_chat<F>(
    client: &reqwest::Client,
    model: &ModelConfig,
    system: &str,
    user: &str,
    retry: bool,
    mut on_event: F,
) where
    F: FnMut(StreamEvent) + Send,
{
    // 内置提供商的端点在应用内置的表里，配置里只有自定义服务商才存地址
    let url = format!("{}/chat/completions", model.endpoint().trim_end_matches('/'));
    let body = build_body(model, system, user, retry);

    let mut req = client.post(&url).json(&body);
    if !model.api_key.trim().is_empty() {
        req = req.header("Authorization", format!("Bearer {}", model.api_key.trim()));
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let hint = if e.is_connect() {
                "。开了网络代理的话，确认代理工具在运行。"
            } else {
                ""
            };
            on_event(StreamEvent::Error(format!("请求失败：{e}{hint}")));
            return;
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let detail = resp.text().await.unwrap_or_default();
        on_event(StreamEvent::Error(explain(model, status, &detail)));
        return;
    }

    // SSE 分片不保证按行对齐，用 buf 攒着按 \n 切。
    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    // MiniMax 这类模型把思考直接写进 content，边流边剪掉。
    let mut think = ThinkFilter::default();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                on_event(StreamEvent::Error(format!("读取流失败：{e}")));
                return;
            }
        };
        buf.push_str(&String::from_utf8_lossy(&chunk));

        while let Some(idx) = buf.find('\n') {
            let line = buf[..idx].trim().to_string();
            buf.drain(..=idx);
            let Some(payload) = line.strip_prefix("data:") else {
                continue;
            };
            let payload = payload.trim();
            if payload.is_empty() {
                continue;
            }
            if payload == "[DONE]" {
                let tail = think.finish();
                if !tail.is_empty() {
                    on_event(StreamEvent::Delta(tail));
                }
                on_event(StreamEvent::Done);
                return;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
                continue;
            };
            // 有的服务（如带 thinking 的模型）会先吐 reasoning_content，这里只取正文。
            if let Some(delta) = v["choices"][0]["delta"]["content"].as_str()
                && !delta.is_empty()
            {
                let visible = think.feed(delta);
                if !visible.is_empty() {
                    on_event(StreamEvent::Delta(visible));
                }
            }
        }
    }

    // 有的服务流结束不发 [DONE]，直接断开，这里补一个正常结束。
    let tail = think.finish();
    if !tail.is_empty() {
        on_event(StreamEvent::Delta(tail));
    }
    on_event(StreamEvent::Done);
}

#[cfg(test)]
mod tests {
    use super::{StreamEvent, build_body, explain, stream_chat};
    use crate::config::{ModelConfig, Thinking};
    use reqwest::StatusCode;

    fn model(thinking: Thinking) -> ModelConfig {
        ModelConfig {
            id: "m".into(),
            name: "m".into(),
            endpoint: "https://open.bigmodel.cn/api/paas/v4".into(),
            provider: None,
            model: "glm-5.3".into(),
            api_key: String::new(),
            enabled: true,
            primary: true,
            thinking,
        }
    }

    /// 内置提供商的地址来自应用内置的表，配置里存了别的也不看。
    #[test]
    fn builtin_model_uses_the_builtin_endpoint() {
        let mut m = model(Thinking::Auto);
        m.provider = Some("zhipu-coding".into());
        assert_eq!(m.endpoint(), "https://open.bigmodel.cn/api/coding/paas/v4");
        m.provider = None;
        assert_eq!(m.endpoint(), "https://open.bigmodel.cn/api/paas/v4");
    }

    /// 认得出的错误要告诉用户去哪里修；原文照留，认不出的原样返回。
    #[test]
    fn explains_known_errors() {
        let mut m = model(Thinking::Auto);
        m.provider = Some("zhipu".into());
        let text = explain(&m, StatusCode::TOO_MANY_REQUESTS, r#"{"error":{"code":"1113"}}"#);
        assert!(text.starts_with("429 Too Many Requests："), "{text}");
        assert!(text.contains("智谱 GLM（Coding 套餐）"), "{text}");
        // 同样是 1113，别的提供商不给这条提示
        m.provider = Some("deepseek".into());
        assert!(!explain(&m, StatusCode::TOO_MANY_REQUESTS, "1113").contains("套餐"));
        let text = explain(&model(Thinking::Auto), StatusCode::UNAUTHORIZED, "bad key");
        assert_eq!(text, "401 Unauthorized：bad key\n提示：到设置里检查这个模型的 API Key。");
        let text = explain(&model(Thinking::Auto), StatusCode::BAD_GATEWAY, "x");
        assert_eq!(text, "502 Bad Gateway：x");
    }

    /// 打真实接口，要联网和一把 GLM Coding Plan 的 key 才跑：
    /// `GLEAN_LIVE_ZHIPU_KEY=… cargo test -p glean-core --lib -- --ignored live_provider --nocapture`
    /// 证明两件事：配置里不存地址、按提供商 id 解析，对真实服务是通的；
    /// 套餐 key 打标准提供商会报 1113，并且带上「换套餐预设」的提示。
    #[tokio::test]
    #[ignore]
    async fn live_builtin_provider_streams_and_hints() {
        let Ok(key) = std::env::var("GLEAN_LIVE_ZHIPU_KEY") else {
            return;
        };
        let client = reqwest::Client::new();
        let live = |provider: &str| ModelConfig {
            provider: Some(provider.into()),
            endpoint: String::new(),
            api_key: key.clone(),
            model: "glm-5.3-flash".into(),
            ..model(Thinking::Low)
        };

        let mut text = String::new();
        let mut done = false;
        stream_chat(
            &client,
            &live("zhipu-coding"),
            "你是翻译引擎，只输出译文。",
            "The quick brown fox jumps over the lazy dog.",
            false,
            |ev| match ev {
                StreamEvent::Delta(d) => text.push_str(&d),
                StreamEvent::Done => done = true,
                StreamEvent::Error(e) => panic!("套餐提供商请求失败：{e}"),
            },
        )
        .await;
        assert!(done, "流没有正常结束");
        assert!(text.contains("狐狸"), "译文不对：{text}");
        println!("套餐提供商：{text}");

        let mut error = String::new();
        stream_chat(&client, &live("zhipu"), "s", "hi", false, |ev| {
            if let StreamEvent::Error(e) = ev {
                error = e;
            }
        })
        .await;
        assert!(error.contains("1113"), "标准提供商应该报 1113：{error}");
        assert!(error.contains("智谱 GLM（Coding 套餐）"), "1113 要带提示：{error}");
        println!("标准提供商：{error}");
    }

    #[test]
    fn auto_sends_no_thinking_params() {
        let b = build_body(&model(Thinking::Auto), "s", "u", false);
        assert!(b.get("thinking").is_none());
        assert!(b.get("reasoning_effort").is_none());
    }

    #[test]
    fn off_sends_disabled() {
        let b = build_body(&model(Thinking::Off), "s", "u", false);
        assert_eq!(b["thinking"]["type"], "disabled");
        // 关思考时不该再带强度
        assert!(b.get("reasoning_effort").is_none());
    }

    #[test]
    fn level_sends_enabled_plus_effort() {
        let b = build_body(&model(Thinking::Low), "s", "u", false);
        assert_eq!(b["thinking"]["type"], "enabled");
        assert_eq!(b["reasoning_effort"], "low");
    }

    #[test]
    fn retry_raises_temperature_for_another_sample() {
        let b = build_body(&model(Thinking::Auto), "s", "u", true);
        assert_eq!(b["temperature"], 0.7);
    }

    #[test]
    fn always_streams() {
        let b = build_body(&model(Thinking::Max), "s", "u", false);
        assert_eq!(b["stream"], true);
        assert_eq!(b["model"], "glm-5.3");
        assert_eq!(b["messages"][0]["content"], "s");
        assert_eq!(b["messages"][1]["content"], "u");
    }
}
