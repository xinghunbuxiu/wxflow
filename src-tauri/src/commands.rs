use std::sync::Arc;

use tauri::{Manager, State};
use wxflow_core::{
    import_bundle::{ImportBundleAdapter, ImportBundleV1},
    source::SourceAdapter,
    source_registry::SourceRegistry,
    sync_coordinator::{SyncCoordinator, SyncReport},
    provider_instance::{ProviderInstance, ProviderInstanceStore, ProviderPlatform},
};

use crate::RuntimeState;

#[tauri::command]
pub fn get_wechat_key_acquisition_readiness() -> Result<wxflow_core::wechat_key_acquisition::KeyAcquisitionReadiness, String> {
    wxflow_core::wechat_key_acquisition::inspect_key_acquisition_readiness()
}

#[tauri::command]
pub fn discover_wechat_accounts() -> Result<Vec<wxflow_core::wechat::WeChatAccountDiscovery>, String> {
    wxflow_core::wechat::discover_accounts()
}

#[tauri::command]
pub fn inspect_wechat_database(
    account_root: String,
    relative_path: String,
    key_candidate: Option<String>,
    app: tauri::AppHandle,
) -> Result<wxflow_core::wechat_schema::DatabaseSchemaReport, String> {
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    wxflow_core::wechat_schema::inspect_database_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &cache_root,
        key_candidate.as_deref(),
    )
}

#[tauri::command]
pub fn read_wechat_database_messages(
    account_root: String,
    relative_path: String,
    key_candidate: Option<String>,
    per_table_limit: Option<usize>,
    app: tauri::AppHandle,
) -> Result<Vec<wxflow_core::wechat_messages::NativeWeChatMessage>, String> {
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    wxflow_core::wechat_messages::read_messages_from_database_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &cache_root,
        key_candidate.as_deref(),
        per_table_limit.unwrap_or(100),
    )
}


