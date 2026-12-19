//! Native macOS ARM64 database-passphrase capture for wxflow.
//!
//! This is an independent implementation written against public macOS
//! debugging APIs and the SQLCipher call contract. It attaches to the user's
//! running WeChat process, installs a temporary software breakpoint at the
//! database key derivation entry (or the legacy key sink), reads the 32-byte
//! passphrase argument while the process is stopped, then restores the
//! original instruction and detaches.
//!
//! The returned value is the 32-byte raw SQLCipher passphrase encoded as 64
//! lowercase hexadecimal characters. It is not a derived page key.

use std::fmt;
use std::time::Duration;
use zeroize::Zeroizing;

pub const KEY_LENGTH: usize = 32;
pub const PBKDF2_ROUNDS: u64 = 256_000;
pub const DEFAULT_CAPTURE_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCaptureErrorKind {
    UnsupportedPlatform,
    InvalidRequest,
    NoSuchProcess,
    PermissionDenied,
    ProcessExited,
    AttachFailed,
    LocateFailed,
    PatchFailed,
    Timeout,
    KeyReadFailed,
    CleanupFailed,
    Internal,
}

impl KeyCaptureErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::InvalidRequest => "invalid_request",
            Self::NoSuchProcess => "no_such_process",
            Self::PermissionDenied => "permission_denied",
            Self::ProcessExited => "process_exited",
            Self::AttachFailed => "attach_failed",
            Self::LocateFailed => "locate_failed",
            Self::PatchFailed => "patch_failed",
            Self::Timeout => "timeout",
            Self::KeyReadFailed => "key_read_failed",
            Self::CleanupFailed => "cleanup_failed",
            Self::Internal => "internal_error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct KeyCaptureError {
    pub kind: KeyCaptureErrorKind,
    pub message: String,
}

impl KeyCaptureError {
    pub fn new(kind: KeyCaptureErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for KeyCaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for KeyCaptureError {}

pub struct CapturedDatabaseKey {
    hex: Zeroizing<String>,
    pub pid: u32,
    pub elapsed: Duration,
    pub target_module: String,
    pub target_address: u64,
    pub target_kind: &'static str,
}

impl CapturedDatabaseKey {
    pub fn expose_hex(&self) -> &str {
        &self.hex
    }
}

impl fmt::Debug for CapturedDatabaseKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CapturedDatabaseKey")
            .field("pid", &self.pid)
            .field("elapsed", &self.elapsed)
            .field("target_module", &self.target_module)
            .field("target_address", &format_args!("{:#x}", self.target_address))
            .field("target_kind", &self.target_kind)
            .field("key", &"[REDACTED]")
            .finish()
    }
}

#[cfg(not(any(all(target_os = "macos", target_arch = "aarch64"))))]
mod platform {
    use super::*;

    pub fn capture_database_key(
        _pid: u32,
        _timeout: Duration,
    ) -> Result<CapturedDatabaseKey, KeyCaptureError> {
        Err(KeyCaptureError::new(
            KeyCaptureErrorKind::UnsupportedPlatform,
            "原生数据库密钥捕获目前只支持 macOS Apple Silicon（ARM64）",
        ))
    }

    pub fn capture_database_key_with_ready<F: FnOnce()>(
        pid: u32,
        timeout: Duration,
        _on_ready: F,
    ) -> Result<CapturedDatabaseKey, KeyCaptureError> {
        capture_database_key(pid, timeout)
    }

