//! 配置数据模型。落盘在 `dirs::config_dir()/Glean/config.json`，由 GUI 侧负责读写。

use serde::{Deserialize, Serialize};

/// 思考强度。各家推理模型的开关方式不统一，这里统一成一个枚举，由用户按模型选。
///
/// - `Auto`：什么都不发，用服务端默认。兼容性最好，但 GLM-5.3 的默认是 `max`，很慢。
/// - `Off`：发 `thinking:{type:"disabled"}`。老的 GLM 推理模型靠它关思考；
///   **GLM-5.3 起不再支持关闭**，发了会返回 400 / code 1210。
/// - `Low` / `High` / `Max`：发 `thinking:{type:"enabled"}` + `reasoning_effort`。
///   划词翻译这种小任务选 `Low` 就够，延迟差别很大。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Thinking {
    #[default]
    Auto,
    Off,
    Low,
    High,
    Max,
}

impl Thinking {
    /// 对应 `reasoning_effort` 的取值；`Auto` / `Off` 不走这条路，返回 None。
    pub fn effort(self) -> Option<&'static str> {
        match self {
            Thinking::Low => Some("low"),
            Thinking::High => Some("high"),
            Thinking::Max => Some("max"),
            Thinking::Auto | Thinking::Off => None,
        }
    }
}

/// 内置的免 key 翻译引擎（传统机器翻译，不是大模型）。请求实现在 `mt`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Translator {
    Microsoft,
    Google,
}

/// 内置引擎的固定顺序，结果区按它排列。
pub const TRANSLATORS: [Translator; 2] = [Translator::Microsoft, Translator::Google];

/// 一个可调用的模型端点。多模型对比就是把同一段文本并发发给列表里的每一项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    /// 稳定标识，前端用它把流式分片归到对应的列。
    pub id: String,
    /// 展示名，如「本地 Qwen3」。
    pub name: String,
    /// 自定义服务商的 OpenAI 兼容根地址，不带 `/chat/completions`，如 `http://localhost:8080/v1`。
    /// 内置提供商留空：地址归应用所有，用的时候按 `provider` 查（见 `endpoint()`）。
    pub endpoint: String,
    /// 内置提供商的 id（见 `providers::PROVIDERS`）。None = 自定义服务商，地址由用户填。
    /// 内置提供商的地址不存配置里：应用更新了地址，用户更新应用就自动跟上。
    /// 老配置没有这个字段，`migrate()` 会按 `endpoint` 认一次。
    #[serde(default)]
    pub provider: Option<String>,
    /// 模型名，如 `qwen3-32b`。
    pub model: String,
    /// 本地服务通常不需要；留空则不发 Authorization 头。
    #[serde(default)]
    pub api_key: String,
    /// 是否参与多模型对比。关掉的模型仍保留在配置里。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 【已废弃】顺序即优先级：第一个启用的模型就是结果区默认展开的主模型。
    /// 字段保留只为旧配置能正常反序列化，不再有任何效果。
    #[serde(default)]
    pub primary: bool,
    /// 思考强度。老配置里没有这个字段，缺省为 `Auto`（什么都不发）。
    #[serde(default)]
    pub thinking: Thinking,
}

impl ModelConfig {
    /// 实际该用的端点：内置提供商用应用内置表里的地址，自定义用用户填的。
    pub fn endpoint(&self) -> &str {
        crate::providers::resolve_endpoint(self.provider.as_deref(), &self.endpoint)
    }
}

fn default_true() -> bool {
    true
}

