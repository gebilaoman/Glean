//! 内置的免 key 翻译：传统机器翻译，不是大模型。
//!
//! 两家走的都是各自产品面向自家客户端的接口，不需要 key：
//! - 微软：Edge 浏览器翻译用的 `translatetext` 端点；
//! - 谷歌：`translate.googleapis.com` 的 `client=gtx` 接口。
//!
//! 两家都没有正式文档，也没有额度承诺，随时可能变。Edge 的旧接口
//! （`/translate/auth` 取 JWT）在 2026 年就已经失效。所以调用细节全部收在
//! 这个文件里；端点变了要同步改单测里的响应样例。
//!
//! 谷歌在中国大陆直连不通，要走代理（设置里填的、TUN 模式或系统代理）。`Cooldown` 记住联网失败的
//! 引擎，让 `run_action` 在冷却期内不自动请求它，省得每次都等到超时。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::{TRANSLATORS, Translator};

const MICROSOFT_URL: &str = "https://edge.microsoft.com/translate/translatetext";
const GOOGLE_URL: &str = "https://translate.googleapis.com/translate_a/single";

/// 微软的端点要求请求带 User-Agent，不带会拒绝（400 Client Browser Version not
/// supported）。内容不限，如实写应用名就行，不用伪装成浏览器。谷歌不看这个头。
const USER_AGENT: &str = "Glean";

/// 连不上时的冷却时间。
const COOLDOWN_UNREACHABLE: Duration = Duration::from_secs(10 * 60);
/// 被限流（429）时的冷却时间。
const COOLDOWN_RATE_LIMITED: Duration = Duration::from_secs(60);
/// 错误里带的服务端正文上限（字符数）。
const BODY_PREVIEW: usize = 200;

/// 译入语在两家的语言码。多数语言两家写法相同，只有中文不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LangCode {
    pub microsoft: &'static str,
    pub google: &'static str,
}

/// 译入语的别名表。设置页的「译入语」是自由输入，这里按别名认出常见的语言。
/// 每行是：别名、微软语言码、谷歌语言码。行的顺序有意义，靠前的先匹配
/// （「繁体中文」要先于「中文」）。
const LANGS: &[(&[&str], &str, &str)] = &[
    (
        &["繁體中文", "繁体中文", "繁體", "繁体", "台灣", "台湾", "traditional chinese", "zh-tw", "zh-hant"],
        "zh-Hant",
        "zh-TW",
    ),
    (
        &["简体中文", "簡體中文", "中文", "简体", "簡體", "汉语", "漢語", "chinese", "mandarin", "zh-cn", "zh-hans", "zh"],
        "zh-Hans",
        "zh-CN",
    ),
    (&["英文", "英语", "english", "en"], "en", "en"),
    (&["日文", "日语", "日語", "japanese", "ja"], "ja", "ja"),
    (&["韩文", "韩语", "韓語", "korean", "ko"], "ko", "ko"),
    (&["法文", "法语", "法語", "french", "fr"], "fr", "fr"),
    (&["德文", "德语", "德語", "german", "de"], "de", "de"),
    (&["西班牙文", "西班牙语", "spanish", "es"], "es", "es"),
    (&["俄文", "俄语", "俄語", "russian", "ru"], "ru", "ru"),
    (&["葡萄牙文", "葡萄牙语", "portuguese", "pt"], "pt", "pt"),
    (&["意大利文", "意大利语", "italian", "it"], "it", "it"),
    (&["阿拉伯文", "阿拉伯语", "arabic", "ar"], "ar", "ar"),
    (&["越南文", "越南语", "vietnamese", "vi"], "vi", "vi"),
    (&["泰文", "泰语", "thai", "th"], "th", "th"),
    (&["印尼文", "印尼语", "indonesian", "id"], "id", "id"),
    (&["印地文", "印地语", "hindi", "hi"], "hi", "hi"),
];

/// 认出译入语。空字符串按默认的「中文」算（和 `system_prompt` 的约定一致）。
/// 认不出的返回 None，这时内置翻译不出场，交给模型。
pub fn lang_code(target_lang: &str) -> Option<LangCode> {
    let input = target_lang.trim().to_lowercase();
    let input = if input.is_empty() { "中文" } else { input.as_str() };
    LANGS.iter()
        .find(|(aliases, _, _)| aliases.iter().any(|a| name_matches(input, &a.to_lowercase())))
        .map(|(_, microsoft, google)| LangCode { microsoft, google })
}

