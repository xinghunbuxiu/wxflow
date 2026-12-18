//! Read-only discovery and key derivation for versioned WeChat media caches.
//!
//! This module is deliberately separate from SQLCipher database credentials.
//! UIN discovery is conservative: only statistic filenames matching
//! `key_<decimal UIN>_*.statistic` are accepted. No key material is persisted.

use std::{
    fs,
    path::{Path, PathBuf},
};
use md5::{Digest, Md5};
use serde::Serialize;
use zeroize::{Zeroize, ZeroizeOnDrop};

const MAX_STATISTIC_FILES: usize = 256;
const MAX_SCAN_DEPTH: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaAccountMetadata {
    /// Account directory name, retained exactly for traceability.
    pub account_directory: String,
    /// Possible account names are kept as candidates; directory naming alone
    /// cannot prove whether a trailing numeric suffix belongs to the wxid.
    pub account_name_candidates: Vec<AccountNameCandidate>,
    pub uin_candidates: Vec<UinCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountNameCandidate {
    pub value: String,
    pub derivation: AccountNameDerivation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountNameDerivation {
    ExactDirectoryName,
    NumericSuffixRemovedCandidate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UinCandidate {
    pub value: String,
    pub source_file: String,
}

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct MediaCacheKey([u8; 16]);

impl MediaCacheKey {
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl std::fmt::Debug for MediaCacheKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MediaCacheKey([REDACTED])")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaDatV2Header {
    pub xor_tail_length: usize,
    pub aes_prefix_length: usize,
}

/// Discover candidate UIN values from account-local statistic filenames.
/// This does not read file contents or inspect process memory.
pub fn discover_media_account_metadata(account_root: &Path) -> Result<MediaAccountMetadata, String> {
    let metadata = fs::symlink_metadata(account_root)
        .map_err(|e| format!("读取微信账号目录失败: {e}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err("账号目录必须是普通目录，拒绝符号链接".to_owned());
    }
    let canonical_root = account_root.canonicalize()
        .map_err(|e| format!("解析微信账号目录失败: {e}"))?;

    let account_directory = canonical_root.file_name()
        .map(|v| v.to_string_lossy().into_owned())
        .ok_or_else(|| "账号目录缺少名称".to_owned())?;
    let account_name_candidates = account_name_candidates(&account_directory);

    let mut pending = vec![(canonical_root.clone(), 0usize)];
    let mut candidates = std::collections::BTreeMap::<String, String>::new();
    let mut scanned = 0usize;

    while let Some((directory, depth)) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(v) => v,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(v) => v,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() && depth < MAX_SCAN_DEPTH {
                let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
                if depth == 0 || name.contains("statistic") || name == "statistics" {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().map(|v| v.to_string_lossy()) else {
                continue;
            };
            let Some(uin) = parse_statistic_uin(&file_name) else {
                continue;
            };
            scanned += 1;
            if scanned > MAX_STATISTIC_FILES {
                return Err("UIN 统计文件数量超过安全扫描上限".to_owned());
            }
            let canonical_file = match path.canonicalize() {
                Ok(v) if v.starts_with(&canonical_root) => v,
                _ => continue,
            };
            let relative = canonical_file.strip_prefix(&canonical_root)
                .unwrap_or(&canonical_file).to_string_lossy().replace('\\', "/");
            candidates.entry(uin).or_insert(relative);
        }
    }

    let uin_candidates = candidates.into_iter()
        .map(|(value, source_file)| UinCandidate { value, source_file })
        .collect();

    Ok(MediaAccountMetadata {
        account_directory,
        account_name_candidates,
        uin_candidates,
    })
}

/// Keep the exact directory name and, when applicable, a second candidate
/// without the trailing numeric suffix. The caller must validate which one
/// matches the installed WeChat version and media fixture.
pub fn account_name_candidates(value: &str) -> Vec<AccountNameCandidate> {
    let mut candidates = vec![AccountNameCandidate {
        value: value.to_owned(),
        derivation: AccountNameDerivation::ExactDirectoryName,
    }];
    if let Some((base, suffix)) = value.rsplit_once('_') {
        if !base.is_empty() && !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            candidates.push(AccountNameCandidate {
                value: base.to_owned(),
                derivation: AccountNameDerivation::NumericSuffixRemovedCandidate,
            });
        }
    }
    candidates
}

fn parse_statistic_uin(file_name: &str) -> Option<String> {
    let lower = file_name.to_ascii_lowercase();
    let rest = lower.strip_prefix("key_")?;
    let (digits, suffix) = rest.split_once('_')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !suffix.ends_with(".statistic") {
        return None;
    }
    // Keep decimal identity canonical without integer overflow.
    let canonical = digits.trim_start_matches('0');
    Some(if canonical.is_empty() { "0" } else { canonical }.to_owned())
}

/// Derive the reported WeChat 4.1.9 image-DAT V2 AES key.
/// The first 16 lowercase MD5 hex characters are used as 16 ASCII bytes,
/// not as the first 16 raw digest bytes.
pub fn derive_image_dat_v2_key(uin: &str, account_name: &str) -> Result<MediaCacheKey, String> {
    if uin.is_empty() || !uin.bytes().all(|b| b.is_ascii_digit()) {
        return Err("UIN 必须是十进制数字字符串".to_owned());
    }
    if account_name.trim().is_empty() || account_name.contains('/') || account_name.contains('\\') {
        return Err("微信账号名无效".to_owned());
    }
    let mut input = format!("{uin}{account_name}");
    let digest = Md5::digest(input.as_bytes());
    input.zeroize();
    let mut hex = String::with_capacity(32);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    let mut key = [0u8; 16];
    key.copy_from_slice(&hex.as_bytes()[..16]);
    hex.zeroize();
    Ok(MediaCacheKey(key))
}

pub fn image_dat_v2_xor_byte(uin: &str) -> Result<u8, String> {
    if uin.is_empty() || !uin.bytes().all(|b| b.is_ascii_digit()) {
        return Err("UIN 必须是十进制数字字符串".to_owned());
    }
    let value = uin.parse::<u64>().map_err(|_| "UIN 超出支持范围".to_owned())?;
    Ok((value & 0xff) as u8)
}

/// Parse the fixed 15-byte DAT V2 header and validate the segment lengths.
pub fn parse_image_dat_v2_header(bytes: &[u8], file_size: usize) -> Result<MediaDatV2Header, String> {
    if bytes.len() < 15 || file_size < 15 || bytes.len() < 15 {
        return Err("DAT V2 文件头不足 15 字节".to_owned());
    }
    if bytes[0] != 0x07 || bytes[1] != 0x08 || bytes[2] != b'V' || bytes[3] != b'2'
        || bytes[4] != 0x08 || bytes[5] != 0x07 {
        return Err("DAT 文件头签名不匹配，不能按 V2 格式解密".to_owned());
    }
    let xor_tail_length = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]) as usize;
    let aes_prefix_length = file_size.checked_sub(15)
        .and_then(|v| v.checked_sub(xor_tail_length))
        .ok_or_else(|| "DAT V2 分段长度超出文件边界".to_owned())?;
    if aes_prefix_length == 0 || aes_prefix_length % 16 != 0 {
        return Err("DAT V2 AES 段长度无效".to_owned());
    }
    Ok(MediaDatV2Header { xor_tail_length, aes_prefix_length })
}


/// Decode one bounded DAT V2 payload. The returned bytes remain untrusted:
/// callers must validate the image signature and, where available, resource digest.
pub fn decode_image_dat_v2(bytes: &[u8], key: &MediaCacheKey, xor_byte: u8) -> Result<Vec<u8>, String> {
    use aes::Aes128;
    use aes::cipher::{BlockDecrypt, KeyInit, generic_array::GenericArray};

    const MAX_DAT_BYTES: usize = 64 * 1024 * 1024;
    if bytes.len() > MAX_DAT_BYTES {
        return Err("DAT 文件超过 64 MiB 安全上限".to_owned());
    }
    let header = parse_image_dat_v2_header(bytes, bytes.len())?;
    let aes_start = 15usize;
    let aes_end = aes_start.checked_add(header.aes_prefix_length)
        .ok_or_else(|| "DAT V2 AES 段长度溢出".to_owned())?;
    let tail_end = aes_end.checked_add(header.xor_tail_length)
        .ok_or_else(|| "DAT V2 XOR 段长度溢出".to_owned())?;
    if tail_end != bytes.len() {
        return Err("DAT V2 分段长度与文件长度不一致".to_owned());
    }

    let cipher = Aes128::new_from_slice(key.as_bytes())
        .map_err(|_| "DAT V2 AES 密钥长度无效".to_owned())?;
    let mut output = bytes[aes_start..aes_end].to_vec();
    for block in output.chunks_exact_mut(16) {
        cipher.decrypt_block(GenericArray::from_mut_slice(block));
    }

    let padding = *output.last().ok_or_else(|| "DAT V2 AES 数据为空".to_owned())? as usize;
    if padding == 0 || padding > 16 || padding > output.len() {
        output.zeroize();
        return Err("DAT V2 AES PKCS#7 填充无效".to_owned());
    }
    let padding_start = output.len() - padding;
    if output[padding_start..].iter().any(|byte| *byte as usize != padding) {
        output.zeroize();
        return Err("DAT V2 AES PKCS#7 填充校验失败".to_owned());
    }
    output.truncate(padding_start);
    output.reserve(header.xor_tail_length);
    output.extend(bytes[aes_end..tail_end].iter().map(|byte| byte ^ xor_byte));
    Ok(output)
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecodedImageFormat {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
}

/// Validate common image signatures only. This is not a full decoder and does
/// not establish that the file belongs to a particular message.
pub fn detect_decoded_image_format(bytes: &[u8]) -> Option<DecodedImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(DecodedImageFormat::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(DecodedImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(DecodedImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(DecodedImageFormat::Webp)
    } else if bytes.starts_with(b"BM") {
        Some(DecodedImageFormat::Bmp)
    } else {
        None
    }
}


#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedMediaImage {
    pub format: DecodedImageFormat,
    pub bytes: Vec<u8>,
}

/// Decode and require a recognized image signature. Message/resource ownership
/// still needs an independent digest or index match before exposing the image.
pub fn decode_validated_image_dat_v2(
    bytes: &[u8],
    key: &MediaCacheKey,
    xor_byte: u8,
) -> Result<DecodedMediaImage, String> {
    let mut decoded = decode_image_dat_v2(bytes, key, xor_byte)?;
    match detect_decoded_image_format(&decoded) {
        Some(format) => Ok(DecodedMediaImage { format, bytes: decoded }),
        None => {
            decoded.zeroize();
            Err("DAT 解码结果不匹配支持的图片签名".to_owned())
        }
    }
}


/// Read and decode one account-local DAT file without following symlinks.
/// The caller supplies the account-name candidate explicitly because directory
/// suffix conventions vary between WeChat installations.
pub fn decode_image_dat_v2_file(
    account_root: &Path,
    relative_path: &str,
    uin: &str,
    account_name: &str,
) -> Result<DecodedMediaImage, String> {
    use std::io::Read;
    const MAX_DAT_BYTES: u64 = 64 * 1024 * 1024;
    let relative = Path::new(relative_path);
    if relative.as_os_str().is_empty() || relative.is_absolute()
        || relative.components().any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err("媒体文件路径必须是账号目录内的相对路径".to_owned());
    }
    let root_meta = fs::symlink_metadata(account_root)
        .map_err(|error| format!("检查微信账号目录失败: {error}"))?;
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Err("微信账号目录必须是普通目录".to_owned());
    }
    let root = account_root.canonicalize()
        .map_err(|error| format!("解析微信账号目录失败: {error}"))?;
    let mut source = root.clone();
    let components: Vec<_> = relative.components().collect();
    let mut source_meta = None;
    for (index, component) in components.iter().enumerate() {
        source.push(component.as_os_str());
        let metadata = fs::symlink_metadata(&source)
            .map_err(|error| format!("检查 DAT 路径组件失败: {error}"))?;
        if metadata.file_type().is_symlink() {
            return Err("DAT 路径包含符号链接，拒绝读取".to_owned());
        }
        let is_last = index + 1 == components.len();
        if (!is_last && !metadata.is_dir()) || (is_last && !metadata.is_file()) {
            return Err("DAT 路径组件类型无效".to_owned());
        }
        if is_last { source_meta = Some(metadata); }
    }
    let source_meta = source_meta.ok_or_else(|| "DAT 文件路径为空".to_owned())?;
    if source_meta.len() > MAX_DAT_BYTES {
        return Err("DAT 文件超过 64 MiB 安全上限".to_owned());
    }
    let canonical_source = source.canonicalize()
        .map_err(|error| format!("解析 DAT 文件路径失败: {error}"))?;
    if !canonical_source.starts_with(&root) {
        return Err("DAT 文件越过微信账号目录边界".to_owned());
    }
    let mut file = fs::File::open(&canonical_source)
        .map_err(|error| format!("打开 DAT 文件失败: {error}"))?;
    let mut encoded = Vec::with_capacity(source_meta.len() as usize);
    file.take(MAX_DAT_BYTES + 1).read_to_end(&mut encoded)
        .map_err(|error| format!("读取 DAT 文件失败: {error}"))?;
    if encoded.len() as u64 > MAX_DAT_BYTES {
        encoded.zeroize();
        return Err("DAT 文件超过 64 MiB 安全上限".to_owned());
    }
    let key = derive_image_dat_v2_key(uin, account_name)?;
    let xor = image_dat_v2_xor_byte(uin)?;
    let result = decode_validated_image_dat_v2(&encoded, &key, xor);
    encoded.zeroize();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, fs};

    fn temp_root() -> PathBuf {
        let p = env::temp_dir().join(format!("wxflow-media-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn discovers_uin_candidates_from_statistic_filenames_only() {
        let root = temp_root().join("wxid_abc_123456");
        fs::create_dir_all(root.join("statistics")).unwrap();
        fs::write(root.join("statistics/key_99887766_session.statistic"), b"").unwrap();
        fs::write(root.join("statistics/key_99887766_other.statistic"), b"").unwrap();
        fs::write(root.join("statistics/key_not-a-uin_x.statistic"), b"").unwrap();
        fs::write(root.join("statistics/unrelated.statistic"), b"").unwrap();

        let found = discover_media_account_metadata(&root).unwrap();
        assert_eq!(found.account_directory, "wxid_abc_123456");
        assert_eq!(found.account_name_candidates.len(), 2);
        assert_eq!(found.account_name_candidates[0].value, "wxid_abc_123456");
        assert_eq!(found.account_name_candidates[1].value, "wxid_abc");
        assert_eq!(found.uin_candidates.len(), 1);
        assert_eq!(found.uin_candidates[0].value, "99887766");
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }

    #[test]
    fn preserves_full_account_name_and_also_offers_suffix_candidate() {
        let candidates = account_name_candidates("wxid_abc_123456");
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].value, "wxid_abc_123456");
        assert_eq!(candidates[1].value, "wxid_abc");
        assert_eq!(candidates[1].derivation, AccountNameDerivation::NumericSuffixRemovedCandidate);
    }

    #[test]
    fn does_not_strip_non_numeric_account_suffixes() {
        let candidates = account_name_candidates("wxid_abc_extra");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].value, "wxid_abc_extra");
    }

    #[test]
    fn derives_ascii_hex_key_and_xor_byte() {
        let key = derive_image_dat_v2_key("123456", "wxid_demo").unwrap();
        let expected = format!("{:x}", Md5::digest(b"123456wxid_demo"));
        assert_eq!(key.as_bytes(), &expected.as_bytes()[..16]);
        assert_eq!(image_dat_v2_xor_byte("123456").unwrap(), 0x40);
        assert!(format!("{key:?}").contains("REDACTED"));
    }

    #[test]
    fn parses_v2_header_and_rejects_bad_lengths() {
        let mut header = [0u8; 15];
        header[..6].copy_from_slice(&[0x07, 0x08, b'V', b'2', 0x08, 0x07]);
        header[10..14].copy_from_slice(&16u32.to_le_bytes());
        let parsed = parse_image_dat_v2_header(&header, 15 + 32 + 16).unwrap();
        assert_eq!(parsed.aes_prefix_length, 32);
        assert_eq!(parsed.xor_tail_length, 16);
        assert!(parse_image_dat_v2_header(&header, 15 + 16 + 17).is_err());
    }


    #[test]
    fn decodes_v2_aes_prefix_and_xor_tail() {
        use aes::Aes128;
        use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};

        let key = derive_image_dat_v2_key("123456", "wxid_demo").unwrap();
        let xor = image_dat_v2_xor_byte("123456").unwrap();
        let plaintext = b"wxflow-media-fixture";
        let padding = 16 - (plaintext.len() % 16);
        let mut padded = plaintext.to_vec();
        padded.extend(std::iter::repeat(padding as u8).take(padding));
        let cipher = Aes128::new_from_slice(key.as_bytes()).unwrap();
        for block in padded.chunks_exact_mut(16) {
            cipher.encrypt_block(GenericArray::from_mut_slice(block));
        }
        let tail = b"tail-bytes";
        let mut encoded = vec![0u8; 15];
        encoded[..6].copy_from_slice(&[0x07, 0x08, b'V', b'2', 0x08, 0x07]);
        encoded[10..14].copy_from_slice(&(tail.len() as u32).to_le_bytes());
        encoded.extend(padded);
        encoded.extend(tail.iter().map(|byte| byte ^ xor));

        let decoded = decode_image_dat_v2(&encoded, &key, xor).unwrap();
        assert_eq!(decoded, [plaintext.as_slice(), tail.as_slice()].concat());
    }

    #[test]
    fn rejects_invalid_pkcs7_padding() {
        let key = derive_image_dat_v2_key("123456", "wxid_demo").unwrap();
        let mut encoded = vec![0u8; 15];
        encoded[..6].copy_from_slice(&[0x07, 0x08, b'V', b'2', 0x08, 0x07]);
        encoded.extend([0u8; 16]);
        assert!(decode_image_dat_v2(&encoded, &key, 0).is_err());
    }


    #[test]
    fn recognizes_common_image_signatures_and_rejects_unknown_bytes() {
        assert_eq!(detect_decoded_image_format(b"\x89PNG\r\n\x1a\nrest"), Some(DecodedImageFormat::Png));
        assert_eq!(detect_decoded_image_format(&[0xff, 0xd8, 0xff, 0]), Some(DecodedImageFormat::Jpeg));
        assert_eq!(detect_decoded_image_format(b"GIF89a"), Some(DecodedImageFormat::Gif));
        assert_eq!(detect_decoded_image_format(b"RIFF0000WEBP"), Some(DecodedImageFormat::Webp));
        assert_eq!(detect_decoded_image_format(b"BMxx"), Some(DecodedImageFormat::Bmp));
        assert_eq!(detect_decoded_image_format(b"not an image"), None);
    }


    #[test]
    fn validated_decoder_rejects_non_image_plaintext() {
        use aes::Aes128;
        use aes::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};

        let key = derive_image_dat_v2_key("123456", "wxid_demo").unwrap();
        let mut padded = b"not an image".to_vec();
        let pad = 16 - padded.len() % 16;
        padded.extend(std::iter::repeat(pad as u8).take(pad));
        let cipher = Aes128::new_from_slice(key.as_bytes()).unwrap();
        for block in padded.chunks_exact_mut(16) {
            cipher.encrypt_block(GenericArray::from_mut_slice(block));
        }
        let mut encoded = vec![0u8; 15];
        encoded[..6].copy_from_slice(&[0x07, 0x08, b'V', b'2', 0x08, 0x07]);
        encoded.extend(padded);
        assert!(decode_validated_image_dat_v2(&encoded, &key, 0).is_err());
    }

    #[test]
    fn rejects_traversal_paths_for_dat_file_decode() {
        let root = temp_root();
        assert!(decode_image_dat_v2_file(&root, "../outside.dat", "123456", "wxid_demo").is_err());
        assert!(decode_image_dat_v2_file(&root, "/tmp/outside.dat", "123456", "wxid_demo").is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_symlink_in_intermediate_dat_path_component() {
        let root = temp_root();
        let outside = temp_root();
        fs::write(outside.join("image.dat"), b"not-a-real-dat").unwrap();
        fs::create_dir_all(root.join("msg")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("msg/attach")).unwrap();
            assert!(decode_image_dat_v2_file(&root, "msg/attach/image.dat", "123456", "wxid_demo").is_err());
        }
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }

    #[test]
    fn rejects_symlink_account_roots() {
        let root = temp_root();
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        #[cfg(unix)]
        {
            let link = root.join("link");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(discover_media_account_metadata(&link).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
