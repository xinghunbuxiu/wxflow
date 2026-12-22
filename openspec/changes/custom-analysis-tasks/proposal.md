## Why

现有 AI 设置只有三个写死的分析类型，用户无法按自己的业务定义“分析谁、判断什么、产出什么”。外部 AI 虽然能通过 MCP 读取配置，但缺少一次性、可校验的工作计划，容易把分析范围、任务产出和发送职责混在一起。

## What Changes

- 支持用户新增、编辑、启用和停用自定义分析任务。
- 每项任务明确适用对象、分析目标、消息时间范围、允许产出、运行时间和执行方式。
- 新增 MCP 工作计划接口，一次返回启用任务、当前跟踪对象、运行标识和机器可读的执行约束。
- AI 提交画像、跟进任务和互动策略时携带任务及运行上下文，服务端校验对象范围和允许产出。
- 将话术规则保留为消息草稿的附属约束，不再作为分析能力或业务任务展示。
- 互动消息由 AI 创建为执行任务；报告整体确认后进入本地执行队列，AI 不直接操作微信。

## Capabilities

### New Capabilities

- `custom-analysis-tasks`: 用户自定义分析任务，以及外部 AI 通过 MCP 获取并执行受约束工作计划的完整行为。

### Modified Capabilities

无。

## Impact

- `crates/wxflow-core/src/analysis_config.rs`：扩展任务设置、验证和持久化模型。
- `crates/wxflow-mcp/src/lib.rs`：新增工作计划接口，并为分析产出增加任务范围校验。
- `src/App.tsx`、`src/modern.css`：将当前固定任务设置改为面向用户的任务管理界面。
- 本地配置文件 `analysis-tasks.json`：需要兼容现有固定任务 ID 和话术规则。
- 不改变 macOS 微信数据库密钥捕获流程，也不在本变更中启用尚未完成的 Windows 微信发送 transport。