/// 输入的译入语是不是这个别名。
fn name_matches(input: &str, alias: &str) -> bool {
    if input == alias {
        return true;
    }
    if alias.chars().all(|c| c.is_ascii()) {
        // 英文全名后面可以跟限定词（"english (us)"）；语言码只认完全相同，
        // 否则 "french" 会被 "en" 认走。
        return alias.len() > 2
            && input
                .strip_prefix(alias)
                .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('('));
    }
    // 中文名可以出现在更长的说法里：「英式英语」「繁体中文（台湾）」。
    input.contains(alias)
}

/// 内置翻译失败。`message` 直接显示在结果区那一列里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MtError {
    pub message: String,
    /// 非空表示：这段时间内别再自动请求这个引擎（连不上、被限流）。
    pub cooldown: Option<Duration>,
}

impl Translator {
    /// 结果区这一列的 id。带前缀，不会和用户配的模型 id 撞。
    pub fn model_id(self) -> &'static str {
        match self {
            Translator::Microsoft => "builtin:microsoft",
            Translator::Google => "builtin:google",
        }
    }

    /// 结果区这一列的名字。
    pub fn name(self) -> &'static str {
        match self {
            Translator::Microsoft => "微软翻译",
            Translator::Google => "谷歌翻译",
        }
    }

    /// 从列 id 认出内置引擎。
    pub fn from_model_id(id: &str) -> Option<Self> {
        TRANSLATORS.iter().copied().find(|t| t.model_id() == id)
    }

    /// 把 `text` 译成 `target`，源语言自动检测。失败原因直接给用户看。
    ///
    /// `client` 要带较短的连接超时：谷歌在不通的网络下会一直连不上。
    pub async fn translate(
        self,
        client: &reqwest::Client,
        text: &str,
        target: LangCode,
    ) -> Result<String, MtError> {
        let req = match self {
            Translator::Microsoft => client
                .post(MICROSOFT_URL)
                // from 留空 = 自动检测。请求体是纯字符串数组，响应按顺序一一对应。
                .query(&[("from", ""), ("to", target.microsoft), ("isEnterpriseClient", "false")])
                .header("content-type", "application/json")
                .header("user-agent", USER_AGENT)
                .json(&[text]),
            Translator::Google => client
                .post(GOOGLE_URL)
                .query(&[
                    ("client", "gtx"),
                    ("dt", "t"),
                    ("dj", "1"),
                    ("ie", "UTF-8"),
                    ("sl", "auto"),
                    ("tl", target.google),
                ])
                // 正文放请求体，不放 URL：长文本不受 URL 长度限制。
                .form(&[("q", text)]),
        };
        let resp = req.send().await.map_err(|e| self.unreachable(&e))?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| self.unreachable(&e))?;
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(self.rate_limited());
        }
        if !status.is_success() {
            return Err(MtError::http(status.as_u16(), &body));
        }
        self.parse(&body).ok_or_else(|| MtError::unrecognized(self.name(), &body))
    }

    /// 从响应正文里取出译文。不是翻译结果（接口变了、返回了验证码页）就返回 None。
    fn parse(self, body: &str) -> Option<String> {
        let v: Value = serde_json::from_str(body).ok()?;
        match self {
            // 只发了一段，所以取第 0 个。
            Translator::Microsoft => v.get(0)?["translations"][0]["text"]
                .as_str()
                .map(str::to_string),
            // 整段译文被拆成一句一个 trans，按顺序拼回来就是完整译文。
            Translator::Google => Some(
                v["sentences"]
                    .as_array()?
                    .iter()
                    .filter_map(|s| s["trans"].as_str())
                    .collect(),
            ),
        }
    }

    /// 连不上（超时、连接被重置）。冷却期内不再自动请求。
    fn unreachable(self, e: &reqwest::Error) -> MtError {
        let why = if e.is_timeout() { "连接超时" } else { "网络错误" };
        let hint = match self {
            Translator::Google => "谷歌在中国大陆需要代理，可以在设置的「网络代理」里填。已经填了就检查代理工具，或换个节点。",
            Translator::Microsoft => "请检查网络连接。开了网络代理的话，确认代理工具在运行。",
        };
        MtError {
            message: format!("连不上{}（{why}）。{hint}", self.name()),
            cooldown: Some(COOLDOWN_UNREACHABLE),
        }
    }

    /// 被限流（429）。短冷却，过一会儿再自动试。
    fn rate_limited(self) -> MtError {
        let hint = match self {
            Translator::Google => "谷歌按代理节点限流，换个节点或稍后再试。",
            Translator::Microsoft => "稍后再试。",
        };
        MtError {
            message: format!("{}被限流（429）。{hint}", self.name()),
            cooldown: Some(COOLDOWN_RATE_LIMITED),
        }
    }
}

