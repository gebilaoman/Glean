/**
 * 设置窗：权限引导、划词手势参数、模型清单、关于与更新。
 *
 * 配置全量读出来在本地改，点「保存」整体写回 Rust（再落盘 config.json）。
 */
import { useEffect, useState } from 'react';

import { applyTheme } from '../theme';
import {
  api,
  type ActionKind,
  type AppConfig,
  type ModelConfig,
  type ProviderInfo,
  type ProxyCheck,
  type SystemInfo,
  type Thinking,
  type Translator,
  type VoiceInfo,
} from '../api';
import { Chevron, Spinner } from '../icons';
import { CUSTOM, providerOf } from '../providers';

/** 工具栏动作的固定渲染顺序与文案（与后端 CANONICAL_ACTIONS 对应）。 */
/** say 的默认语速（约 175 字/分）。滑杆 0 居中 = 跟随默认。 */
const DEFAULT_RATE = 175;

/** 绝对语速 → 滑杆偏移（0 在中间）。旧配置里超范围的值夹到边界。 */
function rateOffset(rate: number): number {
  if (rate === 0) return 0;
  return Math.max(-100, Math.min(100, rate - DEFAULT_RATE));
}

/** 候选排序：中文最前、英文次之、其余靠后。 */
function localeRank(locale: string): number {
  if (locale.startsWith('zh')) return 0;
  if (locale.startsWith('en')) return 1;
  return 2;
}

/** 外观选项 */
const THEMES: { value: string; label: string }[] = [
  { value: 'auto', label: '跟随系统' },
  { value: 'light', label: '浅色' },
  { value: 'dark', label: '深色' },
];
const ACCENTS: { value: string; label: string; color: string }[] = [
  { value: 'blue', label: '蓝', color: '#5b9dff' },
  { value: 'green', label: '绿', color: '#34c759' },
  { value: 'purple', label: '紫', color: '#a970ff' },
  { value: 'orange', label: '橙', color: '#ff9f43' },
  { value: 'pink', label: '粉', color: '#ff6b9d' },
  { value: 'graphite', label: '灰', color: '#9a9aa2' },
];

const TOOLBAR_ACTIONS: { kind: ActionKind; label: string }[] = [
  { kind: 'search', label: 'AI 搜索' },
  { kind: 'translate', label: '翻译' },
  { kind: 'explain', label: '解释' },
  { kind: 'copy', label: '复制' },
  { kind: 'speak', label: '朗读' },
  { kind: 'attune', label: '收藏到Attune' },
];

/** 内置的免 key 翻译引擎（与后端 TRANSLATORS 对应）。 */
const BUILTIN_TRANSLATORS: { kind: Translator; label: string }[] = [
  { kind: 'microsoft', label: '微软翻译' },
  { kind: 'google', label: '谷歌翻译' },
];

/** 思考强度选项。文案里写清各档的代价，免得用户要去翻文档。 */
const THINKING_OPTIONS: { value: Thinking; label: string }[] = [
  { value: 'auto', label: '思考：默认' },
  { value: 'off', label: '思考：关闭' },
  { value: 'low', label: '思考：低' },
  { value: 'high', label: '思考：高' },
  { value: 'max', label: '思考：最高' },
];

const blankModel = (): ModelConfig => ({
  id: crypto.randomUUID().slice(0, 8),
  name: '新模型',
  // 默认是内置的 Ollama：地址由应用维护，这里不填
  endpoint: '',
  provider: 'ollama',
  model: '',
  api_key: '',
  enabled: true,
  primary: false,
  thinking: 'auto',
});

