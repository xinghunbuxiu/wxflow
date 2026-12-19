//! Read-only, privacy-conscious local environment diagnostics for support reports.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatDoctorReport {
    pub app_version: &'static str,
    pub operating_system: &'static str,
    pub architecture: &'static str,
    pub platform: String,
    pub wechat_process_count: usize,
    pub wechat_processes: Vec<ProcessSummary>,
    pub account_count: usize,
    pub accounts: Vec<AccountSummary>,
    pub key_backend_implemented: bool,
    pub key_backend_strategy: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessSummary {
    pub pid: u32,
    pub process_name: String,
    pub bundle_version: Option<String>,
    pub architectures: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub account_label: String,
    pub database_count: usize,
    pub plain_sqlite_count: usize,
    pub encrypted_or_unknown_count: usize,
    pub unreadable_count: usize,
    pub categories: Vec<String>,
}

/// Collects local diagnostics only. No message contents, database keys, contact
/// details, or absolute account paths are included in the returned report.
pub fn collect_doctor_report() -> Result<WeChatDoctorReport, String> {
    let readiness = crate::wechat_key_acquisition::inspect_key_acquisition_readiness()?;
    let discovered = crate::wechat::discover_accounts()?;
    let mut warnings = readiness.limitations.clone();

    if readiness.processes.is_empty() {
        warnings.push("未检测到微信主进程；请确认微信已安装并登录。".to_owned());
    }
    if discovered.is_empty() {
        warnings.push("标准位置未发现微信账号目录；请确认微信已登录，或检查数据目录是否为自定义位置。".to_owned());
    }
    if !readiness.backend_implemented {
        warnings.push("当前构建尚未实现自动数据库密钥获取；加密数据库无法仅凭文件发现完成解密。".to_owned());
    }

    let accounts = discovered.into_iter().enumerate().map(|(index, account)| {
        let plain_sqlite_count = account.databases.iter()
            .filter(|db| db.format == crate::wechat::DatabaseFileFormat::PlainSqlite).count();
        let encrypted_or_unknown_count = account.databases.iter()
            .filter(|db| db.format == crate::wechat::DatabaseFileFormat::EncryptedOrUnknown).count();
        let unreadable_count = account.databases.iter()
            .filter(|db| db.format == crate::wechat::DatabaseFileFormat::Unreadable).count();
        let mut categories: Vec<String> = account.databases.iter()
            .map(|db| db.category.clone()).collect();
        categories.sort();
        categories.dedup();
        AccountSummary {
            account_label: format!("微信账号 {}", index + 1),
            database_count: account.databases.len(),
            plain_sqlite_count,
            encrypted_or_unknown_count,
            unreadable_count,
            categories,
        }
    }).collect::<Vec<_>>();

    let wechat_processes = readiness.processes.iter().map(|process| ProcessSummary {
        pid: process.pid,
        process_name: process.process_name.clone(),
        bundle_version: process.bundle_version.clone(),
        architectures: process.binary_architectures.clone(),
    }).collect::<Vec<_>>();

    Ok(WeChatDoctorReport {
        app_version: env!("CARGO_PKG_VERSION"),
        operating_system: std::env::consts::OS,
        architecture: std::env::consts::ARCH,
        platform: readiness.platform,
        wechat_process_count: wechat_processes.len(),
        wechat_processes,
        account_count: accounts.len(),
        accounts,
        key_backend_implemented: readiness.backend_implemented,
        key_backend_strategy: readiness.strategy,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_report_does_not_expose_account_paths_or_database_keys() {
        let report = WeChatDoctorReport {
            app_version: "test",
            operating_system: "macos",
            architecture: "aarch64",
            platform: "macos-arm64".to_owned(),
            wechat_process_count: 0,
            wechat_processes: Vec::new(),
            account_count: 0,
            accounts: vec![AccountSummary { account_label: "微信账号 1".to_owned(), database_count: 0, plain_sqlite_count: 0, encrypted_or_unknown_count: 0, unreadable_count: 0, categories: Vec::new() }],
            key_backend_implemented: false,
            key_backend_strategy: "not_available".to_owned(),
            warnings: Vec::new(),
        };
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("accountPath"));
        assert!(!json.contains("wxid_"));
        assert!(json.contains("微信账号 1"));
        assert!(!json.contains("keyCandidate"));
        assert!(!json.contains("messageContent"));
    }
}