    pub fn process_exists(_pid: u32) -> bool {
        false
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod platform {
    use super::*;

    use std::collections::{HashMap, HashSet};
    use std::ffi::CStr;
    use std::slice;
    use std::time::Instant;

    use mach2::kern_return::KERN_SUCCESS;
    use mach2::mach_port::mach_port_deallocate;
    use mach2::mach_types::{task_t, thread_act_array_t, thread_t};
    use mach2::message::mach_msg_type_number_t;
    use mach2::port::mach_port_t;
    use mach2::structs::arm_thread_state64_t;
    use mach2::thread_act::{thread_get_state, thread_set_state};
    use mach2::traps::{mach_task_self, task_for_pid};
    use mach2::vm::{mach_vm_protect, mach_vm_read_overwrite, mach_vm_region, mach_vm_write};
    use mach2::vm_region::{vm_region_basic_info_64, VM_REGION_BASIC_INFO_64};
    use mach2::vm_types::{integer_t, mach_vm_address_t, mach_vm_size_t, vm_offset_t};
    use zeroize::Zeroize;

    extern "C" {
        fn proc_regionfilename(
            pid: libc::c_int,
            address: u64,
            buffer: *mut libc::c_void,
            buffersize: u32,
        ) -> libc::c_int;
    }

    const ARCH_THREAD_STATE64: integer_t = 6;
    const ARCH_THREAD_STATE64_COUNT: mach_msg_type_number_t = 68;
    const TASK_DYLD_INFO_COUNT: mach_msg_type_number_t = 5;
    const BRK_ZERO: u32 = 0xd420_0000;
    const MIN_MODULE_BYTES: u64 = 100 * 1024 * 1024;
    const LEGACY_SINK_RVA: u64 = 0x458_c570;
    const SCAN_CHUNK_BYTES: usize = 1024 * 1024;
    const MAX_SCAN_REGION_BYTES: u64 = 512 * 1024 * 1024;
    const ATTACH_TIMEOUT: Duration = Duration::from_secs(5);
    const STEP_TIMEOUT: Duration = Duration::from_secs(2);
    const CLEANUP_STOP_TIMEOUT: Duration = Duration::from_secs(2);
    const POLL_INTERVAL: Duration = Duration::from_millis(5);

    // The two-instruction sequence `mov x3, x2; mov x2, x1` is the
    // signature immediately after the legacy database key sink call.
    const LEGACY_ANCHOR: [u8; 8] = [0xe3, 0x03, 0x02, 0xaa, 0xe2, 0x03, 0x01, 0xaa];
    const ANCHOR_BACK_BYTES: u64 = 0x10;
    const SINK_WINDOW_BYTES: usize = 0x80;
    const SINK_TARGET_BYTES: usize = 0x20;
    const MOV_X3_X2: u32 = 0xaa02_03e3;
    const MOV_X2_X1: u32 = 0xaa01_03e2;
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const LC_SEGMENT_64: u32 = 0x19;
    const LC_SYMTAB: u32 = 0x2;
    const LC_DYSYMTAB: u32 = 0xb;
    const S_SYMBOL_STUBS: u32 = 0x8;
    const INDIRECT_SYMBOL_LOCAL: u32 = 0x8000_0000;
    const INDIRECT_SYMBOL_ABS: u32 = 0x4000_0000;
    const MACHO_HEADER_BYTES: usize = 32;
    const MAX_LOAD_COMMANDS: u32 = 0x10_0000;
    const MAX_SYMBOLS: u32 = 1_000_000;
    const MAX_STRINGS: u32 = 0x10_0000;
    const MAX_INDIRECT_SYMBOLS: u32 = 1_000_000;
    const MAX_STUB_BYTES: u32 = 64;
    const STUB_INSN_BYTES: usize = 12;

    fn mach_error_text(kr: i32) -> String {
        unsafe {
            let text = libc::mach_error_string(kr);
            if text.is_null() {
                format!("KernReturn({kr})")
            } else {
                CStr::from_ptr(text).to_string_lossy().into_owned()
            }
        }
    }

    fn page_size() -> u64 {
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        u64::try_from(size).unwrap_or(4096).max(4096)
    }

    pub fn process_exists(pid: u32) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        if pid <= 0 {
            return false;
        }
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    fn ptrace_call(request: libc::c_int, pid: u32, address: *mut libc::c_char, data: libc::c_int) -> bool {
        unsafe { libc::ptrace(request, pid as libc::pid_t, address, data) == 0 }
    }

    fn wait_status(pid: u32) -> Option<libc::c_int> {
        let mut status = 0;
        loop {
            let result = unsafe { libc::waitpid(pid as libc::pid_t, &raw mut status, libc::WNOHANG) };
            if result == 0 {
                return None;
            }
            if result > 0 {
                return Some(status);
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
    }

    fn process_terminated(status: libc::c_int) -> bool {
        let low = status & 0x7f;
        low == 0 || (low != 0x7f && low != 0)
    }

    fn stop_signal(status: libc::c_int) -> Option<libc::c_int> {
        ((status & 0xff) == 0x7f).then_some((status >> 8) & 0xff)
    }

    struct TaskPort(task_t);

    impl TaskPort {
        fn get(&self) -> task_t {
            self.0
        }
    }

    impl Drop for TaskPort {
        fn drop(&mut self) {
            if self.0 != 0 {
                let _ = unsafe { mach_port_deallocate(mach_task_self(), self.0) };
            }
        }
    }

    fn acquire_task(pid: u32) -> Result<TaskPort, KeyCaptureError> {
        if pid == 0 || !process_exists(pid) {
            return Err(KeyCaptureError::new(
                KeyCaptureErrorKind::NoSuchProcess,
                format!("微信进程（PID {pid}）不存在或已经退出"),
            ));
        }
        let mut task: task_t = 0;
        let kr = unsafe { task_for_pid(mach_task_self(), pid as libc::c_int, &raw mut task) };
        if kr != KERN_SUCCESS {
            if !process_exists(pid) {
                return Err(KeyCaptureError::new(
                    KeyCaptureErrorKind::NoSuchProcess,
                    format!("微信进程（PID {pid}）在附加前已经退出"),
                ));
            }
            let hint = if unsafe { libc::geteuid() } == 0 {
                "即使以管理员身份运行也无法附加：当微信启用 Hardened Runtime 且未启用 get-task-allow 时，macOS 会拒绝 task_for_pid；wxflow 不会关闭 SIP、重签或修改微信。请在允许调试的环境中重试，或改用各数据库输入框手动填写密钥候选"
            } else {
                "需要管理员授权（捕获助手必须以 root 运行）才能读取微信进程"
            };
            return Err(KeyCaptureError::new(
                KeyCaptureErrorKind::PermissionDenied,
                format!(
                    "无法打开微信进程（PID {pid}）的 task 端口：task_for_pid 返回 {kr}（{}）。{hint}。",
                    mach_error_text(kr)
                ),
            ));
        }
        if task == 0 {
            return Err(KeyCaptureError::new(
                KeyCaptureErrorKind::AttachFailed,
                "task_for_pid 返回了空的 task 端口",
            ));
        }
        Ok(TaskPort(task))
    }

    fn read_memory(task: task_t, address: u64, length: usize) -> Result<Vec<u8>, String> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let mut buffer = vec![0_u8; length];
        let mut received: mach_vm_size_t = 0;
        let kr = unsafe {
            mach_vm_read_overwrite(
                task,
                address,
                length as mach_vm_size_t,
                buffer.as_mut_ptr() as mach_vm_address_t,
                &raw mut received,
            )
        };
        if kr != KERN_SUCCESS {
            return Err(format!(
                "mach_vm_read_overwrite(0x{address:x}, {length}) 失败：{kr}（{}）",
                mach_error_text(kr)
            ));
        }
        let count = usize::try_from(received).unwrap_or(0).min(length);
        buffer.truncate(count);
        Ok(buffer)
    }

    fn read_exact_memory(task: task_t, address: u64, length: usize) -> Result<Vec<u8>, String> {
        let bytes = read_memory(task, address, length)?;
        if bytes.len() != length {
            return Err(format!(
                "短读：地址 0x{address:x} 期望 {length} 字节，实际 {} 字节",
                bytes.len()
            ));
        }
        Ok(bytes)
    }

    fn write_memory(task: task_t, address: u64, bytes: &[u8]) -> Result<(), String> {
        let count = mach_msg_type_number_t::try_from(bytes.len())
            .map_err(|_| "待写入指令长度超出限制".to_owned())?;
        let kr = unsafe {
            mach_vm_write(
                task,
                address,
                bytes.as_ptr() as vm_offset_t,
                count,
            )
        };
        if kr != KERN_SUCCESS {
            return Err(format!(
                "mach_vm_write(0x{address:x}) 失败：{kr}（{}）",
                mach_error_text(kr)
            ));
        }
        Ok(())
    }

    fn write_code_bytes(task: task_t, address: u64, bytes: &[u8]) -> Result<(), String> {
        let page = page_size();
        let page_base = address & !(page - 1);
        let kr = unsafe {
            mach_vm_protect(
                task,
                page_base,
                page,
                0,
                libc::VM_PROT_READ | libc::VM_PROT_WRITE | libc::VM_PROT_EXECUTE,
            )
        };
        if kr != KERN_SUCCESS {
            let rw = unsafe {
                mach_vm_protect(
                    task,
                    page_base,
                    page,
                    0,
                    libc::VM_PROT_READ | libc::VM_PROT_WRITE,
                )
            };
            if rw != KERN_SUCCESS {
                return Err(format!(
                    "mach_vm_protect(RWX) 失败：{kr}（{}）；mach_vm_protect(RW) 失败：{rw}（{}）",
                    mach_error_text(kr),
                    mach_error_text(rw)
                ));
            }
        }
        let write_result = write_memory(task, address, bytes);
        let restore = unsafe {
            mach_vm_protect(
                task,
                page_base,
                page,
                0,
                libc::VM_PROT_READ | libc::VM_PROT_EXECUTE,
            )
        };
        write_result?;
        if restore != KERN_SUCCESS {
            return Err(format!(
                "mach_vm_protect(RX) 恢复失败：{restore}（{}）",
                mach_error_text(restore)
            ));
        }
        Ok(())
    }

    fn executable_path(pid: u32) -> Option<String> {
        let mut buffer = vec![0_u8; 4096];
        let length = unsafe {
            libc::proc_pidpath(
                pid as libc::c_int,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
            )
        };
        let length = usize::try_from(length).ok().filter(|value| *value > 0)?;
        let bytes = &buffer[..length.min(buffer.len())];
        let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    fn app_version_key(version: &str) -> Option<[u64; 3]> {
        let mut key = [0_u64; 3];
        let mut parts = version.trim().split('.');
        for slot in &mut key {
            let Some(part) = parts.next() else {
                return Some(key);
            };
            let digits = part
                .as_bytes()
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if digits == 0 {
                return None;
            }
            *slot = part[..digits].parse().ok()?;
        }
        Some(key)
    }

    fn read_bundle_version(executable: &str) -> Option<String> {
        let marker = ".app/";
        let end = executable.find(marker)? + ".app".len();
        let plist_path = format!("{}/Contents/Info.plist", &executable[..end]);
        let plist = std::fs::read_to_string(plist_path).ok()?;
        let marker = "<key>CFBundleShortVersionString</key>";
        let start = plist.find(marker)? + marker.len();
        let rest = &plist[start..];
        let value_start = rest.find("<string>")? + "<string>".len();
        let value_rest = &rest[value_start..];
        let value_end = value_rest.find("</string>")?;
        let version = value_rest[..value_end].trim();
        (!version.is_empty()).then(|| version.to_owned())
    }

    fn known_sink_rva(version: Option<&str>) -> u64 {
        match version.and_then(app_version_key) {
            Some(key) if key > [4, 1, 7] => 0,
            _ => LEGACY_SINK_RVA,
        }
    }

    fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
        let end = offset.checked_add(4)?;
        let raw: [u8; 4] = bytes.get(offset..end)?.try_into().ok()?;
        Some(u32::from_le_bytes(raw))
    }

    fn le_u64(bytes: &[u8], offset: usize) -> Option<u64> {
        let end = offset.checked_add(8)?;
        let raw: [u8; 8] = bytes.get(offset..end)?.try_into().ok()?;
        Some(u64::from_le_bytes(raw))
    }

    #[derive(Clone, Debug)]
    struct LoadedModule {
        path: String,
        base: u64,
        size: u64,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum TargetKind {
        LegacySink,
        PbkdfStub,
    }

    impl TargetKind {
        fn label(self) -> &'static str {
            match self {
                Self::LegacySink => "legacy_sink",
                Self::PbkdfStub => "pbkdf_stub",
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Target {
        address: u64,
        kind: TargetKind,
    }

    fn image_size(task: task_t, base: u64) -> Option<u64> {
        let header = read_exact_memory(task, base, MACHO_HEADER_BYTES).ok()?;
        if le_u32(&header, 0)? != MH_MAGIC_64 {
            return None;
        }
        let commands = le_u32(&header, 16)? as usize;
        let command_bytes = le_u32(&header, 20)? as usize;
        if commands == 0 || command_bytes == 0 || command_bytes > MAX_LOAD_COMMANDS as usize {
            return None;
        }
        let data = read_exact_memory(task, base + MACHO_HEADER_BYTES as u64, command_bytes).ok()?;
        let mut at = 0usize;
        let mut lowest: Option<u64> = None;
        let mut highest = 0u64;
        for _ in 0..commands {
            let command = le_u32(&data, at)?;
            let size = le_u32(&data, at.checked_add(4)?)? as usize;
            if size < 8 || at.checked_add(size)? > data.len() {
                break;
            }
            if command == LC_SEGMENT_64 && size >= 72 {
                let name = data.get(at + 8..at + 24)?;
                let is_pagezero = name == [0u8; 16] || name.starts_with(b"__PAGEZERO");
                if !is_pagezero {
                    let address = le_u64(&data, at + 24)?;
                    let length = le_u64(&data, at + 32)?;
                    if length > 0 {
                        lowest = Some(lowest.map_or(address, |current| current.min(address)));
                        highest = highest.max(address.saturating_add(length));
                    }
                }
            }
            at = at.checked_add(size)?;
        }
        let lowest = lowest?;
        (highest > lowest).then_some(highest - lowest)
    }

    fn region_path(pid: u32, address: u64, buffer: &mut [u8]) -> Option<String> {
        let length = unsafe {
            proc_regionfilename(
                pid as libc::c_int,
                address,
                buffer.as_mut_ptr().cast::<libc::c_void>(),
                buffer.len() as u32,
            )
        };
        if length <= 0 {
            return None;
        }
        let bytes = &buffer[..(length as usize).min(buffer.len())];
        let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
        (end > 0).then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    fn list_loaded_modules(task: task_t, pid: u32) -> Result<Vec<LoadedModule>, KeyCaptureError> {
        let mut modules = Vec::new();
        let mut buffer = vec![0u8; 4096];
        let mut address: mach_vm_address_t = 0;
        loop {
            let mut size: mach_vm_size_t = 0;
            let mut info = [0_i32; 32];
            let mut count: mach_msg_type_number_t = 9;
            let mut object_name: mach_port_t = 0;
            let kr = unsafe {
                mach_vm_region(
                    task,
                    &raw mut address,
                    &raw mut size,
                    VM_REGION_BASIC_INFO_64,
                    info.as_mut_ptr(),
                    &raw mut count,
                    &raw mut object_name,
                )
            };
            if object_name != 0 {
                unsafe {
                    let _ = mach_port_deallocate(mach_task_self(), object_name);
                }
            }
            if kr != KERN_SUCCESS || size == 0 {
                break;
            }
            let Some(next) = address.checked_add(size) else {
                break;
            };
            if next <= address {
                break;
            }
            let header_matches = read_exact_memory(task, address, 4)
                .ok()
                .and_then(|bytes| le_u32(&bytes, 0))
                == Some(MH_MAGIC_64);
            if header_matches {
                if let Some(path) = region_path(pid, address, &mut buffer) {
                    if let Some(image_bytes) = image_size(task, address) {
                        modules.push(LoadedModule {
                            path,
                            base: address,
                            size: image_bytes,
                        });
                    }
                }
            }
            address = next;
        }
        if modules.is_empty() {
            return Err(KeyCaptureError::new(
                KeyCaptureErrorKind::LocateFailed,
                format!("未能枚举微信进程（PID {pid}）已加载的 Mach-O 映像"),
            ));
        }
        Ok(modules)
    }

    fn is_wechat_dylib(path: &str) -> bool {
        path.to_ascii_lowercase().contains("wechat.dylib")
    }

    fn is_main_wechat_binary(path: &str) -> bool {
        let lower = path.to_ascii_lowercase();
        if lower.contains("wechatappex")
            || lower.contains("crashpad")
            || lower.contains("helper")
            || lower.contains("/helpers/")
            || lower.contains("/plugins/")
        {
            return false;
        }
        lower.ends_with("/contents/macos/wechat") || lower.ends_with("/wechat")
    }

    fn select_module(modules: &[LoadedModule]) -> Result<LoadedModule, KeyCaptureError> {
        let dylib = modules
            .iter()
            .find(|module| is_wechat_dylib(&module.path) && module.size >= MIN_MODULE_BYTES)
            .cloned();
        let main = modules
            .iter()
            .find(|module| is_main_wechat_binary(&module.path) && module.size >= MIN_MODULE_BYTES)
            .cloned();
        match (dylib, main) {
            (Some(dylib), Some(main)) => Err(KeyCaptureError::new(
                KeyCaptureErrorKind::LocateFailed,
                format!(
                    "找到多个超过 100 MiB 的候选代码映像（{} 与 {}），无法确定扫描目标",
                    dylib.path, main.path
                ),
            )),
            (Some(module), None) | (None, Some(module)) => Ok(module),
            (None, None) => Err(KeyCaptureError::new(
                KeyCaptureErrorKind::LocateFailed,
                format!(
                    "未找到超过 100 MiB 的微信主程序或 wechat.dylib 代码映像（已枚举 {} 个映像）",
                    modules.len()
                ),
            )),
        }
    }

    fn is_cbz(word: u32) -> bool {
        word & 0x7f00_0000 == 0x3400_0000
    }

    fn register(word: u32) -> u32 {
        word & 0x1f
    }

    fn is_guarded_jump([adrp, ldr, cbz, br]: [u32; 4]) -> bool {
        let key_register = register(adrp);
        adrp & 0x9f00_0000 == 0x9000_0000
            && ldr & 0xffc0_0000 == 0xf940_0000
            && register(ldr) == key_register
            && (ldr >> 5) & 0x1f == key_register
            && is_cbz(cbz)
            && cbz & 0x8000_0000 != 0
            && register(cbz) == key_register
            && br & 0xffff_fc1f == 0xd61f_0000
            && (br >> 5) & 0x1f == key_register
    }

    fn words_at<const N: usize>(bytes: &[u8]) -> Option<[u32; N]> {
        if bytes.len() < N * 4 {
            return None;
        }
        let mut words = [0_u32; N];
        for (index, slot) in words.iter_mut().enumerate() {
            *slot = le_u32(bytes, index * 4)?;
        }
        Some(words)
    }

    fn has_unconditional_branch(words: &[u32]) -> bool {
        words
            .iter()
            .any(|word| word & 0xfc00_0000 == 0x1400_0000)
    }

    fn legacy_candidate_shape(bytes: &[u8]) -> bool {
        let Some(window) = words_at::<32>(bytes) else {
            return false;
        };
        let [adrp, ldr, cbz, br, mov_x3_x2, mov_x2_x1, ..] = window;
        is_guarded_jump([adrp, ldr, cbz, br])
            && mov_x3_x2 == MOV_X3_X2
            && mov_x2_x1 == MOV_X2_X1
            && has_unconditional_branch(&window)
    }

    fn legacy_sink_shape(bytes: &[u8]) -> bool {
        let Some([adrp, ldr, cbz, br, check_x0, check_x2, check_w3, _]) = words_at::<8>(bytes)
        else {
            return false;
        };
        is_guarded_jump([adrp, ldr, cbz, br])
            && check_x0 & 0x8000_001f == 0x8000_0000
            && check_x2 & 0x8000_001f == 0x8000_0002
            && check_w3 & 0x8000_001f == 0x0000_0003
    }

    fn branch_targets(bytes: &[u8], base_address: u64) -> Vec<u64> {
        let mut targets = Vec::new();
        for index in 0..(SINK_WINDOW_BYTES / 4) {
            let Some(word) = le_u32(bytes, index * 4) else {
                break;
            };
            if word & 0x7c00_0000 != 0x1400_0000 {
                continue;
            }
            let immediate = (((word & 0x03ff_ffff) << 6) as i32 >> 6) as i64;
            let offset = (index as i64) * 4 + immediate * 4;
            targets.push(base_address.wrapping_add_signed(offset));
        }
        targets
    }

    fn pick_nearest(candidates: &[u64], module_base: u64, known_rva: u64) -> Option<u64> {
        let wanted = module_base.wrapping_add(known_rva);
        candidates
            .iter()
            .copied()
            .min_by_key(|address| address.abs_diff(wanted))
    }

    fn scan_for_legacy_sink(
        task: task_t,
        module: &LoadedModule,
        known_rva: u64,
    ) -> Result<Option<u64>, KeyCaptureError> {
        let module_end = module
            .base
            .checked_add(module.size)
            .ok_or_else(|| KeyCaptureError::new(KeyCaptureErrorKind::LocateFailed, "代码映像地址范围溢出"))?;
        let mut candidates = Vec::new();
        let mut cursor = module.base;
        while cursor < module_end {
            let mut region_address = cursor;
            let mut region_size: mach_vm_size_t = 0;
            let mut object: mach_port_t = 0;
            let mut info = vm_region_basic_info_64::default();
            let mut info_count = vm_region_basic_info_64::count();
            let kr = unsafe {
                mach_vm_region(
                    task,
                    &raw mut region_address,
                    &raw mut region_size,
                    VM_REGION_BASIC_INFO_64,
                    (&raw mut info).cast::<integer_t>(),
                    &raw mut info_count,
                    &raw mut object,
                )
            };
            if object != 0 {
                let _ = unsafe { mach_port_deallocate(mach_task_self(), object) };
            }
            if kr != KERN_SUCCESS || region_size == 0 {
                break;
            }
            let region_start = region_address;
            let region_end = region_start.saturating_add(region_size);
            let next_cursor = region_end.max(cursor.saturating_add(page_size()));
            let readable_executable = info.protection
                & (libc::VM_PROT_READ | libc::VM_PROT_EXECUTE)
                == (libc::VM_PROT_READ | libc::VM_PROT_EXECUTE);
            if readable_executable && region_size <= MAX_SCAN_REGION_BYTES {
                let scan_start = region_start.max(module.base);
                let scan_end = region_end.min(module_end);
                scan_region_for_anchors(
                    task,
                    module,
                    scan_start,
                    scan_end,
                    &mut candidates,
                );
            }
            cursor = next_cursor;
        }
        if candidates.is_empty() {
            return Ok(None);
        }

        let mut strict = HashSet::new();
        for candidate in candidates {
            let Ok(window) = read_exact_memory(task, candidate, SINK_WINDOW_BYTES) else {
                continue;
            };
            for target in branch_targets(&window, candidate) {
                if target < module.base || target >= module_end {
                    continue;
                }
                let Ok(sink) = read_exact_memory(task, target, SINK_TARGET_BYTES) else {
                    continue;
                };
                if legacy_sink_shape(&sink) {
                    strict.insert(candidate);
                    break;
                }
            }
        }
        let strict: Vec<u64> = strict.into_iter().collect();
        Ok(pick_nearest(&strict, module.base, known_rva))
    }

    fn scan_region_for_anchors(
        task: task_t,
        module: &LoadedModule,
        scan_start: u64,
        scan_end: u64,
        candidates: &mut Vec<u64>,
    ) {
        if scan_start >= scan_end {
            return;
        }
        let module_end = module.base.saturating_add(module.size);
        let mut position = scan_start;
        while position.saturating_add(LEGACY_ANCHOR.len() as u64) <= scan_end {
            let remaining = scan_end - position;
            let read_len = remaining
                .min(SCAN_CHUNK_BYTES as u64 + LEGACY_ANCHOR.len() as u64 - 1)
                .min(usize::MAX as u64) as usize;
            let Ok(bytes) = read_exact_memory(task, position, read_len) else {
                position = position.saturating_add(SCAN_CHUNK_BYTES as u64);
                continue;
            };
            let mut offset = 0usize;
            // `read_len` includes up to 7 trailing bytes so an anchor that
            // straddles a chunk boundary is still recognized in this chunk.
            let scan_limit = bytes.len();
            while offset + LEGACY_ANCHOR.len() <= scan_limit {
                if bytes[offset..offset + LEGACY_ANCHOR.len()] == LEGACY_ANCHOR {
                    let anchor = position + offset as u64;
                    if let Some(candidate) = anchor.checked_sub(ANCHOR_BACK_BYTES) {
                        if candidate >= module.base
                            && candidate < module_end
                            && !candidates.contains(&candidate)
                        {
                            if let Ok(window) =
                                read_exact_memory(task, candidate, SINK_WINDOW_BYTES)
                            {
                                if legacy_candidate_shape(&window) {
                                    candidates.push(candidate);
                                }
                            }
                        }
                    }
                }
                offset += 4;
            }
            position = position.saturating_add(SCAN_CHUNK_BYTES as u64);
        }
    }

    #[derive(Debug)]
    struct MachSegment {
        vmaddr: u64,
        fileoff: u64,
        filesize: u64,
    }

    #[derive(Debug)]
    struct MachSection {
        addr: u64,
        size: u64,
        flags: u32,
        reserved1: u32,
        reserved2: u32,
    }

    #[derive(Debug)]
    struct SymbolTables {
        symoff: u32,
        nsyms: u32,
        stroff: u32,
        strsize: u32,
        indirectoff: u32,
        nindirect: u32,
    }

    #[derive(Debug)]
    struct MachImage {
        text_vmaddr: u64,
        segments: Vec<MachSegment>,
        sections: Vec<MachSection>,
        tables: Option<SymbolTables>,
    }

    fn parse_load_commands(bytes: &[u8], ncmds: u32) -> Option<MachImage> {
        let mut segments = Vec::new();
        let mut sections = Vec::new();
        let mut symtab: Option<(u32, u32, u32, u32)> = None;
        let mut dysymtab: Option<(u32, u32)> = None;
        let mut at = 0usize;
        for _ in 0..ncmds {
            let command = le_u32(bytes, at)?;
            let size = le_u32(bytes, at.checked_add(4)?)? as usize;
            if size < 8 {
                return None;
            }
            let end = at.checked_add(size)?;
            if end > bytes.len() {
                return None;
            }
            let body = &bytes[at..end];
            match command {
                LC_SEGMENT_64 if size >= 72 => {
                    let vmaddr = le_u64(body, 24)?;
                    let fileoff = le_u64(body, 40)?;
                    let filesize = le_u64(body, 48)?;
                    let nsects = le_u32(body, 64)? as usize;
                    if 72usize.checked_add(nsects.checked_mul(80)?)? > size {
                        return None;
                    }
                    segments.push(MachSegment {
                        vmaddr,
                        fileoff,
                        filesize,
                    });
                    for index in 0..nsects {
                        let offset = 72 + index * 80;
                        let section = body.get(offset..offset + 80)?;
                        sections.push(MachSection {
                            addr: le_u64(section, 32)?,
                            size: le_u64(section, 40)?,
                            flags: le_u32(section, 64)?,
                            reserved1: le_u32(section, 68)?,
                            reserved2: le_u32(section, 72)?,
                        });
                    }
                }
                LC_SYMTAB if size >= 24 => {
                    symtab = Some((
                        le_u32(body, 8)?,
                        le_u32(body, 12)?,
                        le_u32(body, 16)?,
                        le_u32(body, 20)?,
                    ));
                }
                LC_DYSYMTAB if size >= 64 => {
                    dysymtab = Some((le_u32(body, 56)?, le_u32(body, 60)?));
                }
                _ => {}
            }
            at = end;
        }
        let text_segment = segments
            .iter()
            .find(|segment| segment.fileoff == 0 && segment.filesize > 0)?;
        let text_vmaddr = text_segment.vmaddr;
        let tables = match (symtab, dysymtab) {
            (Some((symoff, nsyms, stroff, strsize)), Some((indirectoff, nindirect))) => {
                Some(SymbolTables {
                    symoff,
                    nsyms,
                    stroff,
                    strsize,
                    indirectoff,
                    nindirect,
                })
            }
            _ => None,
        };
        Some(MachImage {
            text_vmaddr,
            segments,
            sections,
            tables,
        })
    }

    fn read_file_data(
        reader: &mut impl FnMut(u64, usize) -> Option<Vec<u8>>,
        image: &MachImage,
        base: u64,
        file_offset: u32,
        length: usize,
    ) -> Option<Vec<u8>> {
        let offset = u64::from(file_offset);
        let length_u64 = u64::try_from(length).ok()?;
        let end = offset.checked_add(length_u64)?;
        let segment = image.segments.iter().find(|segment| {
            offset >= segment.fileoff
                && segment
                    .fileoff
                    .checked_add(segment.filesize)
                    .is_some_and(|segment_end| end <= segment_end)
        })?;
        let delta = segment.vmaddr.checked_sub(image.text_vmaddr)?;
        let runtime_address = base
            .checked_add(delta)?
            .checked_add(offset.checked_sub(segment.fileoff)?)?;
        let bytes = reader(runtime_address, length)?;
        (bytes.len() == length).then_some(bytes)
    }

    fn runtime_vm_address(image: &MachImage, base: u64, vmaddr: u64) -> Option<u64> {
        let delta = vmaddr.checked_sub(image.text_vmaddr)?;
        base.checked_add(delta)
    }

    fn symbol_name(symbols: &[u8], strings: &[u8], index: u32) -> Option<String> {
        let at = usize::try_from(index).ok()?.checked_mul(16)?;
        let name_offset = usize::try_from(le_u32(symbols, at)?).ok()?;
        let tail = strings.get(name_offset..)?;
        let end = tail.iter().position(|byte| *byte == 0)?;
        std::str::from_utf8(&tail[..end]).ok().map(str::to_owned)
    }

    fn is_import_stub_instruction(bytes: &[u8]) -> bool {
        let Some([adrp, ldr, br]) = words_at::<3>(bytes) else {
            return false;
        };
        if adrp & 0x9f00_0000 != 0x9000_0000 {
            return false;
        }
        let target = adrp & 0x1f;
        if target < 16 {
            return false;
        }
        ldr & 0xffc0_0000 == 0xf940_0000
            && (ldr >> 5) & 0x1f == target
            && ldr & 0x1f == target
            && br == 0xd61f_0000 | (target << 5)
    }

    fn find_import_stub(
        reader: &mut impl FnMut(u64, usize) -> Option<Vec<u8>>,
        image_base: u64,
        wanted_symbol: &str,
    ) -> Option<u64> {
        let header = reader(image_base, MACHO_HEADER_BYTES)?;
        if header.len() != MACHO_HEADER_BYTES || le_u32(&header, 0)? != MH_MAGIC_64 {
            return None;
        }
        let ncmds = le_u32(&header, 16)?;
        let sizeofcmds = le_u32(&header, 20)?;
        if ncmds == 0 || sizeofcmds == 0 || sizeofcmds > MAX_LOAD_COMMANDS {
            return None;
        }
        let commands = reader(image_base.checked_add(MACHO_HEADER_BYTES as u64)?, sizeofcmds as usize)?;
        if commands.len() != sizeofcmds as usize {
            return None;
        }
        let image = parse_load_commands(&commands, ncmds)?;
        let tables = image.tables.as_ref()?;
        if tables.nsyms > MAX_SYMBOLS
            || tables.strsize > MAX_STRINGS
            || tables.nindirect > MAX_INDIRECT_SYMBOLS
        {
            return None;
        }
        let symbols = read_file_data(
            reader,
            &image,
            image_base,
            tables.symoff,
            usize::try_from(tables.nsyms).ok()?.checked_mul(16)?,
        )?;
        let strings = read_file_data(
            reader,
            &image,
            image_base,
            tables.stroff,
            usize::try_from(tables.strsize).ok()?,
        )?;
        let indirect = read_file_data(
            reader,
            &image,
            image_base,
            tables.indirectoff,
            usize::try_from(tables.nindirect).ok()?.checked_mul(4)?,
        )?;
        let wanted = [wanted_symbol, &format!("_{wanted_symbol}")];
        for section in &image.sections {
            if section.flags & 0xff != S_SYMBOL_STUBS {
                continue;
            }
            let stub_size = section.reserved2;
            if stub_size == 0 || stub_size > MAX_STUB_BYTES {
                continue;
            }
            let first_indirect = section.reserved1 as usize;
            let stub_count = section.size / u64::from(stub_size);
            let section_address = runtime_vm_address(&image, image_base, section.addr)?;
            for index in 0..stub_count {
                let indirect_index = first_indirect.checked_add(usize::try_from(index).ok()?)?;
                let Some(symbol_index) = le_u32(&indirect, indirect_index.checked_mul(4)?) else {
                    break;
                };
                if symbol_index & (INDIRECT_SYMBOL_LOCAL | INDIRECT_SYMBOL_ABS) != 0 {
                    continue;
                }
                let Some(name) = symbol_name(&symbols, &strings, symbol_index) else {
                    continue;
                };
                if !wanted.iter().any(|candidate| name == *candidate) {
                    continue;
                }
                let stub_address = section_address.checked_add(index.checked_mul(u64::from(stub_size))?)?;
                if let Some(stub_bytes) = reader(stub_address, STUB_INSN_BYTES) {
                    if stub_bytes.len() == STUB_INSN_BYTES && is_import_stub_instruction(&stub_bytes) {
                        return Some(stub_address);
                    }
                }
            }
        }
        None
    }

    fn locate_target(task: task_t, pid: u32) -> Result<(LoadedModule, Target), KeyCaptureError> {
        let executable = executable_path(pid).ok_or_else(|| {
            KeyCaptureError::new(
                KeyCaptureErrorKind::LocateFailed,
                format!("无法读取微信进程（PID {pid}）的可执行文件路径"),
            )
        })?;
        let version = read_bundle_version(&executable);
        let known_rva = known_sink_rva(version.as_deref());
        let modules = list_loaded_modules(task, pid)?;
        let module = select_module(&modules)?;
        if let Some(address) = scan_for_legacy_sink(task, &module, known_rva)? {
            return Ok((
                module,
                Target {
                    address,
                    kind: TargetKind::LegacySink,
                },
            ));
        }
        let mut reader = |address: u64, length: usize| {
            read_memory(task, address, length)
                .ok()
                .filter(|bytes| bytes.len() == length)
        };
        let stub = find_import_stub(&mut reader, module.base, "CCKeyDerivationPBKDF").ok_or_else(|| {
            KeyCaptureError::new(
                KeyCaptureErrorKind::LocateFailed,
                format!(
                    "未在 {} 中找到旧版密钥写入点，也未在符号表中找到 CCKeyDerivationPBKDF 导入桩",
                    module.path
                ),
            )
        })?;
        Ok((
            module,
            Target {
                address: stub,
                kind: TargetKind::PbkdfStub,
            },
        ))
    }

    struct ThreadPorts(Vec<thread_t>);

    impl Drop for ThreadPorts {
        fn drop(&mut self) {
            for thread in &self.0 {
                let _ = unsafe { mach_port_deallocate(mach_task_self(), *thread) };
            }
        }
    }

    fn task_thread_ports(task: task_t) -> Result<ThreadPorts, String> {
        let mut raw: thread_act_array_t = std::ptr::null_mut();
        let mut count: mach_msg_type_number_t = 0;
        let kr = unsafe { mach2::task::task_threads(task, &raw mut raw, &raw mut count) };
        if kr != KERN_SUCCESS {
            return Err(format!(
                "task_threads 失败：{kr}（{}）",
                mach_error_text(kr)
            ));
        }
        let ports = if raw.is_null() {
            Vec::new()
        } else {
            unsafe { slice::from_raw_parts(raw, count as usize) }.to_vec()
        };
        if !raw.is_null() {
            let byte_count = (count as usize).saturating_mul(std::mem::size_of::<thread_t>());
            let _ = unsafe { libc::vm_deallocate(mach_task_self(), raw as libc::vm_address_t, byte_count) };
        }
        Ok(ThreadPorts(ports))
    }

    fn read_thread_state(thread: thread_t) -> Result<arm_thread_state64_t, String> {
        let mut state = arm_thread_state64_t::default();
        let mut count = ARCH_THREAD_STATE64_COUNT;
        let kr = unsafe {
            thread_get_state(
                thread,
                ARCH_THREAD_STATE64,
                (&raw mut state).cast::<u32>(),
                &raw mut count,
            )
        };
        if kr != KERN_SUCCESS {
            return Err(format!(
                "thread_get_state 失败：{kr}（{}）",
                mach_error_text(kr)
            ));
        }
        Ok(state)
    }

    fn write_thread_state(thread: thread_t, state: &arm_thread_state64_t) -> Result<(), String> {
        let kr = unsafe {
            thread_set_state(
                thread,
                ARCH_THREAD_STATE64,
                std::ptr::from_ref(state).cast::<u32>().cast_mut(),
                ARCH_THREAD_STATE64_COUNT,
            )
        };
        if kr != KERN_SUCCESS {
            return Err(format!(
                "thread_set_state 失败：{kr}（{}）",
                mach_error_text(kr)
            ));
        }
        Ok(())
    }

    enum BreakpointHit {
        Key(String),
        Skip,
        Unrelated,
    }

    struct Hook {
        pid: u32,
        task: TaskPort,
        target: Target,
        timeout: Duration,
        original_instruction: u32,
        patched: bool,
        attached: bool,
        stopped: bool,
        finished: bool,
    }

    impl Hook {
        fn new(pid: u32, task: TaskPort, target: Target, timeout: Duration) -> Self {
            Self {
                pid,
                task,
                target,
                timeout,
                original_instruction: 0,
                patched: false,
                attached: false,
                stopped: false,
                finished: false,
            }
        }

        fn attach_and_patch(&mut self) -> Result<(), KeyCaptureError> {
            if !ptrace_call(libc::PT_ATTACH, self.pid, std::ptr::null_mut(), 0) {
                return Err(KeyCaptureError::new(
                    KeyCaptureErrorKind::AttachFailed,
                    format!(
                        "ptrace(PT_ATTACH) 微信（PID {}）失败：{}",
                        self.pid,
                        std::io::Error::last_os_error()
                    ),
                ));
            }
            self.attached = true;
            let deadline = Instant::now() + ATTACH_TIMEOUT;
            loop {
                if let Some(status) = wait_status(self.pid) {
                    if process_terminated(status) {
                        return Err(KeyCaptureError::new(
                            KeyCaptureErrorKind::ProcessExited,
                            "微信进程在附加过程中退出",
                        ));
                    }
                    if stop_signal(status).is_some() {
                        self.stopped = true;
                        break;
                    }
                }
                if Instant::now() >= deadline {
                    return Err(KeyCaptureError::new(
                        KeyCaptureErrorKind::AttachFailed,
                        "等待微信进程因附加而停止超时",
                    ));
                }
                std::thread::sleep(POLL_INTERVAL);
            }

            let original = read_exact_memory(
                self.task.get(),
                self.target.address,
                std::mem::size_of::<u32>(),
            )
            .map_err(|error| {
                KeyCaptureError::new(
                    KeyCaptureErrorKind::PatchFailed,
                    format!("读取断点处的原指令失败：{error}"),
                )
            })?;
            self.original_instruction =
                u32::from_le_bytes(original.try_into().map_err(|_| {
                    KeyCaptureError::new(KeyCaptureErrorKind::PatchFailed, "原指令长度不是 4 字节")
                })?);
            self.patch_breakpoint()?;
            self.continue_process(0)?;
            self.stopped = false;
            Ok(())
        }

        fn patch_breakpoint(&mut self) -> Result<(), KeyCaptureError> {
            let bytes = BRK_ZERO.to_le_bytes();
            let mut errors = Vec::new();
            match write_code_bytes(self.task.get(), self.target.address, &bytes) {
                Ok(()) => {
                    self.patched = true;
                    return Ok(());
                }
                Err(error) => errors.push(error),
            }
            let adjusted = BRK_ZERO.cast_signed();
            if ptrace_call(
                libc::PT_WRITE_I,
                self.pid,
                self.target.address as *mut libc::c_char,
                adjusted,
            ) || ptrace_call(
                libc::PT_WRITE_D,
                self.pid,
                self.target.address as *mut libc::c_char,
                adjusted,
            ) {
                self.patched = true;
                return Ok(());
            }
            errors.push(format!(
                "ptrace(PT_WRITE_I/PT_WRITE_D) 写入断点失败：{}",
                std::io::Error::last_os_error()
            ));
            Err(KeyCaptureError::new(
                KeyCaptureErrorKind::PatchFailed,
                format!(
                    "无法在地址 0x{:x} 安装临时断点：{}",
                    self.target.address,
                    errors.join("；")
                ),
            ))
        }

        fn restore_original_instruction(&mut self) -> Result<(), KeyCaptureError> {
            let bytes = self.original_instruction.to_le_bytes();
            let mut errors = Vec::new();
            if write_code_bytes(self.task.get(), self.target.address, &bytes).is_ok() {
                self.patched = false;
                return Ok(());
            }
            errors.push("mach_vm_write 恢复失败".to_owned());
            let adjusted = self.original_instruction.cast_signed();
            if ptrace_call(
                libc::PT_WRITE_I,
                self.pid,
                self.target.address as *mut libc::c_char,
                adjusted,
            ) || ptrace_call(
                libc::PT_WRITE_D,
                self.pid,
                self.target.address as *mut libc::c_char,
                adjusted,
            ) {
                self.patched = false;
                return Ok(());
            }
            errors.push(format!(
                "ptrace(PT_WRITE_I/PT_WRITE_D) 恢复失败：{}",
                std::io::Error::last_os_error()
            ));
            Err(KeyCaptureError::new(
                KeyCaptureErrorKind::CleanupFailed,
                format!(
                    "恢复地址 0x{:x} 处的原指令（0x{:08x}）失败：{}",
                    self.target.address,
                    self.original_instruction,
                    errors.join("；")
                ),
            ))
        }

        fn continue_process(&mut self, signal: libc::c_int) -> Result<(), KeyCaptureError> {
            if ptrace_call(
                libc::PT_CONTINUE,
                self.pid,
                std::ptr::dangling_mut::<libc::c_char>(),
                signal,
            ) {
                self.stopped = false;
                Ok(())
            } else {
                Err(KeyCaptureError::new(
                    KeyCaptureErrorKind::AttachFailed,
                    format!(
                        "ptrace(PT_CONTINUE) 恢复微信运行失败（PID {}）：{}",
                        self.pid,
                        std::io::Error::last_os_error()
                    ),
                ))
            }
        }

        fn step_over_breakpoint_instruction(&mut self) -> Result<(), KeyCaptureError> {
            self.restore_original_instruction()?;
            if !ptrace_call(libc::PT_STEP, self.pid, std::ptr::null_mut(), 0) {
                return Err(KeyCaptureError::new(
                    KeyCaptureErrorKind::AttachFailed,
                    format!(
                        "ptrace(PT_STEP) 单步执行失败：{}",
                        std::io::Error::last_os_error()
                    ),
                ));
            }
            self.stopped = false;
            let deadline = Instant::now() + STEP_TIMEOUT;
            loop {
                if let Some(status) = wait_status(self.pid) {
                    if process_terminated(status) {
                        return Err(KeyCaptureError::new(
                            KeyCaptureErrorKind::ProcessExited,
                            "微信进程在单步执行原指令时退出",
                        ));
                    }
                    if stop_signal(status).is_some() {
                        self.stopped = true;
                        break;
                    }
                }
                if Instant::now() >= deadline {
                    return Err(KeyCaptureError::new(
                        KeyCaptureErrorKind::Timeout,
                        "等待微信完成单步执行超时",
                    ));
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            self.patch_breakpoint()?;
            Ok(())
        }

        fn inspect_breakpoint(&mut self) -> Result<BreakpointHit, KeyCaptureError> {
            let threads = task_thread_ports(self.task.get()).map_err(|error| {
                KeyCaptureError::new(
                    KeyCaptureErrorKind::KeyReadFailed,
                    format!("枚举微信线程失败：{error}"),
                )
            })?;
            let mut result = BreakpointHit::Unrelated;
            for thread in &threads.0 {
                let Ok(mut state) = read_thread_state(*thread) else {
                    continue;
                };
                let pc = state.__pc & 0xffff_ffff_ffff;
                if pc != self.target.address && pc != self.target.address.wrapping_add(4) {
                    continue;
                }
                let pointer = state.__x[1];
                let length = state.__x[2];
                let rounds = state.__x[6] & 0xffff_ffff;
                let rounds_match = match self.target.kind {
                    TargetKind::LegacySink => true,
                    TargetKind::PbkdfStub => rounds == PBKDF2_ROUNDS,
                };
                state.__pc = self.target.address;
                let _ = write_thread_state(*thread, &state);
                if pointer == 0 || length != KEY_LENGTH as u64 || !rounds_match {
                    result = BreakpointHit::Skip;
                    break;
                }
                let mut bytes = read_exact_memory(self.task.get(), pointer, KEY_LENGTH).map_err(|error| {
                    KeyCaptureError::new(
                        KeyCaptureErrorKind::KeyReadFailed,
                        format!("读取 32 字节数据库口令失败：{error}"),
                    )
                })?;
                let mut hex = String::with_capacity(KEY_LENGTH * 2);
                for byte in &bytes {
                    use std::fmt::Write as _;
                    let _ = write!(hex, "{byte:02x}");
                }
                bytes.zeroize();
                result = BreakpointHit::Key(hex);
                break;
            }
            Ok(result)
        }

        fn wait_for_key(&mut self) -> Result<String, KeyCaptureError> {
            let started = Instant::now();
            loop {
                if started.elapsed() >= self.timeout {
                    return Err(KeyCaptureError::new(
                        KeyCaptureErrorKind::Timeout,
                        format!(
                            "等待数据库密钥超时（{} 秒内未命中密钥派生调用）。请先将微信退出登录并停留在登录窗口（保持微信进程运行），再重新获取密钥，并在授权后点击微信的「登录」或「进入微信」。",
                            self.timeout.as_secs()
                        ),
                    ));
                }
                let Some(status) = wait_status(self.pid) else {
                    std::thread::sleep(POLL_INTERVAL);
                    continue;
                };
                if process_terminated(status) {
                    return Err(KeyCaptureError::new(
                        KeyCaptureErrorKind::ProcessExited,
                        "微信进程已退出，无法继续捕获密钥。请重新启动微信并停留在登录窗口后重试。",
                    ));
                }
                let Some(signal) = stop_signal(status) else {
                    continue;
                };
                self.stopped = true;
                if signal == libc::SIGTRAP {
                    match self.inspect_breakpoint()? {
                        BreakpointHit::Key(hex) => return Ok(hex),
                        BreakpointHit::Skip => {
                            self.step_over_breakpoint_instruction()?;
                            self.continue_process(0)?;
                        }
                        BreakpointHit::Unrelated => {
                            self.continue_process(0)?;
                        }
                    }
                } else {
                    self.continue_process(signal)?;
                }
            }
        }

        fn cleanup(&mut self) -> Option<KeyCaptureError> {
            if self.finished {
                return None;
            }
            self.finished = true;
            let mut failures = Vec::new();
            let alive_before = process_exists(self.pid);
            if self.attached && !self.stopped && alive_before {
                // Make sure the target is stopped before restoring code so no
                // thread can execute a half-written instruction stream.
                unsafe {
                    libc::kill(self.pid as libc::pid_t, libc::SIGSTOP);
                }
                let deadline = Instant::now() + CLEANUP_STOP_TIMEOUT;
                while Instant::now() < deadline {
                    if let Some(status) = wait_status(self.pid) {
                        if process_terminated(status) {
                            break;
                        }
                        if stop_signal(status).is_some() {
                            self.stopped = true;
                            break;
                        }
                    }
                    std::thread::sleep(POLL_INTERVAL);
                }
                if !self.stopped && process_exists(self.pid) {
                    failures.push("恢复断点前未能停止微信进程".to_owned());
                }
            }
            if self.patched {
                if let Err(error) = self.restore_original_instruction() {
                    failures.push(error.message);
                }
            }
            if self.attached {
                if ptrace_call(libc::PT_DETACH, self.pid, std::ptr::null_mut(), 0) {
                    self.attached = false;
                    self.stopped = false;
                } else if process_exists(self.pid) {
                    failures.push(format!(
                        "ptrace(PT_DETACH) 解除附加失败：{}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
            if failures.is_empty() || !process_exists(self.pid) {
                None
            } else {
                Some(KeyCaptureError::new(
                    KeyCaptureErrorKind::CleanupFailed,
                    format!("恢复微信运行现场失败：{}", failures.join("；")),
                ))
            }
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            let _ = self.cleanup();
        }
    }

    fn combine_with_cleanup(
        primary: KeyCaptureError,
        cleanup: Option<KeyCaptureError>,
    ) -> KeyCaptureError {
        match cleanup {
            Some(cleanup) => KeyCaptureError::new(
                primary.kind,
                format!("{}；另外{}", primary.message, cleanup.message),
            ),
            None => primary,
        }
    }

    pub fn capture_database_key(
        pid: u32,
        timeout: Duration,
    ) -> Result<CapturedDatabaseKey, KeyCaptureError> {
        capture_database_key_with_ready(pid, timeout, || {})
    }

    /// Captures the database passphrase and invokes `on_ready` as soon as the
    /// breakpoint has been installed and the target has been resumed, so a
    /// coordinator can trigger the key-deriving UI action at the right time.
    pub fn capture_database_key_with_ready<F: FnOnce()>(
        pid: u32,
        timeout: Duration,
        on_ready: F,
    ) -> Result<CapturedDatabaseKey, KeyCaptureError> {
        if pid == 0 {
            return Err(KeyCaptureError::new(
                KeyCaptureErrorKind::InvalidRequest,
                "微信进程 PID 无效",
            ));
        }
        if timeout.is_zero() {
            return Err(KeyCaptureError::new(
                KeyCaptureErrorKind::InvalidRequest,
                "捕获超时时间必须大于 0",
            ));
        }
        let started = Instant::now();
        let task = acquire_task(pid)?;
        let (module, target) = match locate_target(task.get(), pid) {
            Ok(found) => found,
            Err(error) => {
                if !process_exists(pid) {
                    return Err(KeyCaptureError::new(
                        KeyCaptureErrorKind::NoSuchProcess,
                        format!("微信进程（PID {pid}）在定位密钥调用位置时退出"),
                    ));
                }
                return Err(error);
            }
        };
        let target_module = module.path.clone();
        let mut hook = Hook::new(pid, task, target, timeout);
        if let Err(error) = hook.attach_and_patch() {
            let cleanup = hook.cleanup();
            return Err(combine_with_cleanup(error, cleanup));
        }
        on_ready();
        let key_result = hook.wait_for_key();
        let cleanup = hook.cleanup();
        match key_result {
            Ok(hex) => {
                if let Some(cleanup) = cleanup {
                    let mut hex = hex;
                    hex.zeroize();
                    return Err(KeyCaptureError::new(
                        KeyCaptureErrorKind::CleanupFailed,
                        format!("已捕获密钥，但{}；为安全起见未返回该密钥", cleanup.message),
                    ));
                }
                Ok(CapturedDatabaseKey {
                    hex: Zeroizing::new(hex),
                    pid,
                    elapsed: started.elapsed(),
                    target_module,
                    target_address: target.address,
                    target_kind: target.kind.label(),
                })
            }
            Err(error) => Err(combine_with_cleanup(error, cleanup)),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn words_to_bytes(words: &[u32]) -> Vec<u8> {
            let mut bytes = Vec::with_capacity(words.len() * 4);
            for word in words {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            bytes
        }

        fn put_word(bytes: &mut [u8], offset: usize, word: u32) {
            bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }

        fn synthetic_legacy_window() -> Vec<u8> {
            let mut words = vec![
                0x9000_0000, // adrp x0, ...
                0xf940_0000, // ldr x0, [x0]
                0xb400_0000, // cbz x0, ...
                0xd61f_0000, // br x0
                MOV_X3_X2,
                MOV_X2_X1,
            ];
            words.resize(32, 0xd503_201f);
            words[8] = 0x1400_0004; // b +16
            words_to_bytes(&words)
        }

        fn synthetic_sink() -> Vec<u8> {
            words_to_bytes(&[
                0x9000_0000,
                0xf940_0000,
                0xb400_0000,
                0xd61f_0000,
                0xb400_0000, // cbz x0
                0xb400_0002, // cbz x2
                0x3400_0003, // cbz w3
                0xd503_201f,
            ])
        }

        #[test]
        fn recognizes_the_legacy_candidate_and_sink_shapes() {
            let window = synthetic_legacy_window();
            assert!(legacy_candidate_shape(&window));
            assert!(legacy_sink_shape(&synthetic_sink()));

            let mut broken_window = window.clone();
            broken_window[12] ^= 0x01;
            assert!(!legacy_candidate_shape(&broken_window));

            let mut broken_sink = synthetic_sink();
            put_word(&mut broken_sink, 12, 0xd61f_0020); // br x1
            assert!(!legacy_sink_shape(&broken_sink));

            assert!(!legacy_candidate_shape(&window[..0x7c]));
        }

        #[test]
        fn decodes_branch_targets_from_the_window() {
            let window = synthetic_legacy_window();
            let base = 0x1_0000_1000u64;
            let targets = branch_targets(&window, base);
            assert!(targets.contains(&(base + 8 * 4 + 4 * 4)));
            assert!(targets.iter().all(|target| *target >= base));
        }

        #[test]
        fn chooses_the_candidate_nearest_the_known_rva() {
            let base = 0x1_0000_0000u64;
            let candidates = [base + 0x500, base + 0x458_c570, base + 0x1000];
            assert_eq!(
                pick_nearest(&candidates, base, LEGACY_SINK_RVA),
                Some(base + 0x458_c570)
            );
            assert_eq!(
                pick_nearest(&candidates, base, 0),
                Some(base + 0x500)
            );
        }

        #[test]
        fn maps_versions_to_the_expected_sink_strategy() {
            assert_eq!(known_sink_rva(Some("4.1.7.31")), LEGACY_SINK_RVA);
            assert_eq!(known_sink_rva(Some("4.1.6")), LEGACY_SINK_RVA);
            assert_eq!(known_sink_rva(None), LEGACY_SINK_RVA);
            for version in ["4.1.8", "4.2.1", "4.10.0.1", "5.0"] {
                assert_eq!(known_sink_rva(Some(version)), 0, "{version}");
            }
            assert_eq!(app_version_key("4.2.1.1"), Some([4, 2, 1]));
            assert_eq!(app_version_key("bad"), None);
        }

        fn synthetic_image(stub_size: u32) -> Vec<u8> {
            const BASE_STUB_SECTION: usize = 0x200;
            const LINKEDIT_OFFSET: usize = 0x300;
            const SYMTAB_OFFSET: usize = 0x300;
            const STRTAB_OFFSET: usize = 0x340;
            const INDIRECT_OFFSET: usize = 0x380;
            let mut bytes = vec![0_u8; 0x1000];
            put_word(&mut bytes, 0, MH_MAGIC_64);
            put_word(&mut bytes, 12, 6);
            put_word(&mut bytes, 16, 4);
            put_word(&mut bytes, 20, 0x148);

            let mut at = MACHO_HEADER_BYTES;
            // __TEXT segment with one __stubs section.
            put_word(&mut bytes, at, LC_SEGMENT_64);
            put_word(&mut bytes, at + 4, 152);
            bytes[at + 8..at + 14].copy_from_slice(b"__TEXT");
            bytes[at + 24..at + 32].copy_from_slice(&0x1_0000_0000u64.to_le_bytes());
            bytes[at + 32..at + 40].copy_from_slice(&0x1000u64.to_le_bytes());
            bytes[at + 40..at + 48].copy_from_slice(&0u64.to_le_bytes());
            bytes[at + 48..at + 56].copy_from_slice(&0x1000u64.to_le_bytes());
            put_word(&mut bytes, at + 64, 1);
            let section = at + 72;
            bytes[section..section + 7].copy_from_slice(b"__stubs");
            bytes[section + 32..section + 40].copy_from_slice(&(0x1_0000_0200u64).to_le_bytes());
            bytes[section + 40..section + 48]
                .copy_from_slice(&(u64::from(stub_size) * 2).to_le_bytes());
            put_word(&mut bytes, section + 64, 0x8000_0408);
            put_word(&mut bytes, section + 72, stub_size);
            at += 152;

            // __LINKEDIT segment whose vmaddr differs from its file offset.
            put_word(&mut bytes, at, LC_SEGMENT_64);
            put_word(&mut bytes, at + 4, 72);
            bytes[at + 8..at + 18].copy_from_slice(b"__LINKEDIT");
            bytes[at + 24..at + 32].copy_from_slice(&0x1_0000_1000u64.to_le_bytes());
            bytes[at + 40..at + 48].copy_from_slice(&(LINKEDIT_OFFSET as u64).to_le_bytes());
            bytes[at + 48..at + 56].copy_from_slice(&0x100u64.to_le_bytes());
            at += 72;

            put_word(&mut bytes, at, LC_SYMTAB);
            put_word(&mut bytes, at + 4, 24);
            put_word(&mut bytes, at + 8, SYMTAB_OFFSET as u32);
            put_word(&mut bytes, at + 12, 2);
            put_word(&mut bytes, at + 16, STRTAB_OFFSET as u32);
            put_word(&mut bytes, at + 20, 0x40);
            at += 24;

            put_word(&mut bytes, at, LC_DYSYMTAB);
            put_word(&mut bytes, at + 4, 80);
            put_word(&mut bytes, at + 56, INDIRECT_OFFSET as u32);
            put_word(&mut bytes, at + 60, 2);

            let stub_bytes = words_to_bytes(&[0xf001_b210, 0xf940_0a10, 0xd61f_0200]);
            for index in 0..2 {
                let offset = BASE_STUB_SECTION + index * stub_size as usize;
                bytes[offset..offset + 12].copy_from_slice(&stub_bytes);
            }
            put_word(&mut bytes, SYMTAB_OFFSET, 1);
            put_word(&mut bytes, SYMTAB_OFFSET + 16, 11);
            bytes[STRTAB_OFFSET + 1..STRTAB_OFFSET + 9].copy_from_slice(b"not_this");
            let symbol = b"_CCKeyDerivationPBKDF\0";
            bytes[STRTAB_OFFSET + 11..STRTAB_OFFSET + 11 + symbol.len()]
                .copy_from_slice(symbol);
            put_word(&mut bytes, INDIRECT_OFFSET, 0);
            put_word(&mut bytes, INDIRECT_OFFSET + 4, 1);
            bytes
        }

        #[test]
        fn finds_cc_key_derivation_import_stub_in_synthetic_image() {
            let base = 0x2_0000_0000u64;
            for stub_size in [12u32, 16] {
                let image = synthetic_image(stub_size);
                let mut reader = |address: u64, length: usize| {
                    let offset = usize::try_from(address.checked_sub(base)?).ok()?;
                    let end = offset.checked_add(length)?;
                    image.get(offset..end).map(<[u8]>::to_vec)
                };
                let expected = base + 0x200 + u64::from(stub_size);
                assert_eq!(
                    find_import_stub(&mut reader, base, "CCKeyDerivationPBKDF"),
                    Some(expected),
                    "stub size {stub_size}"
                );
                assert_eq!(
                    find_import_stub(&mut reader, base, "CCKeyDerivationPBKDF"),
                    Some(expected)
                );
            }
        }

        #[test]
        fn import_stub_rejects_mismatched_symbol_or_broken_stub() {
            let base = 0x2_0000_0000u64;
            let image = synthetic_image(12);
            let mut reader = |address: u64, length: usize| {
                let offset = usize::try_from(address.checked_sub(base)?).ok()?;
                let end = offset.checked_add(length)?;
                image.get(offset..end).map(<[u8]>::to_vec)
            };
            assert_eq!(
                find_import_stub(&mut reader, base, "CCKeyDerivationPBKDFOther"),
                None
            );
            let mut broken = image.clone();
            broken[0x200 + 12] = 0x1f; // corrupt second stub's first instruction
            let mut broken_reader = |address: u64, length: usize| {
                let offset = usize::try_from(address.checked_sub(base)?).ok()?;
                let end = offset.checked_add(length)?;
                broken.get(offset..end).map(<[u8]>::to_vec)
            };
            assert_eq!(
                find_import_stub(&mut broken_reader, base, "CCKeyDerivationPBKDF"),
                None
            );
        }

        #[test]
        #[ignore = "requires the local WeChat application at /Applications/WeChat.app"]
        fn resolves_the_real_wechat_dylib_import_stub() {
            let path = "/Applications/WeChat.app/Contents/Resources/wechat.dylib";
            let raw = std::fs::read(path).expect("read WeChat dylib");
            let data: &[u8] = if raw.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
                let count = u32::from_be_bytes(raw[4..8].try_into().unwrap()) as usize;
                let mut slice = None;
                for index in 0..count {
                    let record = &raw[8 + index * 20..8 + index * 20 + 20];
                    let cpu = u32::from_be_bytes(record[0..4].try_into().unwrap());
                    if cpu == 0x0100_000c {
                        let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
                        let size = u32::from_be_bytes(record[12..16].try_into().unwrap()) as usize;
                        slice = raw.get(offset..offset + size);
                    }
                }
                slice.expect("arm64 slice in WeChat dylib")
            } else {
                &raw
            };
            let ncmds = le_u32(data, 16).unwrap();
            let sizeofcmds = le_u32(&data, 20).unwrap() as usize;
            let commands = &data[MACHO_HEADER_BYTES..MACHO_HEADER_BYTES + sizeofcmds];
            let parsed = parse_load_commands(commands, ncmds).expect("parse load commands");
            let base = parsed.text_vmaddr;
            let mut reader = |address: u64, length: usize| {
                let (segment, offset_in_segment) = parsed.segments.iter().find_map(|segment| {
                    let end = segment.vmaddr.checked_add(segment.filesize)?;
                    (address >= segment.vmaddr && address.checked_add(length as u64)? <= end)
                        .then_some((segment, address - segment.vmaddr))
                })?;
                let offset = segment.fileoff.checked_add(offset_in_segment)? as usize;
                let end = offset.checked_add(length)?;
                data.get(offset..end).map(<[u8]>::to_vec)
            };
            let stub = find_import_stub(&mut reader, base, "CCKeyDerivationPBKDF");
            assert!(stub.is_some(), "stub not found in real wechat.dylib");
        }

        #[test]
        fn this_process_memory_is_readable_through_its_task_port() {
            let task = unsafe { mach_task_self() };
            let value = 0x0123_4567_89ab_cdefu64;
            let bytes = read_exact_memory(task, (&raw const value) as u64, 8).unwrap();
            assert_eq!(u64::from_le_bytes(bytes.try_into().unwrap()), value);
            assert!(read_memory(task, 1, 4).is_err());
        }

        #[test]
        fn process_existence_distinguishes_current_process() {
            assert!(process_exists(std::process::id()));
            assert!(!process_exists(u32::MAX));
        }
    }
}

pub use platform::{capture_database_key, capture_database_key_with_ready, process_exists};
