//! 全局状态。核心是「划词文本一拿到就缓存」——后续所有动作都读缓存，
//! 不再依赖实时选区，这样点工具栏导致选区失焦也不影响。

use std::process::Child;
use std::time::Duration;

use glean_core::{AppConfig, Cooldown, proxy};
use parking_lot::{Mutex, RwLock};

use crate::panel::PanelGeometry;

/// 应用用的两个 HTTP client。代理只能建在 client 上，所以改代理要整组换掉。
pub struct Clients {
    /// 模型用。复用连接，避免每次动作都重新握手。
    pub http: reqwest::Client,
    /// 内置翻译专用的 client：连接超时比 `http` 短得多。
    /// 谷歌在不通的网络下会一直连不上，等 180 秒会把那一列拖死。
    pub mt_http: reqwest::Client,
}

impl Clients {
    /// `proxy` 是 `AppConfig::proxy()` 的结果。
    pub fn new(proxy: Option<&str>) -> Result<Self, String> {
        let build = |b: reqwest::ClientBuilder| {
            proxy::apply(b, proxy)?
                .build()
                .map_err(|e| format!("构建 HTTP client 失败：{e}"))
        };
        Ok(Self {
            http: build(reqwest::Client::builder().timeout(Duration::from_secs(180)))?,
            mt_http: build(
                reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(4))
                    .timeout(Duration::from_secs(20)),
            )?,
        })
    }
}

pub struct AppState {
    pub config: RwLock<AppConfig>,
    /// 最近一次成功取到的划词文本。
    selection: Mutex<String>,
    pub geometry: PanelGeometry,
    /// 保存配置时可能整组换掉，用 `http()` / `mt_http()` 取当前的。
    pub clients: RwLock<Clients>,
    /// 内置翻译里正在冷却的引擎（上次联网失败的那个）。
    pub mt_down: Mutex<Cooldown>,
    /// 正在进行的朗读（`say` 子进程）。None = 没在念。
    pub speech: Mutex<Speech>,
}

#[derive(Default)]
pub struct Speech {
    child: Option<Child>,
    /// 轮次号。「停」会杀进程并 bump 它，看护线程据此知道自己盯的那轮已经没了。
    round: u64,
}

/// 看护线程每 200ms 问一次进度。
pub enum SpeechTick {
    /// 还在念。
    Running,
    /// 念完了（进程退出），状态已清。
    Done,
    /// 这轮被停掉或被新的一轮顶掉了，别再管它。
    Gone,
}

impl AppState {
    pub fn new(config: AppConfig) -> Self {
        // 配置文件可能被手改坏：代理用不了也要能启动，用户才能进设置页改
        let clients = config
            .proxy()
            .and_then(|p| Clients::new(p.as_deref()))
            .unwrap_or_else(|e| {
                crate::diag::log(format!("代理配置无效，本次不用代理：{e}"));
                Clients::new(None).expect("构建 HTTP client 失败")
            });
        Self {
            config: RwLock::new(config),
            selection: Mutex::new(String::new()),
            geometry: PanelGeometry::default(),
            clients: RwLock::new(clients),
            mt_down: Mutex::new(Cooldown::default()),
            speech: Mutex::new(Speech::default()),
        }
    }

    /// 模型用的 client。克隆很便宜（内部是 Arc），也不会把锁带过 await。
    pub fn http(&self) -> reqwest::Client {
        self.clients.read().http.clone()
    }

    /// 内置翻译用的 client。
    pub fn mt_http(&self) -> reqwest::Client {
        self.clients.read().mt_http.clone()
    }

    /// 换上按新代理建好的 client。旧网络下记的冷却不再作数。
    pub fn replace_clients(&self, clients: Clients) {
        *self.clients.write() = clients;
        *self.mt_down.lock() = Cooldown::default();
    }

    pub fn set_selection(&self, text: String) {
        *self.selection.lock() = text;
    }

    pub fn selection(&self) -> String {
        self.selection.lock().clone()
    }

    /// 有朗读在跑就杀掉。返回是否真的停了一个（调用方据此发 tts-stopped）。
    pub fn stop_speech(&self) -> bool {
        let mut s = self.speech.lock();
        match s.child.take() {
            Some(mut c) => {
                let _ = c.kill();
                let _ = c.wait();
                s.round += 1;
                true
            }
            None => false,
        }
    }

    /// 登记新一轮朗读，返回轮次号。
    pub fn start_speech(&self, child: Child) -> u64 {
        let mut s = self.speech.lock();
        s.round += 1;
        let round = s.round;
        s.child = Some(child);
        round
    }

    /// 看护线程用：非阻塞地看一眼 `round` 这轮到什么状态了。
    pub fn speech_tick(&self, round: u64) -> SpeechTick {
        let mut s = self.speech.lock();
        if s.round != round {
            return SpeechTick::Gone;
        }
        match s.child.as_mut() {
            Some(c) => match c.try_wait() {
                Ok(Some(_)) | Err(_) => {
                    s.child = None;
                    SpeechTick::Done
                }
                Ok(None) => SpeechTick::Running,
            },
            // round 对得上却没有进程：不该发生，当作已结束处理。
            None => {
                s.child = None;
                SpeechTick::Done
            }
        }
    }
}
