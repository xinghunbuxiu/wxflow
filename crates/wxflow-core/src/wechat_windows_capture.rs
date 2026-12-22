//! Explicit, read-only database-key capture for the official Windows WeChat 4.x client.
//!
//! Nothing in this module runs at startup. The desktop command calls it only
//! after a user asks to capture a key. It opens an already-running Weixin.exe,
//! reads committed readable regions, extracts bounded WCDB cipher candidates,
//! and accepts a candidate only after wxflow opens one of the user's encrypted
//! databases through its normal snapshot/SQLCipher validation path.

use std::{path::Path, time::Duration};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsDatabaseKeyCapture {
    pub key_candidate: String,
    pub pid: u32,
    pub elapsed_ms: u64,
    pub target_address: usize,
    pub target_kind: String,
    pub verified_account_id: String,
    pub verified_database: String,
    pub encrypted_database_count: usize,
}

pub fn capture_database_key(
    requested_pid: Option<u32>,
    cache_root: &Path,
    timeout: Duration,
) -> Result<WindowsDatabaseKeyCapture, String> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        platform::capture(requested_pid, cache_root, timeout)
    }
    #[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
    {
        let _ = (requested_pid, cache_root, timeout);
        Err("Windows 微信数据库密钥捕获只支持 Windows x64".to_owned())
    }
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const CONFIG_CIPHER_NAME: &[u8] = b"com.Tencent.WCDB.Config.Cipher";
#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
const CONFIG_XOR_MASK: [u8; 32] = [
    0xd2, 0xc7, 0x44, 0x24, 0x58, 0x02, 0x00, 0x00, 0x00, 0x48, 0x89, 0x44, 0x24, 0x50, 0x48, 0x8b,
    0x45, 0x00, 0x48, 0x84, 0x4c, 0x24, 0x48, 0x48, 0x89, 0x44, 0x25, 0x40, 0x48, 0x58, 0x4c, 0x24,
];
#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
const MAX_LITERAL_HEX: usize = 192;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const MAX_CANDIDATES: usize = 256;

#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
fn is_hex(byte: u8) -> bool {
    byte.is_ascii_hexdigit()
}

#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
fn plausible_key(hex: &[u8]) -> bool {
    if hex.len() != 64 || !hex.iter().all(|byte| is_hex(*byte)) {
        return false;
    }
    let mut decoded = [0u8; 32];
    for (index, pair) in hex.chunks_exact(2).enumerate() {
        let high = (pair[0] as char).to_digit(16).unwrap_or(0) as u8;
        let low = (pair[1] as char).to_digit(16).unwrap_or(0) as u8;
        decoded[index] = high << 4 | low;
    }
    if decoded.iter().all(|byte| *byte == 0) || decoded.iter().all(|byte| *byte == 0xff) {
        return false;
    }
    let mut distinct = [false; 256];
    for byte in decoded {
        distinct[byte as usize] = true;
    }
    distinct.into_iter().filter(|present| *present).count() >= 15
}

#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
fn candidate_tokens(run: &[u8]) -> Vec<String> {
    if run.len() < 64 || run.len() > MAX_LITERAL_HEX || !run.iter().all(|byte| is_hex(*byte)) {
        return Vec::new();
    }
    let mut starts = vec![0usize];
    if run.len() > 96 {
        starts.extend((0..=run.len() - 64).step_by(32));
        starts.push(run.len() - 64);
    }
    starts.sort_unstable();
    starts.dedup();

    let mut result = Vec::new();
    for start in starts {
        let Some(key) = run.get(start..start + 64) else {
            continue;
        };
        if !plausible_key(key) {
            continue;
        }
        if let Some(with_salt) = run.get(start..start + 96) {
            let token = String::from_utf8_lossy(with_salt).to_ascii_lowercase();
            if !result.contains(&token) {
                result.push(token);
            }
        }
        let token = String::from_utf8_lossy(key).to_ascii_lowercase();
        if !result.contains(&token) {
            result.push(token);
        }
    }
    result
}

