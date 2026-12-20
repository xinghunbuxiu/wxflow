use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

const SETTINGS_FILE_NAME: &str = "analysis-skills.json";
const LEGACY_SETTINGS_FILE_NAME: &str = "ai-settings.json";
const MAX_CUSTOM_SKILLS: usize = 20;
const MAX_SKILL_PROMPT_CHARS: usize = 12_000;

const HUMANIZER_ZH_PROMPT: &str = r#"你正在使用「去 AI 味 · 中文自然表达」技能。

目标：让文字像真实的人写出来一样自然，同时保留事实、确定程度和说话人的声音。

- 保留名字、数字、日期、条件、否定、承诺范围和信息来源，不新增事实。
- 清理空泛铺垫、三段式套话、夸张承诺和“赋能、抓手、闭环、底层逻辑”等模板词。
- 微信话术使用自然短句，一次只推进一件事；不写公告，不用 Markdown 列表，不强行总结。
- 信息不足时保持克制，先确认，不把推断写成客户原话。
- 只输出最终可审核文本，不附带评分或修改说明。"#;

const WECHAT_CONCISE_PROMPT: &str = r#"「微信短句 · 简洁口吻」：
- 每条消息控制在 2-4 句，先回应对方关心的点，再给一个清晰下一步。
- 少客套、少感叹号、少表情；不用标题、编号或邮件腔。
- 保持原意与承诺范围，不添加未经确认的信息。"#;

const CONSULTATIVE_SALES_PROMPT: &str = r#"「顾问式沟通 · 需求澄清」：
- 先理解使用场景、当前做法、预算、时间表和决策人，再建议匹配方案。
- 一次只问 1-2 个关键问题，不审问客户。
- 对价格、功能边界和交付时间不做未经确认的承诺。
- 对方意向明确时给具体下一步；暂时没意向时保留低压力选项。"#;

const RELATIONSHIP_CARE_PROMPT: &str = r#"「老客户维护 · 有分寸的跟进」：
- 只使用历史沟通中真实出现的业务、时间点或偏好。
- 每次联系都要有具体理由或实际价值，不群发模板，不硬推销。
- 对方冷淡或未回复时不连续追问。"#;

const COMPLIANCE_GUARD_PROMPT: &str = r#"「稳健沟通 · 风险提醒」：
- 不承诺未确认的价格、折扣、上线时间、功能效果或收益。
- 不制造焦虑，不冒充他人，不索要密码和验证码。
- 避免“保证、一定、百分百”等绝对化说法。
- 不捏造聊天记录中不存在的事实；信息不足时先问清楚。"#;

