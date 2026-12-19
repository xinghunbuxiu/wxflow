import { useEffect, useRef, useState, type ChangeEvent } from "react";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./styles.css";

type ServiceStatus = {
  state: string;
  mode: string;
  database: string;
  mcp: string;
  mcpEndpoint: string | null;
};

type SyncAccountResult = {
  sourceAccountId: string;
  localAccountId: string | null;
  displayName: string | null;
  status: string;
  error: string | null;
};

type SyncReport = {
  sourceType: string;
  accountsSeen: number;
  accountsSucceeded: number;
  accountsFailed: number;
  accountResults: SyncAccountResult[];
  contactsSeen: number;
  conversationsSeen: number;
  messagesSeen: number;
};

type AccountSummary = {
  id: string;
  sourceType: string;
  sourceInstanceId: string;
  sourceAccountId: string;
  displayName: string | null;
  status: string;
  syncState: string;
  syncStage: string | null;
  lastSyncAt: string | null;
  lastSyncError: string | null;
  archivedAt: string | null;
};

type LocalConversationSummary = {
  id: string;
  accountId: string;
  accountName?: string | null;
  title: string | null;
  conversationType: string;
  lastMessageAt: string | null;
  messageCount: number;
  lastMessagePreview?: string | null;
  lastMessageDirection?: string | null;
};

type WorkspaceOverview = {
  accountCount: number;
  contactCount: number;
  conversationCount: number;
  messageCount: number;
  activeAccountName: string | null;
  activeAccountId: string | null;
  activeAccountSource: string | null;
  lastSyncAt: string | null;
  recentConversations: LocalConversationSummary[];
};

type LocalTimelineAttachment = {
  id: string;
  resourceKind: "image" | "video" | "file" | "voice" | "unknown";
  matchStatus: "matched" | "shared" | "ambiguous" | "missing" | "unmatched";
  relativePath: string | null;
  resourceIdentifier: string | null;
  fileSizeBytes: number | null;
  metadata: Record<string, unknown> | null;
  observedAt: string;
};

type LocalTimelineMessage = {
  id: string;
  direction: string;
  messageType: string;
  contentText: string | null;
  createdAt: string;
  senderName: string | null;
  attachments: LocalTimelineAttachment[];
};

type WeChatAutomationReadiness = {
  platform: string;
  accessibilityPermission: boolean;
  wechatProcessDetected: boolean;
  readyForUiInspection: boolean;
  readyForSending: boolean;
  reason: string;
};
type EngagementDeliveryReadiness = {
  automaticSendReady: boolean;
  dispatchEnabled: boolean;
  reason: string;
  hostPlatform: string;
  queue: { queued: number; sending: number; sent: number; failed: number; cancelled: number; outcomeUnknown: number };
  transports: Array<{
    transportType: string; instanceId: string; eligibleForAutomaticSend: boolean;
    supportsAccountVerification: boolean; supportsRecipientVerification: boolean;
    supportsDeliveryReceipts: boolean; supportsIdempotency: boolean;
    supportedPlatforms: string[];
  }>;
};
type PendingDeliveryHold = {
  itemId: string; resolution: "pending" | "reconciled_not_sent"; reason: string;
  createdAt: string; recipientName: string; messageText: string; attemptCount: number; planTitle: string;
};
type EngagementNotification = {
  notificationId: string; kind: string; title: string; body: string;
  resourceType: string | null; resourceId: string | null; createdAt: string;
};
type PendingEngagementPlan = {
  planId: string; title: string; objective: string; rationale: string; status: string; recipientCount: number;
  maxPerDay: number; maxPerHour: number; quietHoursStart: string | null; quietHoursEnd: string | null; quietHoursTimezone: string | null; createdAt: string;
};
type EngagementPlanPreview = {
  planId: string; title: string; objective: string; rationale: string; status: string;
  recipientCount: number; maxPerDay: number; maxPerHour: number; quietHoursStart: string | null;
  quietHoursEnd: string | null; quietHoursTimezone: string | null; offset: number; limit: number; totalMatching: number; hasMore: boolean;
  recipientQuery: string | null; approvalScope: string;
  summary: { matchedRecipients: number; awaitingApproval: number; queued: number; sent: number; scheduled: number; withEvidence: number };
  items: Array<{ itemId: string; contactId: string; recipientName: string; conversationId: string;
    messageText: string; rationale: string; scheduledAt: string | null; status: string;
    evidence: Array<{ messageId: string; content: string | null; createdAt: string }> }>;
};
type McpConnectionInfo = {
  endpoint: string;
  token: string;
};

type WeChatDatabaseFile = {
  relativePath: string;
  category: string;
  sizeBytes: number;
  modifiedUnixSeconds: number | null;
  format: "plain_sqlite" | "encrypted_or_unknown" | "unreadable";
};

type WeChatAccountDiscovery = {
  accountId: string;
  accountPath: string;
  dbStoragePath: string;
  databases: WeChatDatabaseFile[];
};

type WeChatDoctorReport = {
  appVersion: string;
  operatingSystem: string;
  architecture: string;
  platform: string;
  wechatProcessCount: number;
  wechatProcesses: Array<{ pid: number; processName: string; bundleVersion: string | null; architectures: string[] }>;
  accountCount: number;
  accounts: Array<{ accountLabel: string; databaseCount: number; plainSqliteCount: number; encryptedOrUnknownCount: number; unreadableCount: number; categories: string[] }>;
  keyBackendImplemented: boolean;
  keyBackendStrategy: string;
  warnings: string[];
};

type NativeImportResult = {
  report: {
    localAccountId: string;
    sourceMessagesRead: number;
    sourceMessagesImported: number;
    contactsImported: number;
    conversationsImported: number;
    messagesWithoutStableId: number;
    messagesWithoutTimestamp: number;
    duplicateMessagesReplayed: number;
  };
  shardErrors: string[];
};
type NativeContactImportReport = {
  localAccountId: string;
  databasesRead: number;
  contactsRead: number;
  contactsImported: number;
  sourceObservationsSaved: number;
  skippedInvalidRows: number;
  skippedOversizedFields: number;
  shardErrors: string[];
};


type WeChatMediaAccountMetadata = {
  accountDirectory: string;
  accountNameCandidates: Array<{ value: string; derivation: string }>;
  uinCandidates: Array<{ value: string; sourceFile: string }>;
};

type DecodedWeChatImage = { cachePath: string; format: string; sizeBytes: number };

type NativeWeChatMessage = {
  tableName: string;
  conversationRef: string;
  conversationUsername: string | null;
  localId: number | null;
  serverId: number | null;
  localType: number | null;
  sortSeq: number | null;
  createTime: number | null;
  realSenderId: number | null;
  senderUsername: string | null;
  content: string | null;
  payloadKind: string;
  xmlMetadata: { appType: string | null; title: string | null; description: string | null; url: string | null; fileExtension: string | null } | null;
  contentStatus: string;
  compressionType: number | null;
};

type NativeMessageResourceRead = {
  index: {
    resources: Array<{
      tableName: string;
      messageId: string;
      chatId: string | null;
      chatUsername: string | null;
      messageLocalId: string | null;
      messageSvrId: string | null;
      resourceMd5: string | null;
    }>;
    voiceResources: Array<{ tableName: string; localId: string | null; messageId: string | null; dataIndex: string | null; createTime: string | null; duration: string | null; voiceDataBytes: number | null }>;
    details: Array<{
      tableName: string;
      resourceId: string | null;
      messageId: string | null;
      resourceType: string | null;
      size: string | null;
      createTime: string | null;
      dataIndex: string | null;
      filename: string | null;
      displayName: string | null;
    }>;
    skippedOversizedRows: number;
    skippedInvalidRows: number;
    totalPackedInfoBytes: number;
    chatNameMapEntries: number;
  };
  attribution: {
    resourceMatches: Array<{
      messageId: string;
      chatUsername: string | null;
      identifier: string;
      status: string;
      referencingConversationCount: number;
      candidates: Array<{ relativePath: string; fileName: string; sizeBytes: number; kind: string }>;
    }>;
    fileMatches: Array<{
      messageId: string | null;
      chatUsername: string | null;
      requestedFilename: string;
      status: string;
      candidates: Array<{ relativePath: string; fileName: string; sizeBytes: number; kind: string }>;
    }>;
    scannedFileCount: number;
  };
};

type WeChatMessageLinkInspection = {
  resourceDatabase: string;
  messageDatabases: string[];
  messageShardErrors: string[];
  resourceCount: number;
  messageCount: number;
  matchedCount: number;
  ambiguousCount: number;
  unmatchedCount: number;
  links: Array<{
    resourceMessageId: string;
    resourceMessageLocalId: string | null;
    resourceMessageServerId: string | null;
    chatUsername: string | null;
    status: "matched" | "ambiguous" | "unmatched";
    candidateCount: number;
    message: {
      tableName: string;
      conversationRef: string;
      localId: number | null;
      serverId: number | null;
      createTime: number | null;
    } | null;
  }>;
};
type WeChatResourcePersistenceReport = {
  resourceRows: number;
  matchedMessages: number;
  ambiguousResources: number;
  unmatchedResources: number;
  attachmentCandidates: number;
  attachmentsSaved: number;
  shardErrors: string[];
};


type WeChatKeyCaptureResult = {
  keyCandidate: string;
  pid: number;
  elapsedMs: number;
  targetModule: string;
  targetAddress: string;
  targetKind: string;
  verifiedAccountId: string;
  verifiedDatabase: string;
  encryptedDatabaseCount: number;
  cleanupWarning?: string | null;
  originalReopened?: boolean;
};

type SavedWeChatDatabaseKeyResult = {
  keyCandidate: string;
  verifiedAccountId: string;
  verifiedDatabase: string;
  encryptedDatabaseCount: number;
};

type KeyCloneProgressEvent = {
  stage: string;
  label: string;
  status: "running" | "done" | "failed";
  detail: string | null;
};

type KeyCloneStepState = {
  status: "pending" | "running" | "done" | "failed";
  detail: string | null;
};

const KEY_CLONE_STEPS: Array<{ stage: string; label: string }> = [
  { stage: "preflight", label: "检查微信、辅助功能授权与残留副本" },
  { stage: "clone", label: "创建临时微信副本（APFS 克隆）" },
  { stage: "sign", label: "仅为副本重签调试授权" },
  { stage: "launch", label: "启动副本并定位登录窗口" },
  { stage: "capture", label: "安装断点并自动点击「进入微信」" },
  { stage: "verify", label: "逐库校验捕获的 32 字节口令" },
  { stage: "cleanup", label: "清理副本进程与临时文件" },
];

type KeyAcquisitionReadiness = {
  platform: string;
  strategy: string;
  backendImplemented: boolean;
  requiresElevatedPermission: boolean;
  requiresWechatRestart: boolean;
  processes: Array<{ pid: number; processName: string; executablePath: string | null; bundleVersion: string | null; binaryArchitectures: string[]; targetHasGetTaskAllow: boolean | null; targetHardenedRuntime: boolean | null }>;
  message: string;
  limitations: string[];
};

type DatabaseSchemaReport = {
  relativePath: string;
  databaseRole: string;
  schemaFingerprint: string;
  unknownTableCount: number;
  tables: Array<{
    tableName: string;
    role: string;
    matchedColumns: string[];
    missingRequiredColumns: string[];
    confidence: string;
  }>;
};

type ViewId = "overview" | "engagement" | "customers" | "engine";

function formatCompactCount(value: number): string {
  if (!Number.isFinite(value)) return "—";
  if (value >= 100_000_000) return `${(value / 100_000_000).toFixed(1).replace(/\.0$/, "")} 亿`;
  if (value >= 10_000) return `${(value / 10_000).toFixed(1).replace(/\.0$/, "")} 万`;
  return value.toLocaleString("zh-CN");
}

function parseDateValue(iso: string | null | undefined): Date | null {
  if (!iso) return null;
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? null : date;
}

function formatRelativeTime(iso: string | null | undefined): string {
  const date = parseDateValue(iso);
  if (!date) return "—";
  const diffMs = Date.now() - date.getTime();
  const future = diffMs < 0;
  const absMs = Math.abs(diffMs);
  const minutes = Math.floor(absMs / 60_000);
  const hours = Math.floor(absMs / 3_600_000);
  const days = Math.floor(absMs / 86_400_000);
  if (!future && minutes < 1) return "刚刚";
  if (!future && minutes < 60) return `${minutes} 分钟前`;
  if (!future && hours < 24) return `${hours} 小时前`;
  if (!future && days < 7) return `${days} 天前`;
  const now = new Date();
  const sameYear = date.getFullYear() === now.getFullYear();
  return sameYear
    ? `${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`
    : `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function formatClockTime(iso: string | null | undefined): string {
  const date = parseDateValue(iso);
  if (!date) return "时间未知";
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}

function formatFullDateTime(iso: string | null | undefined): string {
  const date = parseDateValue(iso);
  if (!date) return "时间未知";
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")} ${formatClockTime(iso)}`;
}

