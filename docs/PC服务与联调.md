# QuantitativeTrade Windows 服务与联调

## 在 PC 上试跑

在仓库根目录打开 PowerShell。已有服务运行时，直接打开 `apps\target\debug\QuantitativeTradeAdmin.exe`。首次从源码启动时，使用 Windows Rust MSVC 工具链执行以下命令。

~~~powershell
cargo build -p hc-server
cargo run --manifest-path apps/Cargo.toml -p hc-admin
~~~

1. 在「服务管理」检查端口和状态。状态为「已停止」时点「启动」，等待「运行中」。开发版管理端从仓库根目录查找 `target\debug\QuantitativeTradeServer.exe`。发布版将两个 exe 和 `data` 放在同一目录。
2. 打开「量化研究」，查看快照日期与覆盖数量。已有快照可直接筛选。新库点击「同步并开启自动补数」，首次全量拉取可能需要约一小时。也可直接输入单个代码测试回测，服务会按需取数。
3. 选择「ETF」和「成交额」，点「筛选前 10 只」。默认排除名称含 ST 或退、当日成交额为零、历史不足 60 个交易日的标的。点击结果行，右侧应显示对应代码。切换条件后重新点筛选，结果标题标明上次查询的条件与日期。
4. 输入 `sh510300`，选择「双均线」并点「运行回测」。核对报告的代码、模板、数据日期、区间、收益、买入持有收益、最大回撤、夏普比率、期末权益和交易情况。切换 MACD、通道突破或 RSI 均值回归后重新运行即可比较。报告使用实际回测时的标的和模板。

## 数据口径

| 项目 | 当前实现 |
| --- | --- |
| 市场 | 沪深 A 股及 ETF，代码用小写 sh 或 sz 加 6 位数字。港股、国内期货属后续扩展。 |
| 来源 | 新浪标的列表、历史日线、分钟线和后复权因子，腾讯搜索和行情快照。现有适配器通过公开网页接口读取，服务运行无需购买行情密钥。第三方接口的延迟、可用性及授权以提供方为准。 |
| 分钟线 | 沪深 A 股及 ETF 支持 1、5、15、30、60 分钟。按北京时间的收盘时刻过滤未完成的 K 线。详情打开时每 60 秒请求一次。服务按标的、周期和自然分钟复用缓存，SQLite 按收盘时间去重并累计，每次图表和提醒使用最近最多 1,023 根。 |
| 时间 | 回测与筛选使用日线。新浪单次请求最多 1,023 根，实际历史长度随标的和本地积累变化。北京时间 15:30 起允许纳入当日线，交易日由上证指数日线判断。报价接口返回查询时的快照，未提供逐笔序列或固定秒级延时保证。 |
| 精度 | 原始开高低收以整数存储，1 单位为 0.001 元。接口价格单位为元，成交量为股或份，成交额和市值为元。上游报价的有效位数决定实际精度。 |
| 复权 | 保存原始日线与因子，按需计算复权序列。复权图以最新价格为基准。回测按真实价格结合滑点成交。 |
| 百分比 | 筛选 `change`、`return20` 和行情 `change_pct` 的 1.25 表示 1.25%。回测 `total_return` 的 0.0125 表示 1.25%，`max_drawdown` 用正数幅度表示。 |
| 存储 | 本机 SQLite，WAL 模式。默认库为 `data/hcapp.sqlite`，保存历史、因子、标的、选股快照、自选、策略版本、AI 任务与同步元数据。备份运行中的数据库可用 SQLite 在线备份接口。 |

首次手动同步会持久开启补数。服务启动及此后每 30 分钟检查一次，跳过 15:30 至 16:00 的结算缓冲期。交易日数据已发布时跳过重复自动同步。同步期间可查询上一份已发布快照，完成后重新筛选。中断后可重新发起同步，已有历史可复用。研究页在同步期间约每两秒读取进度，其他时间可点击「刷新状态」。

## 服务配置

