//! User-owned configuration for external-AI analysis tasks.
//!
//! wxflow stores the scope and rules, but it does not run a model itself. Both
//! the desktop UI and the local MCP server read this module so they cannot
//! disagree about what should be analysed or how generated drafts are written.

use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub const SETTINGS_FILE_NAME: &str = "analysis-tasks.json";
const LEGACY_SETTINGS_FILE_NAMES: [&str; 2] = ["analysis-skills.json", "ai-settings.json"];
pub const MAX_CUSTOM_RULES: usize = 20;
pub const MAX_ANALYSIS_TASKS: usize = 20;
pub const MAX_RULE_PROMPT_CHARS: usize = 12_000;
pub const ANALYSIS_TASK_IDS: [&str; 3] =
    ["customer_profile", "customer_followup", "group_tracking"];

const HUMANIZER_ZH_PROMPT: &str = r#"目标：让文字像真实的人写出来一样自然，同时保留事实、确定程度和说话人的声音。

- 保留名字、数字、日期、条件、否定、承诺范围和信息来源，不新增事实。
- 清理空泛铺垫、三段式套话、夸张承诺和“赋能、抓手、闭环、底层逻辑”等模板词。
- 微信话术使用自然短句，一次只推进一件事；不写公告，不用 Markdown 列表，不强行总结。
- 信息不足时保持克制，先确认，不把推断写成客户原话。
- 只输出最终可审核文本，不附带评分或修改说明。"#;

const WECHAT_CONCISE_PROMPT: &str = r#"- 每条消息控制在 2-4 句，先回应对方关心的点，再给一个清晰下一步。
- 少客套、少感叹号、少表情；不用标题、编号或邮件腔。
- 保持原意与承诺范围，不添加未经确认的信息。"#;

const CONSULTATIVE_SALES_PROMPT: &str = r#"- 先理解使用场景、当前做法、预算、时间表和决策人，再建议匹配方案。
- 一次只问 1-2 个关键问题，不审问客户。
- 对价格、功能边界和交付时间不做未经确认的承诺。
- 对方意向明确时给具体下一步；暂时没意向时保留低压力选项。"#;

const RELATIONSHIP_CARE_PROMPT: &str = r#"- 只使用历史沟通中真实出现的业务、时间点或偏好。
- 每次联系都要有具体理由或实际价值，不群发模板，不硬推销。
- 对方冷淡或未回复时不连续追问。"#;

const COMPLIANCE_GUARD_PROMPT: &str = r#"- 不承诺未确认的价格、折扣、上线时间、功能效果或收益。
- 不制造焦虑，不冒充他人，不索要密码和验证码。
- 避免“保证、一定、百分百”等绝对化说法。
- 不捏造聊天记录中不存在的事实；信息不足时先问清楚。"#;

fn default_enabled_rule_ids() -> Vec<String> {
    vec!["humanizer-zh".to_owned(), "consultative-sales".to_owned()]
}

fn default_enabled_task_ids() -> Vec<String> {
    ANALYSIS_TASK_IDS
        .iter()
        .map(|id| (*id).to_owned())
        .collect()
}

fn default_analysis_window() -> String {
    "since_last_run".to_owned()
}