impl MtError {
    /// 服务端返回了别的错误状态。重试也没用，不冷却。
    fn http(status: u16, body: &str) -> Self {
        let preview: String = body.chars().take(BODY_PREVIEW).collect();
        Self {
            message: format!("{status}：{preview}"),
            cooldown: None,
        }
    }

    /// 状态码正常但正文不是翻译结果：接口变了，或者返回了验证码页。
    fn unrecognized(engine: &str, body: &str) -> Self {
        let preview: String = body.chars().take(BODY_PREVIEW).collect();
        Self {
            message: format!("{engine}返回了无法识别的内容：{preview}"),
            cooldown: Some(COOLDOWN_UNREACHABLE),
        }
    }
}

/// 每个引擎「上次联网失败」的冷却截止时间。
#[derive(Debug, Default)]
pub struct Cooldown {
    down_until: HashMap<Translator, Instant>,
}

impl Cooldown {
    /// 冷却期内返回 true：别自动请求这个引擎。
    pub fn is_down(&self, t: Translator) -> bool {
        self.down_until
            .get(&t)
            .is_some_and(|until| *until > Instant::now())
    }

    pub fn mark_down(&mut self, t: Translator, how_long: Duration) {
        self.down_until.insert(t, Instant::now() + how_long);
    }

    /// 请求成功后调用：马上恢复自动请求。
    pub fn clear(&mut self, t: Translator) {
        self.down_until.remove(&t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_common_target_languages() {
        let zh = lang_code("中文").unwrap();
        assert_eq!((zh.microsoft, zh.google), ("zh-Hans", "zh-CN"));
        // 繁体要先于简体匹配，否则「繁体中文」会被认成简体
        let tw = lang_code("繁体中文").unwrap();
        assert_eq!((tw.microsoft, tw.google), ("zh-Hant", "zh-TW"));
        // 首尾空白、大小写、括号里的限定词都不影响
        let en = lang_code("  English (US) ").unwrap();
        assert_eq!((en.microsoft, en.google), ("en", "en"));
        assert_eq!(lang_code("zh-CN").unwrap().google, "zh-CN");
        // 中文名可以出现在更长的说法里
        assert_eq!(lang_code("英式英语").unwrap().microsoft, "en");
        // 空字符串按默认的「中文」算，和 system_prompt 的约定一致
        assert_eq!(lang_code("").unwrap().microsoft, "zh-Hans");
        assert_eq!(lang_code("日文").unwrap().google, "ja");
    }

    #[test]
    fn unrecognized_target_is_none() {
        // 语言码只认完全相同："french" 是法语，不能被 "en" 认走
        assert_eq!(lang_code("french").unwrap().microsoft, "fr");
        // "esperanto" 不能被 "es"（西语）认走
        assert_eq!(lang_code("esperanto"), None);
        assert_eq!(lang_code("粤语"), None);
    }

    #[test]
    fn column_ids_round_trip() {
        for t in TRANSLATORS {
            assert_eq!(Translator::from_model_id(t.model_id()), Some(t));
        }
        assert_eq!(Translator::from_model_id("builtin:deepl"), None);
        assert_eq!(Translator::from_model_id("m1"), None);
    }

    /// 响应样例的形状是 2026-12-20 从真实接口抓的。接口变了这里会先红。
    #[test]
    fn parses_response_shapes() {
        let ms = r#"[
            {"detectedLanguage":{"language":"en","score":1.0},
             "translations":[{"text":"那只敏捷的棕色狐狸跳过了懒狗。\n\n这是第二段。","to":"zh-Hans"}]}
        ]"#;
        assert_eq!(
            Translator::Microsoft.parse(ms).as_deref(),
            Some("那只敏捷的棕色狐狸跳过了懒狗。\n\n这是第二段。")
        );
        // 谷歌把整段拆成一句一个 trans，换行跟在后一句的开头
        let gg = r#"{"sentences":[
            {"trans":"敏捷的棕色狐狸跳过了那只懒狗。","orig":"The quick brown fox jumps over the lazy dog.","backend":3},
            {"trans":"\n\n这是第二段。","orig":"\n\nThis is the second paragraph."}
        ],"src":"en"}"#;
        assert_eq!(
            Translator::Google.parse(gg).as_deref(),
            Some("敏捷的棕色狐狸跳过了那只懒狗。\n\n这是第二段。")
        );
    }

    #[test]
    fn rejects_bodies_that_are_not_translations() {
        // 验证码页、空对象、缺字段：都返回 None，不能把 HTML 当译文显示
        assert_eq!(Translator::Google.parse("<html>sorry</html>"), None);
        assert_eq!(Translator::Microsoft.parse("{}"), None);
        assert_eq!(Translator::Microsoft.parse("[]"), None);
    }

    #[test]
    fn cooldown_expires_and_clears() {
        let mut down = Cooldown::default();
        assert!(!down.is_down(Translator::Google));
        down.mark_down(Translator::Google, Duration::from_millis(200));
        assert!(down.is_down(Translator::Google));
        // 只冷却出事的那个引擎
        assert!(!down.is_down(Translator::Microsoft));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!down.is_down(Translator::Google), "过了冷却期要自动恢复");
        down.mark_down(Translator::Google, COOLDOWN_UNREACHABLE);
        assert!(down.is_down(Translator::Google));
        down.clear(Translator::Google);
        assert!(!down.is_down(Translator::Google), "请求成功后要马上恢复");
    }

    /// 连不上要冷却，并告诉用户怎么办；服务端的其它错误不冷却。
    #[tokio::test]
    async fn network_failures_cool_down() {
        let target = LangCode {
            microsoft: "zh-Hans",
            google: "zh-CN",
        };
        // 1 毫秒的总超时：请求必然超时，不依赖网络状态
        let instant = reqwest::Client::builder()
            .timeout(Duration::from_millis(1))
            .build()
            .unwrap();
        let err = Translator::Google
            .translate(&instant, "hi", target)
            .await
            .unwrap_err();
        assert!(err.message.starts_with("连不上谷歌翻译"), "{}", err.message);
        assert!(err.message.contains("代理"), "要告诉用户去开代理：{}", err.message);
        assert_eq!(err.cooldown, Some(COOLDOWN_UNREACHABLE));
        let err = Translator::Microsoft
            .translate(&instant, "hi", target)
            .await
            .unwrap_err();
        assert!(err.message.starts_with("连不上微软翻译"), "{}", err.message);

        let err = Translator::Google.rate_limited();
        assert!(err.message.contains("429"), "{}", err.message);
        assert_eq!(err.cooldown, Some(COOLDOWN_RATE_LIMITED));
        let err = MtError::http(400, "Request exceeds the maximum allowed translation size.");
        assert_eq!(err.message, "400：Request exceeds the maximum allowed translation size.");
        assert_eq!(err.cooldown, None);
    }

    /// 打真实接口，要联网才跑：
    /// `cargo test -p glean-core --lib -- --ignored real_endpoints --nocapture`
    #[tokio::test]
    #[ignore]
    async fn real_endpoints_keep_paragraphs() {
        // 超时设置和 AppState::mt_http 相同
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let target = lang_code("中文").unwrap();
        let text = "The quick brown fox jumps over the lazy dog.\n\nThis is the second paragraph.";
        for t in TRANSLATORS {
            let out = t
                .translate(&client, text, target)
                .await
                .unwrap_or_else(|e| panic!("{:?} 失败：{}", t, e.message));
            // 两段文字中间的空行是一个 "\n\n"
            let breaks = out.matches("\n\n").count();
            assert_eq!(breaks, 1, "{:?} 要保留段落换行：{out:?}", t);
            println!("{:?}: {out}", t);
        }
    }
}