默认基址为 `http://127.0.0.1:8787/api/v1`。所有接口（含健康检查）需携带 `Authorization: Bearer <令牌>`。带 JSON 请求体时使用 `Content-Type: application/json` 和 UTF-8 编码。服务仅监听回环地址。

- `HC_DATA` 指定数据目录。默认首次启动生成 `data/config.json` 和 `data/token.txt`。管理端拉起服务时将输出收集到 `data/logs/server.log`。
- `config.json` 提供 `port`、`ai.base_url`、`ai.model`、`ai.key`。服务端优先使用非空环境变量 `HC_BIND`、`HC_TOKEN`、`HC_AI_BASE_URL`、`HC_AI_MODEL`、`HC_AI_KEY`。用管理端联调时，保持监听地址为 127.0.0.1、端口与配置文件一致。保存配置后重启服务生效。
- AI 可按需接入本地 OpenAI 兼容模型。以 Ollama 为例，填入 `http://127.0.0.1:11434/v1` 和本机已安装的模型名，测试连接后保存并重启。模板回测可独立使用。PC 窗口提供模型配置和连接测试，生成草稿用下方接口。

客户端首次连接成功后，将最近一次使用的地址和令牌一起存入本机安全存储。iOS 使用钥匙串，Android 使用 Keystore 保护密钥，Windows 使用凭据管理器保护密钥。重启时自动验证。服务暂时不可用时可留空令牌重连。服务返回 401 后输入新令牌。

### AI 协议和模型

在「服务管理」填写服务商提供的基址（通常以 `/v1` 结尾）。先选择协议并设置密钥，再点击「获取模型」选择完整 ID。点击「测试 AI 连接」会向模型发送一次简短请求，费用取决于服务商。保存配置后重启服务。

| 界面 | 配置项 ai.protocol | 请求路径（相对基址） |
| --- | --- | --- |
| Chat Completions | chat_completions | /chat/completions |
| OpenAI Responses | responses（默认） | /responses |
| Anthropic Messages | anthropic | /messages |

Anthropic 官方基址为 `https://api.anthropic.com/v1`，模型列表和推理都使用 `x-api-key` 和 `anthropic-version: 2023-06-01`。兼容网关请填写其提供的版本基址。

管理端将所选协议明确写入配置。省略协议的旧配置使用 Responses，使用 Chat Completions 的部署请显式选择并保存。重启后可在「生效协议」或健康检查的 protocol 字段核对。

「获取模型」读取 /models。网关返回分组权限错误时，先核对完整模型 ID（包括大小写、连字符）和所选协议，再检查令牌分组。模型目录可见性与实际推理权限可能不同。

## PowerShell 联调

从仓库根目录执行。示例使用配置文件端口，查询现有快照后独立回测沪深 300 ETF。预期有快照时返回最多 10 行，并能在报告中看到区间、交易数和收益。脚本仅在内存中构建授权头。

~~~powershell
$hcDir = if ($env:HC_DATA) { $env:HC_DATA } else { 'data' }
$hcConfig = Get-Content -Raw -Encoding utf8 (Join-Path $hcDir 'config.json') | ConvertFrom-Json
$hcPort = if ($hcConfig.port) { $hcConfig.port } else { 8787 }
$hcBase = "http://127.0.0.1:$hcPort/api/v1"
$hcToken = if ($env:HC_TOKEN) { $env:HC_TOKEN } else { (Get-Content -Raw (Join-Path $hcDir 'token.txt')).Trim() }
$hcAuth = @{ Authorization = "Bearer $hcToken" }
Invoke-RestMethod "$hcBase/health" -Headers $hcAuth | Format-List
Invoke-RestMethod "$hcBase/screener/status" -Headers $hcAuth | Select-Object running, as_of, rows, symbols, failed | Format-List
$hcResults = Invoke-RestMethod "$hcBase/screener/query" -Headers $hcAuth -Method Post -ContentType application/json -Body '{"kind":"etf","sort":"amount","limit":10}'
$hcResults.rows | Select-Object symbol, name, price, change, amount | Format-Table
$hcTemplates = Invoke-RestMethod "$hcBase/templates?symbol=sh510300" -Headers $hcAuth
$hcRequest = @{spec = $hcTemplates[0].spec; initial_cash = 100000} | ConvertTo-Json -Depth 50 -Compress
$hcReport = Invoke-RestMethod "$hcBase/backtests" -Headers $hcAuth -Method Post -ContentType application/json -Body ([Text.Encoding]::UTF8.GetBytes($hcRequest))
$hcReport | Select-Object as_of, stale, rules | Format-List
$hcReport.metrics | Format-List
~~~

