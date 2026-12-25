//! Glean 核心：与 UI / Tauri 无关的纯逻辑。
//!
//! 五块：配置数据模型（`config`）、内置的模型提供商表（`providers`）、
//! OpenAI 兼容的流式对话客户端（`llm`）、内置的免 key 翻译（`mt`）、
//! 网络代理（`proxy`）。
//! 放在独立 crate 里是为了能脱离 Tauri 单测，也方便以后接 CLI。

pub mod config;
pub mod llm;
pub mod mt;
pub mod providers;
pub mod proxy;
pub mod think;

pub use config::{ActionKind, AppConfig, ModelConfig, Thinking, Translator};
pub use llm::{StreamEvent, stream_chat};
pub use mt::{Cooldown, LangCode, MtError, lang_code};
pub use providers::{Provider, provider, provider_for_endpoint, resolve_endpoint};
pub use think::ThinkFilter;