function dayKey(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function formatDayLabel(date: Date): string {
  const now = new Date();
  const today = dayKey(now);
  const target = dayKey(date);
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (target === today) return "今天";
  if (target === dayKey(yesterday)) return "昨天";
  const base = `${date.getMonth() + 1} 月 ${date.getDate()} 日`;
  return date.getFullYear() === now.getFullYear() ? base : `${date.getFullYear()} 年 ${base}`;
}

function conversationTitle(conversation: LocalConversationSummary): string {
  const title = (conversation.title || "").trim();
  if (!title) return conversation.conversationType === "group" ? "未命名群聊" : "未命名会话";
  return title;
}

function conversationInitial(title: string, conversationType: string): string {
  if (title.endsWith("@chatroom") || conversationType === "group") return "群";
  if (title.startsWith("gh_")) return "公";
  if (title.startsWith("wxid_")) return "微";
  const chars = Array.from(title.trim());
  return (chars[0] || "聊").toUpperCase();
}

function conversationTone(id: string): number {
  let hash = 0;
  for (let index = 0; index < id.length; index += 1) hash = (hash * 31 + id.charCodeAt(index)) | 0;
  return Math.abs(hash) % 5;
}

function cleanMessagePreview(text: string | null | undefined): string {
  const value = (text || "").trim();
  if (!value) return "暂无消息预览";
  if (value.startsWith("<?xml") || value.startsWith("<msg") || value.startsWith("<appmsg")) return "[卡片或文件消息]";
  return value.replace(/\s+/g, " ").slice(0, 72);
}

function isRawWechatIdentifier(value: string | null | undefined): boolean {
  const normalized = (value || "").trim();
  return /^wxid_[a-z0-9_]+$/i.test(normalized) || /^gh_[a-z0-9]+$/i.test(normalized);
}

function friendlyAccountName(name: string | null | undefined, accountId?: string | null): string {
  const value = (name || "").trim();
  if (!value) return accountId && isRawWechatIdentifier(accountId) ? "本机微信账号" : "未命名账号";
  if (isRawWechatIdentifier(value)) return "本机微信账号";
  return value;
}

function shortIdentifier(value: string | null | undefined): string {
  const normalized = (value || "").trim();
  if (!normalized) return "";
  if (normalized.length <= 20) return normalized;
  return `${normalized.slice(0, 10)}…${normalized.slice(-4)}`;
}

function accountSyncStateLabel(account: AccountSummary): string {
  if (account.archivedAt) return "已归档";
  switch (account.syncState) {
    case "never": return "未同步";
    case "completed": return "已完成";
    case "failed": return "失败";
    case "running": return "同步中";
    case "pending": return "等待同步";
    default: return account.syncState;
  }
}

function decodeXmlEntities(value: string): string {
  return value
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

function messageDisplayText(message: LocalTimelineMessage): string {
  const raw = (message.contentText || "").trim();
  if (!raw) return message.attachments.length > 0 ? "（附件消息）" : "（无文本内容）";
  const decoded = decodeXmlEntities(raw);
  if (/<\/?(msg|appmsg|msgsource|sysmsg|refermsg)\b/i.test(decoded) || /^<\?xml/i.test(decoded)) {
    const cleanText = (value: string) =>
      value
        .replace(/<!\[CDATA\[/g, "")
        .replace(/\]\]>/g, "")
        .replace(/<[^>]+>/g, "")
        .replace(/\s+/g, " ")
        .trim();
    const title = decoded.match(/<title>([\s\S]{1,160}?)<\/title>/i)?.[1];
    if (title && cleanText(title)) return `[卡片消息] ${cleanText(title).slice(0, 72)}`;
    const refer = decoded.match(/<refermsg>[\s\S]*?<content>([\s\S]{1,160}?)<\/content>/i)?.[1];
    if (refer && cleanText(refer)) return `[引用消息] ${cleanText(refer).slice(0, 72)}`;
    return "[卡片、引用或系统消息] 原始 XML 已保存在本地，未在此展开";
  }
  return raw;
}

function messageDirectionLabel(direction: string): string {
  if (direction === "outgoing") return "发出";
  if (direction === "incoming") return "收到";
  return "方向未知";
}

function messageTypeLabel(type: string): string {
  const normalized = type.replace(/^wechat:/i, "");
  if (normalized === "1") return "文本";
  if (normalized === "3") return "图片";
  if (normalized === "34") return "语音";
  if (normalized === "43") return "视频";
  if (normalized === "47") return "表情";
  if (normalized === "49") return "卡片/文件";
  if (normalized === "10000") return "系统消息";
  return type.startsWith("wechat:") ? "微信消息" : type;
}

type TimelineDayGroup = { key: string; label: string; messages: LocalTimelineMessage[] };

function groupTimelineByDay(messages: LocalTimelineMessage[]): TimelineDayGroup[] {
  const ordered = [...messages].sort((left, right) => {
    const leftTime = parseDateValue(left.createdAt)?.getTime() ?? 0;
    const rightTime = parseDateValue(right.createdAt)?.getTime() ?? 0;
    return leftTime - rightTime;
  });
  const groups: TimelineDayGroup[] = [];
  for (const message of ordered) {
    const date = parseDateValue(message.createdAt) || new Date(0);
    const key = dayKey(date);
    const last = groups[groups.length - 1];
    if (last && last.key === key) last.messages.push(message);
    else groups.push({ key, label: formatDayLabel(date), messages: [message] });
  }
  return groups;
}

function countAccessibilityNodes(tree: string | null): { nodes: number; buttons: number } | null {
  if (!tree) return null;
  try {
    const root: unknown = JSON.parse(tree);
    let nodes = 0;
    let buttons = 0;
    const stack: unknown[] = [root];
    while (stack.length > 0) {
      const item = stack.pop();
      if (!item || typeof item !== "object") continue;
      nodes += 1;
      const record = item as Record<string, unknown>;
      const role = typeof record.role === "string" ? record.role : typeof record.AXRole === "string" ? record.AXRole : "";
      if (role.toLowerCase().includes("button")) buttons += 1;
      for (const [key, value] of Object.entries(record)) {
        if (key === "role" || key === "AXRole") continue;
        if (Array.isArray(value)) {
          for (const child of value) if (child && typeof child === "object") stack.push(child);
        } else if (value && typeof value === "object") {
          stack.push(value);
        }
      }
    }
    return { nodes, buttons };
  } catch {
    return null;
  }
}

const NAV_ITEMS: Array<{ id: ViewId; label: string }> = [
  { id: "overview", label: "总览" },
  { id: "engagement", label: "互动" },
  { id: "customers", label: "客户与会话" },
  { id: "engine", label: "数据引擎" },
];

function ViewIcon({ name }: { name: ViewId }) {
  const common = {
    width: 18,
    height: 18,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.7,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
  };
  if (name === "overview") {
    return (
      <svg {...common}>
        <rect x="3" y="3" width="7" height="7" rx="1.6" />
        <rect x="14" y="3" width="7" height="7" rx="1.6" />
        <rect x="3" y="14" width="7" height="7" rx="1.6" />
        <rect x="14" y="14" width="7" height="7" rx="1.6" />
      </svg>
    );
  }
  if (name === "engagement") {
    return (
      <svg {...common}>
        <path d="M21 11.5a8.4 8.4 0 0 1-8.5 8.3 9 9 0 0 1-3.7-.8L3 21l1.9-5.2a8.1 8.1 0 0 1-1-4A8.4 8.4 0 0 1 12.5 3 8.4 8.4 0 0 1 21 11.5Z" />
        <path d="M8.5 11h7M8.5 14.5h4.5" />
      </svg>
    );
  }
  if (name === "customers") {
    return (
      <svg {...common}>
        <path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2" />
        <circle cx="9" cy="7" r="3.6" />
        <path d="M22 21v-2a4 4 0 0 0-3-3.87M16 3.3a4 4 0 0 1 0 7.4" />
      </svg>
    );
  }
  return (
    <svg {...common}>
      <ellipse cx="12" cy="5" rx="8" ry="3" />
      <path d="M4 5v6c0 1.66 3.58 3 8 3s8-1.34 8-3V5" />
      <path d="M4 11v6c0 1.66 3.58 3 8 3s8-1.34 8-3v-6" />
    </svg>
  );
}

const ONBOARDING_STORAGE_KEY = "wxflow.onboarding.v1";
const ONBOARDING_STEP_LABELS = ["欢迎", "数据源", "MCP 连接", "完成"];

function readOnboardingDone(): boolean {
  try {
    return window.localStorage.getItem(ONBOARDING_STORAGE_KEY) === "done";
  } catch {
    return false;
  }
}

type OnboardingWizardProps = {
  step: number;
  onStep: (step: number) => void;
  onFinish: () => void;
  status: ServiceStatus | null;
  connection: McpConnectionInfo | null;
  nativeAccounts: WeChatAccountDiscovery[];
  discovering: boolean;
  discoveryError: string | null;
  onScan: () => void;
};

function OnboardingWizard({ step, onStep, onFinish, status, connection, nativeAccounts, discovering, discoveryError, onScan }: OnboardingWizardProps) {
  const [tokenVisible, setTokenVisible] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);

  const copy = async (text: string, label: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(label);
      window.setTimeout(() => setCopied((current) => (current === label ? null : current)), 2200);
    } catch {
      setCopied("复制失败，请手动选择文本复制");
    }
  };

  const mcpConfig = connection
    ? JSON.stringify(
        {
          mcpServers: {
            wxflow: {
              type: "http",
              url: connection.endpoint,
              headers: { Authorization: `Bearer ${connection.token}` },
            },
          },
        },
        null,
        2,
      )
    : "";

  const databaseCount = nativeAccounts.reduce((total, account) => total + account.databases.length, 0);

  return (
    <div className="onboarding">
      <div className="onboarding-glow" aria-hidden="true" />
      <header className="onboarding-header">
        <div className="brand">
          <div className="brand-mark">w</div>
          <div>
            <div className="brand-name">wxflow</div>
            <div className="brand-caption">LOCAL WECHAT WORKSPACE</div>
          </div>
        </div>
        <span className="local-pill">
          <i className="pill-dot" aria-hidden="true" />
          本地模式 · 数据仅存本机
        </span>
      </header>

      <main className="onboarding-card">
        <ol className="onboarding-progress" aria-label="配置进度">
          {ONBOARDING_STEP_LABELS.map((label, index) => (
            <li
              key={label}
              className={index === step ? "onboarding-step current" : index < step ? "onboarding-step complete" : "onboarding-step"}
              aria-current={index === step ? "step" : undefined}
            >
              <span className="step-dot">{index < step ? "✓" : index + 1}</span>
              <em>{label}</em>
            </li>
          ))}
        </ol>

        {step === 0 && (
          <section className="onboarding-body">
            <p className="eyebrow">FIRST-RUN SETUP</p>
            <h1>
              三步完成本地配置，<span className="accent-text">开始整理会话。</span>
            </h1>
            <p className="onboarding-lead">
              wxflow 会在本机启动服务并发现微信数据目录。所有会话、客户记忆与任务数据都只保存在这台设备上。
            </p>
            <div className="onboarding-checks">
              <div className="onboarding-check">
                <span className="check-icon">01</span>
                <div>
                  <strong>发现本机微信数据</strong>
                  <small>只读扫描标准目录，不修改微信原始数据库。</small>
                </div>
              </div>
              <div className="onboarding-check">
                <span className="check-icon">02</span>
                <div>
                  <strong>连接本地 MCP</strong>
                  <small>获得仅本机可访问的 Endpoint 与访问 Token，接入本地 AI 客户端。</small>
                </div>
              </div>
              <div className="onboarding-check">
                <span className="check-icon">03</span>
                <div>
                  <strong>进入工作台看板</strong>
                  <small>审核互动策略、查看会话时间线并管理客户数据。</small>
                </div>
              </div>
            </div>
            <div className="hero-chips onboarding-chips">
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />数据仅存本机</span>
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />MCP 仅监听 127.0.0.1</span>
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />无需注册</span>
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />不会自动发送消息</span>
            </div>
            <div className="onboarding-actions">
              <button type="button" className="onboarding-primary" onClick={() => onStep(1)}>开始配置</button>
              <button type="button" className="onboarding-ghost" onClick={onFinish}>跳过，直接进入工作台</button>
            </div>
          </section>
        )}

        {step === 1 && (
          <section className="onboarding-body">
            <p className="eyebrow">STEP 1 · DATA SOURCE</p>
            <h1>
              发现本机微信数据<span className="accent-text">。</span>
            </h1>
            <p className="onboarding-lead">
              wxflow 只读扫描微信的标准数据目录，识别账号与数据库结构。此步骤可以稍后在工作台的「数据引擎」中继续。
            </p>
            <div className="onboarding-scan-state">
              {discovering ? (
                <div className="scan-line"><span className="scan-spinner" aria-hidden="true" />正在扫描本机微信数据目录…</div>
              ) : discoveryError ? (
                <p className="error-text">扫描失败：{discoveryError}</p>
              ) : nativeAccounts.length === 0 ? (
                <p className="muted">未发现标准位置下的微信数据目录。可确认微信已安装并登录后重试，或先跳过，稍后在「数据引擎」中配置。</p>
              ) : (
                <div className="onboarding-source-list">
                  {nativeAccounts.map((account) => (
                    <article key={account.accountPath} className="onboarding-source">
                      <div>
                        <strong>{account.accountId}</strong>
                        <small>{account.dbStoragePath}</small>
                      </div>
                      <span className="source-ready">{account.databases.length} 个数据库 · 已发现</span>
                    </article>
                  ))}
                </div>
              )}
            </div>
            <div className="onboarding-actions">
              <button type="button" className="onboarding-primary" onClick={() => onStep(2)}>
                {nativeAccounts.length > 0 ? "下一步：连接 MCP" : "先继续，稍后配置"}
              </button>
              <button type="button" className="onboarding-ghost" disabled={discovering} onClick={onScan}>
                {discovering ? "扫描中…" : "重新扫描"}
              </button>
              <button type="button" className="onboarding-link" onClick={() => onStep(0)}>上一步</button>
            </div>
          </section>
        )}

        {step === 2 && (
          <section className="onboarding-body">
            <p className="eyebrow">STEP 2 · MCP CONNECTION</p>
            <h1>
              把本地 MCP <span className="accent-text">接到你的 AI 客户端。</span>
            </h1>
            <p className="onboarding-lead">
              wxflow 的 MCP 服务只监听 127.0.0.1，并用每次安装独立的 Token 鉴权。复制下面的配置到支持 Streamable HTTP 的 MCP 客户端即可。
            </p>
            {connection ? (
              <>
                <div className="onboarding-mcp">
                  <div className="connection-field">
                    <span>Endpoint</span>
                    <code>{connection.endpoint}</code>
                  </div>
                  <div className="connection-field">
                    <span>访问 Token</span>
                    <code>{tokenVisible ? connection.token : "••••••••••••••••"}</code>
                    <div className="token-actions">
                      <button type="button" onClick={() => setTokenVisible((visible) => !visible)} aria-label={tokenVisible ? "隐藏 Token" : "显示 Token"}>
                        {tokenVisible ? "隐藏 Token" : "显示 Token"}
                      </button>
                      <button type="button" onClick={() => void copy(connection.token, "token")}>复制 Token</button>
                    </div>
                  </div>
                </div>
                <div className="onboarding-config">
                  <div className="onboarding-config-head">
                    <strong>MCP 客户端配置示例</strong>
                    <button type="button" onClick={() => void copy(mcpConfig, "config")}>{copied === "config" ? "已复制 ✓" : "复制配置"}</button>
                  </div>
                  <pre>{mcpConfig}</pre>
                </div>
                {copied === "token" && <p className="onboarding-copied">Token 已复制到剪贴板。</p>}
                {copied === "config" && <p className="onboarding-copied">MCP 配置已复制到剪贴板。</p>}
                {copied === "复制失败，请手动选择文本复制" && <p className="error-text">{copied}</p>}
              </>
            ) : (
              <p className="muted">正在读取本地 MCP 连接信息…</p>
            )}
            <div className="onboarding-actions">
              <button type="button" className="onboarding-primary" onClick={() => onStep(3)}>下一步：完成配置</button>
              <button type="button" className="onboarding-link" onClick={() => onStep(1)}>上一步</button>
            </div>
          </section>
        )}

        {step === 3 && (
          <section className="onboarding-body">
            <p className="eyebrow">STEP 3 · READY</p>
            <h1>
              配置完成，<span className="accent-text">进入工作台看板。</span>
            </h1>
            <p className="onboarding-lead">
              你可以随时在侧边栏重新运行引导，或在工作台中继续导入会话、审核互动策略和检查本机数据源。
            </p>
            <div className="onboarding-summary">
              <div className="summary-item">
                <span>本地服务</span>
                <strong>{status ? (status.state === "running" ? "运行中" : status.state) : "正在读取"}</strong>
              </div>
              <div className="summary-item">
                <span>MCP 服务</span>
                <strong>{connection ? connection.endpoint.replace(/^https?:\/\//, "") : "尚未就绪"}</strong>
              </div>
              <div className="summary-item">
                <span>微信数据源</span>
                <strong>{databaseCount > 0 ? `${nativeAccounts.length} 个账号 · ${databaseCount} 个数据库` : "未发现（可稍后配置）"}</strong>
              </div>
            </div>
            <div className="onboarding-actions">
              <button type="button" className="onboarding-primary" onClick={onFinish}>进入工作台看板</button>
              <button type="button" className="onboarding-link" onClick={() => onStep(2)}>上一步</button>
            </div>
          </section>
        )}
      </main>
      <p className="onboarding-foot">数据默认保存在此设备 · 无需注册 · 不会自动发送消息</p>
    </div>
  );
}

export default function App() {
  const [activeView, setActiveView] = useState<ViewId>("overview");
  const [onboardingStep, setOnboardingStep] = useState<number | null>(() => (readOnboardingDone() ? null : 0));
  const [status, setStatus] = useState<ServiceStatus | null>(null);
  const [connection, setConnection] = useState<McpConnectionInfo | null>(null);
  const [tokenVisible, setTokenVisible] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [importMessage, setImportMessage] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const [accounts, setAccounts] = useState<AccountSummary[]>([]);
  const [overview, setOverview] = useState<WorkspaceOverview | null>(null);
  const [overviewError, setOverviewError] = useState<string | null>(null);
  const [selectedLocalAccountId, setSelectedLocalAccountId] = useState("");
  const [localConversations, setLocalConversations] = useState<LocalConversationSummary[]>([]);
  const [conversationsLoading, setConversationsLoading] = useState(false);
  const [conversationSearch, setConversationSearch] = useState("");
  const [selectedLocalConversationId, setSelectedLocalConversationId] = useState("");
  const [localTimeline, setLocalTimeline] = useState<LocalTimelineMessage[]>([]);
  const [timelineLoading, setTimelineLoading] = useState(false);
  const [timelineError, setTimelineError] = useState<string | null>(null);
  const pendingConversationRef = useRef<{ accountId: string; conversationId: string } | null>(null);
  const timelineListRef = useRef<HTMLDivElement | null>(null);
  const [engagementNotifications, setEngagementNotifications] = useState<EngagementNotification[]>([]);
  const [pendingDeliveryHolds, setPendingDeliveryHolds] = useState<PendingDeliveryHold[]>([]);
  const [engagementReadiness, setEngagementReadiness] = useState<EngagementDeliveryReadiness | null>(null);
  const [wechatAutomationReadiness, setWechatAutomationReadiness] = useState<WeChatAutomationReadiness | null>(null);
  const [wechatAccessibilityTree, setWechatAccessibilityTree] = useState<string | null>(null);
  const [pendingEngagementPlans, setPendingEngagementPlans] = useState<PendingEngagementPlan[]>([]);
  const [engagementPreview, setEngagementPreview] = useState<EngagementPlanPreview | null>(null);
  const [engagementError, setEngagementError] = useState<string | null>(null);
  const [engagementBusy, setEngagementBusy] = useState(false);
  const [engagementRecipientQuery, setEngagementRecipientQuery] = useState("");
  const knownEngagementNotificationIds = useRef<Set<string> | null>(null);

  const [nativeAccounts, setNativeAccounts] = useState<WeChatAccountDiscovery[]>([]);
  const [mediaAccountMetadata, setMediaAccountMetadata] = useState<Record<string, WeChatMediaAccountMetadata>>({});
  const [mediaMetadataErrors, setMediaMetadataErrors] = useState<Record<string, string>>({});
  const [decodedImagePreviews, setDecodedImagePreviews] = useState<Record<string, DecodedWeChatImage>>({});
  const [mediaDecodeErrors, setMediaDecodeErrors] = useState<Record<string, string>>({});
  const [discovering, setDiscovering] = useState(false);
  const [discoveryError, setDiscoveryError] = useState<string | null>(null);
  const [keyReadiness, setKeyReadiness] = useState<KeyAcquisitionReadiness | null>(null);
  const [keyReadinessError, setKeyReadinessError] = useState<string | null>(null);
  const [checkingKeyReadiness, setCheckingKeyReadiness] = useState(false);
  const [capturingKey, setCapturingKey] = useState(false);
  const [cloningKey, setCloningKey] = useState(false);
  const [cloneProgress, setCloneProgress] = useState<Record<string, KeyCloneStepState>>({});
  const [keyCaptureResult, setKeyCaptureResult] = useState<WeChatKeyCaptureResult | null>(null);
  const [keyCaptureError, setKeyCaptureError] = useState<string | null>(null);
  const [doctorReport, setDoctorReport] = useState<WeChatDoctorReport | null>(null);
  const [runningDoctor, setRunningDoctor] = useState(false);
  const [doctorError, setDoctorError] = useState<string | null>(null);
  const [databaseKeyCandidates, setDatabaseKeyCandidates] = useState<Record<string, string>>({});
  const [savedDatabaseKeyCount, setSavedDatabaseKeyCount] = useState(0);
  const [messageLinkPreviews, setMessageLinkPreviews] = useState<Record<string, WeChatMessageLinkInspection>>({});
  const [messageLinkErrors, setMessageLinkErrors] = useState<Record<string, string>>({});
  const [resourcePersistenceReports, setResourcePersistenceReports] = useState<Record<string, WeChatResourcePersistenceReport>>({});
  const [resourcePersistenceErrors, setResourcePersistenceErrors] = useState<Record<string, string>>({});

  const encryptedDatabaseKeysReady = (() => {
    let encryptedCount = 0;
    for (const account of nativeAccounts) {
      for (const database of account.databases) {
        if (database.format !== "encrypted_or_unknown") continue;
        encryptedCount += 1;
        const key = `${account.accountPath}::${database.relativePath}`;
        if (!databaseKeyCandidates[key]?.trim()) return false;
      }
    }
    return encryptedCount > 0;
  })();

  const refreshWorkspaceOverview = async () => {
    try {
      setOverview(await invoke<WorkspaceOverview>("get_workspace_overview"));
      setOverviewError(null);
    } catch (reason) {
      setOverviewError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const [inspectingDatabase, setInspectingDatabase] = useState<string | null>(null);
  const [schemaReports, setSchemaReports] = useState<Record<string, DatabaseSchemaReport>>({});
  const [schemaErrors, setSchemaErrors] = useState<Record<string, string>>({});
  const [messagePreviews, setMessagePreviews] = useState<Record<string, NativeWeChatMessage[]>>({});
  const [messageErrors, setMessageErrors] = useState<Record<string, string>>({});
  const [resourcePreviews, setResourcePreviews] = useState<Record<string, NativeMessageResourceRead>>({});
  const [resourceErrors, setResourceErrors] = useState<Record<string, string>>({});
  const [nativeImporting, setNativeImporting] = useState<string | null>(null);
  const [nativeImportErrors, setNativeImportErrors] = useState<Record<string, string>>({});
  const [nativeImportReports, setNativeImportReports] = useState<Record<string, NativeImportResult>>({});
  const [nativeContactImporting, setNativeContactImporting] = useState<string | null>(null);
  const [nativeContactImportErrors, setNativeContactImportErrors] = useState<Record<string, string>>({});
  const [nativeContactImportReports, setNativeContactImportReports] = useState<Record<string, NativeContactImportReport>>({});



  useEffect(() => {
    Promise.all([
      invoke<ServiceStatus>("get_service_status"),
      invoke<McpConnectionInfo>("get_mcp_connection_info"),
      invoke<AccountSummary[]>("list_accounts"),
      invoke<WeChatAccountDiscovery[]>("discover_wechat_accounts"),
      invoke<SavedWeChatDatabaseKeyResult[]>("load_saved_wechat_database_keys").catch((reason: unknown) => {
        setKeyCaptureError(reason instanceof Error ? reason.message : String(reason));
        return [];
      }),
    ])
      .then(([nextStatus, nextConnection, nextAccounts, discoveredAccounts, savedKeys]) => {
        setStatus(nextStatus);
        setConnection(nextConnection);
        setAccounts(nextAccounts);
        setNativeAccounts(discoveredAccounts);
        setSavedDatabaseKeyCount(savedKeys.length);
        if (savedKeys.length > 0) {
          setDatabaseKeyCandidates((current) => {
            const next = { ...current };
            for (const saved of savedKeys) {
              for (const account of discoveredAccounts) {
                if (account.accountId !== saved.verifiedAccountId) continue;
                for (const database of account.databases) {
                  if (database.format === "encrypted_or_unknown") {
                    next[`${account.accountPath}::${database.relativePath}`] = saved.keyCandidate;
                  }
                }
              }
            }
            return next;
          });
        }
      })
      .catch((reason: unknown) => {
        setError(reason instanceof Error ? reason.message : String(reason));
      });
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<KeyCloneProgressEvent>("wechat-key-clone-progress", (event) => {
      if (disposed) return;
      const { stage, status, detail } = event.payload;
      setCloneProgress((current) => ({ ...current, [stage]: { status, detail } }));
    })
      .then((dispose) => {
        if (disposed) dispose();
        else unlisten = dispose;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    window.scrollTo({ top: 0, behavior: "smooth" });
  }, [activeView]);

  useEffect(() => {
    let active = true;
    const refresh = async () => {
      try {
        const [notifications, plans, readiness, automationReadiness, deliveryHolds] = await Promise.all([
          invoke<EngagementNotification[]>("list_engagement_notifications", { limit: 100 }),
          invoke<PendingEngagementPlan[]>("list_pending_engagement_plans", { limit: 100 }),
          invoke<EngagementDeliveryReadiness>("get_engagement_delivery_readiness"),
          invoke<WeChatAutomationReadiness>("get_wechat_automation_readiness"),
          invoke<PendingDeliveryHold[]>("list_pending_delivery_holds", { limit: 100 }),
        ]);
        if (active) {
          const known = knownEngagementNotificationIds.current;
          if (known === null) {
            knownEngagementNotificationIds.current = new Set(notifications.map((item) => item.notificationId));
          } else {
            const fresh = notifications.filter((item) => !known.has(item.notificationId));
            for (const item of notifications) known.add(item.notificationId);
            if (fresh.length > 0) {
              void (async () => {
                let granted = await isPermissionGranted();
                if (!granted) granted = (await requestPermission()) === "granted";
                if (granted) for (const item of fresh) sendNotification({ title: item.title, body: item.body });
              })();
            }
          }
          setEngagementNotifications(notifications);
          setPendingEngagementPlans(plans);
          setEngagementReadiness(readiness);
          setWechatAutomationReadiness(automationReadiness);
          setPendingDeliveryHolds(deliveryHolds);
          setEngagementError(null);
        }
      } catch (reason) {
        if (active) setEngagementError(reason instanceof Error ? reason.message : String(reason));
      }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 15000);
    return () => { active = false; window.clearInterval(timer); };
  }, []);

  const openEngagementPreview = async (planId: string, offset = 0, recipientQuery = engagementRecipientQuery) => {
    setEngagementBusy(true); setEngagementError(null);
    try {
      setEngagementPreview(await invoke<EngagementPlanPreview>("get_engagement_plan_preview", {
        planId, offset, limit: 20, recipientQuery: recipientQuery.trim() || null,
      }));
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const reviewEngagementPlan = async (planId: string, decision: "approve" | "reject") => {
    if (engagementPreview?.planId !== planId) { setEngagementError("请先打开该策略的预览，再进行批量确认。"); return; }
    setEngagementBusy(true); setEngagementError(null);
    try {
      await invoke("review_engagement_plan", { planId, decision, note: null });
      setEngagementPreview(null);
      const [notifications, plans, readiness] = await Promise.all([
        invoke<EngagementNotification[]>("list_engagement_notifications", { limit: 100 }),
        invoke<PendingEngagementPlan[]>("list_pending_engagement_plans", { limit: 100 }),
        invoke<EngagementDeliveryReadiness>("get_engagement_delivery_readiness"),
      ]);
      setEngagementNotifications(notifications); setPendingEngagementPlans(plans); setEngagementReadiness(readiness);
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const controlEngagementPlan = async (planId: string, action: "pause" | "resume" | "cancel") => {
    const labels = { pause: "暂停", resume: "恢复", cancel: "取消" };
    if (!window.confirm(`确定要${labels[action]}这项互动策略吗？`)) return;
    setEngagementBusy(true); setEngagementError(null);
    try {
      await invoke("control_engagement_plan", { planId, action, note: null });
      if (engagementPreview?.planId === planId) setEngagementPreview(null);
      const [notifications, plans, readiness] = await Promise.all([
        invoke<EngagementNotification[]>("list_engagement_notifications", { limit: 100 }),
        invoke<PendingEngagementPlan[]>("list_pending_engagement_plans", { limit: 100 }),
        invoke<EngagementDeliveryReadiness>("get_engagement_delivery_readiness"),
      ]);
      setEngagementNotifications(notifications); setPendingEngagementPlans(plans); setEngagementReadiness(readiness);
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const copyWeChatAccessibilityTree = async () => {
    if (!wechatAccessibilityTree) return;
    try {
      await navigator.clipboard.writeText(wechatAccessibilityTree);
      setEngagementError(null);
    } catch (reason) {
      setEngagementError("复制失败，请手动选择下方诊断内容复制。");
    }
  };

  const inspectWeChatAccessibilityTree = async () => {
    setEngagementBusy(true); setEngagementError(null);
    try {
      const tree = await invoke<unknown>("inspect_wechat_accessibility_tree");
      setWechatAccessibilityTree(JSON.stringify(tree, null, 2));
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const reconcileDeliveryHold = async (itemId: string, resolution: "sent" | "not_sent") => {
    const prompt = resolution === "sent"
      ? "请先在微信客户端核实这条消息确实已发送。确认后将记录为已发送。"
      : "请先在微信客户端核实这条消息确实没有发送。确认后仍不会自动重发。";
    if (!window.confirm(prompt)) return;
    setEngagementBusy(true); setEngagementError(null);
    try {
      await invoke("reconcile_delivery_hold", {
        itemId, resolution, providerMessageId: null,
        note: "用户在微信客户端人工核对",
      });
      setPendingDeliveryHolds(await invoke<PendingDeliveryHold[]>("list_pending_delivery_holds", { limit: 100 }));
      const readiness = await invoke<EngagementDeliveryReadiness>("get_engagement_delivery_readiness");
      setEngagementReadiness(readiness);
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const retryReconciledDelivery = async (itemId: string) => {
    if (!window.confirm("已核实原消息未发送。确认将该消息重新放回发送队列？")) return;
    setEngagementBusy(true); setEngagementError(null);
    try {
      await invoke("retry_reconciled_delivery_item", { itemId, note: "用户确认核实未发送后重新排队" });
      setPendingDeliveryHolds(await invoke<PendingDeliveryHold[]>("list_pending_delivery_holds", { limit: 100 }));
      const readiness = await invoke<EngagementDeliveryReadiness>("get_engagement_delivery_readiness");
      setEngagementReadiness(readiness);
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const markEngagementNotificationRead = async (notificationId: string) => {
    try {
      await invoke("mark_engagement_notification_read", { notificationId });
      setEngagementNotifications((current) => current.filter((item) => item.notificationId !== notificationId));
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
  };

  const toggleAccountArchive = async (account: AccountSummary) => {
    try {
      await invoke(account.archivedAt ? "restore_source_account" : "archive_source_account", { accountId: account.id });
      setAccounts(await invoke<AccountSummary[]>("list_accounts"));
      void refreshWorkspaceOverview();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleImport = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;

    if (!file.name.toLowerCase().endsWith(".json")) {
      setImportError("请选择 JSON 导入文件。");
      return;
    }
    if (file.size > 100 * 1024 * 1024) {
      setImportError("导入文件超过 100 MB 限制。");
      return;
    }

    setImporting(true);
    setImportError(null);
    setImportMessage(null);
    try {
      const bundleJson = await file.text();
      const report = await invoke<SyncReport>("import_bundle", { bundleJson });
      setAccounts(await invoke<AccountSummary[]>("list_accounts"));
      const failedAccounts = report.accountResults
        .filter((account) => account.status === "failed")
        .map((account) => account.displayName || account.sourceAccountId);
      setImportMessage(
        `同步完成：${report.accountsSucceeded}/${report.accountsSeen} 个账号成功，${report.accountsFailed} 个失败；${report.contactsSeen} 位联系人、${report.conversationsSeen} 个会话、${report.messagesSeen} 条消息。${failedAccounts.length ? ` 失败账号：${failedAccounts.join("、")}。` : ""}`
      );
      void refreshWorkspaceOverview();
    } catch (reason) {
      setImportError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setImporting(false);
    }
  };

  const scanWechatData = async () => {
    setDiscovering(true);
    setDiscoveryError(null);
    try {
      setNativeAccounts(await invoke<WeChatAccountDiscovery[]>("discover_wechat_accounts"));
    } catch (reason) {
      setDiscoveryError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setDiscovering(false);
    }
  };

  useEffect(() => {
    if (onboardingStep === 1 && nativeAccounts.length === 0 && !discoveryError && !discovering) {
      void scanWechatData();
    }
    // 仅在进入引导的数据源步骤时触发一次扫描
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onboardingStep]);

  const decodeWechatImage = async (account: WeChatAccountDiscovery, relativePath: string, uin: string, accountName: string) => {
    const key = account.accountPath + "::" + relativePath + "::" + uin + "::" + accountName;
    setMediaDecodeErrors((current) => ({ ...current, [key]: "" }));
    try {
      const decoded = await invoke<DecodedWeChatImage>("decode_wechat_image_dat", { accountRoot: account.accountPath, relativePath, uin, accountName });
      setDecodedImagePreviews((current) => ({ ...current, [key]: decoded }));
    } catch (reason) {
      setMediaDecodeErrors((current) => ({ ...current, [key]: reason instanceof Error ? reason.message : String(reason) }));
    }
  };

  const inspectMediaAccountMetadata = async (account: WeChatAccountDiscovery) => {
    setMediaMetadataErrors((current) => ({ ...current, [account.accountPath]: "" }));
    try {
      const metadata = await invoke<WeChatMediaAccountMetadata>("get_wechat_media_account_metadata", {
        accountRoot: account.accountPath,
      });
      setMediaAccountMetadata((current) => ({ ...current, [account.accountPath]: metadata }));
    } catch (reason) {
      setMediaMetadataErrors((current) => ({
        ...current,
        [account.accountPath]: reason instanceof Error ? reason.message : String(reason),
      }));
    }
  };

  const checkKeyAcquisitionReadiness = async () => {
    setCheckingKeyReadiness(true);
    setKeyReadinessError(null);
    try {
      setKeyReadiness(await invoke<KeyAcquisitionReadiness>("get_wechat_key_acquisition_readiness"));
    } catch (reason) {
      setKeyReadinessError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setCheckingKeyReadiness(false);
    }
  };

  const applyCapturedDatabaseKey = async (result: WeChatKeyCaptureResult) => {
    const discoveredAccounts = await invoke<WeChatAccountDiscovery[]>("discover_wechat_accounts");
    setNativeAccounts(discoveredAccounts);
    setKeyCaptureResult(result);
    setSavedDatabaseKeyCount((current) => Math.max(current, 1));
    setDatabaseKeyCandidates((current) => {
      const next = { ...current };
      for (const account of discoveredAccounts) {
        if (account.accountId !== result.verifiedAccountId) continue;
        for (const database of account.databases) {
          if (database.format === "encrypted_or_unknown") {
            next[`${account.accountPath}::${database.relativePath}`] = result.keyCandidate;
          }
        }
      }
      return next;
    });
  };

  const captureWechatDatabaseKeyViaClone = async () => {
    setCloningKey(true);
    setKeyCaptureError(null);
    setKeyCaptureResult(null);
    setCloneProgress({});
    try {
      const result = await invoke<WeChatKeyCaptureResult>("capture_wechat_database_key_via_clone");
      await applyCapturedDatabaseKey(result);
    } catch (reason) {
      setKeyCaptureError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setCloningKey(false);
    }
  };

  const captureWechatDatabaseKey = async () => {
    setCapturingKey(true);
    setKeyCaptureError(null);
    setKeyCaptureResult(null);
    try {
      const result = await invoke<WeChatKeyCaptureResult>("capture_wechat_database_key", {
        pid: keyReadiness?.processes[0]?.pid ?? null,
        timeoutSeconds: 180,
      });
      await applyCapturedDatabaseKey(result);
    } catch (reason) {
      setKeyCaptureError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setCapturingKey(false);
    }
  };

  const runWechatDoctor = async () => {
    setRunningDoctor(true);
    setDoctorError(null);
    try {
      const report = await invoke<WeChatDoctorReport>("run_wechat_doctor");
      setDoctorReport(report);
    } catch (reason) {
      setDoctorError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setRunningDoctor(false);
    }
  };

  const copyWechatDoctorReport = async () => {
    if (!doctorReport) return;
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error("当前环境不支持剪贴板，请稍后使用系统截图或手动复制报告。");
      }
      await navigator.clipboard.writeText(JSON.stringify(doctorReport, null, 2));
      setDoctorError(null);
    } catch (reason) {
      setDoctorError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const inspectWechatDatabase = async (account: WeChatAccountDiscovery, database: WeChatDatabaseFile) => {
    const key = `${account.accountPath}::${database.relativePath}`;
    setInspectingDatabase(key);
    setSchemaErrors((current) => ({ ...current, [key]: "" }));
    try {
      const report = await invoke<DatabaseSchemaReport>("inspect_wechat_database", {
        accountRoot: account.accountPath,
        relativePath: database.relativePath,
        keyCandidate: databaseKeyCandidates[key]?.trim() || null,
      });
      setSchemaReports((current) => ({ ...current, [key]: report }));
    } catch (reason) {
      setSchemaErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setInspectingDatabase(null);
    }
  };

  const readWechatMessages = async (account: WeChatAccountDiscovery, database: WeChatDatabaseFile) => {
    const key = `${account.accountPath}::${database.relativePath}`;
    setInspectingDatabase(key);
    setMessageErrors((current) => ({ ...current, [key]: "" }));
    try {
      const messages = await invoke<NativeWeChatMessage[]>("read_wechat_database_messages", {
        accountRoot: account.accountPath,
        relativePath: database.relativePath,
        keyCandidate: databaseKeyCandidates[key]?.trim() || null,
        perTableLimit: 5,
      });
      setMessagePreviews((current) => ({ ...current, [key]: messages.slice(0, 20) }));
    } catch (reason) {
      setMessageErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setInspectingDatabase(null);
    }
  };

  const importNativeWechatAccount = async (account: WeChatAccountDiscovery) => {
    const key = account.accountPath;
    const messageDatabases = account.databases.filter((database) => database.category === "message");
    if (messageDatabases.length === 0) {
      setNativeImportErrors((current) => ({ ...current, [key]: "没有发现消息数据库分片。" }));
      return;
    }
    setNativeImporting(key);
    setNativeImportErrors((current) => ({ ...current, [key]: "" }));
    try {
      const result = await invoke<NativeImportResult>("import_native_wechat_messages", {
        accountRoot: account.accountPath,
        sourceAccountId: account.accountId,
        displayName: account.accountId,
        messageDatabases: messageDatabases.map((database) => ({
          relativePath: database.relativePath,
          keyCandidate: databaseKeyCandidates[`${account.accountPath}::${database.relativePath}`]?.trim() || null,
        })),
        perTableLimit: 5000,
      });
      setNativeImportReports((current) => ({ ...current, [key]: result }));
      setAccounts(await invoke<AccountSummary[]>("list_accounts"));
      void refreshWorkspaceOverview();
    } catch (reason) {
      setNativeImportErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setNativeImporting(null);
    }
  };


  const importNativeWechatContacts = async (account: WeChatAccountDiscovery) => {
    const key = account.accountPath;
    const contactDatabases = account.databases.filter((database) => database.category === "contact");
    if (contactDatabases.length === 0) {
      setNativeContactImportErrors((current) => ({ ...current, [key]: "没有发现联系人数据库。" }));
      return;
    }
    setNativeContactImporting(key);
    setNativeContactImportErrors((current) => ({ ...current, [key]: "" }));
    try {
      const report = await invoke<NativeContactImportReport>("import_native_wechat_contacts", {
        accountRoot: account.accountPath,
        sourceAccountId: account.accountId,
        displayName: account.accountId,
        contactDatabases: contactDatabases.map((database) => ({
          relativePath: database.relativePath,
          keyCandidate: databaseKeyCandidates[account.accountPath + "::" + database.relativePath]?.trim() || null,
        })),
      });
      setNativeContactImportReports((current) => ({ ...current, [key]: report }));
      setAccounts(await invoke<AccountSummary[]>("list_accounts"));
      void refreshWorkspaceOverview();
    } catch (reason) {
      setNativeContactImportErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setNativeContactImporting(null);
    }
  };

  const readWechatResources = async (account: WeChatAccountDiscovery, database: WeChatDatabaseFile) => {
    const key = `${account.accountPath}::${database.relativePath}`;
    setInspectingDatabase(key);
    setResourceErrors((current) => ({ ...current, [key]: "" }));
    try {
      const report = await invoke<NativeMessageResourceRead>("read_wechat_database_resources", {
        accountRoot: account.accountPath,
        relativePath: database.relativePath,
        keyCandidate: databaseKeyCandidates[key]?.trim() || null,
        rowLimit: 500,
      });
      setResourcePreviews((current) => ({ ...current, [key]: report }));
    } catch (reason) {
      setResourceErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setInspectingDatabase(null);
    }
  };

  const linkWechatResourcesToMessages = async (account: WeChatAccountDiscovery, resourceDatabase: WeChatDatabaseFile) => {
    const key = `${account.accountPath}::${resourceDatabase.relativePath}`;
    const messageDatabases = account.databases.filter((database) => database.category === "message");
    if (messageDatabases.length === 0) {
      setMessageLinkErrors((current) => ({ ...current, [key]: "当前账号没有发现消息数据库分片。" }));
      return;
    }
    setInspectingDatabase(key);
    setMessageLinkErrors((current) => ({ ...current, [key]: "" }));
    try {
      const report = await invoke<WeChatMessageLinkInspection>("link_wechat_resources_to_messages", {
        accountRoot: account.accountPath,
        resourceRelativePath: resourceDatabase.relativePath,
        resourceKeyCandidate: databaseKeyCandidates[key]?.trim() || null,
        messageDatabases: messageDatabases.map((database) => ({
          relativePath: database.relativePath,
          keyCandidate: databaseKeyCandidates[`${account.accountPath}::${database.relativePath}`]?.trim() || null,
        })),
        perTableMessageLimit: 50,
        rowLimit: 500,
      });
      setMessageLinkPreviews((current) => ({ ...current, [key]: report }));
    } catch (reason) {
      setMessageLinkErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setInspectingDatabase(null);
    }
  };


  const persistWechatMessageResources = async (account: WeChatAccountDiscovery, resourceDatabase: WeChatDatabaseFile) => {
    const key = `${account.accountPath}::${resourceDatabase.relativePath}`;
    const messageDatabases = account.databases.filter((database) => database.category === "message");
    setInspectingDatabase(key);
    setResourcePersistenceErrors((current) => ({ ...current, [key]: "" }));
    try {
      const report = await invoke<WeChatResourcePersistenceReport>("persist_wechat_message_resources", {
        accountRoot: account.accountPath,
        sourceAccountId: account.accountId,
        resourceRelativePath: resourceDatabase.relativePath,
        resourceKeyCandidate: databaseKeyCandidates[key]?.trim() || null,
        messageDatabases: messageDatabases.map((database) => ({
          relativePath: database.relativePath,
          keyCandidate: databaseKeyCandidates[`${account.accountPath}::${database.relativePath}`]?.trim() || null,
        })),
      });
      setResourcePersistenceReports((current) => ({ ...current, [key]: report }));
    } catch (reason) {
      setResourcePersistenceErrors((current) => ({
        ...current,
        [key]: reason instanceof Error ? reason.message : String(reason),
      }));
    } finally {
      setInspectingDatabase(null);
    }
  };

  const loadLocalTimeline = async (conversationId: string) => {
    if (!conversationId) {
      setSelectedLocalConversationId("");
      setLocalTimeline([]);
      return;
    }
    setTimelineLoading(true);
    setTimelineError(null);
    setSelectedLocalConversationId(conversationId);
    setLocalTimeline([]);
    try {
      const rows = await invoke<LocalTimelineMessage[]>("read_local_conversation_timeline", {
        conversationId,
        limit: 200,
      });
      setLocalTimeline(rows);
    } catch (reason) {
      setTimelineError(reason instanceof Error ? reason.message : String(reason));
      setLocalTimeline([]);
    } finally {
      setTimelineLoading(false);
    }
  };

  const loadLocalConversations = async (accountId: string, preferredConversationId?: string) => {
    if (!accountId) {
      setLocalConversations([]);
      setSelectedLocalAccountId("");
      setSelectedLocalConversationId("");
      setLocalTimeline([]);
      return;
    }
    setConversationsLoading(true);
    setTimelineError(null);
    setSelectedLocalAccountId(accountId);
    setSelectedLocalConversationId("");
    setLocalTimeline([]);
    setConversationSearch("");
    try {
      const rows = await invoke<LocalConversationSummary[]>("list_local_conversations", {
        accountId,
        limit: 300,
      });
      setLocalConversations(rows);
      const targetId =
        (preferredConversationId && rows.find((item) => item.id === preferredConversationId)?.id) ||
        rows[0]?.id ||
        "";
      if (targetId) await loadLocalTimeline(targetId);
    } catch (reason) {
      setLocalConversations([]);
      setTimelineError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setConversationsLoading(false);
    }
  };

  const openConversation = (accountId: string, conversationId: string) => {
    if (activeView === "customers") {
      void loadLocalConversations(accountId, conversationId);
      return;
    }
    pendingConversationRef.current = { accountId, conversationId };
    setActiveView("customers");
  };

  useEffect(() => {
    if (activeView === "overview" || activeView === "customers" || activeView === "engagement") {
      void refreshWorkspaceOverview();
    }
    if (activeView === "customers" && accounts.length > 0) {
      const pending = pendingConversationRef.current;
      pendingConversationRef.current = null;
      if (pending) {
        void loadLocalConversations(pending.accountId, pending.conversationId);
        return;
      }
      const targetAccount =
        accounts.find((account) => account.id === selectedLocalAccountId && !account.archivedAt) ||
        accounts.find((account) => !account.archivedAt) ||
        accounts[0];
      if (targetAccount) {
        void loadLocalConversations(targetAccount.id, selectedLocalConversationId || undefined);
      }
    }
    // 仅在切换视图时刷新会话，避免覆盖当前筛选
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeView]);

  useEffect(() => {
    window.scrollTo({ top: 0 });
  }, [activeView]);

  useEffect(() => {
    const element = timelineListRef.current;
    if (!element || timelineLoading) return;
    element.scrollTop = element.scrollHeight;
  }, [selectedLocalConversationId, timelineLoading, localTimeline]);

  useEffect(() => {
    if (!selectedLocalAccountId) return;
    const stillActive = accounts.some((account) => account.id === selectedLocalAccountId && !account.archivedAt);
    if (!stillActive) {
      setSelectedLocalAccountId("");
      setLocalConversations([]);
      setSelectedLocalConversationId("");
      setLocalTimeline([]);
    }
  }, [accounts, selectedLocalAccountId]);

  const completeOnboarding = () => {
    try {
      window.localStorage.setItem(ONBOARDING_STORAGE_KEY, "done");
    } catch {
      // 本地存储不可用时仅本次会话生效
    }
    setOnboardingStep(null);
    setActiveView("overview");
    window.scrollTo({ top: 0, behavior: "smooth" });
  };

  const copyToken = async () => {
    if (!connection) return;
    try {
      await navigator.clipboard.writeText(connection.token);
    } catch {
      setError("复制失败，请手动选择并复制本地 MCP Token。");
    }
  };

  if (onboardingStep !== null) {
    return (
      <OnboardingWizard
        step={onboardingStep}
        onStep={setOnboardingStep}
        onFinish={completeOnboarding}
        status={status}
        connection={connection}
        nativeAccounts={nativeAccounts}
        discovering={discovering}
        discoveryError={discoveryError}
        onScan={() => void scanWechatData()}
      />
    );
  }

  const selectedAccount =
    accounts.find((account) => account.id === selectedLocalAccountId) ||
    accounts.find((account) => !account.archivedAt) ||
    null;
  const selectedConversation =
    localConversations.find((conversation) => conversation.id === selectedLocalConversationId) || null;
  const normalizedConversationSearch = conversationSearch.trim().toLowerCase();
  const filteredConversations = normalizedConversationSearch
    ? localConversations.filter((conversation) => {
        const haystack = `${conversationTitle(conversation)} ${cleanMessagePreview(conversation.lastMessagePreview)}`.toLowerCase();
        return haystack.includes(normalizedConversationSearch);
      })
    : localConversations;
  const timelineGroups = groupTimelineByDay(localTimeline);
  const selectedMacNativeAccount =
    nativeAccounts.find((item) => item.accountId === accounts.find((account) => account.id === selectedLocalAccountId)?.sourceAccountId) || null;
  const selectedMediaMetadata = selectedMacNativeAccount ? mediaAccountMetadata[selectedMacNativeAccount.accountPath] : undefined;
  const selectedDecodeCandidates = selectedMediaMetadata
    ? selectedMediaMetadata.uinCandidates.slice(0, 3).flatMap((uin) =>
        selectedMediaMetadata.accountNameCandidates.slice(0, 2).map((name) => ({ uin: uin.value, accountName: name.value }))
      )
    : [];
  const accessibilityTreeStats = countAccessibilityNodes(wechatAccessibilityTree);
  const workspaceAccountCount = overview?.accountCount ?? accounts.length;
  const hasWorkspaceData = workspaceAccountCount > 0;

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">w</div>
          <div>
            <div className="brand-name">wxflow</div>
            <div className="brand-caption">LOCAL WECHAT WORKSPACE</div>
          </div>
        </div>

        <nav className="sidenav" aria-label="工作台导航">
          {NAV_ITEMS.map((item) => (
            <button
              key={item.id}
              type="button"
              className={activeView === item.id ? "nav-item active" : "nav-item"}
              aria-current={activeView === item.id ? "page" : undefined}
              onClick={() => setActiveView(item.id)}
            >
              <ViewIcon name={item.id} />
              <span>{item.label}</span>
              {item.id === "engagement" && pendingEngagementPlans.length > 0 && (
                <em className="nav-badge">{pendingEngagementPlans.length}</em>
              )}
              {item.id === "customers" && accounts.length > 0 && (
                <em className="nav-count">{accounts.length}</em>
              )}
            </button>
          ))}
        </nav>

        <div className="sidebar-foot">
          <span className="local-pill">
            <i className={status?.state === "running" ? "pill-dot" : "pill-dot pending"} aria-hidden="true" />
            本地模式
          </span>
          <button type="button" className="sidebar-setup" onClick={() => { setOnboardingStep(0); window.scrollTo({ top: 0 }); }}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <circle cx="12" cy="12" r="3" />
              <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5h.1a1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
            </svg>
            引导配置
          </button>
          <p>数据仅存本机<br />无需注册 · 不会自动发送消息</p>
        </div>
      </aside>

      <main className="content">
        <div className="view" hidden={activeView !== "overview"}>
          <section className="welcome">
            <p className="eyebrow">YOUR CONVERSATION WORKSPACE</p>
            <h1>
              让每段沟通，<span className="accent-text">都有迹可循。</span>
            </h1>
            <p className="intro">
              在本机整理会话、理解客户需求，并持续积累有证据来源的客户记忆。
            </p>
            <div className="hero-chips">
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />数据仅存本机</span>
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />MCP 仅监听 127.0.0.1</span>
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />无需注册</span>
              <span className="hero-chip"><i className="chip-dot" aria-hidden="true" />不会自动发送消息</span>
            </div>
          </section>
          {overviewError && <p className="error-text">读取工作台数据失败：{overviewError}</p>}
          {!hasWorkspaceData && (
            <section className="empty-data-card">
              <div className="empty-data-icon" aria-hidden="true">
                <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M21 12a8.5 8.5 0 0 1-12.6 7.4L3 21l1.6-5.2A8.5 8.5 0 1 1 21 12Z" />
                  <path d="M8.5 11.5h7M8.5 15h4.5" />
                </svg>
              </div>
              <div className="empty-data-copy">
                <p className="eyebrow">GET STARTED</p>
                <h2>还没有本地会话数据</h2>
                <p>wxflow 已经准备好。先在「数据引擎」捕获并保存微信密钥，再导入消息与联系人；也可以导入 JSON Bundle 开始体验。</p>
                <ol className="empty-data-steps">
                  <li><em>01</em><span>在数据引擎捕获并保存本机微信密钥</span></li>
                  <li><em>02</em><span>导入消息与联系人到本地客户库</span></li>
                  <li><em>03</em><span>在客户与会话中查看时间线与跟进线索</span></li>
                </ol>
                <div className="empty-data-actions">
                  <button type="button" className="primary-cta" onClick={() => setActiveView("engine")}>去数据引擎导入</button>
                  <button type="button" onClick={() => setActiveView("customers")}>查看客户与会话</button>
                </div>
              </div>
            </section>
          )}
          <div className="stat-grid workspace-stats" aria-label="工作台概览">
            <div className="stat-card accent">
              <span>本地账号</span>
              <strong>{formatCompactCount(workspaceAccountCount)}</strong>
              <small>{hasWorkspaceData ? friendlyAccountName(overview?.activeAccountName, overview?.activeAccountId) : "等待接入微信账号"}</small>
            </div>
            <div className="stat-card">
              <span>联系人</span>
              <strong>{formatCompactCount(overview?.contactCount ?? 0)}</strong>
              <small>本机微信通讯录或 JSON 导入</small>
            </div>
            <div className="stat-card">
              <span>会话</span>
              <strong>{formatCompactCount(overview?.conversationCount ?? 0)}</strong>
              <small>单聊与群聊，可按账号筛选</small>
            </div>
            <div className="stat-card">
              <span>消息</span>
              <strong>{formatCompactCount(overview?.messageCount ?? 0)}</strong>
              <small>本地只读保存，保留来源</small>
            </div>
          </div>
          <div className="insight-strip" aria-label="互动队列概览">
            <button type="button" className="insight-card warn" onClick={() => setActiveView("engagement")}>
              <span>待确认策略</span>
              <strong>{pendingEngagementPlans.length}</strong>
              <small>审核通过后才会进入受限队列</small>
            </button>
            <button type="button" className="insight-card" onClick={() => setActiveView("engagement")}>
              <span>未读通知</span>
              <strong>{engagementNotifications.length}</strong>
              <small>互动与投递提醒</small>
            </button>
            <button type="button" className="insight-card" onClick={() => setActiveView("engagement")}>
              <span>待发送队列</span>
              <strong>{engagementReadiness ? engagementReadiness.queue.queued + engagementReadiness.queue.sending : "—"}</strong>
              <small>{engagementReadiness ? `已确认送达 ${engagementReadiness.queue.sent} 条` : "正在读取服务状态"}</small>
            </button>
          </div>
          <div className="workspace-grid">
            <section className="workspace-panel recent-panel">
              <div className="section-heading">
                <div>
                  <p className="eyebrow">RECENT CONVERSATIONS</p>
                  <h2>最近会话</h2>
                </div>
                <button type="button" className="secondary-button" onClick={() => setActiveView("customers")}>查看全部会话</button>
              </div>
              {overview && overview.recentConversations.length > 0 ? (
                <div className="recent-conversation-list">
                  {overview.recentConversations.slice(0, 6).map((item) => (
                    <button
                      type="button"
                      className="recent-conversation"
                      key={item.id}
                      onClick={() => openConversation(item.accountId, item.id)}
                    >
                      <span className={`conversation-avatar tone-${conversationTone(item.id)}`}>
                        {conversationInitial(conversationTitle(item), item.conversationType)}
                      </span>
                      <span className="recent-conversation-main">
                        <span className="recent-conversation-top">
                          <strong>{conversationTitle(item)}</strong>
                          <em>{item.conversationType === "group" ? "群聊" : item.conversationType === "direct" ? "单聊" : "会话"}</em>
                          <time>{formatRelativeTime(item.lastMessageAt)}</time>
                        </span>
                        <span className="recent-conversation-preview">{cleanMessagePreview(item.lastMessagePreview)}</span>
                      </span>
                      <span className="recent-conversation-count">{formatCompactCount(item.messageCount)} 条</span>
                    </button>
                  ))}
                </div>
              ) : (
                <div className="inline-empty-state">
                  <span className="inline-empty-icon" aria-hidden="true">···</span>
                  <div>
                    <strong>还没有已导入的会话</strong>
                    <p>在数据引擎导入微信消息后，最近的沟通会显示在这里。</p>
                  </div>
                  <button type="button" onClick={() => setActiveView("engine")}>去导入数据</button>
                </div>
              )}
            </section>
            <aside className="workspace-panel account-spotlight">
              <p className="eyebrow">ACTIVE SOURCE</p>
              <h2>当前数据源</h2>
              {overview?.activeAccountName ? (
                <>
                  <div className="source-card">
                    <span className={`conversation-avatar tone-${conversationTone(overview.activeAccountId || overview.activeAccountName)}`}>
                      {Array.from(friendlyAccountName(overview.activeAccountName, overview.activeAccountId))[0]?.toUpperCase() || "微"}
                    </span>
                    <div title={overview.activeAccountId || undefined}>
                      <strong>{friendlyAccountName(overview.activeAccountName, overview.activeAccountId)}</strong>
                      <span>{overview.activeAccountSource === "wechat-native" ? "本机微信 · 只读导入" : overview.activeAccountSource || "本地数据源"}</span>
                    </div>
                    <em className="source-state">已接入</em>
                  </div>
                  <dl className="source-facts">
                    <div><dt>联系人</dt><dd>{formatCompactCount(overview.contactCount)}</dd></div>
                    <div><dt>会话</dt><dd>{formatCompactCount(overview.conversationCount)}</dd></div>
                    <div><dt>消息</dt><dd>{formatCompactCount(overview.messageCount)}</dd></div>
                  </dl>
                  <p className="source-note">
                    最近同步：{overview.lastSyncAt ? formatFullDateTime(overview.lastSyncAt) : "刚刚完成导入"}
                  </p>
                </>
              ) : (
                <p className="source-empty">还没有接入账号。打开数据引擎扫描并导入本机微信数据。</p>
              )}
              <div className="source-actions">
                <button type="button" onClick={() => setActiveView("customers")}>查看客户会话</button>
                <button type="button" onClick={() => setActiveView("engine")}>打开数据引擎</button>
              </div>
            </aside>
          </div>
          <div className="quick-actions" aria-label="快捷入口">
            <button type="button" onClick={() => setActiveView("engagement")}>
              审核待确认策略
              {pendingEngagementPlans.length > 0 && <em>{pendingEngagementPlans.length}</em>}
            </button>
            <button type="button" onClick={() => setActiveView("customers")}>查看客户会话</button>
            <button type="button" onClick={() => setActiveView("engine")}>扫描本机微信数据</button>
          </div>
          <div className="panel-grid">
            <section id="runtime" className="status-panel">
              <div className="section-heading">
                <div>
                  <p className="eyebrow">RUNTIME</p>
                  <h2>本地服务</h2>
                </div>
                <span className={status?.state === "running" ? "status-dot" : "status-dot pending"} />
              </div>
              {error ? (
                <p className="error-text">读取服务状态失败：{error}</p>
              ) : status ? (
                <div className="status-grid">
                  <StatusItem label="运行模式" value={status.mode} />
                  <StatusItem label="应用状态" value={status.state} />
                  <StatusItem label="本地数据库" value={status.database} />
                  <StatusItem label="MCP 服务" value={status.mcp} />
                </div>
              ) : (
                <p className="muted">正在读取本地服务状态…</p>
              )}
            </section>

            {connection && (
              <section id="mcp" className="connection-panel">
                <div className="section-heading">
                  <div>
                    <p className="eyebrow">MODEL CONTEXT PROTOCOL</p>
                    <h2>本地 MCP 连接</h2>
                  </div>
                  <span className="connection-state">仅本机可访问</span>
                </div>
                <div className="connection-field">
                  <span>Endpoint</span>
                  <code>{connection.endpoint}</code>
                </div>
                <div className="connection-field token-field">
                  <span>访问 Token</span>
                  <code>{tokenVisible ? connection.token : "••••••••••••••••"}</code>
                  <div className="token-actions">
                    <button type="button" onClick={() => setTokenVisible((visible) => !visible)} aria-label={tokenVisible ? "隐藏 Token" : "显示 Token"}>
                      {tokenVisible ? "隐藏 Token" : "显示 Token"}
                    </button>
                    <button type="button" onClick={copyToken}>复制 Token</button>
                  </div>
                </div>
                <p className="connection-note">
                  Token 保存在本机应用数据目录的 mcp.token 文件中。不要分享给其他人。
                </p>
              </section>
            )}
          </div>
          <section id="import" className="import-panel">
            <div className="section-heading">
              <div>
                <p className="eyebrow">LOCAL DATA INGESTION</p>
                <h2>导入微信会话</h2>
              </div>
              <span className="connection-state">本地处理</span>
            </div>
            <p className="import-description">
              选择符合 wxflow JSON Bundle v1 格式的文件。数据会先校验，再写入本机 SQLite；不会上传到云端，也不会修改微信。
            </p>
            <label className={importing ? "import-button disabled" : "import-button"}>
              {importing ? "正在导入…" : "选择 JSON 文件"}
              <input type="file" accept=".json,application/json" disabled={importing} onChange={handleImport} />
            </label>
            {importMessage && <p className="import-success">{importMessage}</p>}
            {importError && <p className="error-text">{importError}</p>}
          </section>
          <section className="next-step">
            <div className="next-icon">01</div>
            <div>
              <h3>连接微信数据源</h3>
              <p>自研数据引擎已具备账号发现、数据库快照、SQLCipher 只读打开和结构指纹识别；macOS Apple Silicon 可对调试签名副本捕获本机密钥并逐库校验，官方原版微信受 Hardened Runtime 保护，需使用调试副本。</p>
            </div>
            <span className="coming-soon">macOS ARM64 已支持捕获</span>
          </section>
        </div>

        <div className="view" hidden={activeView !== "engagement"}>
          <section id="engagement" className="status-panel engagement-panel">
            <div className="section-heading">
              <div><p className="eyebrow">ENGAGEMENT</p><h2>客户互动与待确认策略</h2></div>
              <span className="connection-state">{pendingEngagementPlans.length} 项策略 · {engagementNotifications.length} 条通知</span>
            </div>
            <p className="muted">助手可在后台生成批量互动方案；你只需审核策略范围和抽样内容。未确认的方案不会发送。确认后进入受限队列，不代表已经送达。</p>

            <div className="engagement-summary-grid">
              <div className="engagement-stat">
                <span>自动化环境</span>
                <strong>{wechatAutomationReadiness ? (wechatAutomationReadiness.readyForUiInspection ? "可界面探测" : "尚未就绪") : "检测中"}</strong>
                <small>{wechatAutomationReadiness ? `平台 ${wechatAutomationReadiness.platform}` : "正在读取环境状态"}</small>
              </div>
              <div className="engagement-stat">
                <span>微信发送通道</span>
                <strong>{engagementReadiness ? (engagementReadiness.automaticSendReady ? "已登记能力" : "尚未接通") : "读取中"}</strong>
                <small>当前不会自动发送消息</small>
              </div>
              <div className="engagement-stat warn">
                <span>待确认策略</span>
                <strong>{pendingEngagementPlans.length}</strong>
                <small>整批审核后才会进入受限队列</small>
              </div>
              <div className="engagement-stat">
                <span>人工核对</span>
                <strong>{pendingDeliveryHolds.length}</strong>
                <small>发送结果待核实的任务</small>
              </div>
            </div>

            {wechatAutomationReadiness && (
              <div className="automation-panel">
                <div className="automation-panel-head">
                  <div>
                    <p className="eyebrow">WECHAT AUTOMATION</p>
                    <h3>本机微信自动化环境</h3>
                  </div>
                  <span className={wechatAutomationReadiness.readyForUiInspection ? "status-pill ok" : "status-pill warn"}>
                    {wechatAutomationReadiness.readyForUiInspection ? "可进行界面探测" : "尚未就绪"}
                  </span>
                </div>
                <div className="status-chip-row">
                  <span className="status-chip"><i className={wechatAutomationReadiness.accessibilityPermission ? "chip-indicator ok" : "chip-indicator warn"} />辅助功能权限：{wechatAutomationReadiness.accessibilityPermission ? "已授权" : "未授权"}</span>
                  <span className="status-chip"><i className={wechatAutomationReadiness.wechatProcessDetected ? "chip-indicator ok" : "chip-indicator warn"} />微信进程：{wechatAutomationReadiness.wechatProcessDetected ? "已检测到" : "未检测到"}</span>
                  <span className="status-chip">平台：{wechatAutomationReadiness.platform}</span>
                </div>
                <p className="automation-reason">{wechatAutomationReadiness.reason}</p>
                <p className="automation-note">界面探测就绪不等于发送就绪；只有通过收件人核验和真实回执验证后才会开放发送。</p>
                <div className="engagement-actions">
                  <button type="button" disabled={engagementBusy || !wechatAutomationReadiness.readyForUiInspection} onClick={() => void inspectWeChatAccessibilityTree()}>只读检查微信控件树</button>
                </div>
                {wechatAccessibilityTree && (
                  <div className="tree-result">
                    <div className="tree-result-head">
                      <div>
                        <strong>控件树诊断结果</strong>
                        <small>{accessibilityTreeStats ? `已读取 ${accessibilityTreeStats.nodes} 个节点、${accessibilityTreeStats.buttons} 个按钮` : "已读取微信控件树"}</small>
                      </div>
                      <button type="button" disabled={engagementBusy} onClick={() => void copyWeChatAccessibilityTree()}>复制诊断结果（分享前请检查）</button>
                    </div>
                    <details className="tree-details">
                      <summary>查看完整控件树（JSON）</summary>
                      <pre className="engagement-accessibility-tree">{wechatAccessibilityTree}</pre>
                    </details>
                  </div>
                )}
              </div>
            )}

            {engagementReadiness && (
              <div className="automation-panel">
                <div className="automation-panel-head">
                  <div>
                    <p className="eyebrow">WECHAT DELIVERY</p>
                    <h3>微信发送通道</h3>
                  </div>
                  <span className={engagementReadiness.automaticSendReady ? "status-pill ok" : "status-pill warn"}>
                    {engagementReadiness.automaticSendReady ? "已登记安全能力" : "尚未接通"}
                  </span>
                </div>
                <p className="automation-reason">{engagementReadiness.reason}</p>
                <div className="queue-grid">
                  <div><span>待发送</span><strong>{engagementReadiness.queue.queued}</strong></div>
                  <div><span>发送中</span><strong>{engagementReadiness.queue.sending}</strong></div>
                  <div><span>已确认送达</span><strong>{engagementReadiness.queue.sent}</strong></div>
                  <div><span>结果待核对</span><strong>{engagementReadiness.queue.outcomeUnknown}</strong></div>
                  <div><span>失败</span><strong>{engagementReadiness.queue.failed}</strong></div>
                </div>
                <p className="automation-note">当前平台：{engagementReadiness.hostPlatform}。即使策略已批准，发送执行器仍保持关闭；不会把排队状态误报为发送成功。</p>
              </div>
            )}

            {pendingDeliveryHolds.length > 0 && (
              <section className="engagement-section">
                <div className="engagement-section-head">
                  <h3>需要人工核对的发送任务</h3>
                  <span className="count-pill">{pendingDeliveryHolds.length}</span>
                </div>
                <p className="muted compact">发送结果不确定时不会自动重发。请先查看微信聊天记录，再选择核对结果。</p>
                {pendingDeliveryHolds.map((item) => (
                  <article className="hold-card engagement-draft" key={item.itemId}>
                    <div className="hold-card-head">
                      <div>
                        <strong>{item.recipientName}</strong>
                        <small>{item.planTitle}</small>
                      </div>
                      <span className="status-pill warn">待核对</span>
                    </div>
                    <p className="hold-message">{item.messageText}</p>
                    <div className="hold-meta">
                      <span>尝试次数：{item.attemptCount}</span>
                      <span>原因：{item.reason}</span>
                    </div>
                    {item.resolution === "pending" ? (
                      <div className="engagement-actions">
                        <button type="button" disabled={engagementBusy} onClick={() => void reconcileDeliveryHold(item.itemId, "sent")}>我已核实：微信中已发送</button>
                        <button type="button" disabled={engagementBusy} onClick={() => void reconcileDeliveryHold(item.itemId, "not_sent")}>我已核实：微信中未发送</button>
                      </div>
                    ) : (
                      <div className="engagement-actions">
                        <small>已核实未发送；不会自动重发。</small>
                        <button type="button" disabled={engagementBusy} onClick={() => void retryReconciledDelivery(item.itemId)}>确认重新排队</button>
                      </div>
                    )}
                  </article>
                ))}
              </section>
            )}

            {engagementError && <p className="error-text">{engagementError}</p>}

            {engagementNotifications.length > 0 && (
              <section className="engagement-section">
                <div className="engagement-section-head">
                  <h3>通知</h3>
                  <span className="count-pill">{engagementNotifications.length}</span>
                </div>
                <div className="notification-list">
                  {engagementNotifications.map((item) => (
                    <article key={item.notificationId} className="engagement-notification">
                      <span className="notification-dot" aria-hidden="true" />
                      <div>
                        <strong>{item.title}</strong>
                        <small>{item.body}</small>
                        <time>{formatRelativeTime(item.createdAt)}</time>
                      </div>
                      <button type="button" onClick={() => void markEngagementNotificationRead(item.notificationId)}>已读</button>
                    </article>
                  ))}
                </div>
              </section>
            )}

            <section className="engagement-section">
              <div className="engagement-section-head">
                <h3>互动策略</h3>
                <span className="count-pill">{pendingEngagementPlans.length}</span>
              </div>
              {pendingEngagementPlans.length > 0 ? (
                <div className="plan-list">
                  {pendingEngagementPlans.map((plan) => (
                    <article
                      className={`plan-card engagement-plan ${plan.status === "pending_approval" ? "is-pending" : plan.status === "paused" ? "is-paused" : "is-approved"}`}
                      key={plan.planId}
                    >
                      <div className="plan-card-head">
                        <div>
                          <strong>{plan.title}</strong>
                          <small>{plan.recipientCount.toLocaleString()} 位客户 · 创建于 {formatRelativeTime(plan.createdAt)}</small>
                        </div>
                        <span className={`plan-status ${plan.status === "pending_approval" ? "warn" : plan.status === "paused" ? "paused" : "ok"}`}>
                          {plan.status === "pending_approval" ? "待确认" : plan.status === "approved" ? "执行已授权" : "已暂停"}
                        </span>
                      </div>
                      <div className="plan-metrics">
                        <div><span>目标客户</span><strong>{plan.recipientCount.toLocaleString()}</strong></div>
                        <div><span>每日上限</span><strong>{plan.maxPerDay} 条</strong></div>
                        <div><span>每小时上限</span><strong>{plan.maxPerHour} 条</strong></div>
                        <div><span>免打扰</span><strong>{plan.quietHoursStart && plan.quietHoursEnd ? `${plan.quietHoursStart}-${plan.quietHoursEnd}` : "未设置"}</strong></div>
                      </div>
                      <dl className="plan-detail">
                        <div><dt>目标</dt><dd>{plan.objective}</dd></div>
                        <div><dt>策略依据</dt><dd>{plan.rationale}</dd></div>
                        <div><dt>时区</dt><dd>{plan.quietHoursStart && plan.quietHoursEnd ? (plan.quietHoursTimezone || "时区未配置") : "未配置免打扰"}</dd></div>
                      </dl>
                      <div className="engagement-actions">
                        <button type="button" disabled={engagementBusy} onClick={() => void openEngagementPreview(plan.planId)}>查看方案抽样与证据</button>
                        {plan.status === "approved" && <button type="button" disabled={engagementBusy} onClick={() => void controlEngagementPlan(plan.planId, "pause")}>暂停</button>}
                        {plan.status === "paused" && <button type="button" disabled={engagementBusy} onClick={() => void controlEngagementPlan(plan.planId, "resume")}>恢复</button>}
                        <button type="button" disabled={engagementBusy} onClick={() => void controlEngagementPlan(plan.planId, "cancel")}>取消策略</button>
                      </div>
                    </article>
                  ))}
                </div>
              ) : (
                <div className="inline-empty-state">
                  <span className="inline-empty-icon" aria-hidden="true">✓</span>
                  <div>
                    <strong>目前没有待确认的互动策略</strong>
                    <p>助手生成新的批量互动方案后会显示在这里，审核前不会发送。</p>
                  </div>
                  <button type="button" onClick={() => setActiveView("customers")}>查看客户会话</button>
                </div>
              )}
            </section>

            {engagementPreview && (
              <section className="engagement-preview">
                <div className="engagement-section-head">
                  <div>
                    <p className="eyebrow">PLAN PREVIEW</p>
                    <h3>方案预览：{engagementPreview.title}</h3>
                  </div>
                  <span className="count-pill">已加载 {engagementPreview.items.length} 条</span>
                </div>
                <p className="muted compact">整批 {engagementPreview.recipientCount.toLocaleString()} 位客户；当前筛选 {engagementPreview.totalMatching.toLocaleString()} 位。</p>
                <div className="preview-summary-grid">
                  <div><span>待确认</span><strong>{engagementPreview.summary.awaitingApproval}</strong></div>
                  <div><span>待发送</span><strong>{engagementPreview.summary.queued}</strong></div>
                  <div><span>已确认发送</span><strong>{engagementPreview.summary.sent}</strong></div>
                  <div><span>已预约</span><strong>{engagementPreview.summary.scheduled}</strong></div>
                  <div><span>有证据</span><strong>{engagementPreview.summary.withEvidence}</strong></div>
                </div>
                <div className="preview-scope-box">
                  <span>确认范围</span>
                  <p>{engagementPreview.approvalScope}</p>
                </div>
                <div className="engagement-actions">
                  <input aria-label="按客户名称或备注筛选" placeholder="筛选客户名称 / 备注" value={engagementRecipientQuery} onChange={(event) => setEngagementRecipientQuery(event.target.value)} />
                  <button type="button" disabled={engagementBusy} onClick={() => void openEngagementPreview(engagementPreview.planId, 0)}>筛选</button>
                </div>
                {engagementPreview.items.length > 0 ? (
                  <div className="preview-item-list">
                    {engagementPreview.items.map((item) => (
                      <article className="engagement-draft preview-item" key={item.itemId}>
                        <div className="preview-item-head">
                          <div>
                            <strong>{item.recipientName}</strong>
                            <small>{item.rationale}</small>
                          </div>
                          <span className="preview-item-status">{item.status === "awaiting_approval" ? "待确认" : item.status}</span>
                        </div>
                        <p className="preview-message">{item.messageText}</p>
                        <div className="preview-item-meta">
                          <span>预约：{item.scheduledAt ? formatFullDateTime(item.scheduledAt) : "未预约"}</span>
                        </div>
                        {item.evidence.length > 0 && (
                          <div className="preview-evidence">
                            {item.evidence.map((evidence) => (
                              <small key={evidence.messageId}>依据：{evidence.content ?? "非文本消息"} · {formatFullDateTime(evidence.createdAt)}</small>
                            ))}
                          </div>
                        )}
                      </article>
                    ))}
                  </div>
                ) : (
                  <div className="inline-empty-state">
                    <span className="inline-empty-icon" aria-hidden="true">···</span>
                    <div><strong>没有匹配的客户</strong><p>调整筛选关键词后再查看抽样内容。</p></div>
                  </div>
                )}
                <div className="engagement-actions preview-pagination">
                  <button type="button" disabled={engagementBusy || engagementPreview.offset === 0} onClick={() => void openEngagementPreview(engagementPreview.planId, Math.max(0, engagementPreview.offset - engagementPreview.limit))}>上一页</button>
                  <small>{engagementPreview.totalMatching === 0 ? 0 : engagementPreview.offset + 1}–{Math.min(engagementPreview.offset + engagementPreview.items.length, engagementPreview.totalMatching)} / {engagementPreview.totalMatching}</small>
                  <button type="button" disabled={engagementBusy || !engagementPreview.hasMore} onClick={() => void openEngagementPreview(engagementPreview.planId, engagementPreview.offset + engagementPreview.limit)}>下一页</button>
                </div>
                {engagementPreview.status === "pending_approval" && (
                  <div className="engagement-actions preview-approval-actions">
                    <button type="button" disabled={engagementBusy} onClick={() => void reviewEngagementPlan(engagementPreview.planId, "approve")}>确认整批策略并排队</button>
                    <button type="button" disabled={engagementBusy} onClick={() => void reviewEngagementPlan(engagementPreview.planId, "reject")}>拒绝整批策略</button>
                  </div>
                )}
                <p className="automation-note">确认范围是整批不可变方案，不是当前页。发送执行器与微信发送适配器尚未接通，当前不会实际发送。</p>
              </section>
            )}
          </section>
        </div>

        <div className="view" hidden={activeView !== "customers"}>
          <section id="accounts" className="status-panel accounts-panel">
            <div className="section-heading">
              <div><p className="eyebrow">WECHAT ACCOUNTS</p><h2>微信账号</h2></div>
              <span className="connection-state">{accounts.length} 个账号</span>
            </div>
            {accounts.length === 0 ? (
              <p className="muted">尚无已导入账号。导入包含多个账号的 Bundle 后，会分别显示在这里。</p>
            ) : (
              <div className="account-list">
                {accounts.map((account) => (
                  <article className="account-row" key={account.id}>
                    <div className="account-main">
                      <strong>{friendlyAccountName(account.displayName, account.sourceAccountId)}</strong>
                      <span>
                        {account.sourceType}
                        {account.sourceInstanceId && account.sourceInstanceId !== account.sourceAccountId ? ` · 实例 ${account.sourceInstanceId}` : ""}
                        {" · "}
                        {account.sourceAccountId}
                      </span>
                    </div>
                    <span className={account.archivedAt ? "account-state" : account.syncState === "completed" ? "account-state complete" : account.syncState === "failed" ? "account-state failed" : "account-state"}>{accountSyncStateLabel(account)}</span>
                    <button type="button" className="secondary-button" onClick={() => void toggleAccountArchive(account)}>{account.archivedAt ? "恢复账号" : "归档账号"}</button>
                    {account.archivedAt && <p className="muted account-error">归档于 {account.archivedAt}；本地消息和客户历史均保留。</p>}
                    {account.syncState === "running" && account.syncStage && <small className="muted">同步阶段：{({ contacts: "联系人", conversations: "会话", messages: "消息" } as Record<string, string>)[account.syncStage] ?? account.syncStage}</small>}
                     {account.lastSyncError && <p className="error-text account-error">{account.lastSyncError}</p>}
                  </article>
                ))}
              </div>
            )}
          </section>
          <section id="timeline" className="status-panel timeline-panel">
            <div className="section-heading">
              <div><p className="eyebrow">CUSTOMER CONVERSATIONS</p><h2>客户会话时间线</h2></div>
              <span className="connection-state">本地只读</span>
            </div>
            <p className="import-description">按账号查看已导入的会话。消息正文、发送方向、时间和已关联附件来自本地客户库；不会读取或修改微信原始数据。</p>
            <div className="timeline-controls inbox-toolbar">
              <label>
                <span>微信账号</span>
                <select value={selectedLocalAccountId} onChange={(event) => void loadLocalConversations(event.target.value)}>
                  <option value="">选择本地账号</option>
                  {accounts.map((account) => (
                    <option key={account.id} value={account.id}>
                      {friendlyAccountName(account.displayName, account.sourceAccountId) + (isRawWechatIdentifier(account.displayName) ? "（" + shortIdentifier(account.sourceAccountId) + "）" : "") + " · " + (account.archivedAt ? "已归档 · " : "") + account.sourceType}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                <span>会话</span>
                <select value={selectedLocalConversationId} onChange={(event) => void loadLocalTimeline(event.target.value)} disabled={!localConversations.length}>
                  <option value="">选择会话</option>
                  {localConversations.map((conversation) => (
                    <option key={conversation.id} value={conversation.id}>
                      {conversationTitle(conversation) + " · " + conversation.messageCount + " 条"}
                    </option>
                  ))}
                </select>
              </label>
              <button type="button" disabled={!selectedLocalAccountId || timelineLoading} onClick={() => void loadLocalConversations(selectedLocalAccountId, selectedLocalConversationId || undefined)}>
                {timelineLoading ? "读取中…" : "刷新会话"}
              </button>
            </div>
            {timelineError && <p className="error-text">{timelineError}</p>}
            {!selectedLocalAccountId && (
              <div className="inline-empty-state">
                <span className="inline-empty-icon" aria-hidden="true">···</span>
                <div>
                  <strong>选择一个微信账号开始查看</strong>
                  <p>{accounts.length ? "从上方选择账号，会话列表会自动加载最新消息。" : "当前还没有已导入账号，请先到数据引擎完成导入。"}</p>
                </div>
                {!accounts.length && <button type="button" onClick={() => setActiveView("engine")}>去数据引擎</button>}
              </div>
            )}
            {selectedLocalAccountId && (
              <div className="inbox-layout">
                <aside className="conversation-sidebar" aria-label="会话列表">
                  <div className="conversation-search">
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" aria-hidden="true">
                      <circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" />
                    </svg>
                    <input
                      type="search"
                      placeholder="搜索联系人或消息内容"
                      value={conversationSearch}
                      onChange={(event) => setConversationSearch(event.target.value)}
                    />
                    {conversationSearch && <button type="button" onClick={() => setConversationSearch("")} aria-label="清除搜索">×</button>}
                  </div>
                  <div className="conversation-list-meta">
                    <span>{conversationSearch ? `匹配 ${filteredConversations.length} / ${localConversations.length}` : localConversations.length >= 300 ? `最近 ${localConversations.length} 个会话` : `共 ${localConversations.length} 个会话`}</span>
                    <small title={selectedAccount?.sourceAccountId || ""}>{selectedAccount ? friendlyAccountName(selectedAccount.displayName, selectedAccount.sourceAccountId) : ""}</small>
                  </div>
                  {conversationsLoading ? (
                    <div className="conversation-skeletons" aria-label="正在读取会话">
                      {[0, 1, 2, 3, 4].map((item) => <span key={item} />)}
                    </div>
                  ) : localConversations.length === 0 ? (
                    <div className="conversation-empty">
                      <strong>该账号暂时没有会话</strong>
                      <p>在数据引擎导入微信消息后，会话会按最近活跃时间显示在这里。</p>
                      <button type="button" onClick={() => setActiveView("engine")}>去导入消息</button>
                    </div>
                  ) : filteredConversations.length === 0 ? (
                    <div className="conversation-empty">
                      <strong>没有匹配的会话</strong>
                      <p>换个关键词试试，或清除搜索查看全部会话。</p>
                      <button type="button" onClick={() => setConversationSearch("")}>清除搜索</button>
                    </div>
                  ) : (
                    <div className="conversation-list">
                      {filteredConversations.map((conversation) => {
                        const title = conversationTitle(conversation);
                        const active = conversation.id === selectedLocalConversationId;
                        return (
                          <button
                            type="button"
                            key={conversation.id}
                            className={active ? "conversation-item active" : "conversation-item"}
                            onClick={() => void loadLocalTimeline(conversation.id)}
                            aria-pressed={active}
                          >
                            <span className={`conversation-avatar tone-${conversationTone(conversation.id)}`}>{conversationInitial(title, conversation.conversationType)}</span>
                            <span className="conversation-item-main">
                              <span className="conversation-item-top">
                                <strong>{title}</strong>
                                <time title={formatFullDateTime(conversation.lastMessageAt)}>{formatRelativeTime(conversation.lastMessageAt)}</time>
                              </span>
                              <span className="conversation-item-bottom">
                                <span className="conversation-preview">
                                  {conversation.lastMessageDirection === "outgoing" ? "我：" : ""}
                                  {cleanMessagePreview(conversation.lastMessagePreview)}
                                </span>
                                <em>{formatCompactCount(conversation.messageCount)}</em>
                              </span>
                            </span>
                          </button>
                        );
                      })}
                    </div>
                  )}
                </aside>

                <div className="conversation-thread" aria-label="会话内容">
                  {selectedConversation ? (
                    <>
                      <header className="conversation-thread-head">
                        <span className={`conversation-avatar tone-${conversationTone(selectedConversation.id)}`}>
                          {conversationInitial(conversationTitle(selectedConversation), selectedConversation.conversationType)}
                        </span>
                        <div className="conversation-thread-title">
                          <strong>{conversationTitle(selectedConversation)}</strong>
                          <span>
                            {selectedConversation.conversationType === "group" ? "群聊" : selectedConversation.conversationType === "direct" ? "单聊" : selectedConversation.conversationType}
                            <i aria-hidden="true">·</i>
                            共 {formatCompactCount(selectedConversation.messageCount)} 条消息
                            <i aria-hidden="true">·</i>
                            最近 {formatRelativeTime(selectedConversation.lastMessageAt)}
                          </span>
                        </div>
                        <span className="connection-state">本地只读</span>
                      </header>
                      <div className="timeline-list" aria-live="polite" ref={timelineListRef}>
                        {timelineLoading && <div className="thread-loading"><span />正在读取消息…</div>}
                        {!timelineLoading && !localTimeline.length && (
                          <div className="thread-placeholder">
                            <strong>该会话没有已导入的消息</strong>
                            <p>可能是会话只有元数据，或消息分片尚未导入。</p>
                          </div>
                        )}
                        {!timelineLoading && timelineGroups.map((group) => (
                          <section className="timeline-day" key={group.key}>
                            <div className="timeline-day-label"><span>{group.label}</span></div>
                            {group.messages.map((message) => {
                              const mood = message.direction === "outgoing" ? "outgoing" : message.direction === "incoming" ? "incoming" : "";
                              return (
                                <article className={`timeline-message ${mood}`.trim()} key={message.id}>
                                  <div className="timeline-message-heading">
                                    <strong>{isRawWechatIdentifier(message.senderName) ? (message.direction === "outgoing" ? "我方账号" : "微信联系人") : (message.senderName || (message.direction === "outgoing" ? "我方账号" : "发送者未知"))}</strong>
                                    <span>{messageDirectionLabel(message.direction)} · {messageTypeLabel(message.messageType)}</span>
                                    <time title={formatFullDateTime(message.createdAt)}>{formatClockTime(message.createdAt)}</time>
                                  </div>
                                  <p className="timeline-body">{messageDisplayText(message)}</p>
                                  {!!message.attachments.length && (
                                    <div className="timeline-attachments">
                                      {message.attachments.map((attachment) => {
                                        const previewButtons = attachment.resourceKind === "image" && selectedMacNativeAccount && attachment.relativePath
                                          ? selectedDecodeCandidates.map((candidate) => {
                                              const previewKey = selectedMacNativeAccount.accountPath + "::" + attachment.relativePath + "::" + candidate.uin + "::" + candidate.accountName;
                                              const decoded = decodedImagePreviews[previewKey];
                                              return (
                                                <div className="timeline-preview" key={previewKey}>
                                                  <button type="button" onClick={() => void decodeWechatImage(selectedMacNativeAccount, attachment.relativePath!, candidate.uin, candidate.accountName)}>
                                                    {decoded ? "重新解码图片" : "解码并预览图片"}
                                                  </button>
                                                  {decoded && <img className="timeline-preview-image" src={convertFileSrc(decoded.cachePath)} alt="微信图片附件预览" />}
                                                  {mediaDecodeErrors[previewKey] && <small className="error-text">{mediaDecodeErrors[previewKey]}</small>}
                                                </div>
                                              );
                                            })
                                          : [];
                                        return (
                                          <div className="timeline-attachment" key={attachment.id}>
                                            <strong>{({ image: "图片", video: "视频", file: "文件", voice: "语音", unknown: "未知资源" } as Record<string, string>)[attachment.resourceKind] || attachment.resourceKind}</strong>
                                            <span>{attachment.matchStatus === "matched" ? "已匹配" : attachment.matchStatus === "shared" ? "共享资源" : attachment.matchStatus === "ambiguous" ? "关联有歧义" : attachment.matchStatus === "missing" ? "文件缺失" : "尚未确认"}</span>
                                            {attachment.relativePath && <small>{attachment.relativePath}</small>}
                                            {attachment.resourceIdentifier && <small>标识：{attachment.resourceIdentifier}</small>}
                                            {attachment.fileSizeBytes !== null && <small>{attachment.fileSizeBytes.toLocaleString()} bytes</small>}
                                            {attachment.resourceKind === "voice" && <small>语音格式尚未确认，暂不播放；保留原始索引和关联证据。</small>}
                                            {attachment.relativePath && selectedMacNativeAccount && attachment.resourceKind !== "voice" && (
                                              <button
                                                type="button"
                                                onClick={() => void invoke("open_local_wechat_attachment", {
                                                  accountRoot: selectedMacNativeAccount.accountPath,
                                                  relativePath: attachment.relativePath,
                                                }).catch((reason: unknown) => setTimelineError(reason instanceof Error ? reason.message : String(reason)))}
                                              >
                                                在系统中打开原文件
                                              </button>
                                            )}
                                            {attachment.resourceKind === "image" && !selectedMediaMetadata && selectedMacNativeAccount && <small>先在下方“本机微信数据发现”中点击“发现图片解码参数”，再返回此处预览。</small>}
                                            {previewButtons}
                                          </div>
                                        );
                                      })}
                                    </div>
                                  )}
                                </article>
                              );
                            })}
                          </section>
                        ))}
                      </div>
                    </>
                  ) : (
                    <div className="thread-empty">
                      <div className="thread-empty-art" aria-hidden="true">
                        <svg width="42" height="42" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round">
                          <path d="M21 11.5a8.4 8.4 0 0 1-12.4 7.3L3 20.5l1.7-5.3A8.4 8.4 0 1 1 21 11.5Z" />
                          <path d="M8.5 11h7M8.5 14.5h4.5" />
                        </svg>
                      </div>
                      <strong>{conversationsLoading ? "正在加载会话…" : "从左侧选择一个会话"}</strong>
                      <p>{conversationsLoading ? "正在读取本地会话与最近消息。" : "消息会按日期分组，以对话气泡展示；图片等附件可在消息内解码预览。"}</p>
                    </div>
                  )}
                </div>
              </div>
            )}
          </section>
        </div>

        <div className="view" hidden={activeView !== "engine"}>
          <section id="native" className="status-panel providers-panel">
            <div className="section-heading">
              <div><p className="eyebrow">NATIVE WECHAT ENGINE</p><h2>本机微信数据发现</h2></div>
              <button type="button" disabled={discovering} onClick={scanWechatData}>
                {discovering ? "扫描中…" : "重新扫描"}
              </button>
              <button type="button" disabled={checkingKeyReadiness} onClick={() => void checkKeyAcquisitionReadiness()}>
                {checkingKeyReadiness ? "检测中…" : "检测密钥获取环境"}
              </button>
              <button type="button" disabled={runningDoctor} onClick={() => void runWechatDoctor()}>
                {runningDoctor ? "诊断中…" : "生成本机诊断报告"}
              </button>
              <button type="button" disabled={cloningKey || capturingKey || encryptedDatabaseKeysReady} onClick={() => void captureWechatDatabaseKeyViaClone()}>
                {cloningKey ? "自动捕获流程进行中…" : encryptedDatabaseKeysReady ? savedDatabaseKeyCount > 0 ? "本机密钥已加载，无需重新登录" : "数据库密钥已就绪" : "首次捕获并保存密钥"}
              </button>
            </div>
            <p className="import-description">
              首次自动流程会在 wxflow 私有缓存中创建一份临时微信副本，仅为副本添加调试授权并自动点击登录窗口的「进入微信」；捕获到的 32 字节账号口令通过逐库校验后写入本机 wxflow 应用数据目录的受限文件（仅当前用户可读写），随后终止并删除临时副本。以后启动会自动加载并重新校验本机密钥，校验有效时无需再次启动副本或登录微信。
            </p>
            <div className={`key-clone-flow${cloningKey ? " is-running" : ""}`}>
              <div className="key-clone-flow-head">
                <div>
                  <strong>自动捕获流程</strong>
                  <span>临时副本 · 用完即删 · 原版微信不改动</span>
                </div>
                <em>{cloningKey ? "运行中" : Object.keys(cloneProgress).length > 0 ? "已结束" : "待运行"}</em>
              </div>
              <ol>
                {KEY_CLONE_STEPS.map((step, index) => {
                  const state = cloneProgress[step.stage];
                  const status = state?.status ?? "pending";
                  const marker = status === "done" ? "✓" : status === "failed" ? "!" : String(index + 1).padStart(2, "0");
                  return (
                    <li key={step.stage} className={`key-clone-step is-${status}`}>
                      <span className="key-clone-step-marker">{marker}</span>
                      <div>
                        <strong>{step.label}</strong>
                        {state?.detail && <small>{state.detail}</small>}
                      </div>
                    </li>
                  );
                })}
              </ol>
              <p className="key-clone-hint">
                只有首次捕获或本机密钥失效时，才需要先完全退出正在运行的微信（⌘Q）。流程不需要管理员密码、不会关闭 SIP，但自动点击需要 macOS 辅助功能授权（系统设置 → 隐私与安全性 → 辅助功能 → wxflow）。流程结束会自动清理副本并重新打开原版微信。
              </p>
            </div>
            <div className="key-clone-legacy">
              <span>旧版手动模式（管理员授权 + 手动点击「进入微信」）仍可使用：</span>
              <button type="button" disabled={capturingKey || cloningKey} onClick={() => void captureWechatDatabaseKey()}>
                {capturingKey ? "等待管理员授权并捕获密钥…" : "管理员授权捕获"}
              </button>
            </div>
            {keyCaptureError && <p className="error-text">{keyCaptureError}</p>}
            {keyCaptureResult && (
              <div className="schema-report">
                <strong>已捕获并通过数据库校验 · 账号 {keyCaptureResult.verifiedAccountId}</strong>
                <small>
                  目标 {keyCaptureResult.targetKind} · {keyCaptureResult.targetModule} @ {keyCaptureResult.targetAddress} · PID {keyCaptureResult.pid} · 耗时 {keyCaptureResult.elapsedMs} ms
                </small>
                <small>
                  已用 {keyCaptureResult.verifiedDatabase} 校验成功（共发现 {keyCaptureResult.encryptedDatabaseCount} 个加密或未知格式数据库）；已将密钥候选填充到该账号的加密数据库输入框，请点击「导入消息到客户库」与「导入联系人资料」完成导入。
                </small>
                {keyCaptureResult.cleanupWarning ? (
                  <small className="error-text">清理提示：{keyCaptureResult.cleanupWarning}</small>
                ) : keyCaptureResult.originalReopened !== undefined ? (
                  <small>
                    {keyCaptureResult.originalReopened
                      ? "临时副本进程、授权文件与副本目录已清理，原版微信已重新打开。"
                      : "临时副本进程、授权文件与副本目录已清理；请手动重新打开原版微信。"}
                  </small>
                ) : null}
              </div>
            )}
            <p className="import-description">
              wxflow 直接发现本机微信数据。结构检查会先复制数据库和 WAL 到本地私有缓存，再只读打开快照；不会写入微信原始目录。
            </p>
            {discoveryError && <p className="error-text">{discoveryError}</p>}
            {keyReadinessError && <p className="error-text">{keyReadinessError}</p>}
            {doctorError && <p className="error-text">{doctorError}</p>}
            {doctorReport && (
              <div className="schema-report">
                <strong>本机诊断报告 · {doctorReport.platform} · wxflow {doctorReport.appVersion}</strong>
                <small>系统：{doctorReport.operatingSystem} / {doctorReport.architecture}；微信进程：{doctorReport.wechatProcessCount}；账号目录：{doctorReport.accountCount}</small>
                <small>密钥获取：{doctorReport.keyBackendImplemented ? "已实现" : "尚未实现"} · {doctorReport.keyBackendStrategy}</small>
                {doctorReport.accounts.map((account) => (
                  <small key={account.accountLabel}>
                    {account.accountLabel}：数据库 {account.databaseCount} 个（明文 {account.plainSqliteCount}、加密/未知 {account.encryptedOrUnknownCount}、不可读 {account.unreadableCount}）；类别 {account.categories.join("、") || "无"}
                  </small>
                ))}
                {doctorReport.wechatProcesses.map((process) => (
                  <small key={process.pid}>进程 {process.processName} · PID {process.pid} · {process.bundleVersion ?? "版本未知"} · {process.architectures.join("/") || "架构未知"}</small>
                ))}
                {doctorReport.warnings.map((warning, index) => <small className="error-text" key={index}>{warning}</small>)}
                <button type="button" onClick={() => void copyWechatDoctorReport()}>
                  复制诊断报告（不含聊天内容和密钥）
                </button>
              </div>
            )}
            {keyReadiness && (
              <div className="schema-report">
                <strong>密钥获取环境：{keyReadiness.platform} · {keyReadiness.strategy}</strong>
                <span>{keyReadiness.message}</span>
                <small>自动捕获后端：{keyReadiness.backendImplemented ? "已实现" : "尚未实现"}；权限要求：{keyReadiness.requiresElevatedPermission ? "需要用户授权" : "无特殊权限要求"}；是否需要重启微信：{keyReadiness.requiresWechatRestart ? "需要" : "不需要"}</small>
                <small>检测到的微信主进程：{keyReadiness.processes.length ? keyReadiness.processes.map((process) => process.processName + " (PID " + process.pid + ")" + (process.bundleVersion ? " · 版本 " + process.bundleVersion : "") + (process.binaryArchitectures.length ? " · 架构 " + process.binaryArchitectures.join("/") : "")).join("；") : "未发现"}</small>
                {keyReadiness.processes.map((process) => (
                  <div key={process.pid}>
                    {process.executablePath && <small>可执行文件：{process.executablePath}</small>}
                    <small>目标签名：get-task-allow {process.targetHasGetTaskAllow === true ? "已启用" : process.targetHasGetTaskAllow === false ? "未启用" : "无法判定"}；Hardened Runtime {process.targetHardenedRuntime === true ? "已启用" : process.targetHardenedRuntime === false ? "未启用" : "无法判定"}</small>
                  </div>
                ))}
                {keyReadiness.limitations.map((item) => <small key={item}>{item}</small>)}
              </div>
            )}
            <p className="import-description">
              加密数据库的密钥候选按数据库分别填写；不同数据库的盐值不同，不会共用同一密钥。手工填写的候选只在本次应用内存中使用，不保存到配置；自动捕获的账号密钥经逐库校验后由 wxflow 本机密钥存储保管。
            </p>
            {nativeAccounts.length === 0 ? (
              <p className="muted">暂未发现标准位置下的微信数据目录。请确认微信已安装并登录。</p>
            ) : (
              <div className="provider-list">
                {nativeAccounts.map((account) => (
                  <article className="provider-row" key={account.accountPath}>
                    <div className="provider-main">
                      <strong>{account.accountId}</strong>
                      <span>{account.databases.length} 个数据库文件</span>
                      <small>{account.dbStoragePath}</small>
                      <button
                        type="button"
                        disabled={nativeImporting !== null}
                        onClick={() => void importNativeWechatAccount(account)}
                      >
                        {nativeImporting === account.accountPath ? "正在导入消息…" : "导入消息到客户库"}
                      </button>
                      {nativeImportErrors[account.accountPath] && <small className="error-text">{nativeImportErrors[account.accountPath]}</small>}
                      <button
                        type="button"
                        disabled={nativeContactImporting !== null}
                        onClick={() => void importNativeWechatContacts(account)}
                      >
                        {nativeContactImporting === account.accountPath ? "正在导入联系人…" : "导入联系人资料"}
                      </button>
                      {nativeContactImportErrors[account.accountPath] && <small className="error-text">{nativeContactImportErrors[account.accountPath]}</small>}
                      {nativeContactImportReports[account.accountPath] && (
                        <div className="schema-report">
                          <small>
                            联系人库 {nativeContactImportReports[account.accountPath].databasesRead} 个；
                            读取 {nativeContactImportReports[account.accountPath].contactsRead} 个；
                            写入 {nativeContactImportReports[account.accountPath].contactsImported} 个联系人；保存 {nativeContactImportReports[account.accountPath].sourceObservationsSaved} 份原始资料快照。
                          </small>
                          <small>
                            无效行 {nativeContactImportReports[account.accountPath].skippedInvalidRows}；
                            超长字段 {nativeContactImportReports[account.accountPath].skippedOversizedFields}
                          </small>
                          {nativeContactImportReports[account.accountPath].shardErrors.map((failure) => <small className="error-text" key={failure}>分片未导入：{failure}</small>)}
                        </div>
                      )}
                      {nativeImportReports[account.accountPath] && (
                        <div className="schema-report">
                          <strong>本地客户库导入完成</strong>
                          <small>
                            读取 {nativeImportReports[account.accountPath].report.sourceMessagesRead} 条；
                            写入 {nativeImportReports[account.accountPath].report.sourceMessagesImported} 条消息；
                            {nativeImportReports[account.accountPath].report.contactsImported} 个联系人映射；
                            {nativeImportReports[account.accountPath].report.conversationsImported} 个会话映射
                          </small>
                          <small>
                            跳过：无稳定 ID {nativeImportReports[account.accountPath].report.messagesWithoutStableId} 条；
                            无时间戳 {nativeImportReports[account.accountPath].report.messagesWithoutTimestamp} 条；
                            跨分片重复 {nativeImportReports[account.accountPath].report.duplicateMessagesReplayed} 条
                          </small>
                          {nativeImportReports[account.accountPath].shardErrors.map((failure) => <small className="error-text" key={failure}>分片未导入：{failure}</small>)}
                        </div>
                      )}
                      <button type="button" onClick={() => void inspectMediaAccountMetadata(account)}>发现图片解码参数</button>
                      {mediaMetadataErrors[account.accountPath] && <small className="error-text">{mediaMetadataErrors[account.accountPath]}</small>}
                      {mediaAccountMetadata[account.accountPath] && (
                        <div className="schema-report">
                          <small>UIN 候选：{mediaAccountMetadata[account.accountPath].uinCandidates.map((item) => item.value).join("、") || "未发现"}</small>
                          <small>账号名候选：{mediaAccountMetadata[account.accountPath].accountNameCandidates.map((item) => item.value + "（" + item.derivation + "）").join("、")}</small>
                          {mediaAccountMetadata[account.accountPath].uinCandidates.map((item) => <small key={item.value}>UIN {item.value} · 来源 {item.sourceFile}</small>)}
                        </div>
                      )}
                      <small>
                        {account.databases.filter((db) => db.format === "plain_sqlite").length} 个明文 SQLite；
                        {account.databases.filter((db) => db.format === "encrypted_or_unknown").length} 个加密或未知格式；
                        {account.databases.filter((db) => db.format === "unreadable").length} 个不可读取
                      </small>
                    </div>
                    <div className="provider-meta">
                      <span className="provider-enabled">已发现</span>
                      <span>已接入只读结构检查</span>
                    </div>
                  </article>
                ))}
              </div>
            )}
            {nativeAccounts.some((account) => account.databases.length > 0) && (
              <details className="database-inventory">
                <summary>查看数据库清单</summary>
                {nativeAccounts.map((account) => (
                  <div key={account.accountPath}>
                    <strong>{account.accountId}</strong>
                    {account.databases.map((db) => (
                      <div className="connection-field" key={db.relativePath}>
                        <span>{db.category}</span>
                        <code>{db.relativePath} · {db.format} · {db.sizeBytes.toLocaleString()} bytes</code>
                        <label className="connection-field">
                          <span>此数据库的临时密钥候选</span>
                          <input
                            type="password"
                            autoComplete="off"
                            value={databaseKeyCandidates[`${account.accountPath}::${db.relativePath}`] ?? ""}
                            onChange={(event) => setDatabaseKeyCandidates((current) => ({
                              ...current,
                              [`${account.accountPath}::${db.relativePath}`]: event.currentTarget.value,
                            }))}
                            placeholder="64 位原始密钥，或 96 位密钥 + salt；明文 SQLite 留空"
                          />
                        </label>
                        <button
                          type="button"
                          disabled={inspectingDatabase !== null}
                          onClick={() => void inspectWechatDatabase(account, db)}
                        >
                          {inspectingDatabase === `${account.accountPath}::${db.relativePath}` ? "检查中…" : "识别表结构"}
                        </button>
                        {schemaErrors[`${account.accountPath}::${db.relativePath}`] && (
                          <p className="error-text">{schemaErrors[`${account.accountPath}::${db.relativePath}`]}</p>
                        )}
                        {db.category === "message" && (
                          <button
                            type="button"
                            disabled={inspectingDatabase !== null}
                            onClick={() => void readWechatMessages(account, db)}
                          >
                            {inspectingDatabase === `${account.accountPath}::${db.relativePath}` ? "读取中…" : "读取前 20 条消息"}
                          </button>
                        )}
                        {db.category === "resource" && (
                          <button
                            type="button"
                            disabled={inspectingDatabase !== null}
                            onClick={() => void readWechatResources(account, db)}
                          >
                            {inspectingDatabase === `${account.accountPath}::${db.relativePath}` ? "读取中…" : "解析媒体资源索引"}
                          </button>
                        )}
                        {db.category === "resource" && (
                          <button
                            type="button"
                            disabled={inspectingDatabase !== null || !account.databases.some((item) => item.category === "message")}
                            onClick={() => void linkWechatResourcesToMessages(account, db)}
                          >
                            {inspectingDatabase === `${account.accountPath}::${db.relativePath}` ? "关联中…" : "关联消息分片"}
                          </button>
                        )}

                        {db.category === "resource" && (
                          <button
                            type="button"
                            disabled={inspectingDatabase !== null || !account.databases.some((item) => item.category === "message")}
                            onClick={() => void persistWechatMessageResources(account, db)}
                          >
                            {inspectingDatabase === `${account.accountPath}::${db.relativePath}` ? "保存资源关联中…" : "保存消息媒体关联到客户库"}
                          </button>
                        )}
                        {resourcePersistenceErrors[`${account.accountPath}::${db.relativePath}`] && (
                          <p className="error-text">{resourcePersistenceErrors[`${account.accountPath}::${db.relativePath}`]}</p>
                        )}
                        {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`] && (
                          <div className="schema-report">
                            <strong>已持久化 {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].attachmentsSaved} 条消息资源关联</strong>
                            <small>
                              资源行 {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].resourceRows}；
                              匹配消息 {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].matchedMessages}；
                              待保存候选 {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].attachmentCandidates}
                            </small>
                            <small>
                              歧义 {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].ambiguousResources}；
                              未匹配 {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].unmatchedResources}
                            </small>
                            {resourcePersistenceReports[`${account.accountPath}::${db.relativePath}`].shardErrors.map((failure) => (
                              <small className="error-text" key={failure}>分片跳过：{failure}</small>
                            ))}
                          </div>
                        )}
                        {messageLinkErrors[`${account.accountPath}::${db.relativePath}`] && (
                          <p className="error-text">{messageLinkErrors[`${account.accountPath}::${db.relativePath}`]}</p>
                        )}
                        {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`] && (
                          <div className="schema-report">
                            <strong>
                              消息关联：{messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].matchedCount} 条匹配，
                              {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].ambiguousCount} 条歧义，
                              {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].unmatchedCount} 条未匹配
                            </strong>
                            <small>
                              资源记录 {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].resourceCount} 条；
                              消息行 {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].messageCount} 条；
                              分片 {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].messageDatabases.length} 个
                            </small>
                            {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].messageShardErrors.map((failure) => (
                              <small className="error-text" key={failure}>分片跳过：{failure}</small>
                            ))}
                            {messageLinkPreviews[`${account.accountPath}::${db.relativePath}`].links.slice(0, 20).map((link) => (
                              <small key={link.resourceMessageId}>
                                资源消息 {link.resourceMessageId} · {link.chatUsername ?? "会话未知"} · {link.status} ·
                                {link.message ? ` ${link.message.tableName} / local:${link.message.localId ?? "?"} / server:${link.message.serverId ?? "?"}` : ` 候选 ${link.candidateCount} 条`}
                              </small>
                            ))}
                          </div>
                        )}
                        {resourceErrors[`${account.accountPath}::${db.relativePath}`] && (
                          <p className="error-text">{resourceErrors[`${account.accountPath}::${db.relativePath}`]}</p>
                        )}
                        {resourcePreviews[`${account.accountPath}::${db.relativePath}`] && (
                          <div className="schema-report">
                            <strong>
                              媒体索引：{resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.resources.length} 条消息资源，
                              {resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.details.length} 条资源明细
                            </strong>
                            <small>
                              会话映射 {resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.chatNameMapEntries} 条；
                              跳过超限 {resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.skippedOversizedRows} 条；
                              无效记录 {resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.skippedInvalidRows} 条
                            </small>
                            {resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.resources.slice(0, 20).map((resource) => (
                              <small key={resource.messageId}>
                                消息 {resource.messageId} · {resource.chatUsername ?? `chat_id ${resource.chatId ?? "未知"}`} · MD5 {resource.resourceMd5 ?? "未解析"}
                              </small>
                            ))}
                            {resourcePreviews[`${account.accountPath}::${db.relativePath}`].index.details.slice(0, 20).map((detail, index) => (
                              <small key={`${detail.resourceId ?? "resource"}:${detail.messageId ?? index}`}>
                                资源 {detail.resourceId ?? "未知"} · 消息 {detail.messageId ?? "未知"} · {detail.filename ?? detail.displayName ?? "文件名未解析"} · {detail.size ?? "大小未知"} bytes
                              </small>
                            ))}
                            <strong>
                              本地媒体文件匹配：扫描 {resourcePreviews[`${account.accountPath}::${db.relativePath}`].attribution.scannedFileCount} 个文件；
                              图片/视频索引命中 {resourcePreviews[`${account.accountPath}::${db.relativePath}`].attribution.resourceMatches.filter((item) => item.candidates.length > 0).length} 条；
                              文件名索引命中 {resourcePreviews[`${account.accountPath}::${db.relativePath}`].attribution.fileMatches.filter((item) => item.candidates.length > 0).length} 条
                            </strong>
                            {resourcePreviews[`${account.accountPath}::${db.relativePath}`].attribution.resourceMatches.slice(0, 20).map((match) => (
                              <div key={match.messageId}>
                                <small>{match.chatUsername ?? "会话未知"} · 消息 {match.messageId} · {match.status}</small>
                                {match.candidates.map((file) => {
                                  const metadata = mediaAccountMetadata[account.accountPath];
                                  const combinations = metadata ? metadata.uinCandidates.slice(0, 3).flatMap((uin) =>
                                    metadata.accountNameCandidates.slice(0, 2).map((name) => ({ uin: uin.value, accountName: name.value }))
                                  ) : [];
                                  return (
                                    <div key={file.relativePath}>
                                      <small>{file.relativePath} · {file.sizeBytes.toLocaleString()} bytes</small>
                                      {file.kind === "image" && combinations.map((candidate) => {
                                        const previewKey = account.accountPath + "::" + file.relativePath + "::" + candidate.uin + "::" + candidate.accountName;
                                        const decoded = decodedImagePreviews[previewKey];
                                        return (
                                          <div key={previewKey}>
                                            <button type="button" onClick={() => void decodeWechatImage(account, file.relativePath, candidate.uin, candidate.accountName)}>尝试图片解码 · UIN {candidate.uin} · {candidate.accountName}</button>
                                            {mediaDecodeErrors[previewKey] && <small className="error-text">{mediaDecodeErrors[previewKey]}</small>}
                                            {decoded && <div><small>{decoded.format} · {decoded.sizeBytes.toLocaleString()} bytes</small><img className="timeline-preview-image" src={convertFileSrc(decoded.cachePath)} alt="微信本地图片预览" /></div>}
                                          </div>
                                        );
                                      })}
                                    </div>
                                  );
                                })}
                              </div>
                            ))}
                            <strong>语音资源：{resourcePreviews[account.accountPath + "::" + db.relativePath].index.voiceResources.length} 条索引</strong>
                            {resourcePreviews[account.accountPath + "::" + db.relativePath].index.voiceResources.slice(0, 20).map((voice, index) => (
                              <small key={voice.localId ?? voice.messageId ?? index}>
                                {voice.tableName} · 消息 {voice.messageId ?? "未知"} · data_index {voice.dataIndex ?? "未解析"} · 时长 {voice.duration ?? "未知"} · 数据 {voice.voiceDataBytes ?? "未知"} bytes
                              </small>
                            ))}
                            {resourcePreviews[`${account.accountPath}::${db.relativePath}`].attribution.fileMatches.slice(0, 20).map((match, index) => (
                              <small key={`${match.messageId ?? "unknown"}:${match.requestedFilename}:${index}`}>
                                文件 {match.requestedFilename} · 消息 {match.messageId ?? "未知"} · {match.status} · {match.candidates.map((file) => file.relativePath).join("、") || "本地文件未命中"}
                              </small>
                            ))}
                          </div>
                        )}
                        {messageErrors[`${account.accountPath}::${db.relativePath}`] && (
                          <p className="error-text">{messageErrors[`${account.accountPath}::${db.relativePath}`]}</p>
                        )}
                        {messagePreviews[`${account.accountPath}::${db.relativePath}`] && (
                          <div className="schema-report">
                            <strong>读取到 {messagePreviews[`${account.accountPath}::${db.relativePath}`].length} 条预览消息</strong>
                            {messagePreviews[`${account.accountPath}::${db.relativePath}`].map((message) => (
                              <small key={`${message.tableName}:${message.localId}`}>
                                {message.createTime ?? "无时间"} · {message.conversationUsername ?? message.conversationRef} · 类型 {message.localType ?? "未知"} · {message.payloadKind} · {message.senderUsername ?? "发送者未解析"} · {message.xmlMetadata?.title ? `标题：${message.xmlMetadata.title} · ` : ""}{message.xmlMetadata?.description ? `摘要：${message.xmlMetadata.description} · ` : ""}{message.xmlMetadata?.fileExtension ? `文件：${message.xmlMetadata.fileExtension} · ` : ""}{message.content ?? `[内容状态：${message.contentStatus}]`}
                              </small>
                            ))}
                          </div>
                        )}
                        {schemaReports[`${account.accountPath}::${db.relativePath}`] && (
                          <div className="schema-report">
                            <strong>{schemaReports[`${account.accountPath}::${db.relativePath}`].databaseRole}</strong>
                            <span>{schemaReports[`${account.accountPath}::${db.relativePath}`].tables.length} 张表；未知结构 {schemaReports[`${account.accountPath}::${db.relativePath}`].unknownTableCount} 张</span>
                            {schemaReports[`${account.accountPath}::${db.relativePath}`].tables.map((table) => (
                              <small key={table.tableName}>{table.tableName} · {table.role} · {table.confidence}</small>
                            ))}
                          </div>
                        )}
                      </div>
                    ))}
                  </div>
                ))}
              </details>
            )}
          </section>
        </div>

        <footer>数据默认保存在此设备 · 无需注册 · 不会自动发送消息</footer>
      </main>
    </div>
  );
}

function StatusItem({ label, value }: { label: string; value: string }) {
  return (
    <div className="status-item">
      <span>{label}</span>
      <strong>{value}</strong>
    </div>
  );
}
