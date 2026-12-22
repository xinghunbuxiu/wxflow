//! macOS OCR-based screen driver for WeChat direct-message greeting.
//!
//! This module is the *execution layer*. It deliberately separates:
//!   - observation (capture + locate): read-only, safe to call anytime
//!   - action (click/type/key): requires an explicit, calibrated target anchor
//!   - receipt classification: reads system notices to detect removed/blocked
//!
//! It never decides *who* to message or *what* to say. That is the analysis
//! layer's job. Every action is guarded by the caller's per-process UI lock and
//! the human-paced scheduler in `wechat_greeting_engine`.

#![cfg(target_os = "macos")]

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrToken {
    pub text: String,
    pub confidence: f64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub center_x: f64,
    pub center_y: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrFrame {
    pub ok: bool,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub pixel_width: f64,
    #[serde(default)]
    pub pixel_height: f64,
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default)]
    pub tokens: Vec<OcrToken>,
    #[serde(default)]
    pub error: Option<String>,
}

fn default_scale() -> f64 { 1.0 }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrEnvironment {
    pub ok: bool,
    pub platform: String,
    pub accessibility_trusted: bool,
    pub screen_capture_available: bool,
    pub ocr_languages: Vec<String>,
    pub vision_available: bool,
    pub helper_available: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptSignal {
    /// Message visibly present in the conversation timeline.
    Delivered,
    /// WeChat showed a "friend verification" notice: the contact removed us.
    Removed,
    /// WeChat rejected delivery: the contact blocked us.
    Blocked,
    /// Something changed but could not be classified; must be reconciled by a human.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptAssessment {
    pub signal: ReceiptSignal,
    pub evidence: Vec<String>,
    pub confidence: f64,
}

#[derive(Debug, Clone)]
pub struct OcrDriver {
    helper: PathBuf,
}

impl OcrDriver {
    pub fn new(helper: PathBuf) -> Self {
        Self { helper }
    }

    /// Discover the helper binary: a compiled `wechat_ocr` next to the source
    /// helper during development, or staged under app data in a bundle.
    pub fn discover(app_data_dir: &Path) -> Option<Self> {
        let candidates = [
            app_data_dir.join("bin").join("wechat_ocr"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("helpers").join("wechat_ocr"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("helpers").join("wechat_ocr.swift"),
        ];
        for path in candidates {
            if path.exists() {
                return Some(Self::new(path));
            }
        }
        None
    }

    fn run(&self, args: &[&str]) -> Result<serde_json::Value, String> {
        let is_swift_source = self.helper.extension().and_then(|value| value.to_str()) == Some("swift");
        let mut command = if is_swift_source {
            let mut cmd = Command::new("swift");
            cmd.arg(&self.helper);
            cmd
        } else {
            Command::new(&self.helper)
        };
        command.args(args);
        let output = command.output().map_err(|error| format!("无法启动 OCR 驱动：{error}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("OCR 驱动执行失败：{}", stderr.trim().chars().take(300).collect::<String>()));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let value: serde_json::Value = serde_json::from_str(stdout.trim())
            .map_err(|error| format!("OCR 驱动输出无法解析：{error}"))?;
        if value.get("ok").and_then(|flag| flag.as_bool()) != Some(true) {
            let reason = value.get("error").and_then(|item| item.as_str()).unwrap_or("未知错误");
            return Err(reason.to_owned());
        }
        Ok(value)
    }

    pub fn inspect(&self) -> Result<OcrEnvironment, String> {
        let value = self.run(&["inspect"])?;
        let trusted = value.get("accessibilityTrusted").and_then(|v| v.as_bool()).unwrap_or(false);
        let screen = value.get("screenCaptureAvailable").and_then(|v| v.as_bool()).unwrap_or(false);
        let reason = if !trusted {
            "尚未授予辅助功能权限，无法合成点击与输入"
        } else if !screen {
            "屏幕捕获不可用，请检查屏幕录制权限"
        } else {
            "OCR 执行层就绪；发送仍需校准目标与回执验证"
        };
        Ok(OcrEnvironment {
            ok: value.get("ok").and_then(|v| v.as_bool()).unwrap_or(false),
            platform: value.get("platform").and_then(|v| v.as_str()).unwrap_or("unknown").to_owned(),
            accessibility_trusted: trusted,
            screen_capture_available: screen,
            ocr_languages: value.get("ocrLanguages")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|i| i.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
            vision_available: value.get("visionAvailable").and_then(|v| v.as_bool()).unwrap_or(false),
            helper_available: true,
            reason: reason.to_owned(),
        })
    }

    /// Capture the screen into `app_data_dir/ocr/<timestamp>.png`.
    pub fn capture(&self, app_data_dir: &Path) -> Result<PathBuf, String> {
        let dir = app_data_dir.join("ocr");
        std::fs::create_dir_all(&dir).map_err(|error| format!("无法创建截图目录：{error}"))?;
        let name = format!("{}.png", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis());
        let path = dir.join(name);
        let displayed = path.to_string_lossy().to_string();
        self.run(&["capture", &displayed])?;
        Ok(path)
    }

    /// Capture only a specific WeChat process's main window.
    #[allow(dead_code)]
    pub fn capture_window(&self, app_data_dir: &Path, pid: u32) -> Result<PathBuf, String> {
        let dir = app_data_dir.join("ocr");
        std::fs::create_dir_all(&dir).map_err(|error| format!("无法创建截图目录：{error}"))?;
        let name = format!("{}-window-{}.png", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(), pid);
        let path = dir.join(name);
        let displayed = path.to_string_lossy().to_string();
        let pid_text = pid.to_string();
        self.run(&["capture", &displayed, "--window", &pid_text])?;
        Ok(path)
    }

    pub fn locate(&self, image: &Path) -> Result<OcrFrame, String> {
        let displayed = image.to_string_lossy().to_string();
        let value = self.run(&["locate", &displayed])?;
        let frame: OcrFrame = serde_json::from_value(value)
            .map_err(|error| format!("OCR 结果解析失败：{error}"))?;
        Ok(frame)
    }

    pub fn activate(&self, bundle_id: &str) -> Result<(), String> {
        self.run(&["activate", bundle_id])?;
        Ok(())
    }

    pub fn click(&self, x: f64, y: f64) -> Result<(), String> {
        self.run(&["click", &x.to_string(), &y.to_string()])?;
        Ok(())
    }

    pub fn type_text(&self, text: &str) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("拒绝输入空文本".to_owned());
        }
        self.run(&["type", text])?;
        Ok(())
    }

    pub fn key(&self, name: &str) -> Result<(), String> {
        if !matches!(name, "return" | "escape" | "cmd+f" | "cmd+a") {
            return Err("不支持的按键".to_owned());
        }
        self.run(&["key", name])?;
        Ok(())
    }
}

/// Locate a unique OCR token by exact or normalized text, requiring a single
/// unambiguous match. Returns its center in logical-point coordinates.
#[allow(dead_code)]
pub fn locate_unique(frame: &OcrFrame, needle: &str, exact: bool) -> Result<(f64, f64, OcrToken), String> {
    let needle = needle.trim();
    if needle.is_empty() {
        return Err("定位文本不能为空".to_owned());
    }
    let matches: Vec<&OcrToken> = frame.tokens.iter().filter(|token| {
        let text = token.text.trim();
        if exact {
            text == needle
        } else {
            text.contains(needle) || needle.contains(text)
        }
    }).collect();
    if matches.is_empty() {
        return Err(format!("屏幕上未找到唯一文本「{needle}」"));
    }
    if matches.len() > 1 {
        return Err(format!("文本「{needle}」匹配到 {} 处，拒绝猜测", matches.len()));
    }
    let token = matches[0];
    Ok((token.center_x, token.center_y, token.clone()))
}

/// Classify post-send screen state from OCR text. This is intentionally strict:
/// only clear system notices map to Removed/Blocked; the rest is Unknown unless
/// the exact approved text is visibly present in the timeline.
pub fn assess_receipt(frame: &OcrFrame, sent_text: &str) -> ReceiptAssessment {
    let joined = frame.tokens.iter().map(|token| token.text.trim()).collect::<Vec<_>>().join(" ");
    let removed_markers = ["开启了朋友验证", "还不是你的好友", "请先发送朋友验证", "对方不是你的好友"];
    let blocked_markers = ["消息已发出，但被对方拒收", "消息已发出但被对方拒收", "被对方拒收"];
    for marker in &blocked_markers {
        if joined.contains(marker) {
            return ReceiptAssessment {
                signal: ReceiptSignal::Blocked,
                evidence: vec![marker.to_string()],
                confidence: 0.95,
            };
        }
    }
    for marker in &removed_markers {
        if joined.contains(marker) {
            return ReceiptAssessment {
                signal: ReceiptSignal::Removed,
                evidence: vec![marker.to_string()],
                confidence: 0.95,
            };
        }
    }
    let normalized = sent_text.trim();
    if !normalized.is_empty() {
        let exact = frame.tokens.iter().find(|token| token.text.trim() == normalized);
        if let Some(token) = exact {
            return ReceiptAssessment {
                signal: ReceiptSignal::Delivered,
                evidence: vec![format!("时间线出现已发送文本：{}", token.text)],
                confidence: 0.9,
            };
        }
        // WeChat often splits a message across OCR tokens; require a long enough
        // contiguous fragment to avoid a coincidental match.
        let fragment: String = normalized.chars().take(8).collect();
        if fragment.chars().count() >= 4 && joined.contains(&fragment) {
            return ReceiptAssessment {
                signal: ReceiptSignal::Delivered,
                evidence: vec![format!("时间线出现文本片段：{fragment}")],
                confidence: 0.75,
            };
        }
    }
    ReceiptAssessment {
        signal: ReceiptSignal::Unknown,
        evidence: vec!["未能从屏幕确认发送结果".to_owned()],
        confidence: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str, x: f64, y: f64) -> OcrToken {
        OcrToken {
            text: text.to_owned(), confidence: 1.0, x, y,
            width: 40.0, height: 18.0, center_x: x + 20.0, center_y: y + 9.0,
        }
    }

    #[test]
    fn unique_match_requires_exactly_one_candidate() {
        let frame = OcrFrame {
            ok: true, width: 1000.0, height: 800.0,
            pixel_width: 2000.0, pixel_height: 1600.0, scale: 2.0,
            tokens: vec![token("搜索", 10.0, 10.0)], error: None,
        };
        let (x, y, _) = locate_unique(&frame, "搜索", true).unwrap();
        assert_eq!(x, 30.0);
        assert_eq!(y, 19.0);
        let ambiguous = OcrFrame {
            tokens: vec![token("搜索", 10.0, 10.0), token("搜索", 80.0, 80.0)],
            ..frame
        };
        assert!(locate_unique(&ambiguous, "搜索", true).is_err());
    }

    #[test]
    fn receipt_detects_removed_and_blocked_notices() {
        let frame = OcrFrame {
            ok: true, width: 1000.0, height: 800.0,
            pixel_width: 2000.0, pixel_height: 1600.0, scale: 2.0,
            tokens: vec![token("消息已发出，但被对方拒收", 10.0, 10.0)], error: None,
        };
        assert_eq!(assess_receipt(&frame, "你好").signal, ReceiptSignal::Blocked);
        let frame2 = OcrFrame {
            tokens: vec![token("开启了朋友验证", 10.0, 10.0)], ..frame
        };
        assert_eq!(assess_receipt(&frame2, "你好").signal, ReceiptSignal::Removed);
    }

    #[test]
    fn uncertain_receipt_is_never_treated_as_delivered() {
        let frame = OcrFrame {
            ok: true, width: 1000.0, height: 800.0,
            pixel_width: 2000.0, pixel_height: 1600.0, scale: 2.0,
            tokens: vec![token("无关文字", 10.0, 10.0)], error: None,
        };
        assert_eq!(assess_receipt(&frame, "你好").signal, ReceiptSignal::Unknown);
    }
}