## API v1

以下路径均相对于基址。日期采用 `YYYY-MM-DD`，时间戳为 Unix 秒。

| 方法与路径 | 参数与返回 |
| --- | --- |
| GET /health | 返回 `service`、`version`、`model`，模型可为空。 |
| GET /instruments?q=510300 | 代码或名称 1 至 20 字，返回含 symbol、name 的数组。 |
| GET /quotes?symbols=sh510300,sz000001 | 最多 200 个代码。返回含 date、price、prev_close、change_pct、open、high、low、volume、amount、turnover、pe、pb、market_cap 的报价数组，部分指标可为空。 |
| GET /charts/sh510300?adjusted=true | 默认日线、不复权。返回 stale 和按日期升序对齐的 dates、open、high、low、close、volume 数组。 |
| GET /charts/sh510300?minutes=5&adjusted=true | 分钟线额外返回 times，格式为 HH:MM:SS，与 dates 逐项对应。 |
| GET /alerts | 返回 monitors 和最早的 50 条未读 alerts。last_bar 为最后检查的 K 线收盘时间，error 为最近一次失败原因。 |
| GET /reviews | 返回最近发布的收盘快照 snapshot 和最近 30 次报告任务 history。没有快照时 snapshot 为空。 |
| POST /reviews | 提交 `{"date":"2026-12-28"}`，使用页面当前快照日期。返回 202 和任务信息。同日已有任务运行或快照日期变化时返回 409。 |
| GET /reviews/1 | 按编号读取任务 info、原始 snapshot、报告 report 和错误 error。info.status 取 running、done 或 failed。 |
| POST /alerts | 提交 `{"strategy_id":1,"version":1,"minutes":5}` 开启或切换周期。minutes 为 0 时关闭。仅接受最新策略版本。 |
| POST /alerts/42/ack | 将编号 42 的信号移出未读队列。返回更新后的 monitors 和 alerts。 |
| GET /watchlist | 返回自选代码数组。 |
| PUT /watchlist | 用 JSON 数组整体替换自选，如 `["sh510300"]`，最多 200 个代码，返回保存结果。 |
| POST /screener/sync | 空请求体。202 返回同步状态，409 表示已有同步。首次调用会开启自动补数。 |
| GET /screener/status | running、phase、done、total、failed、last_error、errors、as_of、rows、symbols、last_success。阶段按 universe、quotes、history 推进。as_of 是快照日，rows 是该日记录数，symbols 是标的总数。 |
| POST /screener/query | 返回 as_of、total、rows。total 为截断前数量。支持下文的范围、排序和过滤选项。 |
| POST /screener/drafts | 提交 request（1 至 2,000 字）和可选 current（当前筛选条件）。202 返回任务，使用管理端配置的模型和收盘指标分布。 |
| GET /screener/drafts/{id} | 查看 status、as_of、model、plan、error、saved。plan 包含名称、分析、风险、当日命中数 matches 和可传给筛选接口的 screen。 |
| POST /screener/drafts/{id} | 提交 {"saved":true} 保存已完成的选股策略，false 取消保存。 |
| GET /screener/drafts | 列出已保存的选股策略。在「选股 → AI 选股」查看策略，点「按最新数据筛选」复用条件。 |
| GET /screener/sentiment | 同花顺昨日涨停表现（883900）分时行情。涨跌幅、盘中变化和回撤分别相对昨收、09:30 点位和分时高点计算。选股 AI 仅使用与收盘快照同日的数据。 |
| sentiment.last_reversal | 当日最近反转。连续两分钟各自与 5 分钟前比较，同向跨出弱势区（默认低于 45）或强势区（默认不低于 65），分数变化至少 15 分且同向涨跌至少 0.30%。按首次确认时间展示，午休和缺失分钟切断连续性。 |
| GET、POST /screener/sentiment/rules | 读取当前情绪系数和分档。提交 current、next 应用修改，参数冲突返回 409。 |
| POST /screener/sentiment/edits | 提交 request 生成情绪参数修改建议。用 GET /screener/sentiment/edits/{id} 读取 proposal 或 error。 |
| GET /screener/auction | 北京时间当日自选竞价排名。服务端在 09:25 至 09:30 前采集开盘价和成交额。仅保留开盘涨跌幅大于 -3% 且小于 5% 的标的。强度为竞价成交额占最近一次此前收盘快照成交额的百分比，同分按竞价成交额降序。缺少竞价或基准数据时跳过，页面显示缺数据数量。 |
| GET /templates?symbol=sh510300 | 返回模板数组，每项包括可读规则 rules 和完整策略 spec。 |
| GET /strategies | 返回已保存策略列表。 |
| DELETE /strategies/{id} | 从列表移除策略并停止分钟提醒，保留历史信号与复盘。成功返回策略 ID，已删除或不存在返回 404。 |
| POST /strategies | 提交 `{spec}` 新建，提交 `{id,spec}` 增加版本。返回 id、version、created_at、spec。 |
| POST /backtests | 提交完整 spec，可选 start、initial_cash。返回 as_of、stale、rules、metrics、trades、skipped、equity。 |
| POST /ai/drafts | 提交 symbol、request（1 至 2,000 字）和可选 current（完整策略）。202 返回任务，记录 id。 |
| GET /ai/drafts/{id} | 查看 status（running、done、failed）、model、spec、rules、error。完成后可将 spec 传给回测接口。 |