#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
fn literal_runs(bytes: &[u8]) -> Vec<&[u8]> {
    let mut runs = Vec::new();
    let mut index = 0usize;
    while index + 3 <= bytes.len() {
        if matches!(bytes[index], b'x' | b'X') && bytes[index + 1] == b'\'' {
            let start = index + 2;
            let mut end = start;
            while end < bytes.len() && end - start <= MAX_LITERAL_HEX && is_hex(bytes[end]) {
                end += 1;
            }
            if end < bytes.len()
                && bytes[end] == b'\''
                && (64..=MAX_LITERAL_HEX).contains(&(end - start))
            {
                runs.push(&bytes[start..end]);
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    runs
}

#[cfg(any(all(target_os = "windows", target_arch = "x86_64"), test))]
fn decode_config_blob(blob: &[u8]) -> Vec<String> {
    if blob.is_empty() || blob.len() > 1024 {
        return Vec::new();
    }
    let decoded: Vec<u8> = blob
        .iter()
        .enumerate()
        .map(|(index, byte)| byte ^ CONFIG_XOR_MASK[index % CONFIG_XOR_MASK.len()])
        .collect();
    literal_runs(&decoded)
        .into_iter()
        .flat_map(candidate_tokens)
        .collect()
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
mod platform {
    use std::{
        collections::HashSet,
        ffi::c_void,
        mem::size_of,
        path::Path,
        time::{Duration, Instant},
    };

    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            Diagnostics::Debug::ReadProcessMemory,
            Memory::{
                VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE,
                PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD,
                PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
            },
            Threading::{OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
        },
    };
    use zeroize::Zeroize;

    use super::{
        candidate_tokens, decode_config_blob, literal_runs, WindowsDatabaseKeyCapture,
        CONFIG_CIPHER_NAME, MAX_CANDIDATES,
    };

    const MAX_USER_ADDRESS: usize = 0x0000_8000_0000_0000;
    const MAX_REGION_SIZE: usize = 500 * 1024 * 1024;
    const CHUNK_SIZE: usize = 2 * 1024 * 1024;

    #[derive(Clone, Copy)]
    struct Region {
        base: usize,
        size: usize,
    }

    struct ProcessHandle(HANDLE);

    impl Drop for ProcessHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    #[derive(Debug, Clone)]
    struct Candidate {
        token: String,
        address: usize,
        kind: &'static str,
    }

    pub(super) fn capture(
        requested_pid: Option<u32>,
        cache_root: &Path,
        timeout: Duration,
    ) -> Result<WindowsDatabaseKeyCapture, String> {
        let started = Instant::now();
        let timeout = timeout.clamp(Duration::from_secs(10), Duration::from_secs(300));
        let discovered = crate::wechat_key_acquisition::discover_wechat_processes()?;
        if discovered.is_empty() {
            return Err("未检测到已登录的 WeChat.exe / Weixin.exe，请先打开官方微信".to_owned());
        }
        let pids: Vec<u32> = match requested_pid {
            Some(pid) if discovered.iter().any(|process| process.pid == pid) => vec![pid],
            Some(_) => return Err("指定进程不是当前检测到的官方微信主进程".to_owned()),
            None => discovered.into_iter().map(|process| process.pid).collect(),
        };

        let mut access_errors = Vec::new();
        let mut saw_candidate = false;
        let mut last_validation_error = None;
        for pid in pids {
            check_timeout(started, timeout)?;
            let scanner = match Scanner::open(pid, started, timeout) {
                Ok(scanner) => scanner,
                Err(error) => {
                    access_errors.push(format!("PID {pid}: {error}"));
                    continue;
                }
            };
            let mut candidates = scanner.config_candidates()?;
            candidates.extend(scanner.legacy_candidates()?);
            dedupe_candidates(&mut candidates);
            for mut candidate in candidates {
                check_timeout(started, timeout)?;
                saw_candidate = true;
                match crate::wechat_macos_clone::verify_captured_database_key(
                    &candidate.token,
                    cache_root,
                ) {
                    Ok(verified) => {
                        return Ok(WindowsDatabaseKeyCapture {
                            key_candidate: candidate.token,
                            pid,
                            elapsed_ms: u64::try_from(started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                            target_address: candidate.address,
                            target_kind: candidate.kind.to_owned(),
                            verified_account_id: verified.account_id,
                            verified_database: verified.database_relative_path,
                            encrypted_database_count: verified.encrypted_database_count,
                        });
                    }
                    Err(error) => {
                        candidate.token.zeroize();
                        last_validation_error = Some(error);
                    }
                }
            }
        }

        if !access_errors.is_empty() && !saw_candidate {
            return Err(format!(
                "无法读取当前微信进程；请确认 wxflow 与微信由同一 Windows 用户运行。{}",
                access_errors.join("；")
            ));
        }
        if let Some(error) = last_validation_error {
            return Err(format!(
                "已找到密钥候选，但没有候选通过本机微信数据库校验：{error}"
            ));
        }
        Err("未在当前微信进程中找到可验证的数据库密钥；可能是微信版本内存布局已变化".to_owned())
    }

    fn check_timeout(started: Instant, timeout: Duration) -> Result<(), String> {
        if started.elapsed() >= timeout {
            Err(format!(
                "Windows 微信密钥扫描超时（{} 秒）",
                timeout.as_secs()
            ))
        } else {
            Ok(())
        }
    }

    fn dedupe_candidates(candidates: &mut Vec<Candidate>) {
        let mut seen = HashSet::new();
        candidates.retain(|candidate| seen.insert(candidate.token.clone()));
        candidates.truncate(MAX_CANDIDATES);
    }

    struct Scanner {
        handle: ProcessHandle,
        regions: Vec<Region>,
        started: Instant,
        timeout: Duration,
    }

    impl Scanner {
        fn open(pid: u32, started: Instant, timeout: Duration) -> Result<Self, String> {
            let handle =
                unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
            if handle.is_null() {
                return Err("OpenProcess 被拒绝".to_owned());
            }
            let handle = ProcessHandle(handle);
            let regions = readable_regions(handle.0);
            if regions.is_empty() {
                return Err("没有可读取的进程内存区域".to_owned());
            }
            Ok(Self {
                handle,
                regions,
                started,
                timeout,
            })
        }

        fn check(&self) -> Result<(), String> {
            check_timeout(self.started, self.timeout)
        }

        fn config_candidates(&self) -> Result<Vec<Candidate>, String> {
            let mut needle_addresses = HashSet::new();
            self.scan_chunks(CONFIG_CIPHER_NAME.len() - 1, |base, data| {
                for offset in find_all(data, CONFIG_CIPHER_NAME) {
                    needle_addresses.insert(base.saturating_add(offset));
                }
                Ok(needle_addresses.len() < 256)
            })?;
            if needle_addresses.is_empty() {
                return Ok(Vec::new());
            }

            let patterns: Vec<Vec<u8>> = needle_addresses
                .iter()
                .map(|address| {
                    let mut pattern = Vec::with_capacity(16);
                    pattern.extend_from_slice(&address.to_le_bytes());
                    pattern.extend_from_slice(&(CONFIG_CIPHER_NAME.len() as u64).to_le_bytes());
                    pattern
                })
                .collect();
            let mut seen_objects = HashSet::new();
            let mut candidates = Vec::new();
            self.scan_chunks(0x80, |base, data| {
                for pattern in &patterns {
                    for offset in find_all(data, pattern) {
                        if candidates.len() >= MAX_CANDIDATES {
                            return Ok(false);
                        }
                        let Some(node_address) = base
                            .checked_add(offset)
                            .and_then(|value| value.checked_sub(0x10))
                        else {
                            continue;
                        };
                        let Some(node) = read_memory(self.handle.0, node_address, 0x50) else {
                            continue;
                        };
                        if node.len() < 0x40 {
                            continue;
                        }
                        let name_pointer = read_u64(&node, 0x10) as usize;
                        let name_length = read_u64(&node, 0x18) as usize;
                        if !needle_addresses.contains(&name_pointer)
                            || name_length != CONFIG_CIPHER_NAME.len()
                        {
                            continue;
                        }
                        let object = read_u64(&node, 0x28) as usize;
                        if !valid_user_pointer(object) || !seen_objects.insert(object) {
                            continue;
                        }
                        let Some(blob_record) =
                            read_memory(self.handle.0, object.saturating_add(0x88), 0x28)
                        else {
                            continue;
                        };
                        let data_pointer = read_u64(&blob_record, 0x08) as usize;
                        let data_length = read_u64(&blob_record, 0x10) as usize;
                        if !valid_user_pointer(data_pointer)
                            || data_length == 0
                            || data_length > 1024
                        {
                            continue;
                        }
                        let Some(blob) = read_memory(self.handle.0, data_pointer, data_length)
                        else {
                            continue;
                        };
                        for token in decode_config_blob(&blob) {
                            candidates.push(Candidate {
                                token,
                                address: object,
                                kind: "wcdb-config-cipher",
                            });
                        }
                    }
                }
                Ok(candidates.len() < MAX_CANDIDATES)
            })?;
            Ok(candidates)
        }

        fn legacy_candidates(&self) -> Result<Vec<Candidate>, String> {
            let mut candidates = Vec::new();
            self.scan_chunks(200, |base, data| {
                for run in literal_runs(data).into_iter().filter(|run| run.len() >= 96) {
                    for token in candidate_tokens(run) {
                        candidates.push(Candidate {
                            token,
                            address: base,
                            kind: "legacy-key-literal",
                        });
                        if candidates.len() >= MAX_CANDIDATES {
                            return Ok(false);
                        }
                    }
                }
                Ok(true)
            })?;
            Ok(candidates)
        }

        fn scan_chunks(
            &self,
            overlap: usize,
            mut inspect: impl FnMut(usize, &[u8]) -> Result<bool, String>,
        ) -> Result<(), String> {
            for region in &self.regions {
                let mut offset = 0usize;
                let mut tail = Vec::new();
                let mut tail_base = region.base;
                while offset < region.size {
                    self.check()?;
                    let requested = CHUNK_SIZE.min(region.size - offset);
                    let chunk_address = region.base.saturating_add(offset);
                    let chunk =
                        read_memory(self.handle.0, chunk_address, requested).unwrap_or_default();
                    let data_base = if tail.is_empty() {
                        chunk_address
                    } else {
                        tail_base
                    };
                    let mut data = Vec::with_capacity(tail.len() + chunk.len());
                    data.extend_from_slice(&tail);
                    data.extend_from_slice(&chunk);
                    if !data.is_empty() && !inspect(data_base, &data)? {
                        return Ok(());
                    }
                    if overlap > 0 && !data.is_empty() {
                        let keep = overlap.min(data.len());
                        tail.clear();
                        tail.extend_from_slice(&data[data.len() - keep..]);
                        tail_base = data_base + data.len() - keep;
                    } else {
                        tail.clear();
                    }
                    offset = offset.saturating_add(requested);
                }
            }
            Ok(())
        }
    }

    fn valid_user_pointer(address: usize) -> bool {
        (0x10000..MAX_USER_ADDRESS).contains(&address)
    }

    fn readable_regions(handle: HANDLE) -> Vec<Region> {
        let mut regions = Vec::new();
        let mut address = 0usize;
        while address < MAX_USER_ADDRESS {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            let queried = unsafe {
                VirtualQueryEx(
                    handle,
                    address as *const c_void,
                    &mut info,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if queried == 0 {
                break;
            }
            let base = info.BaseAddress as usize;
            let next = base.saturating_add(info.RegionSize);
            if info.State == MEM_COMMIT
                && info.RegionSize > 0
                && info.RegionSize < MAX_REGION_SIZE
                && readable_protection(info.Protect)
            {
                regions.push(Region {
                    base,
                    size: info.RegionSize,
                });
            }
            if next <= address {
                break;
            }
            address = next;
        }
        regions
    }

    fn readable_protection(protection: u32) -> bool {
        if protection & (PAGE_GUARD | PAGE_NOACCESS) != 0 {
            return false;
        }
        matches!(
            protection & 0xff,
            PAGE_READONLY
                | PAGE_READWRITE
                | PAGE_WRITECOPY
                | PAGE_EXECUTE
                | PAGE_EXECUTE_READ
                | PAGE_EXECUTE_READWRITE
                | PAGE_EXECUTE_WRITECOPY
        )
    }

    fn read_memory(handle: HANDLE, address: usize, size: usize) -> Option<Vec<u8>> {
        if size == 0 || !valid_user_pointer(address) {
            return None;
        }
        let mut buffer = vec![0u8; size];
        let mut bytes_read = 0usize;
        unsafe {
            ReadProcessMemory(
                handle,
                address as *const c_void,
                buffer.as_mut_ptr().cast::<c_void>(),
                size,
                &mut bytes_read,
            );
        }
        if bytes_read == 0 {
            None
        } else {
            buffer.truncate(bytes_read.min(size));
            Some(buffer)
        }
    }

    fn read_u64(bytes: &[u8], offset: usize) -> u64 {
        bytes
            .get(offset..offset + 8)
            .and_then(|value| value.try_into().ok())
            .map(u64::from_le_bytes)
            .unwrap_or(0)
    }

    fn find_all(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
        if needle.is_empty() || haystack.len() < needle.len() {
            return Vec::new();
        }
        haystack
            .windows(needle.len())
            .enumerate()
            .filter_map(|(index, window)| (window == needle).then_some(index))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn representative_key() -> String {
        (0u8..32).map(|value| format!("{value:02x}")).collect()
    }

    #[test]
    fn extracts_raw_and_salt_bound_candidates_from_observed_literal() {
        let key = representative_key();
        let salt = "a5".repeat(16);
        let run = format!("{key}{salt}");
        let tokens = candidate_tokens(run.as_bytes());
        assert_eq!(tokens.first().map(String::len), Some(96));
        assert!(tokens.contains(&key));
        assert!(tokens.contains(&run));
    }

    #[test]
    fn decodes_bounded_xored_wcdb_config_blob() {
        let literal = format!(
            "prefix x'{}{}' suffix",
            representative_key(),
            "3c".repeat(16)
        );
        let encoded: Vec<u8> = literal
            .as_bytes()
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ CONFIG_XOR_MASK[index % CONFIG_XOR_MASK.len()])
            .collect();
        let tokens = decode_config_blob(&encoded);
        assert!(tokens.iter().any(|token| token.len() == 64));
        assert!(tokens.iter().any(|token| token.len() == 96));
    }

    #[test]
    fn rejects_low_entropy_and_unbounded_literals() {
        assert!(candidate_tokens("00".repeat(32).as_bytes()).is_empty());
        assert!(candidate_tokens("ab".repeat(97).as_bytes()).is_empty());
        assert!(literal_runs(b"x'1234'").is_empty());
    }
}
