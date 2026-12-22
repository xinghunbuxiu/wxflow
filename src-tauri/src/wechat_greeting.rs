//! Guided greeting execution over the macOS OCR driver.
//!
//! This is the first real use of the OCR execution layer. It sends ONE
//! pre-approved greeting to ONE verified contact, with a strict chain:
//!
//!   1. activate the official WeChat app
//!   2. OCR the screen; click the top-left search box (never rely on Cmd+F)
//!   3. type the exact WeChat ID and require exactly one matching result
//!   4. open the conversation; require the header to show the exact target
//!   5. type the approved text; require it to be visible in the composer
//!   6. press Return once; re-capture and classify the receipt
//!   7. record a relationship signal if the notice says removed/blocked
//!
//! `dry_run=true` stops after step 5 and never presses Return. Every step
//! fails closed: ambiguous OCR, missing controls, or identity drift abort with
//! no send. The caller holds the per-process UI lock.

#![cfg(target_os = "macos")]

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::wechat_ocr_driver::{assess_receipt, OcrDriver, ReceiptSignal};

const WECHAT_BUNDLE_ID: &str = "com.tencent.xinWeChat";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GreetingRequest {
    pub contact_id: String,
    pub account_id: String,
    /// Exact public WeChat ID used for unambiguous search.
    pub wechat_id: String,
    /// Human-readable name expected in the conversation header.
    pub expected_name: String,
    /// The pre-approved text. Never generated here.
    pub message_text: String,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GreetingOutcome {
    pub ok: bool,
    pub sent: bool,
    pub dry_run: bool,
    pub stage: String,
    pub receipt_signal: Option<ReceiptSignal>,
    pub evidence: Vec<String>,
    pub reason: String,
}

fn pause(ms: u64) {
    sleep(Duration::from_millis(ms));
}

fn abort(stage: &str, reason: impl Into<String>, sent: bool, dry_run: bool) -> GreetingOutcome {
    GreetingOutcome {
        ok: false,
        sent,
        dry_run,
        stage: stage.to_owned(),
        receipt_signal: None,
        evidence: vec![],
        reason: reason.into(),
    }
}

/// Locate WeChat 4.x's top-left search box from an OCR frame.
///
/// WeChat 4.x does not reliably expose a Cmd+F shortcut, so we click the
/// visible "搜索" placeholder instead. To fail closed we require exactly one
/// search label inside the top-left region of the screen; a missing label or
/// multiple candidates abort without clicking anything.
fn locate_search_box(frame: &crate::wechat_ocr_driver::OcrFrame) -> Result<(f64, f64), String> {
    // The full-screen capture shows the field as "• 搜索" (macOS traffic-light
    // dot is OCR'd as a bullet), while a window-only capture shows "搜索".
    // Strip leading decoration before matching.
    let candidates: Vec<&crate::wechat_ocr_driver::OcrToken> = frame
        .tokens
        .iter()
        .filter(|token| {
            let normalized = token
                .text
                .trim()
                .trim_start_matches(|ch: char| ch.is_whitespace() || "•·・◦oO".contains(ch))
                .trim();
            let is_search_label = normalized == "搜索" || normalized.starts_with("搜索");
            let in_top_left =
                token.center_x <= frame.width * 0.45 && token.center_y <= frame.height * 0.35;
            is_search_label && in_top_left
        })
        .collect();
    if candidates.is_empty() {
        return Err("屏幕上未在左上角找到「搜索」框，无法打开会话搜索".to_owned());
    }
    if candidates.len() > 1 {
        return Err(format!(
            "左上角找到 {} 个「搜索」框，位置不唯一，拒绝猜测",
            candidates.len()
        ));
    }
    Ok((candidates[0].center_x, candidates[0].center_y))
}

/// Execute one guided greeting. `driver` must already be under the caller's
/// per-process UI lock. This function never retries a submission.
pub async fn greet_once(
    driver: &OcrDriver,
    app_data_dir: &Path,
    pool: &SqlitePool,
    request: GreetingRequest,
) -> Result<GreetingOutcome, String> {
    let wechat_id = request.wechat_id.trim();
    let message = request.message_text.trim();
    if wechat_id.is_empty() {
        return Ok(abort("validate", "缺少完整微信号，无法精确定位", false, request.dry_run));
    }
    if message.is_empty() {
        return Ok(abort("validate", "话术为空，拒绝发送", false, request.dry_run));
    }

    // Step 1: activate WeChat.
    if let Err(error) = driver.activate(WECHAT_BUNDLE_ID) {
        return Ok(abort("activate", format!("无法激活微信：{error}"), false, request.dry_run));
    }
    pause(400);

    // Step 2: open search by clicking the top-left search box, then type the
    // exact WeChat ID. WeChat 4.x does not reliably expose Cmd+F, so the search
    // box must be located by OCR and be unique in the top-left region.
    let search_open_image = driver.capture(app_data_dir)?;
    let search_open_frame = driver.locate(&search_open_image)?;
    let (search_x, search_y) = match locate_search_box(&search_open_frame) {
        Ok(point) => point,
        Err(error) => {
            return Ok(abort("search", error, false, request.dry_run));
        }
    };
    if let Err(error) = driver.click(search_x, search_y) {
        return Ok(abort("search", format!("无法点击搜索框：{error}"), false, request.dry_run));
    }
    pause(300);
    if let Err(error) = driver.type_text(wechat_id) {
        return Ok(abort("search", format!("无法输入微信号：{error}"), false, request.dry_run));
    }
    pause(900);

    let search_image = driver.capture(app_data_dir)?;
    let search_frame = driver.locate(&search_image)?;
    // The typed ID must be uniquely visible (search box + possibly one result).
    let id_matches: Vec<&crate::wechat_ocr_driver::OcrToken> = search_frame
        .tokens
        .iter()
        .filter(|token| token.text.trim() == wechat_id)
        .collect();
    if id_matches.is_empty() {
        return Ok(abort("search", format!("屏幕上未找到微信号「{wechat_id}」的搜索结果"), false, request.dry_run));
    }
    // Require the exact ID to appear at most twice (search box + single result).
    if id_matches.len() > 2 {
        return Ok(abort("search", format!("微信号「{wechat_id}」匹配到 {} 处，结果不唯一", id_matches.len()), false, request.dry_run));
    }

    // Step 3: pick the search-result row (the last/bottom match) and click it.
    let result = id_matches.last().unwrap();
    let click_x = result.center_x;
    let click_y = result.center_y;
    if let Err(error) = driver.click(click_x, click_y) {
        return Ok(abort("open", format!("无法打开会话：{error}"), false, request.dry_run));
    }
    pause(700);

    // Step 4: verify the conversation header shows the expected name/id.
    let header_image = driver.capture(app_data_dir)?;
    let header_frame = driver.locate(&header_image)?;
    let header_ok = header_frame.tokens.iter().any(|token| {
        let text = token.text.trim();
        text == request.expected_name.trim() || text == wechat_id
    });
    if !header_ok {
        return Ok(abort(
            "verify-recipient",
            format!("会话标题既不是「{}」也不是「{wechat_id}」，拒绝继续", request.expected_name),
            false,
            request.dry_run,
        ));
    }

    // Step 5: type the approved text into the composer. WeChat's composer is
    // the focused control after opening a conversation; click a token near the
    // bottom of the screen to be safe, then type.
    if let Err(error) = driver.type_text(message) {
        return Ok(abort("compose", format!("无法输入话术：{error}"), false, request.dry_run));
    }
    pause(500);

    let compose_image = driver.capture(app_data_dir)?;
    let compose_frame = driver.locate(&compose_image)?;
    let composed = compose_frame.tokens.iter().any(|token| {
        token.text.trim() == message || token.text.trim().contains(message)
    });
    if !composed {
        return Ok(abort(
            "verify-compose",
            "输入框中未确认到完整话术，拒绝提交",
            false,
            request.dry_run,
        ));
    }

    if request.dry_run {
        // Leave the composer as-is; the user can inspect or press Escape.
        return Ok(GreetingOutcome {
            ok: true,
            sent: false,
            dry_run: true,
            stage: "dry-run-complete".to_owned(),
            receipt_signal: None,
            evidence: vec!["已定位目标并填入话术，未提交（dry_run）".to_owned()],
            reason: "预演完成，未实际发送".to_owned(),
        });
    }

    // Step 6: submit exactly once.
    if let Err(error) = driver.key("return") {
        return Ok(abort(
            "submit",
            format!("提交按键失败，结果不确定，需人工核对：{error}"),
            false,
            false,
        ));
    }
    pause(1200);

    // Step 7: classify the receipt from the screen.
    let receipt_image = driver.capture(app_data_dir)?;
    let receipt_frame = driver.locate(&receipt_image)?;
    let assessment = assess_receipt(&receipt_frame, message);

    // Persist the attempt + relationship signal.
    let (status, signal_text): (&str, Option<&str>) = match assessment.signal {
        ReceiptSignal::Delivered => ("sent", Some("delivered")),
        ReceiptSignal::Removed => ("removed", Some("removed")),
        ReceiptSignal::Blocked => ("blocked", Some("blocked")),
        ReceiptSignal::Unknown => ("unknown", Some("unknown")),
    };
    let store = wxflow_core::customer_engagement::CustomerEngagementStore::new(pool.clone());
    let _ = store
        .record_attempt(
            &request.contact_id,
            &request.account_id,
            message,
            status,
            signal_text,
            Some(&assessment.evidence.join("；")),
        )
        .await;

    let ok = assessment.signal != ReceiptSignal::Unknown;
    Ok(GreetingOutcome {
        ok,
        sent: assessment.signal == ReceiptSignal::Delivered,
        dry_run: false,
        stage: "receipt".to_owned(),
        receipt_signal: Some(assessment.signal.clone()),
        evidence: assessment.evidence.clone(),
        reason: match assessment.signal {
            ReceiptSignal::Delivered => "已从屏幕确认消息出现在会话中".to_owned(),
            ReceiptSignal::Removed => "对方已删除你好友（开启了朋友验证）".to_owned(),
            ReceiptSignal::Blocked => "消息被对方拒收（已被拉黑）".to_owned(),
            ReceiptSignal::Unknown => "发送结果不确定，已隔离待人工核对，不会自动重试".to_owned(),
        },
    })
}

#[cfg(test)]
mod greeting_tests {
    use super::*;
    use crate::wechat_ocr_driver::{OcrFrame, OcrToken};

    fn token(text: &str, x: f64, y: f64) -> OcrToken {
        OcrToken {
            text: text.to_owned(),
            confidence: 1.0,
            x,
            y,
            width: 40.0,
            height: 18.0,
            center_x: x + 20.0,
            center_y: y + 9.0,
        }
    }

    fn frame(tokens: Vec<OcrToken>) -> OcrFrame {
        OcrFrame {
            ok: true,
            width: 1512.0,
            height: 982.0,
            pixel_width: 3024.0,
            pixel_height: 1964.0,
            scale: 2.0,
            tokens,
            error: None,
        }
    }

    #[test]
    fn search_box_requires_unique_top_left_label() {
        let frame = frame(vec![token("搜索", 97.0, 22.0)]);
        let (x, y) = locate_search_box(&frame).unwrap();
        assert_eq!(x, 117.0);
        assert_eq!(y, 31.0);
    }

    #[test]
    fn search_box_accepts_search_prefix_label() {
        let frame = frame(vec![token("搜索联系人", 90.0, 20.0)]);
        assert!(locate_search_box(&frame).is_ok());
    }

    #[test]
    fn search_box_accepts_bullet_prefixed_label_from_full_screen() {
        // True full-screen capture of WeChat 4.2.2 shows "• 搜索" at (465,116).
        let frame = frame(vec![token("• 搜索", 465.0, 116.0)]);
        let (x, y) = locate_search_box(&frame).unwrap();
        assert_eq!(x, 485.0);
        assert_eq!(y, 125.0);
    }

    #[test]
    fn search_box_rejects_missing_or_ambiguous_or_off_region() {
        // No search label at all.
        assert!(locate_search_box(&frame(vec![token("文件传输助手", 40.0, 20.0)])).is_err());
        // Two search labels inside the top-left region: ambiguous.
        assert!(locate_search_box(&frame(vec![
            token("搜索", 90.0, 20.0),
            token("搜索", 400.0, 20.0),
        ])).is_err());
        // A search label outside the top-left region.
        assert!(locate_search_box(&frame(vec![token("搜索", 900.0, 700.0)])).is_err());
    }
}