### 筛选参数

~~~json
{
  "kind": "stock",
  "ranges": [{"metric": "change", "min": -2, "max": 3}, {"metric": "amount", "min": 100000000}],
  "sort": "return20",
  "ascending": false,
  "limit": 10,
  "include_risky": false,
  "include_halted": false,
  "min_days": 60
}
~~~

范围可选 all、stock、etf。条件同时满足，边界包含在内，缺少指标的记录无法通过该条件。默认全部市场、无范围条件、按成交额降序、最多 100 行。排序和条件支持 `change`、`amount`、`turnover`、`pe`、`pb`、`market_cap`、`ma20_gap`、`ma60_gap`、`return20`、`return60`、`rsi14`、`volatility20`、`drawdown`。

### 回测与排错

- 默认初始资金 100,000 元，佣金万分之 2.5、最低 5 元，滑点 0.1%。股票卖出按日期计印花税，ETF 免印花税。按收盘信号在下个交易日开盘模拟，未成交原因见 skipped。当前结果仅用于研究。
- 行情更新失败且有缓存时，图表和回测会返回 `stale=true`。结合最后一根 K 线的日期和时间判断覆盖范围。缺少缓存且上游失败时可能返回 502。

- 401 时核对令牌，404 时核对快照或对象 ID，422 时检查代码、JSON 字段及策略，503 时检查 AI 配置。业务错误通常返回 `{"error":"说明"}`，客户端应兼容空响应或文本错误。

个股详情每次打开都请求最新报价，交易时段约每 3 秒刷新并显示行情源时间。客户端将当日开盘、最高、最低、最新价和累计成交量合成当日日 K，盘中随报价更新。策略和复盘仍使用已完成的数据。

## 秒级快照与批量研究