fn default_enabled_skill_ids() -> Vec<String> {
    vec!["humanizer-zh".to_owned(), "consultative-sales".to_owned()]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAnalysisSkill {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AnalysisSkillSettings {
    pub enabled_skill_ids: Vec<String>,
    pub custom_skills: Vec<CustomAnalysisSkill>,
}

impl Default for AnalysisSkillSettings {
    fn default() -> Self {
        Self {
            enabled_skill_ids: default_enabled_skill_ids(),
            custom_skills: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisSkillDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub builtin: bool,
    pub source: Option<String>,
    pub prompt: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisSkillSettingsPayload {
    pub enabled_skill_ids: Vec<String>,
    pub custom_skills: Vec<CustomAnalysisSkill>,
    pub skills: Vec<AnalysisSkillDefinition>,
}

fn builtin_skills() -> Vec<AnalysisSkillDefinition> {
    vec![
        AnalysisSkillDefinition {
            id: "humanizer-zh".to_owned(),
            name: "去 AI 味 · 中文自然表达".to_owned(),
            description: "去掉模板腔、空泛铺垫和 AI 套话，同时保留事实、语气和承诺范围。".to_owned(),
            category: "表达".to_owned(),
            builtin: true,
            source: Some("humanizer-zh 方法整理".to_owned()),
            prompt: HUMANIZER_ZH_PROMPT.to_owned(),
        },
        AnalysisSkillDefinition {
            id: "wechat-concise".to_owned(),
            name: "微信短句 · 简洁口吻".to_owned(),
            description: "短句、口语、少客套，一次只推进一件事。".to_owned(),
            category: "表达".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: WECHAT_CONCISE_PROMPT.to_owned(),
        },
        AnalysisSkillDefinition {
            id: "consultative-sales".to_owned(),
            name: "顾问式沟通 · 需求澄清".to_owned(),
            description: "先确认场景、预算和时间，再给有依据的下一步。".to_owned(),
            category: "策略".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: CONSULTATIVE_SALES_PROMPT.to_owned(),
        },
        AnalysisSkillDefinition {
            id: "relationship-care".to_owned(),
            name: "老客户维护 · 有分寸的跟进".to_owned(),
            description: "基于真实历史做轻量关心，不群发、不硬推销。".to_owned(),
            category: "策略".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: RELATIONSHIP_CARE_PROMPT.to_owned(),
        },
        AnalysisSkillDefinition {
            id: "compliance-guard".to_owned(),
            name: "稳健沟通 · 风险提醒".to_owned(),
            description: "避免过度承诺、施压话术和未经证实的信息。".to_owned(),
            category: "风控".to_owned(),
            builtin: true,
            source: Some("wxflow 内置".to_owned()),
            prompt: COMPLIANCE_GUARD_PROMPT.to_owned(),
        },
    ]
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join(SETTINGS_FILE_NAME))
        .map_err(|error| format!("无法定位 wxflow 应用数据目录：{error}"))
}

fn legacy_settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|dir| dir.join(LEGACY_SETTINGS_FILE_NAME))
        .map_err(|error| format!("无法定位 wxflow 应用数据目录：{error}"))
}

fn all_skills(settings: &AnalysisSkillSettings) -> Vec<AnalysisSkillDefinition> {
    let mut skills = builtin_skills();
    skills.extend(settings.custom_skills.iter().map(|custom| AnalysisSkillDefinition {
        id: custom.id.clone(),
        name: custom.name.clone(),
        description: custom.description.clone(),
        category: "自定义".to_owned(),
        builtin: false,
        source: Some("本地导入".to_owned()),
        prompt: custom.prompt.clone(),
    }));
    skills
}

fn validate_settings(mut settings: AnalysisSkillSettings) -> Result<AnalysisSkillSettings, String> {
    if settings.custom_skills.len() > MAX_CUSTOM_SKILLS {
        return Err(format!("自定义技能不能超过 {MAX_CUSTOM_SKILLS} 个"));
    }
    let mut ids = std::collections::HashSet::new();
    for skill in &mut settings.custom_skills {
        skill.id = skill.id.trim().to_owned();
        skill.name = skill.name.trim().to_owned();
        skill.description = skill.description.trim().to_owned();
        skill.prompt = skill.prompt.trim().to_owned();
        if skill.id.is_empty() {
            skill.id = format!("custom-{}", uuid::Uuid::new_v4());
        }
        if skill.id.len() > 80
            || !skill.id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err("技能 ID 只能包含字母、数字、短横线和下划线".to_owned());
        }
        if builtin_skills().iter().any(|builtin| builtin.id == skill.id) || !ids.insert(skill.id.clone()) {
            return Err(format!("技能 ID 重复：{}", skill.id));
        }
        if skill.name.is_empty() || skill.name.chars().count() > 60 {
            return Err("技能名称不能为空，且最多 60 个字符".to_owned());
        }
        if skill.description.chars().count() > 240 {
            return Err("技能描述最多 240 个字符".to_owned());
        }
        if skill.prompt.is_empty() || skill.prompt.chars().count() > MAX_SKILL_PROMPT_CHARS {
            return Err(format!("技能内容不能为空，且最多 {MAX_SKILL_PROMPT_CHARS} 个字符"));
        }
    }
    let known: std::collections::HashSet<String> = all_skills(&settings)
        .into_iter()
        .map(|skill| skill.id)
        .collect();
    let mut enabled = std::collections::HashSet::new();
    settings.enabled_skill_ids = settings
        .enabled_skill_ids
        .into_iter()
        .filter(|id| known.contains(id) && enabled.insert(id.clone()))
        .collect();
    Ok(settings)
}

fn read_settings_file(path: &Path) -> Result<AnalysisSkillSettings, String> {
    if !path.exists() {
        return Ok(AnalysisSkillSettings::default());
    }
    let bytes = fs::read(path).map_err(|error| format!("无法读取分析技能设置：{error}"))?;
    if bytes.len() > 512 * 1024 {
        return Err("分析技能设置文件超过大小限制".to_owned());
    }
    let settings: AnalysisSkillSettings = serde_json::from_slice(&bytes)
        .map_err(|error| format!("分析技能设置格式无效：{error}"))?;
    validate_settings(settings).or_else(|_| Ok(AnalysisSkillSettings::default()))
}

fn write_settings_file(path: &Path, settings: &AnalysisSkillSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("无法创建应用数据目录：{error}"))?;
    }
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|error| format!("无法序列化分析技能设置：{error}"))?;
    let tmp_path = path.with_extension("json.tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp_path)
        .map_err(|error| format!("无法写入分析技能设置：{error}"))?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|error| format!("无法保存分析技能设置：{error}"))?;
    fs::rename(&tmp_path, path).map_err(|error| format!("无法保存分析技能设置：{error}"))
}

fn payload_from_settings(settings: AnalysisSkillSettings) -> AnalysisSkillSettingsPayload {
    let skills = all_skills(&settings);
    AnalysisSkillSettingsPayload {
        enabled_skill_ids: settings.enabled_skill_ids,
        custom_skills: settings.custom_skills,
        skills,
    }
}

#[tauri::command]
pub fn get_analysis_skill_settings(app: AppHandle) -> Result<AnalysisSkillSettingsPayload, String> {
    let path = settings_path(&app)?;
    if path.exists() {
        return read_settings_file(&path).map(payload_from_settings);
    }
    let legacy = legacy_settings_path(&app)?;
    let settings = read_settings_file(&legacy)?;
    Ok(payload_from_settings(settings))
}

#[tauri::command]
pub fn save_analysis_skill_settings(
    app: AppHandle,
    settings: AnalysisSkillSettings,
) -> Result<AnalysisSkillSettingsPayload, String> {
    let settings = validate_settings(settings)?;
    write_settings_file(&settings_path(&app)?, &settings)?;
    Ok(payload_from_settings(settings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_include_humanizer() {
        let payload = payload_from_settings(AnalysisSkillSettings::default());
        assert!(payload.enabled_skill_ids.contains(&"humanizer-zh".to_owned()));
        assert!(payload.skills.iter().any(|skill| skill.id == "humanizer-zh" && skill.prompt.contains("不新增事实")));
    }
}