/// 工具栏上的动作。复制是纯本地操作，其余走 LLM。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Translate,
    Explain,
    Search,
    /// 朗读：不走模型，调系统 TTS。
    Speak,
    /// 收藏到Attune：不走模型，把选中文本作为草稿写进 Attune 的库（vault）。
    Attune,
    /// 复制：不走模型，把缓存的划词文本直接写进剪贴板（不依赖源应用的 Cmd+C）。
    Copy,
    /// 已下线的动作。旧配置里残留的取值（如 "save"）落到这里，
    /// 反序列化不失败——一旦失败 `load()` 会整份回落默认配置，把用户
    /// 配好的模型全冲掉。永不渲染、永不执行，下次保存自然消失。
    #[serde(other)]
    Removed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub models: Vec<ModelConfig>,
    /// 译入语，默认中文。空字符串表示让模型自动决定。
    #[serde(default = "default_target_lang")]
    pub target_lang: String,
    /// 拖选判定阈值（逻辑像素）。小于它的位移当作普通点击丢弃。
    #[serde(default = "default_drag_threshold")]
    pub drag_threshold: f64,
    /// 松开鼠标后等多久再取词（毫秒）。太短会读到上一次的选区。
    #[serde(default = "default_settle_ms")]
    pub settle_ms: u64,
    /// 是否响应双击选词。
    #[serde(default = "default_true")]
    pub double_click_trigger: bool,
    /// 工具栏上显示哪些动作。渲染按固定顺序来，这里只当开关集合用；
    /// 老配置没有该字段时缺省全开。
    #[serde(default = "default_actions")]
    pub actions: Vec<ActionKind>,
    /// 点「翻译」时参与对比的内置免 key 引擎。只当开关集合用，顺序见 `TRANSLATORS`；
    /// 老配置没有该字段时两项都开。
    #[serde(default = "default_translators")]
    pub builtin_translators: Vec<Translator>,
    /// 外观主题：auto（跟随系统）/ light / dark。空值视为 auto。
    #[serde(default)]
    pub theme: String,
    /// 点缀色预设：blue / green / purple / orange / pink / graphite。
    #[serde(default)]
    pub accent: String,
    /// 朗读音色。空 = 跟随系统默认（中文常听着不对，推荐选个 zh_CN 音色）。
    /// 取值是 `say -v '?'` 列出的名字，如 "Tingting"。
    #[serde(default)]
    pub tts_voice: String,
    /// 朗读语速（每分钟字数，`say -r`）。0 = 系统默认（约 175）。
    #[serde(default)]
    pub tts_rate: u32,
    /// Attune 的库目录（vault）。空 = 自动发现：读 Attune 自己的
    /// `~/Library/Application Support/Attune/config.json` 里的 vault_path。
    #[serde(default)]
    pub attune_vault: String,
    /// 收藏在 Attune 文档树里的住址:docs/ 下的文件夹名(所有收藏文档都住这)。
    #[serde(default = "default_attune_folder")]
    pub attune_folder: String,
    /// 默认收藏文档(收藏选择器置顶的那个;文档可随时新建)。
    #[serde(default = "default_attune_doc")]
    pub attune_doc: String,
    /// 是否走 `proxy_url`。关掉时地址保留，行为是 reqwest 默认（环境变量、系统代理）。
    #[serde(default)]
    pub proxy_enabled: bool,
    /// 代理地址，存用户填的原文；使用时一律走 `AppConfig::proxy()`。
    #[serde(default)]
    pub proxy_url: String,
    /// 动作清单的迁移版本号。新增动作时 +1，`migrate()` 把新动作补进老配置的
    /// `actions`（只补一次；之后用户在设置页关掉它也不会被再补回来）。
    #[serde(default)]
    pub actions_rev: u32,
}

/// 当前动作清单版本。1 = 新增「复制」。
pub const ACTIONS_REV: u32 = 1;

/// 工具栏的固定渲染顺序（前端也按这个顺序过滤）。
pub const CANONICAL_ACTIONS: [ActionKind; 6] = [
    ActionKind::Search,
    ActionKind::Translate,
    ActionKind::Explain,
    ActionKind::Copy,
    ActionKind::Speak,
    ActionKind::Attune,
];

fn default_attune_folder() -> String {
    "Glean".to_string()
}

fn default_attune_doc() -> String {
    "收集箱".to_string()
}

fn default_actions() -> Vec<ActionKind> {
    CANONICAL_ACTIONS.to_vec()
}

fn default_translators() -> Vec<Translator> {
    TRANSLATORS.to_vec()
}

fn default_target_lang() -> String {
    "中文".to_string()
}

fn default_drag_threshold() -> f64 {
    5.0
}

fn default_settle_ms() -> u64 {
    120
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            // 默认指向本地 Ollama（内置提供商，地址由应用维护），开箱即用。
            models: vec![ModelConfig {
                id: "local".to_string(),
                name: "本地模型".to_string(),
                endpoint: String::new(),
                provider: Some("ollama".to_string()),
                model: "qwen3:8b".to_string(),
                api_key: String::new(),
                enabled: true,
                primary: true,
                thinking: Thinking::Auto,
            }],
            target_lang: default_target_lang(),
            drag_threshold: default_drag_threshold(),
            settle_ms: default_settle_ms(),
            double_click_trigger: true,
            actions: default_actions(),
            builtin_translators: default_translators(),
            theme: "auto".to_string(),
            accent: "blue".to_string(),
            tts_voice: String::new(),
            tts_rate: 0,
            attune_vault: String::new(),
            attune_folder: default_attune_folder(),
            attune_doc: default_attune_doc(),
            proxy_enabled: false,
            proxy_url: String::new(),
            actions_rev: ACTIONS_REV,
        }
    }
}