export function Settings() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  /** 内置的模型提供商表（在 Rust，启动时读一次） */
  const [providers, setProviders] = useState<ProviderInfo[]>([]);
  const [trusted, setTrusted] = useState(true);
  const [version, setVersion] = useState('');
  const [sys, setSys] = useState<SystemInfo | null>(null);
  const [status, setStatus] = useState('');
  /** cc-switch 导入的候选，挑中才进模型列表 */
  const [candidates, setCandidates] = useState<ModelConfig[] | null>(null);
  /** 系统已装的音色，中文的排前面 */
  const [voices, setVoices] = useState<VoiceInfo[]>([]);
  /** 每个模型卡的模型候选（实时拉取结果），键是模型 id */
  const [modelOptions, setModelOptions] = useState<Record<string, string[]>>({});
  /** 诊断日志（设置页展开时拉取） */
  const [logs, setLogs] = useState<string[] | null>(null);
  /** 各模型卡的「刷新」是否在拉取中 */
  const [refreshing, setRefreshing] = useState<Record<string, boolean>>({});
  /** Attune 库目录解析结果（随表单值实时刷新） */
  const [vaultStatus, setVaultStatus] = useState<{ path: string; source: string } | null>(null);
  const [vaultErr, setVaultErr] = useState('');
  /** 更新：进行中；装好的新版本号（非空 = 等重启） */
  const [updating, setUpdating] = useState(false);
  const [installed, setInstalled] = useState('');
  /** 「测试代理」：进行中、各引擎的结果、连不上代理的原因 */
  const [proxyTesting, setProxyTesting] = useState(false);
  const [proxyChecks, setProxyChecks] = useState<ProxyCheck[]>([]);
  const [proxyErr, setProxyErr] = useState('');

  /** 解析「按这个值保存后会用哪个目录」；candidate 空串 = 自动发现。 */
  const refreshVault = (candidate: string) => {
    api
      .getAttuneVault(candidate)
      .then((s) => {
        setVaultStatus(s);
        setVaultErr('');
      })
      .catch((e) => {
        setVaultStatus(null);
        setVaultErr(String(e));
      });
  };

  /** 系统目录选择器挑库目录，选中即回填并实时验证。 */
  const pickVault = async () => {
    try {
      const picked = await api.pickAttuneVault();
      if (picked) {
        patch({ attune_vault: picked });
        refreshVault(picked);
      }
    } catch (e) {
      setStatus(String(e));
    }
  };

  /** 路径太长时把家目录折叠成 ~，展示友好。 */
  const shortHome = (p: string) => p.replace(/^\/Users\/[^/]+/, '~');

  useEffect(() => {
    // 配置和提供商表一起到齐再渲染：每张模型卡的提供商要靠这张表认
    Promise.all([api.getConfig(), api.listProviders()])
      .then(([c, list]) => {
        setProviders(list);
        setConfig(c);
        refreshVault(c.attune_vault || ''); // 展示当前保存值对应的生效目录
      })
      .catch((e) => setStatus(String(e)));
    api.getAppVersion().then(setVersion).catch(() => {});
    api.getSystemInfo().then(setSys).catch(() => {});
    // 音色列表只用于候选展示，拉不到也不挡设置。中文排最前，方便挑。
    api.listVoices()
      .then((vs) =>
        setVoices(
          [...vs].sort(
            (a, b) =>
              localeRank(a.locale) - localeRank(b.locale) ||
              a.name.localeCompare(b.name),
          ),
        ),
      )
      .catch(() => {});

    // 权限可能在 App 运行期间被授予，轮询刷新状态。
    const check = () => api.accessibilityTrusted().then(setTrusted).catch(() => {});
    check();
    const timer = window.setInterval(check, 2000);
    return () => window.clearInterval(timer);
  }, []);

  if (!config) return <div className="settings loading">载入中…</div>;

  const patch = (p: Partial<AppConfig>) => setConfig({ ...config, ...p });

  const patchModel = (idx: number, p: Partial<ModelConfig>) => {
    const models = config.models.map((m, i) => (i === idx ? { ...m, ...p } : m));
    patch({ models });
  };

  /** 从服务拉真实模型清单，填进对应模型卡的候选。拉不到就静默保持预设。 */
  const refreshModels = async (
    provider: string | null,
    endpoint: string,
    apiKey: string,
    modelId: string,
  ) => {
    // 内置提供商的地址在应用里；自定义的没填地址就没什么可拉的
    if (!provider && !endpoint.trim()) return;
    setRefreshing((prev) => ({ ...prev, [modelId]: true }));
    try {
      const list = await api.fetchModels(provider, endpoint, apiKey);
      setModelOptions((prev) => ({ ...prev, [modelId]: list }));
    } catch {
      // 留着预设清单
    } finally {
      setRefreshing((prev) => ({ ...prev, [modelId]: false }));
    }
  };

  /**
   * 选定内置提供商：只记它的 id，地址由应用维护；默认模型和思考建议一次填好。
   * 有 Key（或本地服务）就直接拉真实清单。
   */
  const applyProvider = (idx: number, preset: ProviderInfo) => {
    const m = config.models[idx];
    const p: Partial<ModelConfig> = {
      provider: preset.id,
      endpoint: '',
      model: preset.models[0] ?? '',
    };
    if (preset.thinking) p.thinking = preset.thinking;
    patchModel(idx, p);
    setModelOptions((prev) => ({ ...prev, [m.id]: preset.models }));
    if (m.api_key.trim() || !preset.needsKey) {
      refreshModels(preset.id, '', m.api_key, m.id);
    }
  };

  /** 选「自定义」：地址归用户自己填，内置提供商给的默认模型也清掉。 */
  const applyCustom = (idx: number) =>
    patchModel(idx, { provider: null, endpoint: '', model: '' });

  /** 上/下移模型：顺序即优先级，第一个启用的模型默认展开。 */
  const moveModel = (idx: number, dir: -1 | 1) => {
    const to = idx + dir;
    if (to < 0 || to >= config.models.length) return;
    const models = [...config.models];
    [models[idx], models[to]] = [models[to], models[idx]];
    patch({ models });
  };

  const save = async () => {
    try {
      await api.saveConfig(config);
      setStatus('已保存');
      window.setTimeout(() => setStatus(''), 1800);
    } catch (e) {
      // 没保存成功的原因要留够时间看
      setStatus(`没有保存：${e}`);
      window.setTimeout(() => setStatus(''), 6000);
    }
  };

  /** 地址变了，上一次的测试结果就不作数了。 */
  const patchProxyUrl = (proxy_url: string) => {
    patch({ proxy_url });
    setProxyChecks([]);
    setProxyErr('');
  };

  const testProxy = async () => {
    setProxyTesting(true);
    setProxyChecks([]);
    setProxyErr('');
    try {
      setProxyChecks(await api.testProxy(config.proxy_url));
    } catch (e) {
      setProxyErr(String(e));
    } finally {
      setProxyTesting(false);
    }
  };

  const importFromCcSwitch = async () => {
    setStatus('读取 cc-switch…');
    try {
      const list = await api.importCcSwitch();
      setCandidates(list);
      setStatus(`找到 ${list.length} 个供应商`);
    } catch (e) {
      setCandidates(null);
      setStatus(String(e));
    }
    window.setTimeout(() => setStatus(''), 2500);
  };

  const adoptCandidate = (c: ModelConfig) => {
    // 同 id 已经加过就跳过，避免重复点
    if (config.models.some((m) => m.id === c.id)) return;
    patch({ models: [...config.models, { ...c, enabled: true }] });
  };

  const previewVoice = async () => {
    try {
      await api.previewVoice(config.tts_voice, config.tts_rate);
    } catch (e) {
      setStatus(String(e));
      window.setTimeout(() => setStatus(''), 2500);
    }
  };

  const loadLogs = () => api.getLogs().then(setLogs).catch(() => setLogs([]));

  /** 复制日志：优先剪贴板 API，webview 里不行就退回隐藏文本框 + execCommand */
  const copyLogs = async () => {
    const text = (logs ?? []).join('\n');
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setStatus('日志已复制');
    } catch {
      const ta = document.createElement('textarea');
      ta.value = text;
      document.body.appendChild(ta);
      ta.select();
      document.execCommand('copy');
      ta.remove();
      setStatus('日志已复制');
    }
    window.setTimeout(() => setStatus(''), 1500);
  };

  const checkUpdate = async () => {
    setUpdating(true);
    setStatus('检查更新中…');
    try {
      const { check } = await import('@tauri-apps/plugin-updater');
      const proxy = (await api.getProxy()) ?? undefined;
      const update = await check({ timeout: 30000, proxy });
      if (!update) {
        setStatus('已是最新版本');
        return;
      }
      setStatus(`发现新版本 ${update.version}，下载中…`);
      await update.downloadAndInstall();
      setInstalled(update.version);
      setStatus('');
    } catch (e) {
      setStatus(`检查更新失败：${e}`);
    } finally {
      setUpdating(false);
    }
  };

  return (
    <div className="settings">
      <header data-tauri-drag-region>
        <h1>Glean 设置</h1>
        <div className="actions">
          {status && <span className="status">{status}</span>}
          <button className="primary" onClick={save}>
            保存
          </button>
        </div>
      </header>

      {!trusted && (
        <section className="card warn">
          <h2>需要辅助功能权限</h2>
          <p>
            没有这个权限，全局鼠标钩子和跨应用取词都无法工作。到「系统设置 → 隐私与安全性 →
            辅助功能」里勾上 Glean，然后重启本应用。
          </p>
          <button onClick={() => api.openAccessibilitySettings()}>去授权</button>
        </section>
      )}

      <section className="card">
        <h2>划词</h2>
        <label className="row">
          <span>译入语</span>
          <input
            value={config.target_lang}
            onChange={(e) => patch({ target_lang: e.target.value })}
            placeholder="中文"
          />
        </label>
        <label className="row">
          <span>拖选阈值（像素）</span>
          <input
            type="number"
            min={1}
            value={config.drag_threshold}
            onChange={(e) => patch({ drag_threshold: Number(e.target.value) })}
          />
        </label>
        <label className="row">
          <span>取词延迟（毫秒）</span>
          <input
            type="number"
            min={0}
            step={10}
            value={config.settle_ms}
            onChange={(e) => patch({ settle_ms: Number(e.target.value) })}
          />
          <em>太短会读到上一次的选区</em>
        </label>
        <label className="row check">
          <input
            type="checkbox"
            checked={config.double_click_trigger}
            onChange={(e) => patch({ double_click_trigger: e.target.checked })}
          />
          <span>双击选词也触发</span>
        </label>
      </section>

      <section className="card">
        <h2>内置免费翻译</h2>
        <p className="hint">
          不需要配置 key。点「翻译」时，结果区会多出勾选的列。开启后，划词文本会发送给对应的服务商。
        </p>
        <div className="action-toggles">
          {BUILTIN_TRANSLATORS.map(({ kind, label }) => (
            <label className="check" key={kind}>
              <input
                type="checkbox"
                checked={config.builtin_translators.includes(kind)}
                onChange={(e) =>
                  patch({
                    builtin_translators: e.target.checked
                      ? [...config.builtin_translators, kind]
                      : config.builtin_translators.filter((k) => k !== kind),
                  })
                }
              />
              <span>{label}</span>
            </label>
          ))}
        </div>
        <p className="hint">
          谷歌在中国大陆需要代理，可以在下面的「网络代理」里填。连不上时，谷歌列要点一下才会发送。
        </p>
      </section>

      <section className="card">
        <h2>网络代理</h2>
        <p className="hint">
          填代理工具的本地地址，保存后立即生效。翻译、模型和检查更新都走代理；本机和局域网地址直连。
          代理工具退出后，国内的模型也会连不上，这时关掉开关。
        </p>
        <label className="row check">
          <input
            type="checkbox"
            checked={config.proxy_enabled}
            onChange={(e) => patch({ proxy_enabled: e.target.checked })}
          />
          <span>使用代理</span>
        </label>
        <div className="row">
          <span>代理地址</span>
          <input
            aria-label="代理地址"
            value={config.proxy_url}
            disabled={proxyTesting}
            onChange={(e) => patchProxyUrl(e.target.value)}
            // 中文输入法容易打出全角符号。离开输入框再改，不打断输入法组字。
            onBlur={(e) => {
              const fixed = e.target.value.trim().replace(/[。．]/g, '.').replace(/：/g, ':');
              if (fixed !== config.proxy_url) patchProxyUrl(fixed);
            }}
            placeholder="127.0.0.1:7890 或 socks5://127.0.0.1:7890"
          />
          <button disabled={proxyTesting || !config.proxy_url.trim()} onClick={testProxy}>
            {proxyTesting ? '测试中…' : '测试'}
          </button>
        </div>
        {proxyErr && <p className="hint err">{proxyErr}</p>}
        {proxyChecks.map((c) => (
          <p key={c.name} className={`hint ${c.ok ? 'ok' : 'err'}`}>
            {c.ok ? `${c.name}：可用` : c.message}
          </p>
        ))}
      </section>

      <section className="card">
        <h2>工具栏</h2>
        <p className="hint">勾选的动作才会出现在划词工具栏上，顺序固定。保存后立即生效。</p>
        <div className="action-toggles">
          {TOOLBAR_ACTIONS.map(({ kind, label }) => (
            <label className="check" key={kind}>
              <input
                type="checkbox"
                checked={config.actions.includes(kind)}
                onChange={(e) =>
                  patch({
                    actions: e.target.checked
                      ? [...config.actions, kind]
                      : config.actions.filter((k) => k !== kind),
                  })
                }
              />
              <span>{label}</span>
            </label>
          ))}
        </div>
      </section>

      <section className="card">
        <h2>外观</h2>
        <div className="row">
          <span>主题</span>
          <div className="seg">
            {THEMES.map((t) => (
              <button
                key={t.value}
                className={(config.theme || 'auto') === t.value ? 'on' : ''}
                onClick={() => {
                  patch({ theme: t.value });
                  // 立即预览（保存后其它窗口跟随）
                  applyTheme(t.value, config.accent || 'blue');
                }}
              >
                {t.label}
              </button>
            ))}
          </div>
        </div>
        <div className="row">
          <span>点缀色</span>
          <div className="swatches">
            {ACCENTS.map((a) => (
              <button
                key={a.value}
                title={a.label}
                className={`swatch${(config.accent || 'blue') === a.value ? ' on' : ''}`}
                style={{ background: a.color }}
                onClick={() => {
                  patch({ accent: a.value });
                  applyTheme(config.theme || 'auto', a.value);
                }}
              />
            ))}
          </div>
        </div>
      </section>

      <section className="card">
        <div className="card-head">
          <h2>模型</h2>
          <div className="btn-row">
            <button onClick={importFromCcSwitch}>从 cc-switch 导入</button>
            <button onClick={() => patch({ models: [...config.models, blankModel()] })}>
              添加模型
            </button>
          </div>
        </div>
        <p className="hint">
          选提供商 → 贴 API Key → 下拉选模型即可；「自定义」才需要手填端点。
          内置提供商的接口地址由应用维护，更新应用会自动更正。
          启用多个即可并排对比；列表顺序就是结果区顺序，第一个启用的默认展开，用卡片上的
          ↑↓ 调整。
          <br />
          「思考」默认不发任何参数、用服务端默认值。GLM-5.3 起始终思考且默认最高档，
          划词这种小任务选<strong>低</strong>会快很多；老的 GLM 推理模型才用得上
          <strong>关闭</strong>，对 5.3 发关闭会直接报 400。
        </p>
        {candidates && (
          <div className="candidates">
            <div className="candidates-head">
              <span>
                cc-switch 里的供应商（加进来后核对一下模型和 key；认得出内置提供商的，地址由应用维护）
              </span>
              <button onClick={() => setCandidates(null)}>收起</button>
            </div>
            {candidates.map((c) => {
              const added = config.models.some((m) => m.id === c.id);
              return (
                <div className="candidate" key={c.id}>
                  <span className="cand-name">{c.name}</span>
                  <span className="cand-meta">{c.endpoint || providerOf(c, providers)?.label}</span>
                  <span className="cand-meta">{c.model || '（未填模型名）'}</span>
                  <button disabled={added} onClick={() => adoptCandidate(c)}>
                    {added ? '已添加' : '添加'}
                  </button>
                </div>
              );
            })}
          </div>
        )}
        {config.models.map((m, i) => (
          <div className="model-card" key={m.id}>
            <div className="model-top">
              <input
                className="name"
                value={m.name}
                onChange={(e) => patchModel(i, { name: e.target.value })}
              />
              <label className="check">
                <input
                  type="checkbox"
                  checked={m.enabled}
                  onChange={(e) => patchModel(i, { enabled: e.target.checked })}
                />
                <span>启用</span>
              </label>
              <div className="move">
                <button title="上移" disabled={i === 0} onClick={() => moveModel(i, -1)}>
                  <span className="rot up">
                    <Chevron size={11} />
                  </span>
                </button>
                <button
                  title="下移"
                  disabled={i === config.models.length - 1}
                  onClick={() => moveModel(i, 1)}
                >
                  <span className="rot down">
                    <Chevron size={11} />
                  </span>
                </button>
              </div>
              <button
                className="danger"
                onClick={() => patch({ models: config.models.filter((_, j) => j !== i) })}
              >
                删除
              </button>
            </div>
            <div className="model-grid">
              <select
                value={providerOf(m, providers)?.id ?? CUSTOM}
                onChange={(e) => {
                  if (e.target.value === CUSTOM) {
                    applyCustom(i);
                    return;
                  }
                  const preset = providers.find((p) => p.id === e.target.value);
                  if (preset) applyProvider(i, preset);
                }}
              >
                {providers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
                <option value={CUSTOM}>自定义</option>
              </select>
              <input
                type="password"
                value={m.api_key}
                onChange={(e) => patchModel(i, { api_key: e.target.value })}
                placeholder={
                  providerOf(m, providers)?.needsKey === false
                    ? 'API Key（本地可留空）'
                    : 'API Key'
                }
              />
              <div className="model-pick">
                <input
                  list={`model-opts-${m.id}`}
                  value={m.model}
                  onChange={(e) => patchModel(i, { model: e.target.value })}
                  placeholder="模型名（下拉选择或手填）"
                />
                <datalist id={`model-opts-${m.id}`}>
                  {(modelOptions[m.id] ?? providerOf(m, providers)?.models ?? []).map((name) => (
                    <option key={name} value={name} />
                  ))}
                </datalist>
                <button
                  className="refresh"
                  title="从服务拉取模型列表"
                  disabled={refreshing[m.id]}
                  onClick={() => refreshModels(m.provider ?? null, m.endpoint, m.api_key, m.id)}
                >
                  {refreshing[m.id] ? <Spinner size={12} /> : '刷新'}
                </button>
              </div>
              <select
                value={m.thinking ?? 'auto'}
                onChange={(e) => patchModel(i, { thinking: e.target.value as Thinking })}
              >
                {THINKING_OPTIONS.map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.label}
                  </option>
                ))}
              </select>
            </div>
            {/* 只有自定义服务商才让用户填地址；内置提供商的地址归应用 */}
            {!providerOf(m, providers) && (
              <input
                className="endpoint"
                value={m.endpoint}
                onChange={(e) => patchModel(i, { endpoint: e.target.value })}
                placeholder="端点，填到 /v1 为止，如 http://localhost:8080/v1"
              />
            )}
          </div>
        ))}
      </section>

      <section className="card">
        <h2>朗读</h2>
        <p className="hint">
          中文建议选 zh_CN 音色（如 Tingting / Yu-shu）。更多/更高质的音色在
          「系统设置 → 辅助功能 → 朗读内容 → 系统声音」里下载，装好后重开设置页。
        </p>
        <label className="row">
          <span>音色</span>
          <input
            list="tts-voices"
            value={config.tts_voice}
            onChange={(e) => patch({ tts_voice: e.target.value })}
            placeholder={`跟随系统${voices.length ? `（共 ${voices.length} 个可选）` : ''}`}
          />
          <datalist id="tts-voices">
            {voices.map((v) => (
              <option key={v.name + v.locale} value={v.name}>
                {v.locale}
              </option>
            ))}
          </datalist>
        </label>
        <div className="row">
          <span>语速</span>
          <div className="rate">
            <span className="rate-cap">慢</span>
            <input
              type="range"
              min={-100}
              max={100}
              step={5}
              value={rateOffset(config.tts_rate)}
              onChange={(e) => {
                const offset = Number(e.target.value);
                // 0（中间）存成 0 = 跟随系统默认；否则存绝对值 175±偏移
                patch({ tts_rate: offset === 0 ? 0 : DEFAULT_RATE + offset });
              }}
            />
            <span className="rate-cap">快</span>
            <span className="rate-value">
              {config.tts_rate === 0 ? '默认（约 175）' : `${config.tts_rate} 字/分`}
            </span>
          </div>
        </div>
        <div className="btn-row">
          <button onClick={previewVoice}>试听（用当前表单值）</button>
        </div>
      </section>

      <section className="card">
        <h2>联动 Attune</h2>
        <p className="hint">
          工具栏的「收藏到Attune」把选中文本切成句、直接追加进收藏文档（收藏即成品，
          免转化——进 Attune 打开就能逐句听读；可随时新建文档分主题收藏，重复句自动去重。
          句子默认没有译文，需要时在 Attune 里对该句「AI优化」补译）。
          库目录留空 = 自动读取 Attune 自己的配置；需先在 Attune 里选过库。
        </p>
        <label className="row">
          <span>库目录</span>
          <input
            value={config.attune_vault}
            onChange={(e) => {
              patch({ attune_vault: e.target.value });
              refreshVault(e.target.value);
            }}
            placeholder="留空自动发现（读 Attune 配置）"
          />
          <button onClick={pickVault}>选择…</button>
          <button
            title="清空，回到自动发现"
            onClick={() => {
              patch({ attune_vault: '' });
              refreshVault('');
            }}
          >
            自动
          </button>
        </label>
        {vaultStatus && (
          <p className="hint ok">
            当前生效：{shortHome(vaultStatus.path)}
            {vaultStatus.source === 'auto' ? '（自动发现）' : '（手动指定）'}
          </p>
        )}
        {vaultErr && <p className="hint err">{vaultErr}</p>}
        <label className="row">
          <span>收藏文件夹</span>
          <input
            value={config.attune_folder}
            onChange={(e) => patch({ attune_folder: e.target.value })}
            placeholder="Glean"
          />
        </label>
        <label className="row">
          <span>默认收藏文档</span>
          <input
            value={config.attune_doc}
            onChange={(e) => patch({ attune_doc: e.target.value })}
            placeholder="收集箱"
          />
        </label>
      </section>

      <details className="card diag" onToggle={(e) => {
        if ((e.target as HTMLDetailsElement).open && logs === null) loadLogs();
      }}>
        <summary>诊断日志</summary>
        <div className="btn-row">
          <button onClick={loadLogs}>刷新</button>
          <button onClick={copyLogs}>复制全部</button>
        </div>
        <pre className="logs">{logs === null ? '载入中…' : logs.join('\n') || '（空）'}</pre>
      </details>

      <section className="card">
        <h2>关于</h2>
        <p className="mono">
          Glean {version}
          {sys && ` · ${sys.build_type} · ${sys.os_version} · ${sys.arch}`}
        </p>
        {installed && (
          <p className="hint ok">
            新版本 {installed} 已安装，重启后生效。没保存的设置会丢失；重启后可能要重新授权辅助功能。
          </p>
        )}
        <div className="btn-row">
          {installed ? (
            <button className="primary" onClick={() => api.restartApp()}>
              立即重启
            </button>
          ) : (
            <button disabled={updating} onClick={checkUpdate}>
              检查更新
            </button>
          )}
          <button onClick={() => api.openConfigDir()}>打开配置目录</button>
        </div>
      </section>
    </div>
  );
}
