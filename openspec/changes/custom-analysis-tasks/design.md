## Context

wxflow 自身不运行模型，外部 AI 通过本机 MCP 获取聊天上下文并写回分析结果。当前 `analysis_config` 只保存三个固定任务的启用状态；MCP 虽能返回跟踪对象和文字约束，但没有把“哪项任务、哪些对象、允许什么产出”组成可校验的工作计划。

本变更跨越本地设置、MCP 工具和桌面设置界面。设计必须保持用户侧简单，同时避免把 AI 生成消息和微信发送混为同一个动作。

## Goals / Non-Goals

**Goals:**

- 让用户通过表单定义分析任务，而不是编写 Prompt。
- 让外部 AI 一次获得任务、跟踪对象和执行约束。
- 在服务端校验任务适用对象、允许产出和消息证据。
- 让互动消息在报告整体确认后进入本地执行队列。
- 兼容现有三个固定任务和既有话术规则设置。

**Non-Goals:**

- 不在 wxflow 内嵌模型或模型供应商配置。
- 不让外部 AI 直接操作微信 UI 或直接标记消息已发送。
- 不在本变更中实现 Windows 微信 UI transport。
- 不修改 macOS 数据库密钥捕获、重签名或登录流程。
- 不增加逐客户、逐洞察的额外审核页面。

## Decisions

### 1. 将固定任务迁移为用户拥有的任务定义

`AnalysisTaskSettings` 新增 `tasks`，每项任务包含：

- `id`、`name`、`instruction`、`enabled`
- `targetKind`: `direct` 或 `group`
- `analysisWindow`: `since_last_run`、`last_24_hours` 或 `last_7_days`
- `outputs`: `customer_profile`、`conversation_summary`、`followup_task`、`engagement_plan`、`group_insight` 的合法子集
- `scheduleMode`: `manual` 或 `daily`
- `preferredLocalTime`: 每日任务的本地时间

首次读取旧配置时，根据 `enabledTaskIds` 生成三个默认任务。话术规则继续独立保存，只在任务允许 `engagement_plan` 时应用于消息草稿。

采用结构化字段而不是自由 Prompt，是为了让界面可理解、MCP 可校验、后续可以稳定迁移。

### 2. 新增 `get_analysis_work_plan` 作为外部 AI 的入口

该工具按账号返回启用任务及其匹配的已跟踪对象。每个工作项包含任务定义、目标 ID、目标类型、建议时间范围、允许产出和执行契约。

工作计划只返回 `tracked_conversation.enabled=1` 的对象。旧的列表工具可以继续用于普通查看，但分析上下文和写入工具必须按工作计划的规则进行服务端校验，不能只依赖文字提示。

### 3. 复用现有 `analysis_run` 作为任务执行凭证

AI 为每个任务和目标调用 `start_customer_analysis_run`。`analysis_type` 使用自定义任务 ID；服务端检查任务已启用、目标仍被跟踪且目标类型匹配。返回的 `analysis_run_id` 作为后续写入的执行上下文。

画像、群聊洞察、跟进任务和互动策略写入必须携带 `analysis_run_id`。服务端据此确认该任务允许对应产出，并验证引用消息属于同一目标。这样无需增加另一套运行表或签名令牌。

### 4. 报告是唯一人工确认点，发送由本地执行器拥有

AI 完成所有工作项后保存一份日报草稿。报告包含本次运行产生的画像、群聊洞察和互动策略。用户整体确认后，策略项进入 `queued`；AI 没有报告发布、策略批准或发送权限。

`executionMode` 在首版固定为 `after_report_approval`，不向用户暴露“完全无人审核发送”。这保留自动执行体验，同时避免 AI 自己批准自己的输出。

### 5. 设置界面以任务卡片为主

设置页显示任务名称、分析对象、分析内容、结果动作、运行时间和启用状态。新增/编辑使用普通表单；“话术要求”只在勾选“生成发送任务”后出现。底层工具名和 Prompt 不直接展示给用户。

## Risks / Trade-offs

- [旧 MCP 客户端未传 `analysis_run_id`] → 保留只读工具兼容；对分析写入返回明确升级错误，并在文档中给出新调用顺序。
- [自定义说明过于宽泛] → 限制长度，并始终叠加系统证据规则和允许产出校验。
- [任务配置损坏导致运行异常] → 读取失败时显式报错并停止生成工作计划，不静默恢复为全启用默认值。
- [用户取消跟踪后 AI 仍持有旧工作计划] → 每次读取上下文和提交结果时重新检查当前跟踪状态。
- [整体确认后出现大量发送任务] → 继续使用策略已有的每小时、每日上限和免打扰时间；发送器按队列执行。

## Migration Plan

1. 扩展配置结构和兼容反序列化逻辑，加载旧配置时生成等价默认任务。
2. 更新设置命令和 UI，使保存后写入新结构。
3. 增加 MCP 工作计划及任务运行校验。
4. 为分析写入补充 `analysis_run_id` 与允许产出校验。
5. 更新 MCP 文档和纯 SQLite/单元测试。

回滚时可保留旧字段读取逻辑；新任务字段无法被旧版本理解，因此回滚前需要备份或移除新版 `analysis-tasks.json`。

## Open Questions

- 首版只提供“手动”和“每日”调度；每周或事件触发任务留待后续需求明确后增加。
- Windows 自动发送仍依赖后续独立的 selector 校准和 transport 变更。
