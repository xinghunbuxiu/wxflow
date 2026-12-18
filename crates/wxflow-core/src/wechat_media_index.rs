//! Bounded, read-only matching of parsed resource identifiers to files.
//!
//! This module never follows symlinks and only inventories the account-local
//! msg/attach, msg/video and msg/file trees. A filename match is evidence, not
//! proof of decodability; shared content remains many-to-many.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::wechat_resources::{NativeMessageResourceDetail, NativeMessageResourceRecord, NativeMessageResourceRead};

const MAX_MEDIA_FILES: usize = 200_000;
const MAX_MEDIA_DEPTH: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaFileKind {
    Image,
    Video,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaMatchStatus {
    Matched,
    Shared,
    Ambiguous,
    Missing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFileCandidate {
    pub relative_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub kind: MediaFileKind,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageMediaAttribution {
    pub message_id: String,
    pub chat_username: Option<String>,
    pub identifier: String,
    pub status: MediaMatchStatus,
    pub candidates: Vec<MediaFileCandidate>,
    pub referencing_conversation_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageFileAttribution {
    pub message_id: Option<String>,
    pub chat_username: Option<String>,
    pub requested_filename: String,
    pub status: MediaMatchStatus,
    pub candidates: Vec<MediaFileCandidate>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAttributionReport {
    pub resource_matches: Vec<MessageMediaAttribution>,
    pub file_matches: Vec<MessageFileAttribution>,
    pub scanned_file_count: usize,
}

fn collect_tree(
    account_root: &Path,
    relative_tree: &str,
    kind: MediaFileKind,
    output: &mut Vec<MediaFileCandidate>,
) -> Result<(), String> {
    let tree = account_root.join(relative_tree);
    let metadata = match fs::symlink_metadata(&tree) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("检查媒体目录失败: {error}")),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Ok(());
    }

    let canonical_root = account_root.canonicalize()
        .map_err(|error| format!("解析账号目录失败: {error}"))?;
    let canonical_tree = tree.canonicalize()
        .map_err(|error| format!("解析媒体目录失败: {error}"))?;
    if !canonical_tree.starts_with(&canonical_root) {
        return Err("媒体目录越过账号目录边界".to_owned());
    }

    let mut pending = vec![(canonical_tree, 0usize)];
    while let Some((directory, depth)) = pending.pop() {
        let entries = fs::read_dir(&directory)
            .map_err(|error| format!("读取媒体目录失败: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("读取媒体目录项失败: {error}"))?;
            let path = entry.path();
            let file_type = entry.file_type()
                .map_err(|error| format!("读取媒体文件类型失败: {error}"))?;
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if depth < MAX_MEDIA_DEPTH {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if output.len() >= MAX_MEDIA_FILES {
                return Err(format!("媒体文件数量超过安全扫描上限 {MAX_MEDIA_FILES}"));
            }
            let canonical_file = path.canonicalize()
                .map_err(|error| format!("解析媒体文件路径失败: {error}"))?;
            if !canonical_file.starts_with(&canonical_root) {
                continue;
            }
            let metadata = fs::metadata(&canonical_file)
                .map_err(|error| format!("读取媒体文件信息失败: {error}"))?;
            let relative_path = canonical_file.strip_prefix(&canonical_root)
                .unwrap_or(&canonical_file).to_string_lossy().replace('\\', "/");
            let file_name = canonical_file.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            output.push(MediaFileCandidate {
                relative_path,
                file_name,
                size_bytes: metadata.len(),
                kind,
            });
        }
    }
    Ok(())
}

fn image_stem(file_name: &str) -> Option<String> {
    let stem = Path::new(file_name).file_stem()?.to_string_lossy().to_ascii_lowercase();
    for suffix in ["_t_m", "_t", "_h"] {
        if let Some(value) = stem.strip_suffix(suffix) {
            return Some(value.to_owned());
        }
    }
    Some(stem)
}

fn md5_candidates(identifier: &str, files: &[MediaFileCandidate]) -> Vec<MediaFileCandidate> {
    let identifier = identifier.to_ascii_lowercase();
    files.iter().filter(|file| match file.kind {
        MediaFileKind::Image => {
            file.relative_path.to_ascii_lowercase().contains("/img/")
                && file.file_name.to_ascii_lowercase().ends_with(".dat")
                && image_stem(&file.file_name).as_deref() == Some(identifier.as_str())
        }
        MediaFileKind::Video => {
            Path::new(&file.file_name).file_stem()
                .map(|stem| stem.to_string_lossy().eq_ignore_ascii_case(&identifier))
                .unwrap_or(false)
        }
        MediaFileKind::File => false,
    }).cloned().collect()
}

fn status_for_candidates(candidates: &[MediaFileCandidate], shared: bool, allow_variants: bool) -> MediaMatchStatus {
    if candidates.is_empty() {
        MediaMatchStatus::Missing
    } else if shared {
        MediaMatchStatus::Shared
    } else if candidates.len() == 1 || allow_variants {
        MediaMatchStatus::Matched
    } else {
        MediaMatchStatus::Ambiguous
    }
}

fn match_file_name(
    filename: &str,
    expected_size: Option<u64>,
    files: &[MediaFileCandidate],
) -> Vec<MediaFileCandidate> {
    files.iter().filter(|file| {
        file.kind == MediaFileKind::File
            && file.file_name == filename
            && expected_size.map(|size| size == file.size_bytes).unwrap_or(true)
    }).cloned().collect()
}

pub fn attribute_media_files(
    account_root: &Path,
    index: &NativeMessageResourceRead,
) -> Result<MediaAttributionReport, String> {
    let account_root = account_root.canonicalize()
        .map_err(|error| format!("解析微信账号目录失败: {error}"))?;
    let mut files = Vec::new();
    collect_tree(&account_root, "msg/attach", MediaFileKind::Image, &mut files)?;
    collect_tree(&account_root, "msg/video", MediaFileKind::Video, &mut files)?;
    collect_tree(&account_root, "msg/file", MediaFileKind::File, &mut files)?;

    let mut references = HashMap::<String, HashSet<String>>::new();
    for record in &index.resources {
        if let Some(identifier) = record.resource_md5.as_ref() {
            let conversation_key = record.chat_username.clone()
                .unwrap_or_else(|| format!("unknown-message:{}", record.message_id));
            references.entry(identifier.clone()).or_default().insert(conversation_key);
        }
    }

    let resource_matches = index.resources.iter().filter_map(|record| {
        let identifier = record.resource_md5.as_ref()?;
        let candidates = md5_candidates(identifier, &files);
        let referencing_conversation_count = references.get(identifier).map(HashSet::len).unwrap_or(1);
        Some(MessageMediaAttribution {
            message_id: record.message_id.clone(),
            chat_username: record.chat_username.clone(),
            identifier: identifier.clone(),
            status: status_for_candidates(&candidates, referencing_conversation_count > 1, true),
            candidates,
            referencing_conversation_count,
        })
    }).collect();

    let chat_by_message = index.resources.iter()
        .map(|record| (record.message_id.as_str(), record.chat_username.clone()))
        .collect::<HashMap<_, _>>();
    let file_matches = index.details.iter().filter_map(|detail| {
        let filename = detail.filename.as_ref()?;
        let expected_size = detail.size.as_deref().and_then(|value| value.parse::<u64>().ok());
        let candidates = match_file_name(filename, expected_size, &files);
        Some(MessageFileAttribution {
            message_id: detail.message_id.clone(),
            chat_username: detail.message_id.as_deref()
                .and_then(|id| chat_by_message.get(id).cloned().flatten()),
            requested_filename: filename.clone(),
            status: status_for_candidates(&candidates, false, false),
            candidates,
        })
    }).collect();

    Ok(MediaAttributionReport {
        resource_matches,
        file_matches,
        scanned_file_count: files.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wechat_resources::{NativeMessageResourceDetail, NativeMessageResourceRecord};

    fn temp_root() -> PathBuf {
        let path = std::env::temp_dir().join(format!("wxflow-media-index-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn resource(message_id: &str, chat: &str, md5: &str) -> NativeMessageResourceRecord {
        NativeMessageResourceRecord {
            table_name: "MessageResourceInfo".to_owned(),
            message_id: message_id.to_owned(),
            chat_id: Some("1".to_owned()),
            chat_username: Some(chat.to_owned()),
            message_local_id: None,
            message_svr_id: None,
            resource_md5: Some(md5.to_owned()),
            packed_info: Vec::new(),
        }
    }

    #[test]
    fn matches_image_variants_and_marks_shared_content() {
        let root = temp_root();
        let md5 = "06cb609e818d6737028ca5bda4f3e250";
        let image_dir = root.join("msg/attach/chat/month/Img");
        fs::create_dir_all(&image_dir).unwrap();
        fs::write(image_dir.join(format!("{md5}.dat")), b"image").unwrap();
        fs::write(image_dir.join(format!("{md5}_t.dat")), b"thumb").unwrap();

        let index = NativeMessageResourceRead {
            resources: vec![resource("10", "wxid_a", md5), resource("11", "wxid_b", md5)],
            details: Vec::<NativeMessageResourceDetail>::new(),
            skipped_oversized_rows: 0,
            skipped_invalid_rows: 0,
            total_packed_info_bytes: 0,
            chat_name_map_entries: 2,
            voice_resources: Vec::new(),
        };
        let report = attribute_media_files(&root, &index).unwrap();
        assert_eq!(report.scanned_file_count, 2);
        assert_eq!(report.resource_matches.len(), 2);
        assert_eq!(report.resource_matches[0].status, MediaMatchStatus::Shared);
        assert_eq!(report.resource_matches[0].candidates.len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn matches_document_by_filename_and_size_only() {
        let root = temp_root();
        let file_dir = root.join("msg/file/2026-12");
        fs::create_dir_all(&file_dir).unwrap();
        fs::write(file_dir.join("proposal.pdf"), b"12345").unwrap();
        let index = NativeMessageResourceRead {
            resources: Vec::new(),
            details: vec![NativeMessageResourceDetail {
                table_name: "MessageResourceDetail".to_owned(),
                resource_id: Some("7".to_owned()),
                message_id: Some("10".to_owned()),
                resource_type: None,
                size: Some("5".to_owned()),
                create_time: None,
                data_index: None,
                filename: Some("proposal.pdf".to_owned()),
                display_name: Some("Proposal".to_owned()),
                packed_info: Vec::new(),
            }],
            skipped_oversized_rows: 0,
            skipped_invalid_rows: 0,
            total_packed_info_bytes: 0,
            chat_name_map_entries: 0,
            voice_resources: Vec::new(),
        };
        let report = attribute_media_files(&root, &index).unwrap();
        assert_eq!(report.file_matches[0].status, MediaMatchStatus::Matched);
        assert_eq!(report.file_matches[0].candidates[0].relative_path, "msg/file/2026-12/proposal.pdf");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_symlinked_media_tree() {
        let root = temp_root();
        let outside = temp_root();
        fs::write(outside.join("secret.dat"), b"secret").unwrap();
        fs::create_dir_all(root.join("msg")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("msg/attach")).unwrap();
        let index = NativeMessageResourceRead {
            resources: Vec::new(),
            details: Vec::new(),
            skipped_oversized_rows: 0,
            skipped_invalid_rows: 0,
            total_packed_info_bytes: 0,
            chat_name_map_entries: 0,
            voice_resources: Vec::new(),
        };
        let report = attribute_media_files(&root, &index).unwrap();
        assert_eq!(report.scanned_file_count, 0);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }
}