impl AppConfig {
    /// 老配置升级：把它没见过的新动作补进 `actions`，给模型认出提供商（见
    /// `classify_models`）。返回是否有改动（调用方据此回写）。
    pub fn migrate(&mut self) -> bool {
        let mut changed = false;
        if self.actions_rev < ACTIONS_REV {
            if self.actions_rev < 1 && !self.actions.contains(&ActionKind::Copy) {
                self.actions.push(ActionKind::Copy);
            }
            self.actions_rev = ACTIONS_REV;
            changed = true;
        }
        let classified = self.classify_models();
        changed || classified
    }

    /// 给每个模型认提供商。地址和某个内置提供商一样的，归到它名下，并把地址从配置里
    /// 清掉（以后由应用维护）；别的算自定义，地址归用户。
    ///
    /// 每次启动都跑，不用版本号：结果是幂等的，用户之后也不会把内置提供商改回
    /// 「地址一模一样的自定义」。返回是否有改动。
    pub fn classify_models(&mut self) -> bool {
        let mut changed = false;
        for m in &mut self.models {
            match m.provider.as_deref() {
                // 内置提供商：配置里不该留地址
                Some(id) if crate::providers::provider(id).is_some() => {
                    if !m.endpoint.is_empty() {
                        m.endpoint.clear();
                        changed = true;
                    }
                }
                // 认不得的 id（比如换了旧版本的应用）：当自定义处理，地址让用户补
                Some(_) => {
                    m.provider = None;
                    changed = true;
                }
                None => {
                    if let Some(p) = crate::providers::provider_for_endpoint(&m.endpoint) {
                        m.provider = Some(p.id.to_string());
                        m.endpoint.clear();
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// 实际使用的代理地址。没开返回 `Ok(None)`；开了但地址不对返回给用户看的原因。
    pub fn proxy(&self) -> Result<Option<String>, String> {
        if !self.proxy_enabled {
            return Ok(None);
        }
        crate::proxy::normalize(&self.proxy_url).map(Some)
    }

    /// 参与对比的模型，按配置顺序返回——顺序即优先级，
    /// 第一个就是结果区默认展开的那列（设置页可上下调整顺序）。
    pub fn active_models(&self) -> Vec<&ModelConfig> {
        self.models.iter().filter(|m| m.enabled).collect()
    }
}

/// 按动作拼系统提示词。译入语来自配置。
pub fn system_prompt(action: ActionKind, target_lang: &str) -> String {
    let lang = if target_lang.trim().is_empty() {
        "中文"
    } else {
        target_lang.trim()
    };
    match action {
        ActionKind::Translate => format!(
            "你是翻译引擎。自动识别输入语言：若输入是{lang}，译成英文；否则译成{lang}。\
             只输出译文本身，不要解释、不要加引号、不要复述原文。"
        ),
        ActionKind::Explain => format!(
            "你用{lang}解释用户给出的词或句子：先给一句话的核心意思，再补充语境、用法或背景。\
             控制在 150 字以内，不要复述原文。"
        ),
        ActionKind::Search => format!(
            "你是检索型助手。针对用户给出的片段，用{lang}给出与之相关的关键事实、背景和延伸信息。\
             控制在 200 字以内，不确定的地方要明确说不确定。"
        ),
        // 朗读不走模型，这个提示词实际不会被用到，兜底而已。
        // 听读同朗读：不走 LLM,这里是防御性兜底(实际不会调用)
        ActionKind::Speak | ActionKind::Attune | ActionKind::Copy | ActionKind::Removed => {
            format!("用{lang}简要概括用户给出的文本。")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 旧配置里可能残留已下线的动作（save/copy）和已删除的字段（save_dir）。
    /// 解析必须成功且模型完好——失败的话 load() 会整份回落默认配置，
    /// 把用户配好的模型与 key 全冲掉。
    #[test]
    fn parses_config_with_removed_actions_and_fields() {
        let raw = r#"{
            "models": [{
                "id": "m", "name": "n", "endpoint": "http://x/v1", "model": "g",
                "api_key": "sk-x", "enabled": true, "primary": true, "thinking": "auto"
            }],
            "target_lang": "中文",
            "drag_threshold": 5.0,
            "settle_ms": 120,
            "double_click_trigger": true,
            "save_dir": "/tmp/old",
            "actions": ["search", "translate", "save", "copy", "speak", "explain"]
        }"#;
        let cfg: AppConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(cfg.models.len(), 1);
        assert_eq!(cfg.models[0].api_key, "sk-x");
        // 残留动作落到 Removed：不参与渲染执行，但不会让解析失败；
        // "copy" 已重新上线，解析成 Copy
        assert_eq!(
            cfg.actions.iter().filter(|a| **a == ActionKind::Removed).count(),
            1
        );
        assert!(cfg.actions.contains(&ActionKind::Copy));
        assert!(cfg.actions.contains(&ActionKind::Speak));
    }

    /// 老配置（无 actions_rev）升级时补上「复制」，只补一次；用户之后关掉不再补回。
    #[test]
    fn migrate_adds_copy_once() {
        let raw = r#"{"models": [], "actions": ["search", "translate", "attune"]}"#;
        let mut cfg: AppConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(cfg.actions_rev, 0);
        assert!(cfg.migrate());
        assert!(cfg.actions.contains(&ActionKind::Copy));
        assert_eq!(cfg.actions_rev, ACTIONS_REV);
        // 用户在设置页关掉「复制」并保存
        cfg.actions.retain(|a| *a != ActionKind::Copy);
        let mut again: AppConfig =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert!(!again.migrate());
        assert!(!again.actions.contains(&ActionKind::Copy));
        // 新装默认配置不需要迁移，且默认带「复制」
        let mut d = AppConfig::default();
        assert!(!d.migrate());
        assert!(d.actions.contains(&ActionKind::Copy));
    }

    /// 顺序即优先级：按配置顺序过滤启用项；primary 不再影响顺序。
    #[test]
    fn active_models_follow_config_order() {
        let base = AppConfig::default().models.remove(0);
        let mut cfg = AppConfig::default();
        cfg.models = vec![
            ModelConfig { id: "a".into(), enabled: false, ..base.clone() },
            ModelConfig { id: "b".into(), enabled: true, ..base.clone() },
            ModelConfig { id: "c".into(), enabled: true, primary: true, ..base },
        ];
        let ids: Vec<&str> = cfg.active_models().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c"]);
    }

    /// 内置翻译是这个版本才加的字段。老配置里没有它，必须缺省为两项都开，
    /// 而不是解析失败（失败会让 load() 整份回落默认配置）。
    /// 老配置没有代理字段：默认不开。关着时不管地址对不对。
    #[test]
    fn proxy_is_off_unless_enabled() {
        let mut cfg: AppConfig = serde_json::from_str(r#"{"models":[]}"#).unwrap();
        assert_eq!(cfg.proxy(), Ok(None));
        cfg.proxy_url = "写错了".into();
        assert_eq!(cfg.proxy(), Ok(None));
        cfg.proxy_enabled = true;
        assert!(cfg.proxy().is_err());
        cfg.proxy_url = "127.0.0.1:7890".into();
        assert_eq!(cfg.proxy(), Ok(Some("http://127.0.0.1:7890".into())));
    }

    #[test]
    fn old_config_gets_both_builtin_translators() {
        let raw = r#"{"models": [], "actions": ["translate"]}"#;
        let cfg: AppConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(cfg.builtin_translators, TRANSLATORS);
        // 用户只留谷歌：序列化再读回来，关掉的不被补回
        let mut cfg = cfg;
        cfg.builtin_translators = vec![Translator::Google];
        let again: AppConfig = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(again.builtin_translators, vec![Translator::Google]);
    }

    /// 老配置里的模型只存了地址。地址和某个内置提供商一样的，启动时归到它名下，
    /// 地址从配置里清掉（以后由应用维护）。只认一次，之后不会再改。
    #[test]
    fn old_model_with_a_builtin_endpoint_is_claimed_by_its_provider() {
        let raw = r#"{"models": [
            {"id": "z", "name": "Zhipu", "endpoint": "https://open.bigmodel.cn/api/paas/v4/",
             "model": "glm-5.3-flash", "api_key": "k", "enabled": true, "primary": false, "thinking": "auto"}
        ], "actions_rev": 1}"#;
        let mut cfg: AppConfig = serde_json::from_str(raw).unwrap();
        assert!(cfg.migrate());
        let m = &cfg.models[0];
        assert_eq!(m.provider.as_deref(), Some("zhipu"));
        assert_eq!(m.endpoint, "", "内置提供商的地址不该留在配置里");
        assert_eq!(m.endpoint(), "https://open.bigmodel.cn/api/paas/v4");
        // 再跑一次不会再改
        assert!(!cfg.migrate());
    }

    /// 地址不是任何内置提供商的：算自定义，地址归用户，原样保留。
    #[test]
    fn custom_endpoint_stays_with_the_user() {
        let raw = r#"{"models": [
            {"id": "c", "name": "Mine", "endpoint": "http://localhost:1234/v1",
             "model": "m", "api_key": "", "enabled": true, "primary": false, "thinking": "auto"}
        ], "actions_rev": 1}"#;
        let mut cfg: AppConfig = serde_json::from_str(raw).unwrap();
        assert!(!cfg.migrate());
        assert_eq!(cfg.models[0].provider, None);
        assert_eq!(cfg.models[0].endpoint, "http://localhost:1234/v1");
        assert_eq!(cfg.models[0].endpoint(), "http://localhost:1234/v1");
    }

    /// 这么做的根本目的：应用改了内置提供商的地址，用户更新应用后就用新地址，
    /// 配置文件一个字都不用动。配置里残留的旧地址不参与。
    #[test]
    fn builtin_endpoint_follows_the_app_not_the_config() {
        let mut cfg = AppConfig::default();
        cfg.models[0].provider = Some("zhipu-coding".into());
        cfg.models[0].endpoint = "https://stale.example/v1".into();
        assert!(cfg.migrate(), "残留的地址要被清掉");
        assert_eq!(cfg.models[0].endpoint, "");
        assert_eq!(
            cfg.models[0].endpoint(),
            crate::providers::provider("zhipu-coding").unwrap().endpoint
        );
    }

    /// 认不得的提供商 id（比如换了旧版本的应用）：当自定义处理，
    /// 不能让整份配置解析失败。
    #[test]
    fn unknown_provider_id_falls_back_to_custom() {
        let mut cfg = AppConfig::default();
        cfg.models[0].provider = Some("gone-provider".into());
        assert!(cfg.migrate());
        assert_eq!(cfg.models[0].provider, None);
        assert!(!cfg.migrate());
    }

    /// 以前写进配置的地址和现在表里的逐字相同，老用户的卡片才会被认领。
    /// 改表里的地址没问题（认领后用户自动跟上）；但别改了地址又指望老配置还能对上。
    #[test]
    fn builtin_table_matches_the_endpoints_older_versions_wrote() {
        for (endpoint, id) in [
            ("https://open.bigmodel.cn/api/paas/v4", "zhipu"),
            ("https://open.bigmodel.cn/api/coding/paas/v4", "zhipu-coding"),
            ("https://api.deepseek.com/v1", "deepseek"),
            ("https://api.minimaxi.com/v1", "minimax"),
            ("https://api.moonshot.cn/v1", "moonshot"),
            ("https://dashscope.aliyuncs.com/compatible-mode/v1", "qwen"),
            ("http://localhost:11434/v1", "ollama"),
            ("http://localhost:8080/v1", "llamacpp"),
        ] {
            assert_eq!(crate::providers::provider_for_endpoint(endpoint).map(|p| p.id), Some(id), "{endpoint}");
        }
    }

    /// 拿一份真实配置的副本试跑迁移，不写回。改配置结构前先用它看老配置会变成什么样：
    /// `GLEAN_DRY_RUN_CONFIG=/path/to/copy.json cargo test -p glean-core --lib -- --ignored dry_run --nocapture`
    #[test]
    #[ignore]
    fn dry_run_migration_on_a_real_config() {
        let Ok(path) = std::env::var("GLEAN_DRY_RUN_CONFIG") else {
            return;
        };
        let raw = std::fs::read_to_string(&path).unwrap();
        let mut cfg: AppConfig = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("这份配置解析失败，load() 会整份回落默认值：{e}"));
        let changed = cfg.migrate();
        println!("迁移{}改动", if changed { "有" } else { "没有" });
        for m in &cfg.models {
            println!(
                "  「{}」 provider={:?} 配置里的地址={:?} → 实际用 {}",
                m.name,
                m.provider,
                m.endpoint,
                m.endpoint()
            );
        }
    }
}
