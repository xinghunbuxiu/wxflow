//! macOS WeChat outbound transport registration and calibration gate.
//!
//! Sending remains fail-closed until (a) a versioned selector profile resolves
//! every required control uniquely on the installed WeChat build and (b) a
//! verifiable provider-side outgoing receipt path has been validated on that
//! build. This registration deliberately advertises receipt/identity
//! verification as unavailable so the queue never claims an item, and
//! `send_text` never types, clicks or submits anything.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use async_trait::async_trait;
use wxflow_core::outbound::{
    OutboundMessage, OutboundMessageTransport, OutboundReceipt, OutboundSendError,
    OutboundTransportCapabilities,
};
use wxflow_core::source::SourcePlatform;

use crate::{
    wechat_accessibility,
    wechat_process_lock::WeChatProcessLockRegistry,
    wechat_selector_profile::{WeChatSelectorBindingRegistry, WeChatSelectorProfile},
};

pub const MACOS_TRANSPORT_TYPE: &str = "wechat";
pub const MACOS_TRANSPORT_INSTANCE: &str = "default";

pub struct MacosWeChatTransport {
    profile: Option<WeChatSelectorProfile>,
    bindings: Arc<WeChatSelectorBindingRegistry>,
    process_locks: Arc<WeChatProcessLockRegistry>,
}

impl MacosWeChatTransport {
    pub fn new(
        profile: Option<WeChatSelectorProfile>,
        bindings: Arc<WeChatSelectorBindingRegistry>,
        process_locks: Arc<WeChatProcessLockRegistry>,
    ) -> Self {
        Self {
            profile,
            bindings,
            process_locks,
        }
    }

    /// Human-readable calibration and receipt-gate status for preflight.
    pub fn calibration_status(&self) -> serde_json::Value {
        let Some(profile) = self.profile.as_ref() else {
            return serde_json::json!({
                "calibrated": false,
                "reason": "未保存控件校准配置；当前微信主窗口可能未向辅助功能暴露可稳定定位的控件"
            });
        };
        let pids = match wechat_accessibility::wechat_process_ids() {
            Ok(pids) => pids,
            Err(error) => {
                return serde_json::json!({"calibrated": false, "reason": error});
            }
        };
        if pids.is_empty() {
            return serde_json::json!({"calibrated": false, "reason": "未检测到运行中的官方微信进程"});
        }
        if pids.len() != 1 {
            return serde_json::json!({"calibrated": false, "reason": "检测到多个微信进程，拒绝在未明确绑定单一进程时发送"});
        }
        let pid = pids[0];
        let bound = self.bindings.get(pid).is_some_and(|binding| binding.profile_id == profile.profile_id);
        let tree = match wechat_accessibility::inspect_tree() {
            Ok(tree) => tree,
            Err(error) => {
                return serde_json::json!({"calibrated": false, "reason": error});
            }
        };
        let match_result = profile
            .match_observed_tree(&tree)
            .map_err(|error| error.to_string())
            .and_then(|counts| {
                profile
                    .validate_match_counts(&counts)
                    .map(|()| counts)
                    .map_err(|error| error.to_string())
            });
        match match_result {
            Err(reason) => serde_json::json!({"calibrated": false, "reason": reason}),
            Ok(counts) => serde_json::json!({
                "calibrated": true,
                "bound": bound,
                "profileId": profile.profile_id,
                "clientVersion": profile.client_version,
                "processId": pid,
                "matchCounts": counts,
                "receiptVerified": false,
                "reason": if bound {
                    "控件校准通过，但可验证发送回执路径尚未建立，发送保持关闭"
                } else {
                    "控件校准通过，但当前进程尚未完成运行时绑定，发送保持关闭"
                }
            }),
        }
    }
}

#[async_trait]
impl OutboundMessageTransport for MacosWeChatTransport {
    fn transport_type(&self) -> &str {
        MACOS_TRANSPORT_TYPE
    }

    fn transport_instance_id(&self) -> &str {
        MACOS_TRANSPORT_INSTANCE
    }

    fn capabilities(&self) -> OutboundTransportCapabilities {
        OutboundTransportCapabilities {
            supported_platforms: vec![SourcePlatform::MacosArm64, SourcePlatform::MacosIntel],
            supports_account_verification: false,
            supports_recipient_verification: false,
            supports_delivery_receipts: false,
            supports_idempotency: true,
        }
    }

    async fn send_text(
        &self,
        _message: OutboundMessage,
    ) -> Result<OutboundReceipt, OutboundSendError> {
        let profile = self.profile.as_ref().ok_or_else(|| {
            OutboundSendError::NotReady("尚未保存经过校准的微信控件配置".to_owned())
        })?;
        let pids = wechat_accessibility::wechat_process_ids()
            .map_err(OutboundSendError::NotReady)?;
        if pids.len() != 1 {
            return Err(OutboundSendError::NotReady(
                "必须唯一确定一个运行中的官方微信进程".to_owned(),
            ));
        }
        let pid = pids[0];
        let binding = self.bindings.get(pid).ok_or_else(|| {
            OutboundSendError::NotReady("当前微信进程未完成控件运行时绑定".to_owned())
        })?;
        if binding.profile_id != profile.profile_id {
            return Err(OutboundSendError::NotReady(
                "微信进程绑定与当前控件配置版本不一致".to_owned(),
            ));
        }
        let tree = wechat_accessibility::inspect_tree().map_err(OutboundSendError::NotReady)?;
        let counts = profile
            .match_observed_tree(&tree)
            .map_err(|error| OutboundSendError::NotReady(error.to_string()))?;
        profile
            .validate_match_counts(&counts)
            .map_err(|error| OutboundSendError::NotReady(error.to_string()))?;
        let _ui_guard = self
            .process_locks
            .acquire(pid)
            .await
            .map_err(OutboundSendError::NotReady)?;
        Err(OutboundSendError::NotReady(
            "macOS 发送回执路径尚未验证，拒绝在未确认已发送消息的情况下提交文本".to_owned(),
        ))
    }
}
