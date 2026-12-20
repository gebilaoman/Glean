/**
 * 悬浮工具栏。
 *
 * 两个形态：收起时只有一条药丸工具栏；点翻译/解释/AI 搜索后在下方展开结果区，
 * 多个模型并列成若干段，主模型默认展开、其余折叠。
 * 「翻译」还多出内置的免 key 翻译列（微软 / 谷歌），紧跟主模型。
 *
 * 高度由前端量、Rust 摆位：内容一变就把实际高度报给 `set_panel_height`，
 * 由 Rust 按锚点重算位置（含贴边翻转），避免前端去猜屏幕边界。
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';

import { api, events, type ActionKind, type AppConfig, type ModelBrief } from '../api';
import {
  Chevron,
  Close,
  Copy,
  DragHandle,
  Explain,
  Headphones,
  Logo,
  Refresh,
  SearchAI,
  Speaker,
  Spinner,
  Translate,
} from '../icons';

type Status = 'streaming' | 'done' | 'error';

interface Result {
  text: string;
  status: Status;
}

/** 配置还没加载到时先按全量渲染，避免闪一下空工具栏。 */
const DEFAULT_ACTIONS: ActionKind[] = ['search', 'translate', 'explain', 'copy', 'speak', 'attune'];

export function Spotlight() {
  const [selection, setSelection] = useState('');
  const [action, setAction] = useState<ActionKind | null>(null);
  const [models, setModels] = useState<ModelBrief[]>([]);
  const [results, setResults] = useState<Record<string, Result>>({});
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [toast, setToast] = useState('');
  /** 工具栏动作开关（哪些按钮显示） */
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [speaking, setSpeaking] = useState(false);
  /** 收藏文档选择器（B站式）：点「收藏到Attune」展开，选文档/新建即收藏 */
  const [attuneOpen, setAttuneOpen] = useState(false);
  const [attuneDocs, setAttuneDocs] = useState<{ name: string; def: boolean }[]>([]);
  const [attuneNew, setAttuneNew] = useState('');

  // 每列只认自己当前那一路流：换动作时全部作废，重试时只换被点的那列，
  // 其它列照常收分片。凭动作 id 兜底放行「模型清单还没回来」的窗口期。
  const currentActionId = useRef('');
  const streamIds = useRef<Record<string, string>>({});
  const rootRef = useRef<HTMLDivElement>(null);

  const reset = useCallback(() => {
    currentActionId.current = '';
    streamIds.current = {};
    setAction(null);
    setModels([]);
    setResults({});
    setExpanded(new Set());
    setToast('');
    setAttuneOpen(false);
    setAttuneNew('');
  }, []);

  useEffect(() => {
    api.getSelection().then(setSelection).catch(() => {});
    api.getConfig().then(setConfig).catch(() => {});

    const unlisten = Promise.all([
      events.onSelection((text) => {
        reset();
        setSelection(text);
      }),
      events.onPanelDismiss(reset),
      events.onConfigUpdated(() => api.getConfig().then(setConfig).catch(() => {})),
      events.onTtsStarted(() => setSpeaking(true)),
      events.onTtsStopped(() => setSpeaking(false)),
      events.onLlm((e) => {
        const cur = streamIds.current[e.model_id];
        if (cur !== e.request_id && !(cur === undefined && e.request_id === currentActionId.current))
          return;
        setResults((prev) => {
          const cur = prev[e.model_id] ?? { text: '', status: 'streaming' as Status };
          if (e.kind === 'delta') {
            return { ...prev, [e.model_id]: { text: cur.text + e.data, status: 'streaming' } };
          }
          if (e.kind === 'done') {
            return { ...prev, [e.model_id]: { ...cur, status: 'done' } };
          }
          return { ...prev, [e.model_id]: { text: e.data, status: 'error' } };
        });
      }),
    ]);
    return () => {
      unlisten.then((fns) => fns.forEach((f) => f()));
    };
  }, [reset]);

  // 内容高度变了就报给 Rust，由它重新摆放窗口。
  useLayoutEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const report = () => api.setPanelHeight(Math.ceil(el.getBoundingClientRect().height)).catch(() => {});
    report();
    const ro = new ResizeObserver(report);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 面板是非激活 NSPanel，点过之后才拿得到键盘事件；Esc 收起。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') api.hidePanel().catch(() => {});
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const runLlm = async (kind: ActionKind) => {
    const id = crypto.randomUUID();
    currentActionId.current = id;
    streamIds.current = {};
    setAction(kind);
    setResults({});
    try {
      const briefs = await api.runAction(kind, id);
      if (currentActionId.current !== id) return;
      setModels(briefs);
      // 模型清单回来了，给每列登记本轮流 id；在那之前 onLlm 凭动作 id 放行。
      streamIds.current = Object.fromEntries(briefs.map((m) => [m.id, id]));
      // 后端已经发了请求的列默认展开（主模型 + 内置翻译）；一列都没有时展开第一个。
      const auto = briefs.filter((m) => m.auto).map((m) => m.id);
      const first = briefs.find((m) => m.primary) ?? briefs[0];
      setExpanded(new Set(auto.length > 0 ? auto : first ? [first.id] : []));
    } catch (e) {
      if (currentActionId.current !== id) return;
      setModels([{ id: '__error__', name: '出错了', primary: true, auto: false, builtin: false }]);
      setResults({ __error__: { text: String(e), status: 'error' } });
      setExpanded(new Set(['__error__']));
    }
  };

  /**
   * 单列请求：清掉该列结果重新流式；旧流的分片会被 streamIds 挡在外面。
   * retry=true 是「重译」（高温重抽）；retry=false 是惰性展开的首次请求
   * （run_action 只发了主模型，其余列等展开才发，省 token）。
   */
  const requestModel = async (modelId: string, retry: boolean) => {
    if (!action) return;
    const id = crypto.randomUUID();
    streamIds.current[modelId] = id;
    setResults((prev) => ({ ...prev, [modelId]: { text: '', status: 'streaming' } }));
    setExpanded((prev) => new Set(prev).add(modelId));
    try {
      await api.retryModel(action, modelId, id, retry);
    } catch (e) {
      if (streamIds.current[modelId] !== id) return;
      setResults((prev) => ({ ...prev, [modelId]: { text: String(e), status: 'error' } }));
    }
  };

  const onSpeak = async () => {
    try {
      // 后端是 toggle：在念就停，没在念就开始；按钮状态由 tts 事件驱动
      setSpeaking(await api.speakSelection());
    } catch (e) {
      flash(String(e));
    }
  };

  // 复制：直接把取词时缓存的文本写进剪贴板，不依赖源应用的 Cmd+C。
  const onCopy = async () => {
    try {
      const n = await api.copySelection();
      flash(`已复制 ${n} 字`, true);
    } catch (e) {
      flash(String(e));
    }
  };

  // 收藏到Attune：点开收藏文档选择器（默认文档置顶 + 已有文档 + 新建）。
  const onAttune = async () => {
    setAttuneNew('');
    try {
      const docs = await api.listAttuneDocs();
      const def = config?.attune_doc?.trim() || '收集箱';
      setAttuneDocs([
        { name: def, def: true },
        ...docs.filter((d) => d !== def).map((d) => ({ name: d, def: false })),
      ]);
      setAttuneOpen(true);
    } catch (e) {
      flash(String(e));
    }
  };

  // 选定文档：没有该文档即新建（收藏动作本身建文件），成功后提示并收面板。
  const collect = async (doc: string) => {
    setAttuneOpen(false);
    try {
      const msg = await api.sendToAttune(doc);
      flash(msg, true);
    } catch (e) {
      flash(String(e));
    }
  };

  const flash = (msg: string, thenHide = false) => {
    setToast(msg);
    window.setTimeout(() => {
      setToast('');
      if (thenHide) api.hidePanel().catch(() => {});
    }, 900);
  };

  const toggle = (id: string) => {
    const opening = !expanded.has(id);
    setExpanded((prev) => {
      const next = new Set(prev);
      if (opening) next.add(id);
      else next.delete(id);
      return next;
    });
    // 惰性请求：第一次展开且这列还没有任何结果 → 这时才发（别在 setState
    // 更新函数里做，StrictMode 会双调用更新函数）
    if (opening && results[id] === undefined) requestModel(id, false);
  };

  /** 工具栏动作表。渲染顺序就是这里的顺序；显示与否由 config.actions 决定。 */
  const TOOL_ACTIONS: {
    kind: ActionKind;
    label: () => string;
    Icon: typeof Translate;
    run: () => void;
    active?: () => boolean;
  }[] = [
    { kind: 'search', label: () => 'AI 搜索', Icon: SearchAI, run: () => runLlm('search'), active: () => action === 'search' },
    { kind: 'translate', label: () => '翻译', Icon: Translate, run: () => runLlm('translate'), active: () => action === 'translate' },
    { kind: 'explain', label: () => '解释', Icon: Explain, run: () => runLlm('explain'), active: () => action === 'explain' },
    { kind: 'copy', label: () => '复制', Icon: Copy, run: onCopy },
    { kind: 'speak', label: () => (speaking ? '停止' : '朗读'), Icon: Speaker, run: onSpeak, active: () => speaking },
    { kind: 'attune', label: () => '收藏到Attune', Icon: Headphones, run: onAttune },
  ];

  return (
    <div className="spotlight" ref={rootRef}>
      <div className="toolbar">
        <button
          className="grip"
          title="拖动"
          onMouseDown={(e) => {
            e.preventDefault();
            getCurrentWindow().startDragging().catch(() => {});
          }}
        >
          <DragHandle />
        </button>

        <button className="brand" title="Glean 设置" onClick={() => api.openSettings().catch(() => {})}>
          <Logo />
        </button>

        <span className="sep" />

        {TOOL_ACTIONS.filter((a) => (config?.actions ?? DEFAULT_ACTIONS).includes(a.kind)).map(
          (a) => (
            <button
              key={a.kind}
              className={`item${a.active?.() ? ' active' : ''}`}
              onClick={a.run}
            >
              <a.Icon />
              <span>{a.label()}</span>
            </button>
          ),
        )}

        <span className="sep" />

        <button className="item icon-only" title="关闭" onClick={() => api.hidePanel().catch(() => {})}>
          <Close />
        </button>
      </div>

      {toast && <div className="toast">{toast}</div>}

      {attuneOpen && (
        <div className="results attune-picker">
          <div className="quote">收藏到 Attune —— 选个文档</div>
          <div className="attune-list">
            {attuneDocs.map((f) => (
              <button key={f.name} className="attune-folder" onClick={() => collect(f.name)}>
                {f.def && <span className="badge">默认</span>}
                <span className="folder-name">{f.name}</span>
              </button>
            ))}
          </div>
          <div className="attune-new">
            <input
              value={attuneNew}
              placeholder="新建文档名，回车收藏"
              onChange={(e) => setAttuneNew(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && attuneNew.trim()) collect(attuneNew.trim());
              }}
            />
            <button disabled={!attuneNew.trim()} onClick={() => collect(attuneNew.trim())}>
              收藏
            </button>
          </div>
        </div>
      )}

      {action && (
        <div className="results">
          <div className="quote" title={selection}>
            {selection}
          </div>
          {models.length === 0 && (
            <div className="pending">
              <Spinner /> 正在连接模型…
            </div>
          )}
          {models.map((m) => {
            const r = results[m.id];
            const open = expanded.has(m.id);
            return (
              <section key={m.id} className={`model${open ? ' open' : ''}`}>
                {/* div 而不是 button：里面还要嵌重试按钮，button 不允许嵌套 */}
                <div className="model-head" onClick={() => toggle(m.id)}>
                  <span className="chevron">
                    <Chevron open={open} />
                  </span>
                  <span className="model-name">{m.name}</span>
                  {m.primary && <span className="badge">主</span>}
                  {r === undefined && !open && <span className="badge lazy">点击发送</span>}
                  {r?.status === 'streaming' && <Spinner size={12} />}
                  {r?.status === 'error' && <span className="badge err">失败</span>}
                  {m.id !== '__error__' && (
                    <button
                      className="retry"
                      title={
                        // 内置翻译没有「换个译法」，就是重新请求一次
                        m.builtin
                          ? '重新请求'
                          : action === 'translate'
                            ? '重新翻译：换个译法再抽一次'
                            : '重新生成'
                      }
                      onClick={(e) => {
                        e.stopPropagation();
                        requestModel(m.id, true);
                      }}
                    >
                      <Refresh />
                      {action === 'translate' && !m.builtin ? '重译' : '重试'}
                    </button>
                  )}
                </div>
                {open && (
                  <div className={`model-body${r?.status === 'error' ? ' err' : ''}`}>
                    {r?.text || (r?.status === 'error' ? '' : '…')}
                  </div>
                )}
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
}