#[tauri::command]
pub fn get_wechat_media_account_metadata(
    account_root: String,
) -> Result<wxflow_core::wechat_media::MediaAccountMetadata, String> {
    wxflow_core::wechat_media::discover_media_account_metadata(std::path::Path::new(&account_root))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatMediaInspection {
    pub index: wxflow_core::wechat_resources::NativeMessageResourceRead,
    pub attribution: wxflow_core::wechat_media_index::MediaAttributionReport,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedWeChatImage {
    pub cache_path: String,
    pub format: wxflow_core::wechat_media::DecodedImageFormat,
    pub size_bytes: usize,
}

#[tauri::command]
pub fn decode_wechat_image_dat(
    account_root: String,
    relative_path: String,
    uin: String,
    account_name: String,
    app: tauri::AppHandle,
) -> Result<DecodedWeChatImage, String> {
    let mut decoded = wxflow_core::wechat_media::decode_image_dat_v2_file(
        std::path::Path::new(&account_root), &relative_path, &uin, &account_name,
    )?;
    let extension = match decoded.format {
        wxflow_core::wechat_media::DecodedImageFormat::Png => "png",
        wxflow_core::wechat_media::DecodedImageFormat::Jpeg => "jpg",
        wxflow_core::wechat_media::DecodedImageFormat::Gif => "gif",
        wxflow_core::wechat_media::DecodedImageFormat::Webp => "webp",
        wxflow_core::wechat_media::DecodedImageFormat::Bmp => "bmp",
    };
    let cache_dir = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("decoded-media");
    std::fs::create_dir_all(&cache_dir)
        .map_err(|error| format!("创建媒体缓存目录失败: {error}"))?;
    let cache_metadata = std::fs::symlink_metadata(&cache_dir)
        .map_err(|error| format!("检查媒体缓存目录失败: {error}"))?;
    if cache_metadata.file_type().is_symlink() || !cache_metadata.is_dir() {
        return Err("媒体缓存目录不是普通目录，拒绝写入".to_owned());
    }
    // Decoded images are sensitive local cache artifacts. Expire old regular
    // files after 24 hours; never follow or remove symlinks.
    if let Ok(entries) = std::fs::read_dir(&cache_dir) {
        let now = std::time::SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(metadata) = std::fs::symlink_metadata(&path) {
                if metadata.is_file() && !metadata.file_type().is_symlink()
                    && metadata.modified().ok().and_then(|time| now.duration_since(time).ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(24 * 60 * 60))
                {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
    let output_path = cache_dir.join(format!("{}.{}", uuid::Uuid::new_v4(), extension));
    let size_bytes = decoded.bytes.len();
    let write_result = std::fs::OpenOptions::new().write(true).create_new(true).open(&output_path)
        .and_then(|mut file| {
            use std::io::Write;
            file.write_all(&decoded.bytes)?;
            file.sync_all()
        });
    decoded.bytes.fill(0);
    if let Err(error) = write_result {
        return Err(format!("写入解码图片缓存失败: {error}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&output_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("设置解码图片缓存权限失败: {error}"))?;
    }
    Ok(DecodedWeChatImage { cache_path: output_path.to_string_lossy().into_owned(), format: decoded.format, size_bytes })
}

#[tauri::command]
pub fn read_wechat_database_resources(
    account_root: String,
    relative_path: String,
    key_candidate: Option<String>,
    row_limit: Option<usize>,
    app: tauri::AppHandle,
) -> Result<WeChatMediaInspection, String> {
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let opened = wxflow_core::wechat_schema::open_database_file(
        std::path::Path::new(&account_root),
        &relative_path,
        &cache_root,
        key_candidate.as_deref(),
    )?;
    let schemas = wxflow_core::wechat_db::inspect_schema(opened.connection())?;
    let index = wxflow_core::wechat_resources::read_message_resource_rows(
        opened.connection(),
        &schemas,
        row_limit.unwrap_or(500),
    )?;
    let attribution = wxflow_core::wechat_media_index::attribute_media_files(
        std::path::Path::new(&account_root),
        &index,
    )?;
    Ok(WeChatMediaInspection { index, attribution })
}


#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatMessageDatabaseInput {
    pub relative_path: String,
    pub key_candidate: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatMessageLinkInspection {
    pub resource_database: String,
    pub message_databases: Vec<String>,
    pub message_shard_errors: Vec<String>,
    pub resource_count: usize,
    pub message_count: usize,
    pub matched_count: usize,
    pub ambiguous_count: usize,
    pub unmatched_count: usize,
    pub links: Vec<wxflow_core::wechat_message_link::ResourceMessageLink>,
}

/// Reads the resource index and each message shard independently. Every
/// database receives its own key candidate; no key is reused implicitly.
#[tauri::command]
pub fn link_wechat_resources_to_messages(
    account_root: String,
    resource_relative_path: String,
    resource_key_candidate: Option<String>,
    message_databases: Vec<WeChatMessageDatabaseInput>,
    per_table_message_limit: Option<usize>,
    row_limit: Option<usize>,
    app: tauri::AppHandle,
) -> Result<WeChatMessageLinkInspection, String> {
    if message_databases.is_empty() {
        return Err("至少选择一个消息数据库分片".to_owned());
    }
    if message_databases.len() > 64 {
        return Err("一次最多关联 64 个消息数据库分片".to_owned());
    }
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);

    let resource_db = wxflow_core::wechat_schema::open_database_file(
        account_path,
        &resource_relative_path,
        &cache_root,
        resource_key_candidate.as_deref(),
    )?;
    let resource_schemas = wxflow_core::wechat_db::inspect_schema(resource_db.connection())?;
    let resource_index = wxflow_core::wechat_resources::read_message_resource_rows(
        resource_db.connection(),
        &resource_schemas,
        row_limit.unwrap_or(500),
    )?;

    let mut messages = Vec::new();
    let mut message_paths = Vec::with_capacity(message_databases.len());
    let mut message_shard_errors = Vec::new();
    for database in &message_databases {
        match wxflow_core::wechat_messages::read_messages_from_database_file(
            account_path,
            &database.relative_path,
            &cache_root,
            database.key_candidate.as_deref(),
            per_table_message_limit.unwrap_or(500),
        ) {
            Ok(rows) => {
                messages.extend(rows);
                message_paths.push(database.relative_path.clone());
            }
            Err(error) => {
                // A single locked, damaged, or not-yet-keyed shard must not
                // discard messages already read from other shards.
                message_shard_errors.push(format!("{}：{error}", database.relative_path));
            }
        }
    }
    if message_paths.is_empty() {
        return Err(format!(
            "所有消息分片均无法读取：{}",
            message_shard_errors.join("；")
        ));
    }

    let links = wxflow_core::wechat_message_link::link_resource_messages(
        &resource_index.resources,
        &messages,
    );
    let matched_count = links.iter().filter(|link| link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched).count();
    let ambiguous_count = links.iter().filter(|link| link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Ambiguous).count();
    let unmatched_count = links.iter().filter(|link| link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Unmatched).count();

    Ok(WeChatMessageLinkInspection {
        resource_database: resource_relative_path,
        message_databases: message_paths,
        message_shard_errors,
        resource_count: resource_index.resources.len(),
        message_count: messages.len(),
        matched_count,
        ambiguous_count,
        unmatched_count,
        links,
    })
}


#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatResourcePersistenceReport {
    pub resource_rows: usize,
    pub matched_messages: usize,
    pub ambiguous_resources: usize,
    pub unmatched_resources: usize,
    pub attachment_candidates: usize,
    pub attachments_saved: usize,
    pub shard_errors: Vec<String>,
}

#[tauri::command]
pub async fn persist_wechat_message_resources(
    account_root: String,
    source_account_id: String,
    resource_relative_path: String,
    resource_key_candidate: Option<String>,
    message_databases: Vec<WeChatMessageDatabaseInput>,
    app: tauri::AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<WeChatResourcePersistenceReport, String> {
    if source_account_id.trim().is_empty() {
        return Err("微信来源账号标识不能为空".to_owned());
    }
    if message_databases.is_empty() || message_databases.len() > 64 {
        return Err("请选择 1 到 64 个消息数据库分片".to_owned());
    }
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);
    let resource_db = wxflow_core::wechat_schema::open_database_file(
        account_path, &resource_relative_path, &cache_root, resource_key_candidate.as_deref(),
    )?;
    let resource_schemas = wxflow_core::wechat_db::inspect_schema(resource_db.connection())?;
    let resource_index = wxflow_core::wechat_resources::read_message_resource_rows(
        resource_db.connection(), &resource_schemas, 5_000,
    )?;

    let mut messages = Vec::new();
    let mut shard_errors = Vec::new();
    for database in &message_databases {
        match wxflow_core::wechat_messages::read_messages_from_database_file(
            account_path, &database.relative_path, &cache_root,
            database.key_candidate.as_deref(), 5_000,
        ) {
            Ok(rows) => messages.extend(rows),
            Err(error) => shard_errors.push(format!("{}：{error}", database.relative_path)),
        }
    }
    if messages.is_empty() {
        return Err(format!("没有成功读取消息分片：{}", shard_errors.join("；")));
    }

    let links = wxflow_core::wechat_message_link::link_resource_messages(
        &resource_index.resources, &messages,
    );
    let media = wxflow_core::wechat_media_index::attribute_media_files(account_path, &resource_index)?;
    let local_account_id = {
        let store = wxflow_core::sync::SyncStore::new(state.database_pool.clone());
        let account = wxflow_core::source::SourceAccount {
            source_account_id: source_account_id.clone(),
            display_name: Some(source_account_id.clone()),
            status: "active".to_owned(),
        };
        store.upsert_account("wechat-native", &source_account_id, &account).await
            .map_err(|error| format!("定位本地微信账号失败: {error}"))?
    };

    let message_for_identity = |identity: &wxflow_core::wechat_message_link::LinkedMessageIdentity| {
        let conversation = identity.conversation_username.as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("native-table:{}", identity.conversation_ref));
        let source_message_id = match (identity.server_id, identity.local_id) {
            (Some(server), Some(local)) => format!("server:{server}:local:{local}"),
            (Some(server), None) => format!("server:{server}"),
            (None, Some(local)) => format!("{}:local:{local}", identity.table_name),
            (None, None) => return None,
        };
        Some((conversation, source_message_id))
    };

    let resource_status = |resource_message_id: &str| {
        let mut matching = links.iter().filter(|link| link.resource_message_id == resource_message_id);
        let first = matching.next()?;
        if matching.next().is_some() { None } else { Some(first) }
    };
    let mut attachments = Vec::<wxflow_core::sync::NativeMessageResourceAttachment>::new();

    for attribution in &media.resource_matches {
        let Some(link) = resource_status(&attribution.message_id) else { continue };
        if link.status != wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched { continue; }
        let Some(identity) = link.message.as_ref() else { continue };
        let Some((source_conversation_id, source_message_id)) = message_for_identity(identity) else { continue; };
        for candidate in &attribution.candidates {
            let kind = match candidate.kind {
                wxflow_core::wechat_media_index::MediaFileKind::Image => "image",
                wxflow_core::wechat_media_index::MediaFileKind::Video => "video",
                wxflow_core::wechat_media_index::MediaFileKind::File => "file",
            };
            attachments.push(wxflow_core::sync::NativeMessageResourceAttachment {
                source_conversation_id: source_conversation_id.clone(),
                source_message_id: source_message_id.clone(),
                source_resource_id: format!("resource:{}:{}", attribution.message_id, attribution.identifier),
                resource_kind: kind.to_owned(),
                match_status: match attribution.status {
                    wxflow_core::wechat_media_index::MediaMatchStatus::Matched => "matched",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Shared => "shared",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Ambiguous => "ambiguous",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Missing => "missing",
                }.to_owned(),
                relative_path: Some(candidate.relative_path.clone()),
                resource_identifier: Some(attribution.identifier.clone()),
                file_size_bytes: Some(candidate.size_bytes),
                metadata: serde_json::json!({
                    "resourceMessageId": attribution.message_id,
                    "chatUsername": attribution.chat_username,
                    "referencingConversationCount": attribution.referencing_conversation_count,
                    "fileName": candidate.file_name,
                    "resourceDatabase": resource_relative_path,
                }),
            });
        }
    }

    for attribution in &media.file_matches {
        let Some(resource_message_id) = attribution.message_id.as_deref() else { continue };
        let Some(link) = resource_status(resource_message_id) else { continue };
        if link.status != wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched { continue; }
        let Some(identity) = link.message.as_ref() else { continue; };
        let Some((source_conversation_id, source_message_id)) = message_for_identity(identity) else { continue; };
        for candidate in &attribution.candidates {
            attachments.push(wxflow_core::sync::NativeMessageResourceAttachment {
                source_conversation_id: source_conversation_id.clone(),
                source_message_id: source_message_id.clone(),
                source_resource_id: format!("file:{}:{}", resource_message_id, attribution.requested_filename),
                resource_kind: "file".to_owned(),
                match_status: match attribution.status {
                    wxflow_core::wechat_media_index::MediaMatchStatus::Matched => "matched",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Shared => "shared",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Ambiguous => "ambiguous",
                    wxflow_core::wechat_media_index::MediaMatchStatus::Missing => "missing",
                }.to_owned(),
                relative_path: Some(candidate.relative_path.clone()),
                resource_identifier: Some(attribution.requested_filename.clone()),
                file_size_bytes: Some(candidate.size_bytes),
                metadata: serde_json::json!({
                    "resourceMessageId": resource_message_id,
                    "requestedFilename": attribution.requested_filename,
                    "chatUsername": attribution.chat_username,
                    "resourceDatabase": resource_relative_path,
                }),
            });
        }
    }

    // Voice resource rows have local IDs but no stable media path in this reader.
    // They are retained as unresolved attachments only when the local message ID
    // maps uniquely across every supplied message shard.
    for voice in &resource_index.voice_resources {
        let Some(local_id) = voice.local_id.as_deref().and_then(|value| value.parse::<i64>().ok()) else { continue };
        let candidates: Vec<_> = messages.iter().filter(|message| message.local_id == Some(local_id)).collect();
        if candidates.len() != 1 { continue; }
        let identity = wxflow_core::wechat_message_link::LinkedMessageIdentity {
            table_name: candidates[0].table_name.clone(),
            conversation_ref: candidates[0].conversation_ref.clone(),
            conversation_username: candidates[0].conversation_username.clone(),
            local_id: candidates[0].local_id,
            server_id: candidates[0].server_id,
            create_time: candidates[0].create_time,
        };
        let Some((source_conversation_id, source_message_id)) = message_for_identity(&identity) else { continue; };
        attachments.push(wxflow_core::sync::NativeMessageResourceAttachment {
            source_conversation_id,
            source_message_id,
            source_resource_id: format!("voice:{}:{}", voice.table_name, voice.local_id.as_deref().unwrap_or("unknown")),
            resource_kind: "voice".to_owned(),
            match_status: "unmatched".to_owned(),
            relative_path: None,
            resource_identifier: voice.data_index.clone(),
            file_size_bytes: voice.voice_data_bytes.and_then(|value| u64::try_from(value).ok()),
            metadata: serde_json::json!({
                "tableName": voice.table_name,
                "localId": voice.local_id,
                "messageId": voice.message_id,
                "dataIndex": voice.data_index,
                "createTime": voice.create_time,
                "duration": voice.duration,
                "association": "unique_local_id_only",
                "resourceDatabase": resource_relative_path,
            }),
        });
    }

    let attachment_candidates = attachments.len();
    let store = wxflow_core::sync::SyncStore::new(state.database_pool.clone());
    let attachments_saved = store.append_native_message_resource_attachments(
        &local_account_id, &attachments,
    ).await.map_err(|error| format!("持久化消息资源关联失败: {error}"))? as usize;
    Ok(WeChatResourcePersistenceReport {
        resource_rows: resource_index.resources.len(),
        matched_messages: links.iter().filter(|link| link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Matched).count(),
        ambiguous_resources: links.iter().filter(|link| link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Ambiguous).count(),
        unmatched_resources: links.iter().filter(|link| link.status == wxflow_core::wechat_message_link::ResourceMessageLinkStatus::Unmatched).count(),
        attachment_candidates,
        attachments_saved,
        shard_errors,
    })
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeImportInput {
    pub relative_path: String,
    pub key_candidate: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeImportResult {
    pub report: wxflow_core::wechat_import::NativeImportReport,
    pub shard_errors: Vec<String>,
}

#[tauri::command]
pub async fn import_native_wechat_messages(
    account_root: String,
    source_account_id: String,
    display_name: Option<String>,
    message_databases: Vec<WeChatNativeImportInput>,
    per_table_limit: Option<usize>,
    app: tauri::AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<WeChatNativeImportResult, String> {
    if message_databases.is_empty() || message_databases.len() > 64 {
        return Err("请选择 1 到 64 个微信消息数据库分片".to_owned());
    }
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);
    let mut messages = Vec::new();
    let mut shard_errors = Vec::new();
    for input in &message_databases {
        match wxflow_core::wechat_messages::read_messages_from_database_file(
            account_path,
            &input.relative_path,
            &cache_root,
            input.key_candidate.as_deref(),
            per_table_limit.unwrap_or(5_000),
        ) {
            Ok(mut rows) => messages.append(&mut rows),
            Err(error) => shard_errors.push(format!("{}：{error}", input.relative_path)),
        }
    }
    if messages.is_empty() {
        return Err(if shard_errors.is_empty() {
            "所选数据库没有读取到消息记录".to_owned()
        } else {
            format!("没有可导入的消息分片：{}", shard_errors.join("；"))
        });
    }
    let report = wxflow_core::wechat_import::import_native_messages(
        state.database_pool.clone(),
        &source_account_id,
        display_name.as_deref(),
        messages,
    ).await?;
    Ok(WeChatNativeImportResult { report, shard_errors })
}


#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeContactImportInput {
    pub relative_path: String,
    pub key_candidate: Option<String>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeChatNativeContactImportReport {
    pub local_account_id: String,
    pub databases_read: usize,
    pub contacts_read: usize,
    pub contacts_imported: usize,
    pub source_observations_saved: usize,
    pub skipped_invalid_rows: usize,
    pub skipped_oversized_fields: usize,
    pub shard_errors: Vec<String>,
}

#[tauri::command]
pub async fn import_native_wechat_contacts(
    account_root: String,
    source_account_id: String,
    display_name: Option<String>,
    contact_databases: Vec<WeChatNativeContactImportInput>,
    app: tauri::AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<WeChatNativeContactImportReport, String> {
    if source_account_id.trim().is_empty() {
        return Err("微信来源账号标识不能为空".to_owned());
    }
    if contact_databases.is_empty() || contact_databases.len() > 16 {
        return Err("请选择 1 到 16 个微信联系人数据库".to_owned());
    }
    let cache_root = app.path().app_cache_dir()
        .map_err(|error| format!("无法获取 wxflow 缓存目录: {error}"))?
        .join("wechat-snapshots");
    let account_path = std::path::Path::new(&account_root);
    let mut contacts = std::collections::BTreeMap::<String, wxflow_core::wechat_contacts::NativeWeChatContact>::new();
    let mut shard_errors = Vec::new();
    let mut databases_read = 0usize;
    let mut skipped_invalid_rows = 0usize;
    let mut skipped_oversized_fields = 0usize;

    for input in &contact_databases {
        match wxflow_core::wechat_contacts::read_contacts_from_database_file(
            account_path,
            &input.relative_path,
            &cache_root,
            input.key_candidate.as_deref(),
            50_000,
        ) {
            Ok(read) => {
                databases_read += 1;
                skipped_invalid_rows += read.skipped_invalid_rows;
                skipped_oversized_fields += read.skipped_oversized_fields;
                for contact in read.contacts {
                    contacts.entry(contact.username.clone()).or_insert(contact);
                    if contacts.len() >= 50_000 { break; }
                }
            }
            Err(error) => shard_errors.push(format!("{}：{error}", input.relative_path)),
        }
        if contacts.len() >= 50_000 { break; }
    }
    if databases_read == 0 {
        return Err(format!("没有可读取的联系人数据库：{}", shard_errors.join("；")));
    }

    let store = wxflow_core::sync::SyncStore::new(state.database_pool.clone());
    let account = wxflow_core::source::SourceAccount {
        source_account_id: source_account_id.clone(),
        display_name,
        status: "active".to_owned(),
    };
    let local_account_id = store.upsert_account("wechat-native", &source_account_id, &account)
        .await.map_err(|error| format!("创建本地微信账号映射失败: {error}"))?;
    let source_contacts: Vec<_> = contacts.values().map(|contact| wxflow_core::source::SourceContact {
        source_contact_id: contact.username.clone(),
        display_name: contact.nickname.as_deref()
            .filter(|value| !value.trim().is_empty())
            .or(contact.alias.as_deref())
            .unwrap_or(&contact.username)
            .to_owned(),
        remark: contact.remark.clone(),
        contact_type: "individual".to_owned(),
    }).collect();
    let contacts_read = source_contacts.len();
    let contacts_imported = store.upsert_contacts(&local_account_id, &source_contacts).await
        .map_err(|error| format!("写入微信联系人失败: {error}"))? as usize;

    let source_observations: Vec<_> = contacts.values().map(|contact| (
        contact.username.clone(),
        serde_json::json!({
            "username": contact.username,
            "nickname": contact.nickname,
            "remark": contact.remark,
            "alias": contact.alias,
            "mobile": contact.mobile,
            "signature": contact.signature,
            "avatarUrl": contact.avatar_url,
            "nativeContactType": contact.contact_type,
        }),
    )).collect();
    let source_observations_saved = store.append_contact_source_observations(
        &local_account_id, "wechat-native", &source_observations,
    ).await.map_err(|error| format!("保存微信联系人来源快照失败: {error}"))? as usize;

    Ok(WeChatNativeContactImportReport {
        local_account_id,
        databases_read,
        contacts_read,
        contacts_imported,
        source_observations_saved,
        skipped_invalid_rows,
        skipped_oversized_fields,
        shard_errors,
    })
}

#[tauri::command]
pub fn get_service_status(state: State<'_, RuntimeState>) -> wxflow_core::status::RuntimeStatus {
    state.status()
}

#[tauri::command]
pub fn get_mcp_connection_info(state: State<'_, RuntimeState>) -> McpConnectionInfo {
    McpConnectionInfo {
        endpoint: state.endpoint.clone(),
        token: state.token.clone(),
    }
}

/// Imports a user-selected wxflow JSON bundle. The source file is read by the
/// frontend file picker; the native command validates it before any writes.
#[tauri::command]
pub async fn import_bundle(bundle_json: String, state: State<'_, RuntimeState>) -> Result<SyncReport, String> {
    const MAX_IMPORT_BYTES: usize = 100 * 1024 * 1024;
    if bundle_json.len() > MAX_IMPORT_BYTES {
        return Err("导入文件超过 100 MB 限制。".to_owned());
    }

    let bundle: ImportBundleV1 = serde_json::from_str(&bundle_json)
        .map_err(|error| format!("JSON 格式无效：{error}"))?;
    let adapter = ImportBundleAdapter::new(bundle)
        .map_err(|error| format!("导入数据校验失败：{error}"))?;

    let source_type = adapter.source_type().to_owned();
    let source_instance_id = adapter.source_instance_id().to_owned();
    let adapter: Arc<dyn SourceAdapter> = Arc::new(adapter);
    let mut registry = SourceRegistry::new();
    registry.register(adapter).map_err(|error| error.to_string())?;

    SyncCoordinator::new(state.sync_store.clone())
        .sync_source(&registry, &source_type, &source_instance_id)
        .await
        .map_err(|error| format!("同步失败：{error}"))
}


#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionInfo {
    pub endpoint: String,
    pub token: String,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub source_type: String,
    pub source_instance_id: String,
    pub source_account_id: String,
    pub display_name: Option<String>,
    pub status: String,
    pub sync_state: String,
    pub sync_stage: Option<String>,
    pub last_sync_at: Option<String>,
    pub last_sync_error: Option<String>,
    pub archived_at: Option<String>,
}

#[tauri::command]
pub fn open_local_wechat_attachment(account_root: String, relative_path: String) -> Result<(), String> {
    use std::path::{Component, Path};
    use std::process::Command;

    let root = Path::new(&account_root).canonicalize()
        .map_err(|error| format!("无法定位微信账号目录：{error}"))?;
    let relative = Path::new(&relative_path);
    if relative.as_os_str().is_empty()
        || relative.components().any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("附件路径必须是账号目录内的相对文件路径".to_owned());
    }
    let target = root.join(relative).canonicalize()
        .map_err(|error| format!("附件文件不存在或无法访问：{error}"))?;
    if !target.starts_with(&root) {
        return Err("拒绝打开账号目录之外的文件".to_owned());
    }
    let metadata = std::fs::metadata(&target)
        .map_err(|error| format!("读取附件属性失败：{error}"))?;
    if !metadata.is_file() {
        return Err("附件目标不是普通文件".to_owned());
    }

    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = Command::new("explorer.exe");
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let mut command = Command::new("xdg-open");

    command.arg(&target).spawn()
        .map_err(|error| format!("调用系统文件打开器失败：{error}"))?;
    Ok(())
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalConversationSummary {
    pub id: String,
    pub account_id: String,
    pub title: Option<String>,
    pub conversation_type: String,
    pub last_message_at: Option<String>,
    pub message_count: i64,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTimelineMessage {
    pub id: String,
    pub direction: String,
    pub message_type: String,
    pub content_text: Option<String>,
    pub created_at: String,
    pub sender_name: Option<String>,
    pub attachments: Vec<serde_json::Value>,
}

#[tauri::command]
pub async fn list_local_conversations(
    account_id: String,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<LocalConversationSummary>, String> {
    if account_id.trim().is_empty() {
        return Err("请选择一个本地账号".to_owned());
    }
    let limit = limit.unwrap_or(200).clamp(1, 500);
    let rows = sqlx::query_as::<_, (String, String, Option<String>, String, Option<String>, i64)>(
        "SELECT c.id,c.account_id,c.title,c.conversation_type,c.last_message_at,
                (SELECT COUNT(*) FROM message m WHERE m.conversation_id=c.id)
         FROM conversation c
         WHERE c.account_id=?
         ORDER BY c.last_message_at DESC,c.id
         LIMIT ?"
    )
    .bind(account_id.trim())
    .bind(limit)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取本地会话列表失败：{error}"))?;
    Ok(rows.into_iter().map(|(id, account_id, title, conversation_type, last_message_at, message_count)| {
        LocalConversationSummary { id, account_id, title, conversation_type, last_message_at, message_count }
    }).collect())
}

#[tauri::command]
pub async fn read_local_conversation_timeline(
    conversation_id: String,
    limit: Option<i64>,
    state: State<'_, RuntimeState>,
) -> Result<Vec<LocalTimelineMessage>, String> {
    if conversation_id.trim().is_empty() {
        return Err("会话 ID 不能为空".to_owned());
    }
    let limit = limit.unwrap_or(100).clamp(1, 300);
    let rows = sqlx::query_as::<_, (String, String, String, Option<String>, String, Option<String>, String)>(
        "SELECT m.id,m.direction,m.message_type,m.content_text,m.source_created_at,sender.display_name,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'id',r.id,
                        'resourceKind',r.resource_kind,
                        'matchStatus',r.match_status,
                        'relativePath',r.relative_path,
                        'resourceIdentifier',r.resource_identifier,
                        'fileSizeBytes',r.file_size_bytes,
                        'metadata',json(r.metadata_json),
                        'observedAt',r.observed_at
                    ))
                    FROM message_resource_attachment r
                    WHERE r.message_id=m.id
                ), '[]')
         FROM message m
         LEFT JOIN contact sender ON sender.id=m.sender_contact_id
         WHERE m.conversation_id=?
         ORDER BY m.source_created_at DESC,m.id DESC
         LIMIT ?"
    )
    .bind(conversation_id.trim())
    .bind(limit)
    .fetch_all(&state.database_pool)
    .await
    .map_err(|error| format!("读取会话时间线失败：{error}"))?;
    Ok(rows.into_iter().map(|(id, direction, message_type, content_text, created_at, sender_name, attachments_json)| {
        let attachments = serde_json::from_str::<Vec<serde_json::Value>>(&attachments_json).unwrap_or_default();
        LocalTimelineMessage { id, direction, message_type, content_text, created_at, sender_name, attachments }
    }).collect())
}

#[tauri::command]
pub async fn list_accounts(state: State<'_, RuntimeState>) -> Result<Vec<AccountSummary>, String> {
    sqlx::query_as::<_, (String, String, String, String, Option<String>, String, String, Option<String>, Option<String>, Option<String>, Option<String>)>(
        "SELECT id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at FROM source_account ORDER BY created_at DESC"
    )
    .fetch_all(&state.database_pool)
    .await
    .map(|rows| rows.into_iter().map(|(id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at)| AccountSummary {
        id, source_type, source_instance_id, source_account_id, display_name, status, sync_state, sync_stage, last_sync_at, last_sync_error, archived_at
    }).collect())
    .map_err(|error| format!("读取账号列表失败：{error}"))
}

#[tauri::command]
pub async fn archive_source_account(account_id: String, state: State<'_, RuntimeState>) -> Result<(), String> {
    wxflow_core::sync::SyncStore::new(state.database_pool.clone()).archive_account(&account_id)
        .await.map_err(|error| format!("归档账号失败：{error}"))
}

#[tauri::command]
pub async fn restore_source_account(account_id: String, state: State<'_, RuntimeState>) -> Result<(), String> {
    wxflow_core::sync::SyncStore::new(state.database_pool.clone()).restore_account(&account_id)
        .await.map_err(|error| format!("恢复账号失败：{error}"))
}

#[tauri::command]
pub async fn list_provider_instances(
    state: State<'_, RuntimeState>,
) -> Result<Vec<ProviderInstance>, String> {
    ProviderInstanceStore::new(state.database_pool.clone())
        .list()
        .await
        .map_err(|error| format!("读取数据源实例失败：{error}"))
}

#[tauri::command]
pub async fn create_provider_instance(
    source_type: String,
    display_name: String,
    platform: ProviderPlatform,
    config_json: String,
    state: State<'_, RuntimeState>,
) -> Result<ProviderInstance, String> {
    ProviderInstanceStore::new(state.database_pool.clone())
        .create(&source_type, &display_name, platform, &config_json)
        .await
        .map_err(|error| format!("创建数据源实例失败：{error}"))
}

#[tauri::command]
pub async fn set_provider_instance_enabled(
    source_type: String,
    id: String,
    enabled: bool,
    state: State<'_, RuntimeState>,
) -> Result<ProviderInstance, String> {
    ProviderInstanceStore::new(state.database_pool.clone())
        .set_enabled(&source_type, &id, enabled)
        .await
        .map_err(|error| format!("更新数据源实例失败：{error}"))
}

#[tauri::command]
pub fn get_host_platform() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "windows-x64" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "macos-intel" }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "macos-arm64" }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    { "any" }
}