服务端约每 3 秒采集自选、监控和到价预警标的，在独立 SQLite 缓冲后按交易日归档为 Parquet。管理后台查看采集状态，个股详情下方查看分时回放。DuckDB 安装、归档恢复、字段和批量 SQL 见[秒级行情列存与批量分析](秒级行情列存与批量分析.md)。

## 分钟买卖点提醒

进入「策略 → 我的策略」，打开已保存的策略，在「分钟买卖点提醒」选择周期。每个策略同时监控一个周期，保存新版后需重新开启。指标窗口和偏移按 K 线根数计算，例如 5 分钟周期的 MA20 使用最近 20 根 5 分钟线。选股、回测仍按日线计算。

服务按北京时间工作日 09:30–11:30、13:00–15:00 分段计算应收盘的 K 线，上午和下午分别延长 10 和 15 分钟等待尾盘数据。1 分钟首根在 09:31，5 分钟首根在 09:35。服务在整分后约 1 秒检查，行情落后时前 11 秒每 2 秒重试，其后每 5 秒重试。休市、停牌和行情延迟都可能出现等待提示。「确认用时」为最新一根到期 K 线收盘至服务完成判断的秒数，包含等待上游数据的时间。

服务按复权序列独立判断买入、卖出条件，仅在条件从假变为真时提醒，显示原始收盘价。开启前的信号会跳过。行情更新失败时暂停判断，恢复后从上次进度补查最近窗口内的信号。长时间离线可能超出窗口。提醒独立于实际持仓、成交、止盈止损和可卖数量。

PC 客户端通过带访问令牌的 WebSocket 连接 /api/v1/alerts/ws，连接时及状态变化时推送最新提醒，每 15 秒补发快照。反向代理需转发 WebSocket 升级请求。断线后每 3 秒轮询并尝试重连。顶部显示最早一条，点「已读」后显示下一条。关闭客户端期间，运行中的服务继续保存提醒。

「盘中价格预警」对每个已保存策略单独设置一个上限或下限。服务在交易时段约每 3 秒批量查询腾讯报价，使用设置后、时间戳在最近 15 秒内的最新价。价格达到条件后提醒一次并关闭，短暂穿越可能发生在两次采样之间。更新或删除策略会关闭对应预警。价格预警独立于分钟策略，复盘仅统计策略买卖信号。

POST /api/v1/alerts/price 接收 strategy_id、version、above 和 target。above 为 true 时检查大于等于目标价，false 时检查小于等于目标价，target 为 null 时关闭。提醒中 minutes 为 0，side 为 above 或 below。

## AI 收盘复盘

在 PC 客户端底栏打开「复盘」，确认快照日期。需要更新时先在「选股」完成同步，再回到复盘点「最新」。A 股与 ETF 分开统计有成交额的样本，金额以亿元估算。自选按当日涨跌排序，缺失或无成交的代码单独列出。查看时展示当前自选在该快照日的表现。

点「生成 AI 复盘」将市场统计、自选快照和信号摘要发给管理端配置的模型。生成期间可以切换页面。报告包含市场结构、自选解读、信号回看、风险和次日观察。重新生成会另存一份，点「历史」可读取当时的输入和分析。模型调用失败时仍可查看原始数据。

分钟信号按北京时间匹配快照交易日，买卖分别计数，展示最近 30 条。触发至收盘涨跌按（收盘价 ÷ 触发价 − 1）× 100% 计算，卖点也沿用价格方向。实际持仓、成交和费用未纳入计算。已读操作会保留信号供复盘，升级前已删除的信号无法追溯。

## 回归检查

~~~powershell
cargo test --workspace
cargo test --manifest-path apps/Cargo.toml -p hc-admin
cargo test --manifest-path apps/Cargo.toml -p hc-mobile
cargo test -p hc-server --test sync the_real_market_is_listed -- --ignored
~~~

前三条覆盖量化核心、服务和 PC 窗口。最后一条访问真实行情源，验证市场列表与指数交易日。PC 联调阶段以本机服务为准，移动端开发留到服务契约稳定后。