fn default_preferred_run_time() -> String {
    "09:00".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UserAnalysisTask {
    pub id: String,
    pub name: String,
    pub instruction: String,
    pub enabled: bool,
    pub target_kind: String,
    pub analysis_window: String,
    pub outputs: Vec<String>,
    pub schedule_mode: String,
    pub preferred_local_time: Option<String>,
}

pub fn default_analysis_tasks() -> Vec<UserAnalysisTask> {
    vec![
        UserAnalysisTask {
            id: "customer_profile".to_owned(),
            name: "客户画像诊断".to_owned(),
            instruction: "从已跟踪单聊中整理需求、预算、异议和承诺，只保留有消息证据的结论。"
                .to_owned(),
            enabled: true,
            target_kind: "direct".to_owned(),
            analysis_window: default_analysis_window(),
            outputs: vec![
                "customer_profile".to_owned(),
                "conversation_summary".to_owned(),
            ],
            schedule_mode: "daily".to_owned(),
            preferred_local_time: Some(default_preferred_run_time()),
        },
        UserAnalysisTask {
            id: "customer_followup".to_owned(),
            name: "客户跟进".to_owned(),
            instruction: "结合新消息、已有画像和未完成事项判断下一步，避免重复安排。".to_owned(),
            enabled: true,
            target_kind: "direct".to_owned(),
            analysis_window: default_analysis_window(),
            outputs: vec!["followup_task".to_owned(), "engagement_plan".to_owned()],
            schedule_mode: "daily".to_owned(),
            preferred_local_time: Some(default_preferred_run_time()),
        },
        UserAnalysisTask {
            id: "group_tracking".to_owned(),
            name: "群聊动态".to_owned(),
            instruction: "整理活跃成员、近期话题、未回复问题和机会，不生成个人画像。".to_owned(),
            enabled: true,
            target_kind: "group".to_owned(),
            analysis_window: default_analysis_window(),
            outputs: vec![
                "group_insight".to_owned(),
                "conversation_summary".to_owned(),
            ],
            schedule_mode: "daily".to_owned(),
            preferred_local_time: Some(default_preferred_run_time()),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomWritingRule {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AnalysisTaskSettings {
    #[serde(default)]
    pub tasks: Vec<UserAnalysisTask>,
    /// Legacy compatibility fields. New clients use `tasks`.
    #[serde(default)]
    pub enabled_task_ids: Vec<String>,
    #[serde(default = "default_analysis_window")]
    pub analysis_window: String,
    #[serde(default = "default_preferred_run_time")]
    pub preferred_run_time: String,
    #[serde(alias = "enabledSkillIds")]
    pub enabled_rule_ids: Vec<String>,
    #[serde(alias = "customSkills")]
    pub custom_rules: Vec<CustomWritingRule>,
}

impl Default for AnalysisTaskSettings {
    fn default() -> Self {
        Self {
            tasks: default_analysis_tasks(),
            enabled_task_ids: default_enabled_task_ids(),
            analysis_window: default_analysis_window(),
            preferred_run_time: default_preferred_run_time(),
            enabled_rule_ids: default_enabled_rule_ids(),
            custom_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisTaskDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub applies_to: &'static str,
    pub result: &'static str,
    pub required_tools: &'static [&'static str],
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WritingRuleDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub source: Option<String>,
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisTaskSettingsPayload {
    pub tasks: Vec<UserAnalysisTask>,
    pub enabled_task_ids: Vec<String>,
    pub analysis_window: String,
    pub preferred_run_time: String,
    pub enabled_rule_ids: Vec<String>,
    pub custom_rules: Vec<CustomWritingRule>,
    pub analysis_tasks: Vec<AnalysisTaskDefinition>,
    pub writing_rules: Vec<WritingRuleDefinition>,
}

pub fn analysis_tasks() -> Vec<AnalysisTaskDefinition> {
    vec![
        AnalysisTaskDefinition {
            id: "customer_profile",
            name: "客户画像诊断",
            description: "从已跟踪单聊中整理需求、预算、异议和承诺，只保存有消息证据的结论。",
            applies_to: "客户",
            result: "形成画像候选并写入今日报告；证据不足时不下结论。",
            required_tools: &[
                "get_customer_analysis_context",
                "start_customer_analysis_run",
                "propose_customer_insights",
                "save_conversation_summary",
                "finish_customer_analysis_run",
            ],
        },
        AnalysisTaskDefinition {
            id: "customer_followup",
            name: "跟进机会诊断",
            description: "结合新消息、已有画像和未完成事项判断下一步，不重复安排。",
            applies_to: "客户",
            result: "有明确依据时创建跟进任务；需要联系时生成待审核互动策略。",
            required_tools: &[
                "get_customer_analysis_context",
                "create_followup_task",
                "create_engagement_plan",
            ],
        },
        AnalysisTaskDefinition {
            id: "group_tracking",
            name: "群聊动态诊断",
            description: "整理活跃成员、近期话题、未回复问题和机会，不生成个人画像。",
            applies_to: "群聊",
            result: "形成群聊洞察；有明确后续动作时在报告中安排任务。",
            required_tools: &[
                "get_group_analysis_context",
                "start_customer_analysis_run",
                "propose_group_insights",
                "save_conversation_summary",
                "finish_customer_analysis_run",
            ],
        },
    ]
}

pub fn builtin_writing_rules() -> Vec<WritingRuleDefinition> {
    vec![
        WritingRuleDefinition {
            id: "humanizer-zh".to_owned(),
            name: "中文自然表达".to_owned(),
            description: "去掉模板腔和空泛铺垫，保留事实、语气和承诺范围。".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: HUMANIZER_ZH_PROMPT.to_owned(),
        },
        WritingRuleDefinition {
            id: "wechat-concise".to_owned(),
            name: "微信简短口吻".to_owned(),
            description: "短句、口语、少客套，一次只推进一件事。".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: WECHAT_CONCISE_PROMPT.to_owned(),
        },
        WritingRuleDefinition {
            id: "consultative-sales".to_owned(),
            name: "顾问式沟通".to_owned(),
            description: "先确认场景、预算和时间，再给有依据的下一步。".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: CONSULTATIVE_SALES_PROMPT.to_owned(),
        },
        WritingRuleDefinition {
            id: "relationship-care".to_owned(),
            name: "老客户维护".to_owned(),
            description: "基于真实历史做轻量关心，不群发、不硬推销。".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: RELATIONSHIP_CARE_PROMPT.to_owned(),
        },
        WritingRuleDefinition {
            id: "compliance-guard".to_owned(),
            name: "稳健沟通".to_owned(),
            description: "避免过度承诺、施压话术和未经证实的信息。".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: COMPLIANCE_GUARD_PROMPT.to_owned(),
        },
    ]
}

pub fn all_writing_rules(settings: &AnalysisTaskSettings) -> Vec<WritingRuleDefinition> {
    let mut rules = builtin_writing_rules();
    rules.extend(
        settings
            .custom_rules
            .iter()
            .map(|custom| WritingRuleDefinition {
                id: custom.id.clone(),
                name: custom.name.clone(),
                description: custom.description.clone(),
                builtin: false,
                source: Some("本地导入".to_owned()),
                prompt: custom.prompt.clone(),
            }),
    );
    rules
}

pub fn validate_settings(
    mut settings: AnalysisTaskSettings,
) -> Result<AnalysisTaskSettings, String> {
    if settings.tasks.is_empty() {
        let enabled: HashSet<String> = settings.enabled_task_ids.iter().cloned().collect();
        settings.tasks = default_analysis_tasks();
        for task in &mut settings.tasks {
            task.enabled = enabled.contains(&task.id);
            task.analysis_window = settings.analysis_window.clone();
            task.preferred_local_time = Some(settings.preferred_run_time.clone());
        }
    }
    if settings.tasks.len() > MAX_ANALYSIS_TASKS {
        return Err(format!("分析任务不能超过 {MAX_ANALYSIS_TASKS} 项"));
    }
    let mut task_ids = HashSet::new();
    for task in &mut settings.tasks {
        task.id = task.id.trim().to_owned();
        task.name = task.name.trim().to_owned();
        task.instruction = task.instruction.trim().to_owned();
        task.target_kind = task.target_kind.trim().to_owned();
        task.analysis_window = task.analysis_window.trim().to_owned();
        task.schedule_mode = task.schedule_mode.trim().to_owned();
        task.outputs = task
            .outputs
            .iter()
            .map(|output| output.trim().to_owned())
            .collect();
        if task.id.is_empty()
            || task.id.len() > 80
            || !task
                .id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            || !task_ids.insert(task.id.clone())
        {
            return Err("分析任务 ID 无效或重复".to_owned());
        }
        if task.name.is_empty() || task.name.chars().count() > 60 {
            return Err("分析任务名称必须为 1 到 60 个字符".to_owned());
        }
        if task.instruction.is_empty() || task.instruction.chars().count() > 2000 {
            return Err("分析内容必须为 1 到 2000 个字符".to_owned());
        }
        if !matches!(task.target_kind.as_str(), "direct" | "group") {
            return Err("分析对象必须是客户或群聊".to_owned());
        }
        if !matches!(
            task.analysis_window.as_str(),
            "since_last_run" | "last_24_hours" | "last_7_days"
        ) {
            return Err(format!("任务 {} 的消息范围无效", task.name));
        }
        if !matches!(task.schedule_mode.as_str(), "manual" | "daily") {
            return Err(format!("任务 {} 的运行方式无效", task.name));
        }
        let allowed: &[&str] = if task.target_kind == "direct" {
            &[
                "customer_profile",
                "conversation_summary",
                "followup_task",
                "engagement_plan",
            ]
        } else {
            &["group_insight", "conversation_summary"]
        };
        let mut outputs = HashSet::new();
        if task.outputs.is_empty()
            || task.outputs.iter().any(|output| {
                !allowed.contains(&output.as_str()) || !outputs.insert(output.clone())
            })
        {
            return Err(format!("任务 {} 包含不适用于当前对象的结果动作", task.name));
        }
        if task.schedule_mode == "daily" {
            let time = task.preferred_local_time.as_deref().unwrap_or("");
            if !valid_clock(time) {
                return Err(format!("任务 {} 的每日运行时间无效", task.name));
            }
        } else {
            task.preferred_local_time = None;
        }
    }
    settings.enabled_task_ids = settings
        .tasks
        .iter()
        .filter(|task| task.enabled)
        .map(|task| task.id.clone())
        .collect();
    if !matches!(
        settings.analysis_window.as_str(),
        "since_last_run" | "last_24_hours" | "last_7_days"
    ) {
        return Err("消息范围设置无效".to_owned());
    }
    let time_parts: Vec<&str> = settings.preferred_run_time.split(':').collect();
    let valid_time = time_parts.len() == 2
        && time_parts[0].len() == 2
        && time_parts[1].len() == 2
        && time_parts[0].parse::<u8>().is_ok_and(|hour| hour < 24)
        && time_parts[1].parse::<u8>().is_ok_and(|minute| minute < 60);
    if !valid_time {
        return Err("建议运行时间必须使用 HH:MM 格式".to_owned());
    }
    if settings.custom_rules.len() > MAX_CUSTOM_RULES {
        return Err(format!("自定义话术规则不能超过 {MAX_CUSTOM_RULES} 条"));
    }
    let builtin_ids: HashSet<String> = builtin_writing_rules()
        .into_iter()
        .map(|rule| rule.id)
        .collect();
    let mut custom_ids = HashSet::new();
    for rule in &mut settings.custom_rules {
        rule.id = rule.id.trim().to_owned();
        rule.name = rule.name.trim().to_owned();
        rule.description = rule.description.trim().to_owned();
        rule.prompt = rule.prompt.trim().to_owned();
        if rule.id.is_empty() {
            rule.id = format!("custom-{}", uuid::Uuid::new_v4());
        }
        if rule.id.len() > 80
            || !rule
                .id
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err("话术规则 ID 只能包含字母、数字、短横线和下划线".to_owned());
        }
        if builtin_ids.contains(&rule.id) || !custom_ids.insert(rule.id.clone()) {
            return Err(format!("话术规则 ID 重复：{}", rule.id));
        }
        if rule.name.is_empty() || rule.name.chars().count() > 60 {
            return Err("话术规则名称不能为空，且最多 60 个字符".to_owned());
        }
        if rule.description.chars().count() > 240 {
            return Err("话术规则说明最多 240 个字符".to_owned());
        }
        if rule.prompt.is_empty() || rule.prompt.chars().count() > MAX_RULE_PROMPT_CHARS {
            return Err(format!(
                "话术规则内容不能为空，且最多 {MAX_RULE_PROMPT_CHARS} 个字符"
            ));
        }
    }
    let known: HashSet<String> = all_writing_rules(&settings)
        .into_iter()
        .map(|rule| rule.id)
        .collect();
    let mut enabled = HashSet::new();
    settings.enabled_rule_ids = settings
        .enabled_rule_ids
        .into_iter()
        .filter(|id| known.contains(id) && enabled.insert(id.clone()))
        .collect();
    Ok(settings)
}

pub fn payload_from_settings(settings: AnalysisTaskSettings) -> AnalysisTaskSettingsPayload {
    let writing_rules = all_writing_rules(&settings);
    AnalysisTaskSettingsPayload {
        tasks: settings.tasks,
        enabled_task_ids: settings.enabled_task_ids,
        analysis_window: settings.analysis_window,
        preferred_run_time: settings.preferred_run_time,
        enabled_rule_ids: settings.enabled_rule_ids,
        custom_rules: settings.custom_rules,
        analysis_tasks: analysis_tasks(),
        writing_rules,
    }
}

pub fn settings_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(SETTINGS_FILE_NAME)
}

fn read_settings_file(path: &Path) -> Result<AnalysisTaskSettings, String> {
    let bytes = fs::read(path).map_err(|error| format!("无法读取 AI 任务设置：{error}"))?;
    if bytes.len() > 512 * 1024 {
        return Err("AI 任务设置文件超过大小限制".to_owned());
    }
    let settings: AnalysisTaskSettings =
        serde_json::from_slice(&bytes).map_err(|error| format!("AI 任务设置格式无效：{error}"))?;
    validate_settings(settings)
}

pub fn load_settings(app_data_dir: &Path) -> Result<AnalysisTaskSettings, String> {
    let current = settings_path(app_data_dir);
    if current.exists() {
        return read_settings_file(&current);
    }
    for file_name in LEGACY_SETTINGS_FILE_NAMES {
        let legacy = app_data_dir.join(file_name);
        if legacy.exists() {
            return read_settings_file(&legacy);
        }
    }
    Ok(AnalysisTaskSettings::default())
}

pub fn save_settings(
    app_data_dir: &Path,
    settings: AnalysisTaskSettings,
) -> Result<AnalysisTaskSettings, String> {
    let settings = validate_settings(settings)?;
    fs::create_dir_all(app_data_dir).map_err(|error| format!("无法创建应用数据目录：{error}"))?;
    let path = settings_path(app_data_dir);
    let bytes = serde_json::to_vec_pretty(&settings)
        .map_err(|error| format!("无法序列化 AI 任务设置：{error}"))?;
    let tmp_path = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp_path)
        .map_err(|error| format!("无法写入 AI 任务设置：{error}"))?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|error| format!("无法保存 AI 任务设置：{error}"))?;
    replace_settings_file(&tmp_path, &path)?;
    Ok(settings)
}

#[cfg(not(windows))]
fn replace_settings_file(tmp_path: &Path, path: &Path) -> Result<(), String> {
    fs::rename(tmp_path, path).map_err(|error| format!("无法保存 AI 任务设置：{error}"))
}

#[cfg(windows)]
fn replace_settings_file(tmp_path: &Path, path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source = tmp_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let destination = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let replaced = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if replaced == 0 {
        return Err(format!(
            "无法原子替换 AI 任务设置：{}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn valid_clock(value: &str) -> bool {
    let parts: Vec<&str> = value.split(':').collect();
    parts.len() == 2
        && parts[0].len() == 2
        && parts[1].len() == 2
        && parts[0].parse::<u8>().is_ok_and(|hour| hour < 24)
        && parts[1].parse::<u8>().is_ok_and(|minute| minute < 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_describe_diagnosis_before_writing_rules() {
        let payload = payload_from_settings(AnalysisTaskSettings::default());
        assert_eq!(payload.enabled_task_ids, default_enabled_task_ids());
        assert_eq!(payload.analysis_window, "since_last_run");
        assert_eq!(payload.preferred_run_time, "09:00");
        assert!(payload
            .analysis_tasks
            .iter()
            .any(|task| task.id == "customer_followup" && task.result.contains("创建跟进任务")));
        assert!(payload
            .enabled_rule_ids
            .contains(&"humanizer-zh".to_owned()));
        assert!(payload
            .writing_rules
            .iter()
            .any(|rule| rule.id == "humanizer-zh" && rule.prompt.contains("不新增事实")));
    }

    #[test]
    fn reads_legacy_skill_field_names_as_writing_rules() {
        let json = r#"{
            "enabledTaskIds":["customer_profile"],
            "analysisWindow":"last_24_hours",
            "preferredRunTime":"08:30",
            "enabledSkillIds":["humanizer-zh"],
            "customSkills":[]
        }"#;
        let settings: AnalysisTaskSettings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.enabled_rule_ids, vec!["humanizer-zh"]);
        assert!(settings.custom_rules.is_empty());
        let settings = validate_settings(settings).unwrap();
        assert_eq!(settings.tasks.len(), 3);
        assert!(
            settings
                .tasks
                .iter()
                .find(|task| task.id == "customer_profile")
                .unwrap()
                .enabled
        );
        assert!(
            !settings
                .tasks
                .iter()
                .find(|task| task.id == "customer_followup")
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn rejects_customer_profile_output_for_group_task() {
        let mut settings = AnalysisTaskSettings::default();
        settings.tasks = vec![UserAnalysisTask {
            id: "bad-group-profile".to_owned(),
            name: "错误群任务".to_owned(),
            instruction: "测试非法组合".to_owned(),
            enabled: true,
            target_kind: "group".to_owned(),
            analysis_window: "last_24_hours".to_owned(),
            outputs: vec!["customer_profile".to_owned()],
            schedule_mode: "manual".to_owned(),
            preferred_local_time: None,
        }];
        assert!(validate_settings(settings)
            .unwrap_err()
            .contains("不适用于"));
    }

    #[test]
    fn damaged_settings_are_reported_and_repeated_saves_replace_the_file() {
        let root =
            std::env::temp_dir().join(format!("wxflow-analysis-settings-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        fs::write(settings_path(&root), b"{not-json").unwrap();
        assert!(load_settings(&root).unwrap_err().contains("格式无效"));
        fs::remove_file(settings_path(&root)).unwrap();

        let first = save_settings(&root, AnalysisTaskSettings::default()).unwrap();
        let mut second = first.clone();
        second.tasks[0].name = "更新后的画像任务".to_owned();
        save_settings(&root, second).unwrap();
        assert_eq!(
            load_settings(&root).unwrap().tasks[0].name,
            "更新后的画像任务"
        );
        let _ = fs::remove_dir_all(root);
    }
}
