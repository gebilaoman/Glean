# 内置提供商按引用、不复制：设计

> 2026-12-20 定稿。实现见 `crates/core/src/providers.rs`、`crates/core/src/config.rs`
> 和 `gui/src/settings/Settings.tsx`。

## 问题

以前的流程：用户选一个内置提供商，应用把它的地址复制进配置文件。之后配置里的地址和
内置定义断了联系。应用更新了内置地址，老用户的配置不会跟着变。

v0.1.12 就漏在这里：新版本加了智谱的套餐提供商，也改对了 cc-switch 的导入换算，
但已经导入的卡片还指着旧地址。用户更新应用后照样报 1113，而且只看到原始报错。

## 原则

- 内置提供商：地址归应用所有。用户只提供 key、模型和思考档位。
- 自定义服务商：地址归用户，由用户自己填。

## 设计

### 提供商表

表只有一份，在 `crates/core/src/providers.rs`。前端通过 `list_providers` 命令读取。
cc-switch 的导入也查这张表。前端不再保存副本。

### 配置

`ModelConfig` 多一个字段 `provider`：

- 有值：内置提供商的 id。`endpoint` 留空。
- 为空：自定义服务商。地址在 `endpoint` 里。

`ModelConfig::endpoint()` 返回实际使用的地址：内置的查表，自定义的读配置。
`stream_chat` 和 `fetch_models` 都用它。

### 老配置

`AppConfig::classify_models` 每次启动都跑，不用版本号：

| 模型卡的情况 | 处理 |
| --- | --- |
| 没有 `provider`，地址和某个内置提供商一样 | 归到它名下，清掉地址 |
| 没有 `provider`，地址不是任何内置提供商的 | 算自定义，地址不动 |
| `provider` 认得，但配置里留着地址 | 清掉地址 |
| `provider` 认不得 | 降级成自定义 |

结果是幂等的。用户的实际使用地址不变。

### 设置页

| 卡片类型 | 显示的内容 |
| --- | --- |
| 内置提供商 | 提供商、API Key、模型、思考 |
| 自定义 | 提供商、API Key、地址、模型、思考 |

换成内置提供商时，应用填好默认模型和思考档位，并按新提供商拉模型清单。
换成「自定义」时，应用清掉默认模型，显示空的地址框。

### 错误提示

认得出的错误在原文后面加一行提示：

| 情况 | 提示 |
| --- | --- |
| 智谱标准提供商报 1113 | 余额可能用完了。如果 key 是 GLM Coding Plan 的，换成套餐提供商 |
| 401 或 403 | 检查 API Key |
| 404 | 模型名可能不对，重新选模型 |

## 做不到的事

应用分不出一把 key 是套餐的还是标准的。所以老用户的智谱卡片会被归到标准的 `zhipu`，
行为和升级前一样。套餐 key 仍然要用户换成「智谱 GLM（Coding 套餐）」，
新的错误提示会告诉他这样做。

## 测试

- 单元测试：提供商表、地址解析、老配置归类、错误提示、cc-switch 的换算。
- 命令注册：测试把 `api.ts` 调用的命令和 `lib.rs` 的注册清单逐个比对。
- 界面：无头 Chrome 加载真实的前端产物。模拟后端的提供商表直接从 Rust 源码解析。
- 真实配置试跑：`GLEAN_DRY_RUN_CONFIG=<配置副本> cargo test -p glean-core --lib -- --ignored dry_run --nocapture`。
- 真实接口：`GLEAN_LIVE_ZHIPU_KEY=<套餐 key> cargo test -p glean-core --lib -- --ignored live_builtin --nocapture`。
