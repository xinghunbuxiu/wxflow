import { useEffect, useRef, useState, type ChangeEvent, type ReactNode } from "react";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./modern.css";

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
  contactId?: string | null;
  accountName?: string | null;
  title: string | null;
  wechatAlias?: string | null;
  avatarUrl?: string | null;
  conversationType: string;
  lastMessageAt: string | null;
  messageCount: number;
  lastMessagePreview?: string | null;
  lastMessageDirection?: string | null;
  lastMessageType?: string | null;
};

type WritingRuleDefinition = {
  id: string;
  name: string;
  description: string;
  builtin: boolean;
  source: string | null;
  prompt: string;
};

type CustomWritingRule = {
  id: string;
  name: string;
  description: string;
  prompt: string;
};

type AnalysisTaskDefinition = {
  id: string;
  name: string;
  description: string;
  result: string;
  appliesTo: string;
  requiredTools: string[];
};

type UserAnalysisTask = {
  id: string;
  name: string;
  instruction: string;
  enabled: boolean;
  targetKind: "direct" | "group";
  analysisWindow: AnalysisWindow;
  outputs: string[];
  scheduleMode: "manual" | "daily";
  preferredLocalTime: string | null;
};

type AiSettingsPayload = {
  tasks: UserAnalysisTask[];
  enabledTaskIds: string[];
  analysisWindow: AnalysisWindow;
  preferredRunTime: string;
  enabledRuleIds: string[];
  customRules: CustomWritingRule[];
  analysisTasks: AnalysisTaskDefinition[];
  writingRules: WritingRuleDefinition[];
};

type AnalysisWindow = "since_last_run" | "last_24_hours" | "last_7_days";

type AnalysisEvidence = {
  messageId: string;
  role: string;
  excerpt: string | null;
  createdAt: string;
  senderName?: string | null;
};

type McpAnalysisWorkspace = {
  conversationId: string;
  accountId: string;
  conversationType: string;
  contact: { id: string; name: string } | null;
  contactName: string;
  supported: boolean;
  reason: string | null;
  facts: Array<{
    id: string; key: string; value: string; evidenceKind: string; confidence: number;
    reviewState: string; lifecycleState: string; updatedAt: string; evidenceCount: number;
    evidence: AnalysisEvidence[];
  }>;
  insightCandidates: Array<{
    id: string; candidateType: string; description: string; confidence: number;
    reviewStatus: string; createdAt: string; reviewedAt: string | null;
    evidenceCount: number; evidence: AnalysisEvidence[];
  }>;
  groupInsights: Array<{
    id: string; candidateType: string; description: string; confidence: number;
    reviewStatus: string; createdAt: string; reviewedAt: string | null;
    evidenceCount: number; evidence: AnalysisEvidence[];
  }>;
  summaries: Array<{ id: string; summaryText: string; sourceMessageCount: number; createdAt: string }>;
  analysisRuns: Array<{
    id: string; analysisType: string; status: string; modelProvider: string | null;
    modelName: string | null; startedAt: string; completedAt: string | null; errorSummary: string | null;
  }>;
  followupTasks: CustomerTask[];
  strategies: Array<{
    id: string; title: string; objective: string; rationale: string; status: string;
    messageText: string; createdAt: string;
  }>;
};

type CustomerTask = {
  id: string;
  contactId?: string;
  contactName?: string;
  accountId?: string;
  conversationId?: string | null;
  title: string;
  rationale: string;
  suggestedAction: string;
  dueAt: string | null;
  status: string;
  createdAt?: string;
  updatedAt?: string;
};

type WorkspaceOverview = {
  accountCount: number;
  contactCount: number;
  conversationCount: number;
  messageCount: number;
  pendingCustomerInsightCount: number;
  pendingGroupInsightCount: number;
  activeAccountName: string | null;
  activeAccountId: string | null;
  activeAccountSource: string | null;
  lastSyncAt: string | null;
  recentConversations: LocalConversationSummary[];
};

type TrackingTarget = {
  conversationId: string;
  conversationType: "direct" | "group";
  title: string;
  wechatAlias: string | null;
  avatarUrl: string | null;
  lastMessageAt: string | null;
  contactId: string | null;
  messageCount: number;
  tracked: boolean;
};

type TrackingRecord = {
  conversationId: string;
  accountId: string;
  conversationType: "direct" | "group";
  title: string;
  wechatAlias: string | null;
  avatarUrl: string | null;
  lastMessageAt: string | null;
  messageCount: number;
  lastMessagePreview: string | null;
  latestSummary: string | null;
  pendingInsightCount: number;
  openTaskCount: number;
  lastAnalysisStatus: string | null;
  lastAnalyzedAt: string | null;
};

type DailyReportEntry = {
  record: TrackingRecord;
  workspace: McpAnalysisWorkspace;
};

type DailyAnalysisReport = {
  id: string;
  accountId: string;
  reportDate: string;
  title: string;
  contentMarkdown: string;
  status: "draft" | "published";
  editorKind: "external_ai" | "user";
  publishedAt: string | null;
  createdAt: string;
  updatedAt: string;
  customerInsightCount: number;
  groupInsightCount: number;
  strategyCount: number;
  acceptedCustomerInsights?: number;
  acceptedGroupInsights?: number;
  approvedStrategies?: number;
  queuedTasks?: number;
  notificationStatus?: "disabled" | "sent" | "failed";
};

type ReportNotificationSettings = {
  accountId: string;
  enabled: boolean;
  channel: "generic" | "feishu" | "dingtalk" | "wecom";
  webhookUrl: string;
  includeContent: boolean;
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
type SilenceCandidate = {
  contactId: string;
  accountId: string;
  displayName: string;
  remark: string | null;
  sourceContactId: string;
  conversationId: string | null;
  lastAnyMessageAt: string | null;
  lastOutgoingAt: string | null;
  lastIncomingAt: string | null;
  silentDays: number | null;
  intentEnabled: boolean;
  intentNote: string | null;
  tracked: boolean;
};
type GreetingOutcome = {
  ok: boolean;
  sent: boolean;
  dryRun: boolean;
  stage: string;
  receiptSignal: string | null;
  evidence: string[];
  reason: string;
};
type OcrInspection = {
  ok: boolean;
  platform: string;
  accessibilityTrusted: boolean;
  screenCaptureAvailable: boolean;
  visionAvailable: boolean;
  helperAvailable: boolean;
  reason: string;
};
type SendPreflightResult = {
  automation: WeChatAutomationReadiness;
  selector: {
    hasProfile: boolean;
    profile: unknown | null;
    activePids: number[];
    matchCounts: Record<string, number> | null;
    boundPid: number | null;
    calibrationReady: boolean;
    calibrationError: string | null;
  };
  transport: {
    calibrated: boolean;
    bound?: boolean;
    profileId?: string;
    clientVersion?: string;
    processId?: number;
    matchCounts?: Record<string, number>;
    receiptVerified?: boolean;
    reason: string;
  } | null;
  delivery: EngagementDeliveryReadiness;
  sendAllowed: boolean;
  reason: string;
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
  planId: string; accountId: string; title: string; objective: string; rationale: string; status: string; recipientCount: number;
  maxPerDay: number; maxPerHour: number; quietHoursStart: string | null; quietHoursEnd: string | null; quietHoursTimezone: string | null; createdAt: string;
};
type EngagementTaskItem = {
  itemId: string; planId: string; planTitle: string; accountId: string; contactId: string;
  contactName: string; conversationId: string; messageText: string; status: string;
  scheduledAt: string | null; attemptCount: number; lastError: string | null; sentAt: string | null;
  createdAt: string; updatedAt: string; planStatus: string;
};
type TaskDisplayRow =
  | { kind: "plan"; id: string; group: "needs_action"; sortAt: string; data: PendingEngagementPlan }
  | { kind: "execution"; id: string; group: "needs_action" | "queued" | "active" | "completed" | "ended"; sortAt: string; data: EngagementTaskItem }
  | { kind: "followup"; id: string; group: "needs_action" | "active" | "completed" | "ended"; sortAt: string; data: CustomerTask };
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
  rawLocalType: number | null;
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

type ViewId = "overview" | "ai" | "engagement" | "tasks" | "customers" | "groups" | "engine";

function formatCompactCount(value: number): string {
  if (!Number.isFinite(value)) return "—";
  if (value >= 100_000_000) return `${(value / 100_000_000).toFixed(1).replace(/\.0$/, "")} 亿`;
  if (value >= 10_000) return `${(value / 10_000).toFixed(1).replace(/\.0$/, "")} 万`;
  return value.toLocaleString("zh-CN");
}

function insightTypeLabel(value: string): string {
  return ({
    need: "需求",
    purchase_intent: "购买意向",
    budget: "预算",
    objection: "异议",
    commitment: "承诺",
    followup: "跟进信号",
    active_member: "活跃成员",
    topic: "近期主题",
    unanswered_question: "未回复问题",
    opportunity: "群内机会",
    risk: "风险提醒",
    reply_suggestion: "回复建议",
  } as Record<string, string>)[value] || value;
}

function taskStatusLabel(value: string): string {
  return ({ suggested: "待规划", planned: "计划中", snoozed: "已暂缓", completed: "已完成", dismissed: "已忽略" } as Record<string, string>)[value] || value;
}

function executionStatusLabel(value: string, hasDeliveryHold = false): string {
  if (hasDeliveryHold) return "待核对";
  return ({ queued: "待执行", sending: "执行中", sent: "已完成", failed: "执行失败", cancelled: "已取消" } as Record<string, string>)[value] || value;
}

function analysisStatusLabel(value: string): string {
  return ({ running: "运行中", completed: "已完成", failed: "失败", cancelled: "已取消" } as Record<string, string>)[value] || value;
}

function parseDateValue(iso: string | null | undefined): Date | null {
  if (!iso) return null;
  const normalized = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/.test(iso) ? `${iso.replace(" ", "T")}Z` : iso;
  const date = new Date(normalized);
  return Number.isNaN(date.getTime()) ? null : date;
}

function isTodayValue(iso: string | null | undefined): boolean {
  const date = parseDateValue(iso);
  if (!date) return false;
  const today = new Date();
  return date.getFullYear() === today.getFullYear()
    && date.getMonth() === today.getMonth()
    && date.getDate() === today.getDate();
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

function buildDailyReportMarkdown(entries: DailyReportEntry[], reportDate: string): string {
  const customers = entries.filter((entry) => entry.record.conversationType === "direct");
  const groups = entries.filter((entry) => entry.record.conversationType === "group");
  const strategies = Array.from(new Map(entries.flatMap(({ workspace }) =>
    workspace.strategies.filter((item) => isTodayValue(item.createdAt)).map((item) => [item.id, item] as const)
  )).values());
  const lines = [
    `# ${reportDate} 客户跟进报告`,
    "",
    `今日共分析 ${customers.length} 位跟踪客户、${groups.length} 个跟踪群聊。`,
  ];
  if (strategies.length) {
    lines.push("", "## 今日策略");
    for (const strategy of strategies) {
      lines.push("", `### ${strategy.title}`, strategy.messageText, `执行目的：${strategy.objective}`);
    }
  }
  if (customers.length) {
    lines.push("", "## 客户画像与跟进信号");
    for (const { record, workspace } of customers) {
      const summary = workspace.summaries.find((item) => isTodayValue(item.createdAt));
      const insights = workspace.insightCandidates.filter((item) => isTodayValue(item.createdAt));
      lines.push("", `### ${friendlyConversationName(record.title, "direct")}`);
      if (summary) lines.push(summary.summaryText);
      for (const item of insights) lines.push(`- ${insightTypeLabel(item.candidateType)}：${item.description}`);
    }
  }
  if (groups.length) {
    lines.push("", "## 群聊动态");
    for (const { record, workspace } of groups) {
      const summary = workspace.summaries.find((item) => isTodayValue(item.createdAt));
      const insights = workspace.groupInsights.filter((item) => isTodayValue(item.createdAt));
      lines.push("", `### ${friendlyConversationName(record.title, "group")}`);
      if (summary) lines.push(summary.summaryText);
      for (const item of insights) lines.push(`- ${insightTypeLabel(item.candidateType)}：${item.description}`);
    }
  }
  return lines.join("\n").trim();
}

function ReportMarkdown({ content }: { content: string }) {
  const lines = content.split("\n");
  const elements: ReactNode[] = [];
  let index = 0;
  while (index < lines.length) {
    const line = lines[index].trim();
    if (!line) { index += 1; continue; }
    if (line.startsWith("### ")) { elements.push(<h3 key={index}>{line.slice(4)}</h3>); index += 1; continue; }
    if (line.startsWith("## ")) { elements.push(<h2 key={index}>{line.slice(3)}</h2>); index += 1; continue; }
    if (line.startsWith("# ")) { elements.push(<h2 className="report-document-title" key={index}>{line.slice(2)}</h2>); index += 1; continue; }
    if (line.startsWith("- ")) {
      const items: string[] = [];
      const start = index;
      while (index < lines.length && lines[index].trim().startsWith("- ")) {
        items.push(lines[index].trim().slice(2));
        index += 1;
      }
      elements.push(<ul key={start}>{items.map((item, itemIndex) => <li key={itemIndex}>{item}</li>)}</ul>);
      continue;
    }
    const paragraph = [line];
    const start = index;
    index += 1;
    while (index < lines.length) {
      const next = lines[index].trim();
      if (!next || next.startsWith("#") || next.startsWith("- ")) break;
      paragraph.push(next);
      index += 1;
    }
    elements.push(<p key={start}>{paragraph.join(" ")}</p>);
  }
  return <div className="report-document">{elements}</div>;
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
  if (!title) return conversation.conversationType === "group" ? "未命名群聊" : "未命名客户";
  if (/^wxid_[a-z0-9_]+$/i.test(title)) return `未命名客户 · ${title.slice(-6)}`;
  if (conversation.conversationType === "group" && /@chatroom$/i.test(title)) {
    return `未命名群聊 · ${title.replace(/@chatroom$/i, "").slice(-6)}`;
  }
  return title;
}

function friendlyConversationName(title: string | null | undefined, conversationType: "direct" | "group"): string {
  const value = (title || "").trim();
  if (!value) return conversationType === "group" ? "未命名群聊" : "未命名客户";
  if (/^wxid_[a-z0-9_]+$/i.test(value)) return `未命名客户 · ${value.slice(-6)}`;
  if (conversationType === "group" && /@chatroom$/i.test(value)) {
    return `未命名群聊 · ${value.replace(/@chatroom$/i, "").slice(-6)}`;
  }
  return value;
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

function ConversationAvatar({
  id,
  title,
  conversationType,
  avatarUrl,
}: {
  id: string;
  title: string;
  conversationType: string;
  avatarUrl?: string | null;
}) {
  const [imageFailed, setImageFailed] = useState(false);
  const safeAvatarUrl = avatarUrl && /^https?:\/\//i.test(avatarUrl) ? avatarUrl : null;
  const showImage = Boolean(safeAvatarUrl && !imageFailed);
  return (
    <span className={`conversation-avatar tone-${conversationTone(id)}`}>
      {showImage ? (
        <img src={safeAvatarUrl || ""} alt={`${title}头像`} referrerPolicy="no-referrer" onError={() => setImageFailed(true)} />
      ) : conversationInitial(title, conversationType)}
    </span>
  );
}

function normalizedWechatType(type: string | null | undefined): number | null {
  if (!type) return null;
  const match = type.trim().match(/^wechat:(\d+)$/i);
  if (!match) return null;
  const value = Number(match[1]);
  if (!Number.isFinite(value)) return null;
  return value % 4294967296;
}

function friendlyAccountName(name: string | null | undefined, accountId?: string | null): string {
  const value = (name || "").trim();
  if (value) return value;
  return (accountId || "").trim() || "未命名账号";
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

function humanizeRuntimeError(message: string): string {
  if (message.includes("reading 'invoke'") || message.includes('reading "invoke"')) {
    return "当前未连接桌面运行环境，请打开 wxflow 应用后重试。";
  }
  return message;
}

function decodeXmlEntities(value: string): string {
  return value
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}

function findXmlSegment(text: string): string | null {
  const markers = ["<?xml", "<sysmsg", "<msg", "<voipmsg", "<appmsg", "<img", "<emoji", "<videomsg", "<location", "<voicemsg", "<pushmail"];
  let best = -1;
  for (const marker of markers) {
    const index = text.indexOf(marker);
    if (index >= 0 && (best < 0 || index < best)) best = index;
  }
  if (best < 0) return null;
  const slice = text.slice(best);
  const end = slice.lastIndexOf(">");
  return end >= 0 ? slice.slice(0, end + 1) : slice;
}

function stripXmlTags(value: string): string {
  return decodeXmlEntities(
    value
      .replace(/<!\[CDATA\[/g, "")
      .replace(/\]\]>/g, "")
      .replace(/<[^>]+>/g, " "),
  )
    .replace(/\s+/g, " ")
    .trim();
}

function extractXmlTag(xml: string, tag: string): string {
  const match = xml.match(new RegExp(`<${tag}(?:\\s[^>]*)?>([\\s\\S]*?)<\\/${tag}>`, "i"));
  return match ? stripXmlTags(match[1]) : "";
}

function extractXmlAttr(xml: string, attr: string): string {
  const match = xml.match(new RegExp(`${attr}\\s*=\\s*"([^"]*)"`, "i"));
  return match ? decodeXmlEntities(match[1]).trim() : "";
}

function positiveNumber(value: string): number | undefined {
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
}

function summarizeSystemMessage(xml: string | null, decoded: string): string {
  if (!xml) return decoded.replace(/\s+/g, " ").trim().slice(0, 180) || "系统通知";

  const directText = ["plain", "replacemsg", "title", "content"]
    .map((tag) => extractXmlTag(xml, tag))
    .find((value) => value && !value.includes("<"));
  if (directText) return directText.replace(/\s+/g, " ").trim().slice(0, 180);

  const nicknames = Array.from(xml.matchAll(/<nickname(?:\s[^>]*)?>([\s\S]*?)<\/nickname>/gi))
    .map((match) => stripXmlTags(match[1]))
    .filter(Boolean)
    .slice(0, 3);
  if (nicknames.length) return `${nicknames.join("、")} 相关的群聊系统通知`;

  const type = extractXmlAttr(xml, "type").toLowerCase();
  if (type.includes("revokemsg") || xml.toLowerCase().includes("<revokemsg")) return "有成员撤回了一条消息";
  if (xml.toLowerCase().includes("roomtool") || xml.toLowerCase().includes("roomdata")) return "群聊成员或群设置发生了变化";
  return "群聊系统通知";
}

type MessageKind = "text" | "image" | "voice" | "emoji" | "video" | "location" | "call" | "card" | "system" | "unknown";

type MessagePresentation = {
  kind: MessageKind;
  badge: string;
  text: string;
  preview: string;
  title?: string;
  description?: string;
  durationSeconds?: number;
  width?: number;
  height?: number;
  shortId?: string;
  place?: string;
};

function parseMessagePresentation(content: string | null | undefined, messageType: string | null | undefined): MessagePresentation {
  const raw = (content || "").trim();
  if (!raw) {
    return { kind: "unknown", badge: "空消息", text: "（无内容）", preview: "（无内容）" };
  }
  const type = normalizedWechatType(messageType);
  const decoded = decodeXmlEntities(raw);
  const xml = findXmlSegment(decoded);

  if (type === 10000) {
    const text = summarizeSystemMessage(xml, decoded);
    return { kind: "system", badge: "系统消息", text, preview: `[系统] ${text.slice(0, 60)}` };
  }
  if (type === 34 || xml?.toLowerCase().includes("<voicemsg")) {
    const durationSeconds = positiveNumber(extractXmlAttr(xml || "", "voicelength"))
      ? Math.max(1, Math.round((positiveNumber(extractXmlAttr(xml || "", "voicelength")) || 0) / 1000))
      : undefined;
    const suffix = durationSeconds ? ` ${durationSeconds}″` : "";
    return { kind: "voice", badge: "语音", title: "语音消息", text: `语音${suffix}`, preview: `[语音]${suffix}`, durationSeconds };
  }
  if (type === 3 || xml?.toLowerCase().includes("<img")) {
    const width = positiveNumber(extractXmlAttr(xml || "", "width")) ?? positiveNumber(extractXmlAttr(xml || "", "cdnthumbwidth"));
    const height = positiveNumber(extractXmlAttr(xml || "", "height")) ?? positiveNumber(extractXmlAttr(xml || "", "cdnthumbheight"));
    return { kind: "image", badge: "图片", title: "图片", text: "图片", preview: "[图片]", width, height };
  }
  if (type === 47 || xml?.toLowerCase().includes("<emoji")) {
    const md5 = extractXmlAttr(xml || "", "md5");
    return { kind: "emoji", badge: "表情", title: "表情", text: "表情包", preview: "[表情]", shortId: md5 ? md5.slice(0, 8) : undefined };
  }
  if (type === 43 || xml?.toLowerCase().includes("<videomsg")) {
    const durationSeconds = positiveNumber(extractXmlAttr(xml || "", "playlength"));
    const suffix = durationSeconds ? ` ${durationSeconds}″` : "";
    return { kind: "video", badge: "视频", title: "视频", text: `视频${suffix}`, preview: `[视频]${suffix}`, durationSeconds };
  }
  if (type === 48 || xml?.toLowerCase().includes("<location")) {
    const place = extractXmlAttr(xml || "", "poiname") || extractXmlAttr(xml || "", "label");
    const title = place || extractXmlAttr(xml || "", "poiid") || "位置";
    return { kind: "location", badge: "位置", title: "位置", text: title, preview: `[位置] ${title}`, place };
  }
  if (type === 50 || xml?.toLowerCase().startsWith("<voipmsg")) {
    const inner = xml?.match(/<msg>\s*(?:<!\[CDATA\[)?([\s\S]*?)(?:\]\]>)?\s*<\/msg>/i)?.[1];
    const text = inner ? stripXmlTags(inner) : "通话记录";
    return { kind: "call", badge: "通话", title: "通话", text: text || "通话记录", preview: `[通话] ${(text || "通话记录").slice(0, 60)}` };
  }
  if (type === 35 || xml?.toLowerCase().includes("<pushmail")) {
    const subject = extractXmlTag(xml || "", "subject") || "邮件";
    return { kind: "card", badge: "邮件", title: subject, description: "邮件通知", text: subject, preview: `[邮件] ${subject.slice(0, 60)}` };
  }
  if (type === 42 || type === 66) {
    const nickname = extractXmlAttr(xml || "", "nickname") || extractXmlTag(xml || "", "nickname") || "个人名片";
    return { kind: "card", badge: "名片", title: nickname, description: "微信名片", text: nickname, preview: `[名片] ${nickname.slice(0, 60)}` };
  }
  if (type === 49 || type === 42 || type === 66 || xml?.toLowerCase().includes("<appmsg")) {
    const title = extractXmlTag(xml || "", "title");
    const description = extractXmlTag(xml || "", "des");
    const displayTitle = title || description || "卡片、文件或链接";
    return {
      kind: "card",
      badge: "卡片/文件",
      title: displayTitle,
      description: title ? description : undefined,
      text: displayTitle,
      preview: `[卡片] ${displayTitle.slice(0, 60)}`,
    };
  }
  if (xml) {
    const text = stripXmlTags(xml);
    return { kind: "unknown", badge: "消息", text: text || "（结构化消息）", preview: (text || "[结构化消息]").slice(0, 72) };
  }
  const text = decoded.trim();
  return { kind: "text", badge: "文本", text, preview: text.replace(/\s+/g, " ").slice(0, 72) };
}

function cleanMessagePreview(text: string | null | undefined, messageType?: string | null): string {
  const value = (text || "").trim();
  if (!value) return "暂无消息预览";
  const presentation = parseMessagePresentation(value, messageType);
  return presentation.kind === "text"
    ? presentation.text.replace(/\s+/g, " ").slice(0, 72)
    : presentation.preview.slice(0, 72);
}

function messageDirectionLabel(direction: string): string {
  if (direction === "outgoing") return "发出";
  if (direction === "incoming") return "收到";
  return "方向未知";
}

function messageTypeLabel(type: string): string {
  const kind = normalizedWechatType(type);
  switch (kind) {
    case 1: return "文本";
    case 3: return "图片";
    case 34: return "语音";
    case 43: return "视频";
    case 47: return "表情";
    case 48: return "位置";
    case 49: return "卡片/文件";
    case 50: return "通话";
    case 35: return "邮件";
    case 42: case 66: return "名片";
    case 10000: return "系统消息";
    default: return type.startsWith("wechat:") ? "微信消息" : type;
  }
}

function MessageContent({ presentation, hasAttachment }: { presentation: MessagePresentation; hasAttachment: boolean }) {
  if (presentation.kind === "text" || presentation.kind === "system" || presentation.kind === "unknown") {
    return <p className="timeline-body">{presentation.text}</p>;
  }

  const icon = (() => {
    const common = { width: 22, height: 22, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 1.7, strokeLinecap: "round" as const, strokeLinejoin: "round" as const, "aria-hidden": true };
    if (presentation.kind === "voice") return <svg {...common}><path d="M6 10v4M10 7v10M14 4v16M18 8v8" /></svg>;
    if (presentation.kind === "image") return <svg {...common}><rect x="3" y="4" width="18" height="16" rx="2" /><circle cx="9" cy="10" r="2" /><path d="m5 18 4.5-4 3.5 3 2.5-2 3.5 3" /></svg>;
    if (presentation.kind === "video") return <svg {...common}><rect x="3" y="5" width="14" height="14" rx="2" /><path d="m17 9 4-2v10l-4-2z" /></svg>;
    if (presentation.kind === "emoji") return <svg {...common}><path d="M12 3c5 0 9 3.5 9 8s-4 8-9 8c-1.4 0-2.7-.3-3.8-.8L4 20l1.1-3.6A7.5 7.5 0 0 1 3 11c0-4.5 4-8 9-8Z" /><path d="M8.5 10h.01M15.5 10h.01M9 14c1.7 1.3 4.3 1.3 6 0" /></svg>;
    if (presentation.kind === "location") return <svg {...common}><path d="M20 10c0 5-8 11-8 11S4 15 4 10a8 8 0 1 1 16 0Z" /><circle cx="12" cy="10" r="2.5" /></svg>;
    if (presentation.kind === "call") return <svg {...common}><path d="M5 4h4l2 5-2.5 1.5a14 14 0 0 0 5 5L15 13l5 2v4c0 1.1-.9 2-2 2C10.3 21 3 13.7 3 6c0-1.1.9-2 2-2Z" /></svg>;
    return <svg {...common}><path d="M7 3h7l4 4v14H7z" /><path d="M14 3v5h5M10 13h5M10 17h5" /></svg>;
  })();

  const detail = presentation.kind === "image" && presentation.width && presentation.height
    ? `${presentation.width} × ${presentation.height}`
    : presentation.kind === "emoji" && presentation.shortId
      ? `资源 ${presentation.shortId}`
      : presentation.description || (hasAttachment ? "已关联本地资源" : "等待本地资源关联");

  return (
    <div className={`message-media message-media-${presentation.kind}`}>
      <span className="message-media-icon">{icon}</span>
      <span className="message-media-copy">
        <strong>{presentation.title || presentation.badge}</strong>
        <small>{detail}</small>
      </span>
      {presentation.durationSeconds ? <em>{presentation.durationSeconds}″</em> : null}
      {presentation.kind === "voice" && (
        <span className="voice-wave" aria-hidden="true">
          <i /><i /><i /><i /><i /><i />
        </span>
      )}
    </div>
  );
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

function parseWritingRuleMarkdown(content: string, fileName: string): CustomWritingRule {
  const nameMatch = content.match(/^---[\s\S]*?^name:\s*(.+)$/m);
  const descriptionMatch = content.match(/^---[\s\S]*?^description:\s*(.+)$/m);
  const body = content.replace(/^---[\s\S]*?---\s*/, "").trim();
  const fallbackName = fileName.replace(/\.(md|markdown|txt)$/i, "").trim() || "自定义话术规则";
  const name = (nameMatch?.[1] || fallbackName).replace(/^["']|["']$/g, "").trim().slice(0, 60);
  const description = (descriptionMatch?.[1] || "从本地规则文件导入").replace(/^["']|["']$/g, "").trim().slice(0, 240);
  return {
    id: `custom-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
    name,
    description,
    prompt: (body || content).trim().slice(0, 12000),
  };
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
  { id: "overview", label: "工作台" },
  { id: "customers", label: "客户" },
  { id: "groups", label: "群聊" },
  { id: "tasks", label: "任务" },
  { id: "ai", label: "AI 分析报告" },
  { id: "engine", label: "设置" },
];

const SIDEBAR_COLLAPSED_STORAGE_KEY = "wxflow.sidebar.collapsed.v1";

function readSidebarCollapsed(): boolean {
  try {
    return window.localStorage.getItem(SIDEBAR_COLLAPSED_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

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
  if (name === "ai") {
    return (
      <svg {...common}>
        <path d="M6 3h9l3 3v15H6z" />
        <path d="M15 3v4h4M9 11h6M9 15h6" />
      </svg>
    );
  }
  if (name === "groups") {
    return (
      <svg {...common}>
        <circle cx="8" cy="8" r="3" />
        <circle cx="17" cy="9" r="2.5" />
        <path d="M2.5 20v-1.2A5.5 5.5 0 0 1 8 13.3a5.5 5.5 0 0 1 5.5 5.5V20M14.5 14.5a4.5 4.5 0 0 1 7 3.7V20" />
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
  if (name === "tasks") {
    return (
      <svg {...common}>
        <rect x="4" y="3" width="16" height="18" rx="2" />
        <path d="m8 9 1.5 1.5L12 8M14 9h3M8 15l1.5 1.5L12 14M14 15h3" />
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
const ONBOARDING_STEP_LABELS = ["欢迎", "微信账号", "AI 连接", "完成"];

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
            <div className="brand-caption">本机客户工作台</div>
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
              <span className="step-dot">{index < step ? "已" : index + 1}</span>
              <em>{label}</em>
            </li>
          ))}
        </ol>

        {step === 0 && (
          <section className="onboarding-body">
            <h1>
              三步完成本地配置，<span className="accent-text">开始整理会话。</span>
            </h1>
            <p className="onboarding-lead">
              wxflow 会在本机启动服务并发现微信数据目录。所有会话、客户记忆与任务数据都只保存在这台设备上。
            </p>
            <div className="onboarding-checks">
              <div className="onboarding-check">
                <span className="check-icon">数据</span>
                <div>
                  <strong>发现本机微信数据</strong>
                  <small>只读扫描标准目录，不修改微信原始数据库。</small>
                </div>
              </div>
              <div className="onboarding-check">
                <span className="check-icon">连接</span>
                <div>
                  <strong>连接本地 MCP</strong>
                  <small>获得仅本机可访问的 Endpoint 与访问 Token，接入本地 AI 客户端。</small>
                </div>
              </div>
              <div className="onboarding-check">
                <span className="check-icon">使用</span>
                <div>
                  <strong>进入工作台看板</strong>
                  <small>审核外部 AI 报告与整批策略、查看会话并管理跟踪范围。</small>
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
            <h1>
              发现本机微信数据<span className="accent-text">。</span>
            </h1>
            <p className="onboarding-lead">
              请先安装并登录微信，再手动扫描本机数据。wxflow 不会在后台反复扫描。
            </p>
            <div className="onboarding-scan-state">
              {discovering ? (
                <div className="scan-line"><span className="scan-spinner" aria-hidden="true" />正在扫描本机微信数据目录…</div>
              ) : discoveryError ? (
                <p className="error-text">扫描失败：{discoveryError}</p>
              ) : nativeAccounts.length === 0 ? (
                <p className="muted">尚未扫描。登录微信后点击“扫描微信数据”；也可以先跳过，稍后在「设置」中继续。</p>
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
                {discovering ? "扫描中…" : "扫描微信数据"}
              </button>
              <button type="button" className="onboarding-link" onClick={() => onStep(0)}>上一步</button>
            </div>
          </section>
        )}

        {step === 2 && (
          <section className="onboarding-body">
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
                    <button type="button" onClick={() => void copy(mcpConfig, "config")}>{copied === "config" ? "已复制" : "复制配置"}</button>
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
            <h1>
              配置完成，<span className="accent-text">进入工作台看板。</span>
            </h1>
            <p className="onboarding-lead">
              你可以随时在侧边栏重新运行引导，或在工作台中继续同步会话、审核外部 AI 报告与整批策略。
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
                <span>微信账号</span>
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
  const pendingConversationRef = useRef<{ accountId: string; conversationId: string; conversationType: "direct" | "group" } | null>(null);
  const timelineListRef = useRef<HTMLDivElement | null>(null);
  const [engagementNotifications, setEngagementNotifications] = useState<EngagementNotification[]>([]);
  const [pendingDeliveryHolds, setPendingDeliveryHolds] = useState<PendingDeliveryHold[]>([]);
  const [engagementReadiness, setEngagementReadiness] = useState<EngagementDeliveryReadiness | null>(null);
  const [wechatAutomationReadiness, setWechatAutomationReadiness] = useState<WeChatAutomationReadiness | null>(null);
  const [wechatAccessibilityTree, setWechatAccessibilityTree] = useState<string | null>(null);
  const [sendPreflight, setSendPreflight] = useState<SendPreflightResult | null>(null);
  const [silenceCandidates, setSilenceCandidates] = useState<SilenceCandidate[]>([]);
  const [silenceMinDays, setSilenceMinDays] = useState(30);
  const [ocrInspection, setOcrInspection] = useState<OcrInspection | null>(null);
  const [greetingOutcome, setGreetingOutcome] = useState<GreetingOutcome | null>(null);
  const [pendingEngagementPlans, setPendingEngagementPlans] = useState<PendingEngagementPlan[]>([]);
  const [engagementPreview, setEngagementPreview] = useState<EngagementPlanPreview | null>(null);
  const [engagementError, setEngagementError] = useState<string | null>(null);
  const [engagementNotice, setEngagementNotice] = useState<string | null>(null);
  const [engagementBusy, setEngagementBusy] = useState(false);
  const [engagementRecipientQuery, setEngagementRecipientQuery] = useState("");
  const knownEngagementNotificationIds = useRef<Set<string> | null>(null);
  const [sidebarCollapsed, setSidebarCollapsed] = useState<boolean>(readSidebarCollapsed);
  const [settingsSection, setSettingsSection] = useState<"wechat" | "ai" | "notifications" | "advanced">("wechat");
  const [hostPlatform, setHostPlatform] = useState("");
  const [aiSettings, setAiSettings] = useState<AiSettingsPayload | null>(null);
  const [aiSettingsLoading, setAiSettingsLoading] = useState(true);
  const [aiSettingsSaving, setAiSettingsSaving] = useState(false);
  const [aiSettingsError, setAiSettingsError] = useState<string | null>(null);
  const [aiSkillNotice, setAiSkillNotice] = useState<string | null>(null);
  const [aiSkillError, setAiSkillError] = useState<string | null>(null);
  const [analysisTaskEditor, setAnalysisTaskEditor] = useState<UserAnalysisTask | null>(null);
  const [aiAccountId, setAiAccountId] = useState("");
  const [aiConversationId, setAiConversationId] = useState("");
  const [aiConversationSearch, setAiConversationSearch] = useState("");
  const [aiConversations, setAiConversations] = useState<LocalConversationSummary[]>([]);
  const [aiConversationsLoading, setAiConversationsLoading] = useState(false);
  const [mcpWorkspace, setMcpWorkspace] = useState<McpAnalysisWorkspace | null>(null);
  const [mcpWorkspaceLoading, setMcpWorkspaceLoading] = useState(false);
  const [mcpWorkspaceUpdatedAt, setMcpWorkspaceUpdatedAt] = useState<Date | null>(null);
  const [dailyReportEntries, setDailyReportEntries] = useState<DailyReportEntry[]>([]);
  const [dailyReport, setDailyReport] = useState<DailyAnalysisReport | null>(null);
  const [dailyReportLoading, setDailyReportLoading] = useState(false);
  const [dailyReportUpdatedAt, setDailyReportUpdatedAt] = useState<Date | null>(null);
  const [dailyReportEditing, setDailyReportEditing] = useState(false);
  const [dailyReportDraft, setDailyReportDraft] = useState("");
  const [dailyReportSaving, setDailyReportSaving] = useState(false);
  const [aiError, setAiError] = useState<string | null>(null);
  const [aiNotice, setAiNotice] = useState<string | null>(null);
  const [aiCopied, setAiCopied] = useState<string | null>(null);
  const pendingAiConversationRef = useRef<{ accountId: string; conversationId: string } | null>(null);
  const [customerTasks, setCustomerTasks] = useState<CustomerTask[]>([]);
  const [engagementTaskItems, setEngagementTaskItems] = useState<EngagementTaskItem[]>([]);
  const [taskAccountId, setTaskAccountId] = useState("");
  const [taskViewFilter, setTaskViewFilter] = useState<"all" | "needs_action" | "queued" | "active" | "completed" | "ended">("all");
  const [taskSearch, setTaskSearch] = useState("");
  const [tasksLoading, setTasksLoading] = useState(false);
  const [tasksError, setTasksError] = useState<string | null>(null);
  const [taskUpdatingId, setTaskUpdatingId] = useState<string | null>(null);
  const [trackingTargets, setTrackingTargets] = useState<TrackingTarget[]>([]);
  const [trackingRecords, setTrackingRecords] = useState<TrackingRecord[]>([]);
  const [trackingSelection, setTrackingSelection] = useState<Set<string>>(new Set());
  const [trackingKind, setTrackingKind] = useState<"all" | "direct" | "group">("all");
  const [trackingTargetKind, setTrackingTargetKind] = useState<"direct" | "group">("direct");
  const [trackingTargetSearch, setTrackingTargetSearch] = useState("");
  const [trackingOnlySelected, setTrackingOnlySelected] = useState(false);
  const [trackingAccountId, setTrackingAccountId] = useState("");
  const [trackingSetupOpen, setTrackingSetupOpen] = useState(false);
  const [trackingLoading, setTrackingLoading] = useState(false);
  const [trackingRecordsLoading, setTrackingRecordsLoading] = useState(false);
  const [trackingSaving, setTrackingSaving] = useState(false);
  const [trackingError, setTrackingError] = useState<string | null>(null);
  const [conversationKindFilter, setConversationKindFilter] = useState<"direct" | "group">("direct");
  const [selectedCustomerProfile, setSelectedCustomerProfile] = useState<McpAnalysisWorkspace | null>(null);
  const [selectedCustomerProfileLoading, setSelectedCustomerProfileLoading] = useState(false);
  const autoTrackingPromptedRef = useRef<Set<string>>(new Set());

  const [reportNotificationSettings, setReportNotificationSettings] = useState<ReportNotificationSettings | null>(null);
  const [reportNotificationSaving, setReportNotificationSaving] = useState(false);
  const [reportNotificationNotice, setReportNotificationNotice] = useState<string | null>(null);
  const [reportNotificationError, setReportNotificationError] = useState<string | null>(null);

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

  const loadAiSettings = async () => {
    setAiSettingsLoading(true);
    try {
      const payload = await invoke<AiSettingsPayload>("get_analysis_task_settings");
      setAiSettings(payload);
      setAiSettingsError(null);
    } catch (reason) {
      setAiSettingsError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setAiSettingsLoading(false);
    }
  };

  const loadMcpWorkspace = async (conversationId: string) => {
    if (!conversationId) {
      setMcpWorkspace(null);
      return;
    }
    setMcpWorkspaceLoading(true);
    try {
      setMcpWorkspace(await invoke<McpAnalysisWorkspace>("get_customer_analysis_workspace", { conversationId }));
      setMcpWorkspaceUpdatedAt(new Date());
      setAiError(null);
      void refreshWorkspaceOverview();
    } catch (reason) {
      setMcpWorkspace(null);
      setAiError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setMcpWorkspaceLoading(false);
    }
  };

  const loadAiConversations = async (accountId: string, preferredConversationId?: string) => {
    if (!accountId) {
      setAiAccountId("");
      setAiConversationId("");
      setAiConversations([]);
      setMcpWorkspace(null);
      return;
    }
    setAiAccountId(accountId);
    setAiConversationsLoading(true);
    setAiConversationId("");
    setMcpWorkspace(null);
    setAiNotice(null);
    setAiError(null);
    try {
      const [rows, targets] = await Promise.all([
        invoke<LocalConversationSummary[]>("list_local_conversations", { accountId, limit: 300 }),
        invoke<TrackingTarget[]>("list_tracking_targets", { accountId }),
      ]);
      const trackedIds = new Set(targets.filter((item) => item.tracked).map((item) => item.conversationId));
      const eligibleRows = rows.filter((item) => trackedIds.has(item.id) && (
        item.conversationType === "group" || (item.conversationType === "direct" && Boolean(item.contactId))
      ));
      setAiConversations(eligibleRows);
      const targetId =
        (preferredConversationId && eligibleRows.find((item) => item.id === preferredConversationId)?.id) ||
        eligibleRows[0]?.id ||
        "";
      setAiConversationId(targetId);
      if (targetId) await loadMcpWorkspace(targetId);
    } catch (reason) {
      setAiConversations([]);
      setAiError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setAiConversationsLoading(false);
    }
  };

  const selectAiConversation = (conversationId: string) => {
    setAiConversationId(conversationId);
    setMcpWorkspace(null);
    setAiNotice(null);
    setAiError(null);
    if (conversationId) void loadMcpWorkspace(conversationId);
  };

  const loadDailyReport = async (accountId = aiAccountId) => {
    if (!accountId) {
      setDailyReportEntries([]);
      setDailyReport(null);
      return;
    }
    setAiAccountId(accountId);
    setDailyReportLoading(true);
    setAiError(null);
    try {
      const records = await invoke<TrackingRecord[]>("list_tracking_records", { accountId });
      const entries = await Promise.all(records.map(async (record) => ({
        record,
        workspace: await invoke<McpAnalysisWorkspace>("get_customer_analysis_workspace", { conversationId: record.conversationId }),
      })));
      const supportedEntries = entries.filter((entry) => entry.workspace.supported);
      setDailyReportEntries(supportedEntries);
      const currentEntries = supportedEntries.filter(({ workspace }) =>
        workspace.analysisRuns.some((run) => isTodayValue(run.startedAt))
        || workspace.summaries.some((summary) => isTodayValue(summary.createdAt))
        || workspace.insightCandidates.some((candidate) => isTodayValue(candidate.createdAt))
        || workspace.groupInsights.some((candidate) => isTodayValue(candidate.createdAt))
        || workspace.strategies.some((strategy) => isTodayValue(strategy.createdAt))
      );
      const reportDate = dayKey(new Date());
      const customerInsightIds = currentEntries.flatMap(({ workspace }) =>
        workspace.insightCandidates.filter((item) => isTodayValue(item.createdAt)).map((item) => item.id)
      );
      const groupInsightIds = currentEntries.flatMap(({ workspace }) =>
        workspace.groupInsights.filter((item) => isTodayValue(item.createdAt)).map((item) => item.id)
      );
      const strategyIds = Array.from(new Set(currentEntries.flatMap(({ workspace }) =>
        workspace.strategies.filter((item) => isTodayValue(item.createdAt)).map((item) => item.id)
      )));
      const report = await invoke<DailyAnalysisReport | null>("get_or_create_daily_report", {
        accountId,
        reportDate,
        title: `${reportDate} 客户跟进报告`,
        contentMarkdown: currentEntries.length ? buildDailyReportMarkdown(currentEntries, reportDate) : null,
        customerInsightIds,
        groupInsightIds,
        engagementPlanIds: strategyIds,
      });
      setDailyReport(report);
      setDailyReportDraft(report?.contentMarkdown || "");
      setDailyReportEditing(false);
      setDailyReportUpdatedAt(new Date());
    } catch (reason) {
      setDailyReportEntries([]);
      setDailyReport(null);
      setAiError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setDailyReportLoading(false);
    }
  };

  const saveDailyReport = async () => {
    if (!dailyReport || dailyReport.status !== "draft") return;
    setDailyReportSaving(true);
    setAiError(null);
    try {
      const saved = await invoke<DailyAnalysisReport>("save_daily_report_draft", {
        reportId: dailyReport.id,
        contentMarkdown: dailyReportDraft,
      });
      setDailyReport(saved);
      setDailyReportDraft(saved.contentMarkdown);
      setDailyReportEditing(false);
      setAiNotice("报告草稿已保存。");
    } catch (reason) {
      setAiError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setDailyReportSaving(false);
    }
  };

  const publishDailyReport = async () => {
    if (!dailyReport || dailyReport.status !== "draft") return;
    if (dailyReportEditing && dailyReportDraft.trim() !== dailyReport.contentMarkdown.trim()) {
      setAiError("请先保存修改，再确认发布。");
      return;
    }
    if (!window.confirm("确认发布整份报告？报告内画像会统一生效，策略会统一进入任务执行。发布后正文不可修改。")) return;
    setDailyReportSaving(true);
    setAiError(null);
    try {
      const published = await invoke<DailyAnalysisReport>("publish_daily_report", { reportId: dailyReport.id });
      setDailyReport(published);
      setDailyReportDraft(published.contentMarkdown);
      setDailyReportEditing(false);
      const notification = published.notificationStatus === "sent"
        ? "，远程通知已发送"
        : published.notificationStatus === "failed"
          ? "，报告已发布但远程通知发送失败"
          : "";
      setAiNotice(`报告已发布；${published.queuedTasks || 0} 项策略任务已进入执行${notification}。`);
      await Promise.all([refreshWorkspaceOverview(), loadCustomerTasks()]);
    } catch (reason) {
      setAiError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setDailyReportSaving(false);
    }
  };

  const loadReportNotificationSettings = async (accountId: string) => {
    if (!accountId) {
      setReportNotificationSettings(null);
      return;
    }
    setReportNotificationError(null);
    try {
      setReportNotificationSettings(await invoke<ReportNotificationSettings>("get_report_notification_settings", { accountId }));
    } catch (reason) {
      setReportNotificationError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const saveReportNotificationSettings = async () => {
    if (!reportNotificationSettings) return;
    setReportNotificationSaving(true);
    setReportNotificationError(null);
    setReportNotificationNotice(null);
    try {
      const saved = await invoke<ReportNotificationSettings>("save_report_notification_settings", {
        accountId: reportNotificationSettings.accountId,
        enabled: reportNotificationSettings.enabled,
        channel: reportNotificationSettings.channel,
        webhookUrl: reportNotificationSettings.webhookUrl,
        includeContent: reportNotificationSettings.includeContent,
      });
      setReportNotificationSettings(saved);
      setReportNotificationNotice("通知设置已保存。");
    } catch (reason) {
      setReportNotificationError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setReportNotificationSaving(false);
    }
  };

  const openAiForConversation = (accountId: string, conversationId: string) => {
    pendingAiConversationRef.current = { accountId, conversationId };
    setActiveView("ai");
  };

  const saveAiSettings = async (next: AiSettingsPayload, notice = "分析任务设置已保存。") => {
    setAiSettingsSaving(true);
    setAiSkillError(null);
    setAiSkillNotice(null);
    try {
      const payload = await invoke<AiSettingsPayload>("save_analysis_task_settings", {
        settings: {
          tasks: next.tasks,
          enabledTaskIds: next.enabledTaskIds,
          analysisWindow: next.analysisWindow,
          preferredRunTime: next.preferredRunTime,
          enabledRuleIds: next.enabledRuleIds,
          customRules: next.customRules,
        },
      });
      setAiSettings(payload);
      setAiSettingsError(null);
      setAiSkillNotice(notice);
      return true;
    } catch (reason) {
      setAiSkillError(reason instanceof Error ? reason.message : String(reason));
      return false;
    } finally {
      setAiSettingsSaving(false);
    }
  };

  const toggleAiSkill = async (skillId: string) => {
    if (!aiSettings) return;
    const previous = aiSettings;
    const enabled = new Set(previous.enabledRuleIds);
    if (enabled.has(skillId)) enabled.delete(skillId);
    else enabled.add(skillId);
    const nextEnabled = previous.writingRules.map((rule) => rule.id).filter((id) => enabled.has(id));
    const next = { ...previous, enabledRuleIds: nextEnabled };
    setAiSettings(next);
    const saved = await saveAiSettings(next, "话术规则已保存。");
    if (!saved) setAiSettings(previous);
  };

  const toggleAnalysisTask = async (taskId: string) => {
    if (!aiSettings) return;
    const previous = aiSettings;
    const tasks = previous.tasks.map((task) => task.id === taskId ? { ...task, enabled: !task.enabled } : task);
    const next = { ...previous, tasks, enabledTaskIds: tasks.filter((task) => task.enabled).map((task) => task.id) };
    setAiSettings(next);
    const saved = await saveAiSettings(next);
    if (!saved) setAiSettings(previous);
  };

  const createAnalysisTask = () => {
    setAnalysisTaskEditor({
      id: `task-${Date.now().toString(36)}`,
      name: "",
      instruction: "",
      enabled: true,
      targetKind: "direct",
      analysisWindow: "since_last_run",
      outputs: ["customer_profile"],
      scheduleMode: "daily",
      preferredLocalTime: "09:00",
    });
  };

  const saveAnalysisTaskEditor = async () => {
    if (!aiSettings || !analysisTaskEditor) return;
    const previous = aiSettings;
    const exists = previous.tasks.some((task) => task.id === analysisTaskEditor.id);
    const tasks = exists
      ? previous.tasks.map((task) => task.id === analysisTaskEditor.id ? analysisTaskEditor : task)
      : [...previous.tasks, analysisTaskEditor];
    const next = { ...previous, tasks, enabledTaskIds: tasks.filter((task) => task.enabled).map((task) => task.id) };
    setAiSettings(next);
    const saved = await saveAiSettings(next, exists ? "分析任务已更新。" : "分析任务已创建。");
    if (saved) setAnalysisTaskEditor(null); else setAiSettings(previous);
  };

  const removeAnalysisTask = async (taskId: string) => {
    if (!aiSettings) return;
    const previous = aiSettings;
    const tasks = previous.tasks.filter((task) => task.id !== taskId);
    const next = { ...previous, tasks, enabledTaskIds: tasks.filter((task) => task.enabled).map((task) => task.id) };
    setAiSettings(next);
    const saved = await saveAiSettings(next, "分析任务已删除。");
    if (!saved) setAiSettings(previous);
  };

  const updateAnalysisSchedule = async (values: Partial<Pick<AiSettingsPayload, "analysisWindow" | "preferredRunTime">>) => {
    if (!aiSettings) return;
    const previous = aiSettings;
    const next = { ...previous, ...values };
    setAiSettings(next);
    const saved = await saveAiSettings(next);
    if (!saved) setAiSettings(previous);
  };

  const handleAiSkillFile = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file || !aiSettings) return;
    if (file.size > 256 * 1024) {
      setAiSkillError("规则文件超过 256 KB 限制");
      return;
    }
    try {
      const content = await file.text();
      const skill = parseWritingRuleMarkdown(content, file.name);
      if (!skill.name || !skill.prompt) {
        setAiSkillError("规则文件内容为空，无法导入");
        return;
      }
      if (aiSettings.customRules.length >= 20) {
        setAiSkillError("自定义话术规则已达上限（20 条）");
        return;
      }
      const previous = aiSettings;
      const nextCustom = [...previous.customRules, skill];
      const nextEnabled = [...previous.enabledRuleIds, skill.id];
      const next = { ...previous, customRules: nextCustom, enabledRuleIds: nextEnabled, writingRules: [...previous.writingRules, {
        id: skill.id, name: skill.name, description: skill.description,
        builtin: false, source: "本地导入", prompt: skill.prompt,
      }] };
      setAiSettings(next);
      const saved = await saveAiSettings(next, "自定义话术规则已导入。");
      if (!saved) setAiSettings(previous);
    } catch (reason) {
      setAiSkillError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const removeCustomAiSkill = async (skillId: string) => {
    if (!aiSettings) return;
    const previous = aiSettings;
    const nextCustom = previous.customRules.filter((rule) => rule.id !== skillId);
    const nextEnabled = previous.enabledRuleIds.filter((id) => id !== skillId);
    const next = {
      ...previous,
      customRules: nextCustom,
      enabledRuleIds: nextEnabled,
      writingRules: previous.writingRules.filter((rule) => rule.id !== skillId),
    };
    setAiSettings(next);
    const saved = await saveAiSettings(next, "自定义话术规则已移除。");
    if (!saved) setAiSettings(previous);
  };

  const copyAiText = async (text: string, key: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setAiCopied(key);
      window.setTimeout(() => setAiCopied((current) => (current === key ? null : current)), 2000);
    } catch {
      setAiError("复制失败，请手动选择文本复制。");
    }
  };

  const analysisTaskText = (kind: "profile" | "strategy" | "group_track" | "group_reply") => {
    const conversation = aiConversations.find((item) => item.id === aiConversationId);
    const contactId = mcpWorkspace?.contact?.id || conversation?.contactId || "";
    if (!conversation || !mcpWorkspace?.supported || !aiSettings) return "";
    const requiredOutput = kind === "profile" ? "customer_profile" : kind === "strategy" ? "engagement_plan" : "group_insight";
    const task = aiSettings.tasks.find((item) => item.enabled && item.targetKind === conversation.conversationType && item.outputs.includes(requiredOutput));
    if (!task || (conversation.conversationType === "direct" && !contactId)) return "";
    const scopeType = conversation.conversationType === "group" ? "conversation" : "contact";
    const scopeId = conversation.conversationType === "group" ? conversation.id : contactId;
    return `你已连接 wxflow MCP。请执行一项已配置的分析任务。\n\n账号：${mcpWorkspace.accountId}\n任务：${task.name}（taskId: ${task.id}）\n对象：${mcpWorkspace.contactName}\ncontactId: ${contactId || "不适用"}\nconversationId: ${conversation.id}\n\n先调用 get_analysis_work_plan，确认该任务仍启用且当前对象仍在 targets 中。然后调用 start_customer_analysis_run，scope_type=${scopeType}、scope_id=${scopeId}、analysis_type=${task.id}。只创建 allowedOutputs 中的结果；所有结论和任务必须引用本次会话的 messageId，并携带 analysis_run_id。完成后调用 finish_customer_analysis_run。不要审核自己的结果、操作微信或直接发送消息。`;
  };

  const copyAnalysisTask = async (kind: "profile" | "strategy" | "group_track" | "group_reply") => {
    const text = analysisTaskText(kind);
    if (!text) {
      setAiError("请选择一个可分析的单聊客户或群聊。");
      return;
    }
    await copyAiText(text, kind);
    const notice = kind === "profile"
      ? "客户画像任务已复制，请粘贴给已连接 wxflow MCP 的外部 AI。"
      : kind === "strategy"
        ? "互动策略任务已复制；外部 AI 只能创建待审核草稿和任务。"
        : kind === "group_track"
          ? "群聊跟踪任务已复制；结果只会进入待审核群聊洞察。"
          : "群内回复建议任务已复制；草稿不会自动发送。";
    setAiNotice(notice);
  };

  const dailyAnalysisTaskText = () => {
    if (!aiSettings || !aiAccountId || aiSettings.enabledTaskIds.length === 0) return "";
    const account = accounts.find((item) => item.id === aiAccountId);
    const taskNames = aiSettings.tasks
      .filter((task) => task.enabled)
      .map((task) => task.name)
      .join("、");
    return `你已连接 wxflow MCP。请执行今天的跟踪分析并写回 wxflow。\n\naccountId: ${aiAccountId}\n微信账号: ${friendlyAccountName(account?.displayName, account?.sourceAccountId)}\n报告日期: ${dayKey(new Date())}\n启用任务: ${taskNames}\n\n先调用 get_analysis_work_plan，并严格按返回的 jobs、targets、allowedOutputs 和 executionContract 执行。每个任务和对象先调用 start_customer_analysis_run，analysis_type 使用任务 id；所有写入携带 analysis_run_id 和消息证据。处理完全部工作项后调用 save_daily_analysis_report 保存一份完整日报草稿。不要发布报告、审核自己的结果、操作微信界面或直接发送消息。`;
  };

  const copyDailyAnalysisTask = async () => {
    const text = dailyAnalysisTaskText();
    if (!text) {
      setAiError("请先选择微信账号，并在设置中启用至少一项分析任务。");
      return;
    }
    await copyAiText(text, "daily-analysis");
    setAiNotice("今日分析任务已复制。交给已连接 wxflow MCP 的外部 AI 执行即可。");
  };

  const loadCustomerTasks = async (accountId = taskAccountId, status = "") => {
    setTasksLoading(true);
    try {
      const [tasks, executionItems] = await Promise.all([
        invoke<CustomerTask[]>("list_customer_tasks", {
          accountId: accountId || null,
          status: status || null,
          limit: 500,
        }),
        invoke<EngagementTaskItem[]>("list_engagement_task_items", {
          accountId: accountId || null,
          limit: 1000,
        }),
      ]);
      setCustomerTasks(tasks);
      setEngagementTaskItems(executionItems);
      setTasksError(null);
    } catch (reason) {
      setTasksError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setTasksLoading(false);
    }
  };

  const loadTrackingRecords = async (accountId?: string) => {
    setTrackingRecordsLoading(true);
    try {
      const records = await invoke<TrackingRecord[]>("list_tracking_records", { accountId: accountId || null });
      setTrackingRecords(records);
      setTrackingError(null);
      return records;
    } catch (reason) {
      setTrackingError(reason instanceof Error ? reason.message : String(reason));
      return [];
    } finally {
      setTrackingRecordsLoading(false);
    }
  };

  const openTrackingSetup = async (accountId: string) => {
    if (!accountId) return;
    setTrackingAccountId(accountId);
    setTrackingLoading(true);
    setTrackingError(null);
    try {
      const targets = await invoke<TrackingTarget[]>("list_tracking_targets", { accountId });
      setTrackingTargets(targets);
      setTrackingSelection(new Set(targets.filter((item) => item.tracked).map((item) => item.conversationId)));
      setTrackingTargetKind(targets.some((item) => item.conversationType === "direct") ? "direct" : "group");
      setTrackingTargetSearch("");
      setTrackingOnlySelected(false);
      setTrackingSetupOpen(true);
    } catch (reason) {
      setTrackingError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setTrackingLoading(false);
    }
  };

  const toggleTrackingTarget = (conversationId: string) => {
    setTrackingSelection((current) => {
      const next = new Set(current);
      if (next.has(conversationId)) next.delete(conversationId); else next.add(conversationId);
      return next;
    });
  };

  const saveTrackingSelection = async () => {
    const accountId = trackingAccountId || overview?.activeAccountId || accounts.find((account) => !account.archivedAt)?.id || "";
    if (!accountId) { setTrackingError("当前没有可设置的微信账号"); return; }
    setTrackingSaving(true);
    setTrackingError(null);
    try {
      await invoke("save_tracking_selection", { accountId, conversationIds: Array.from(trackingSelection) });
      const records = await loadTrackingRecords(accountId);
      setTrackingSetupOpen(false);
      setAiNotice(`已选择 ${records.length} 个跟踪对象。外部 AI 通过 MCP 分析后，报告会先进入人工审核。`);
    } catch (reason) {
      setTrackingError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setTrackingSaving(false);
    }
  };

  const updateCustomerTask = async (taskId: string, status: string) => {
    setTaskUpdatingId(taskId);
    try {
      await invoke("update_customer_task", { taskId, status, dueAt: null });
      await loadCustomerTasks();
      if (aiConversationId) void loadMcpWorkspace(aiConversationId);
      setTasksError(null);
    } catch (reason) {
      setTasksError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setTaskUpdatingId(null);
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
  const [contactProfilesRevision, setContactProfilesRevision] = useState(0);



  useEffect(() => {
    void loadAiSettings();
    void invoke<string>("get_host_platform")
      .then(setHostPlatform)
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : String(reason)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    try {
      window.localStorage.setItem(SIDEBAR_COLLAPSED_STORAGE_KEY, sidebarCollapsed ? "1" : "0");
    } catch {
      // 本地存储不可用时仅本次会话生效
    }
  }, [sidebarCollapsed]);

  useEffect(() => {
    void invoke<AccountSummary[]>("list_accounts")
      .then((nextAccounts) => {
        setAccounts(nextAccounts);
        void refreshWorkspaceOverview();
      })
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : String(reason)));
    Promise.all([
      invoke<ServiceStatus>("get_service_status").catch((reason: unknown) => {
        setError(reason instanceof Error ? reason.message : String(reason));
        return null;
      }),
      invoke<McpConnectionInfo>("get_mcp_connection_info").catch((reason: unknown) => {
        setError(reason instanceof Error ? reason.message : String(reason));
        return null;
      }),
      invoke<AccountSummary[]>("list_accounts"),
      Promise.resolve<WeChatAccountDiscovery[]>([]),
      invoke<SavedWeChatDatabaseKeyResult[]>("load_saved_wechat_database_keys").catch((reason: unknown) => {
        setKeyCaptureError(reason instanceof Error ? reason.message : String(reason));
        return [];
      }),
    ])
      .then(([nextStatus, nextConnection, nextAccounts, discoveredAccounts, savedKeys]) => {
        if (nextStatus) setStatus(nextStatus);
        if (nextConnection) setConnection(nextConnection);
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
          void (async () => {
            let refreshed = false;
            for (const account of discoveredAccounts) {
              const saved = savedKeys.find((item) => item.verifiedAccountId === account.accountId);
              const contactDatabases = account.databases.filter((database) => database.category === "contact");
              if (!saved || contactDatabases.length === 0) continue;
              try {
                const needsSync = await invoke<boolean>("native_wechat_contact_profiles_need_sync", { sourceAccountId: account.accountId });
                if (!needsSync) continue;
                setNativeContactImporting(account.accountPath);
                const report = await invoke<NativeContactImportReport>("import_native_wechat_contacts", {
                  accountRoot: account.accountPath,
                  sourceAccountId: account.accountId,
                  displayName: account.accountId,
                  contactDatabases: contactDatabases.map((database) => ({
                    relativePath: database.relativePath,
                    keyCandidate: database.format === "encrypted_or_unknown" ? saved.keyCandidate : null,
                  })),
                });
                setNativeContactImportReports((current) => ({ ...current, [account.accountPath]: report }));
                refreshed = true;
              } catch (reason) {
                setNativeContactImportErrors((current) => ({
                  ...current,
                  [account.accountPath]: reason instanceof Error ? reason.message : String(reason),
                }));
              } finally {
                setNativeContactImporting(null);
              }
            }
            if (refreshed) {
              setAccounts(await invoke<AccountSummary[]>("list_accounts"));
              await refreshWorkspaceOverview();
              setContactProfilesRevision((revision) => revision + 1);
            }
          })();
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
    if (contactProfilesRevision === 0) return;
    if (selectedLocalAccountId) {
      void loadLocalConversations(selectedLocalAccountId, selectedLocalConversationId || undefined, conversationKindFilter);
    }
    if (aiAccountId) {
      void loadDailyReport(aiAccountId);
    }
    void loadTrackingRecords(taskAccountId || undefined);
    // 资料补全完成时刷新当前可见数据，避免用户手动重进页面。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [contactProfilesRevision]);

  useEffect(() => {
    if (onboardingStep !== null) return;
    let active = true;
    const refresh = async () => {
      try {
        const [notifications, plans, readiness, deliveryHolds, executionItems] = await Promise.all([
          invoke<EngagementNotification[]>("list_engagement_notifications", { limit: 100 }),
          invoke<PendingEngagementPlan[]>("list_pending_engagement_plans", { limit: 100 }),
          invoke<EngagementDeliveryReadiness>("get_engagement_delivery_readiness"),
          invoke<PendingDeliveryHold[]>("list_pending_delivery_holds", { limit: 100 }),
          invoke<EngagementTaskItem[]>("list_engagement_task_items", { accountId: null, limit: 1000 }),
        ]);
        if (!active) return;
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
        setPendingDeliveryHolds(deliveryHolds);
        setEngagementTaskItems(executionItems);
        setEngagementError(null);

        // 微信进程与 UI Automation 只在用户打开策略诊断页时检查，
        // 不在后台轮询尚未登录的微信。
        if (activeView === "engagement") {
          setWechatAutomationReadiness(await invoke<WeChatAutomationReadiness>("get_wechat_automation_readiness"));
        }
      } catch (reason) {
        if (active) setEngagementError(reason instanceof Error ? reason.message : String(reason));
      }
    };
    void refresh();
    return () => { active = false; };
  }, [activeView, onboardingStep]);

  const openEngagementPreview = async (planId: string, offset = 0, recipientQuery = engagementRecipientQuery) => {
    setEngagementBusy(true); setEngagementError(null);
    try {
      setEngagementPreview(await invoke<EngagementPlanPreview>("get_engagement_plan_preview", {
        planId, offset, limit: 20, recipientQuery: recipientQuery.trim() || null,
      }));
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

  const runSendPreflight = async () => {
    setEngagementBusy(true); setEngagementError(null);
    try {
      const result = await invoke<SendPreflightResult>("preflight_wechat_send");
      setSendPreflight(result);
      setEngagementReadiness(result.delivery);
      setOcrInspection(await invoke<OcrInspection>("inspect_ocr_execution"));
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const loadSilenceCandidates = async (minDays = silenceMinDays) => {
    setEngagementBusy(true); setEngagementError(null);
    try {
      setSilenceCandidates(await invoke<SilenceCandidate[]>("list_silence_candidates", {
        accountId: null, minSilentDays: minDays, intentOnly: false, limit: 200,
      }));
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const toggleEngagementIntent = async (candidate: SilenceCandidate) => {
    setEngagementBusy(true); setEngagementError(null);
    try {
      await invoke("set_customer_engagement_intent", {
        contactId: candidate.contactId, enabled: !candidate.intentEnabled, note: candidate.intentNote,
      });
      await loadSilenceCandidates();
    } catch (reason) { setEngagementError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setEngagementBusy(false); }
  };

  const sendGreeting = async (candidate: SilenceCandidate, dryRun: boolean) => {
    if (!candidate.conversationId) {
      setEngagementError("该客户没有单聊会话，无法定位"); return;
    }
    setEngagementBusy(true); setEngagementError(null); setGreetingOutcome(null);
    try {
      const text = window.prompt(
        dryRun ? "预演：确认要填入的打招呼话术（不会发送）" : "确认要发送的打招呼话术（将真实发送一次）",
        `您好，${candidate.remark || candidate.displayName}，最近还好吗？`,
      );
      if (!text || !text.trim()) { setEngagementBusy(false); return; }
      if (!dryRun && !window.confirm(`即将向「${candidate.displayName}」真实发送一次消息，确定继续？`)) {
        setEngagementBusy(false); return;
      }
      setGreetingOutcome(await invoke<GreetingOutcome>("greet_contact", {
        contactId: candidate.contactId,
        accountId: candidate.accountId,
        wechatId: candidate.sourceContactId,
        expectedName: candidate.remark || candidate.displayName,
        messageText: text.trim(),
        dryRun,
      }));
      await loadSilenceCandidates();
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
      setEngagementTaskItems(await invoke<EngagementTaskItem[]>("list_engagement_task_items", { accountId: null, limit: 1000 }));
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
      setEngagementTaskItems(await invoke<EngagementTaskItem[]>("list_engagement_task_items", { accountId: null, limit: 1000 }));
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
      const discovered = await invoke<WeChatAccountDiscovery[]>("discover_wechat_accounts");
      setNativeAccounts(discovered);
      const savedKeys = await invoke<SavedWeChatDatabaseKeyResult[]>("load_saved_wechat_database_keys");
      setSavedDatabaseKeyCount(savedKeys.length);
      if (savedKeys.length > 0) {
        setDatabaseKeyCandidates((current) => {
          const next = { ...current };
          for (const saved of savedKeys) {
            for (const account of discovered) {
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
    } catch (reason) {
      setDiscoveryError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setDiscovering(false);
    }
  };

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
    if (hostPlatform !== "macos-arm64") {
      setKeyCaptureError("当前平台不使用微信副本。Windows 只扫描当前官方微信；数据库密钥需由 Windows 当前进程捕获后端读取。");
      return;
    }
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
    if (hostPlatform !== "macos-arm64" && hostPlatform !== "windows-x64") {
      setKeyCaptureError("当前平台不支持此密钥捕获方式。");
      return;
    }
    setCapturingKey(true);
    setKeyCaptureError(null);
    setKeyCaptureResult(null);
    try {
      const result = await invoke<WeChatKeyCaptureResult>("capture_wechat_database_key", {
        pid: keyReadiness?.processes[0]?.pid ?? null,
        timeoutSeconds: hostPlatform === "windows-x64" ? 120 : 180,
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
      if (account.databases.some((database) => database.category === "contact")) {
        await importNativeWechatContacts(account);
      }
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
      setContactProfilesRevision((revision) => revision + 1);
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
      setSelectedCustomerProfile(null);
      return;
    }
    setTimelineLoading(true);
    setTimelineError(null);
    setSelectedLocalConversationId(conversationId);
    setLocalTimeline([]);
    setSelectedCustomerProfile(null);
    setSelectedCustomerProfileLoading(true);
    try {
      const [rows, workspace] = await Promise.all([
        invoke<LocalTimelineMessage[]>("read_local_conversation_timeline", { conversationId, limit: 200 }),
        invoke<McpAnalysisWorkspace>("get_customer_analysis_workspace", { conversationId }).catch(() => null),
      ]);
      setLocalTimeline(rows);
      setSelectedCustomerProfile(workspace?.supported && workspace.conversationType === "direct" ? workspace : null);
    } catch (reason) {
      setTimelineError(reason instanceof Error ? reason.message : String(reason));
      setLocalTimeline([]);
    } finally {
      setTimelineLoading(false);
      setSelectedCustomerProfileLoading(false);
    }
  };

  const loadLocalConversations = async (accountId: string, preferredConversationId?: string, requestedKind?: "direct" | "group") => {
    if (!accountId) {
      setLocalConversations([]);
      setSelectedLocalAccountId("");
      setSelectedLocalConversationId("");
      setLocalTimeline([]);
      setSelectedCustomerProfile(null);
      return;
    }
    setConversationsLoading(true);
    setTimelineError(null);
    setSelectedLocalAccountId(accountId);
    setSelectedLocalConversationId("");
    setLocalTimeline([]);
    setSelectedCustomerProfile(null);
    setConversationSearch("");
    try {
      const rows = await invoke<LocalConversationSummary[]>("list_local_conversations", {
        accountId,
        limit: 300,
      });
      setLocalConversations(rows);
      const preferred = preferredConversationId ? rows.find((item) => item.id === preferredConversationId) : undefined;
      const nextKind = requestedKind || (preferred?.conversationType === "group"
        ? "group"
        : preferred?.conversationType === "direct"
          ? "direct"
          : rows.some((item) => item.conversationType === conversationKindFilter)
            ? conversationKindFilter
            : rows.some((item) => item.conversationType === "direct")
              ? "direct"
              : "group");
      setConversationKindFilter(nextKind);
      const targetId = preferred?.id || rows.find((item) => item.conversationType === nextKind)?.id || "";
      if (targetId) await loadLocalTimeline(targetId);
    } catch (reason) {
      setLocalConversations([]);
      setTimelineError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setConversationsLoading(false);
    }
  };

  const openConversation = (accountId: string, conversationId: string, conversationType: "direct" | "group" = "direct") => {
    const targetView: ViewId = conversationType === "group" ? "groups" : "customers";
    if (activeView === targetView) {
      void loadLocalConversations(accountId, conversationId, conversationType);
      return;
    }
    pendingConversationRef.current = { accountId, conversationId, conversationType };
    setActiveView(targetView);
  };

  const openTrackingAnalysis = (record: TrackingRecord) => {
    pendingAiConversationRef.current = { accountId: record.accountId, conversationId: record.conversationId };
    setActiveView("ai");
  };

  useEffect(() => {
    if (activeView === "overview" || activeView === "ai" || activeView === "customers" || activeView === "groups" || activeView === "engagement" || activeView === "tasks") {
      void refreshWorkspaceOverview();
    }
    if (activeView === "ai") {
      const pending = pendingAiConversationRef.current;
      pendingAiConversationRef.current = null;
      const targetAccountId =
        pending?.accountId ||
        (aiAccountId && accounts.some((account) => account.id === aiAccountId) ? aiAccountId : "") ||
        accounts.find((account) => !account.archivedAt)?.id ||
        accounts[0]?.id ||
        "";
      if (targetAccountId) void loadDailyReport(targetAccountId);
    }
    if ((activeView === "customers" || activeView === "groups") && accounts.length > 0) {
      const requestedKind = activeView === "groups" ? "group" : "direct";
      setConversationKindFilter(requestedKind);
      const pending = pendingConversationRef.current;
      pendingConversationRef.current = null;
      if (pending) {
        void loadLocalConversations(pending.accountId, pending.conversationId, pending.conversationType);
        return;
      }
      const targetAccount =
        accounts.find((account) => account.id === selectedLocalAccountId && !account.archivedAt) ||
        accounts.find((account) => !account.archivedAt) ||
        accounts[0];
      if (targetAccount) {
        const selected = localConversations.find((item) => item.id === selectedLocalConversationId && item.conversationType === requestedKind)?.id;
        void loadLocalConversations(targetAccount.id, selected, requestedKind);
      }
    }
    if (activeView === "tasks") {
      void loadTrackingRecords(taskAccountId || undefined);
      void loadCustomerTasks();
    }
    // 仅在切换视图时刷新会话，避免覆盖当前筛选
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeView]);

  useEffect(() => {
    if (onboardingStep !== null || activeView !== "overview" || accounts.length === 0) return;
    const accountId = overview?.activeAccountId || accounts.find((account) => !account.archivedAt)?.id || accounts[0]?.id || "";
    if (!accountId) return;
    void loadTrackingRecords(accountId).then((records) => {
      if (records.length > 0 || autoTrackingPromptedRef.current.has(accountId)) return;
      autoTrackingPromptedRef.current.add(accountId);
      void openTrackingSetup(accountId);
    });
    // 账号或首页范围变化时刷新；弹窗在单次运行中每个账号只自动出现一次
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeView, accounts, onboardingStep, overview?.activeAccountId]);

  useEffect(() => {
    window.scrollTo({ top: 0 });
  }, [activeView]);

  useEffect(() => {
    if (activeView !== "engine" || settingsSection !== "notifications") return;
    const accountId = reportNotificationSettings?.accountId
      || accounts.find((account) => !account.archivedAt)?.id
      || accounts[0]?.id
      || "";
    if (accountId) void loadReportNotificationSettings(accountId);
    // 加载通知页时按当前账号读取；表单编辑期间不自动覆盖。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeView, settingsSection]);

  useEffect(() => {
    if (activeView !== "engine" || settingsSection !== "ai") return;
    const accountId = overview?.activeAccountId
      || accounts.find((account) => !account.archivedAt)?.id
      || accounts[0]?.id
      || "";
    if (accountId) void loadTrackingRecords(accountId);
    // 进入 AI 任务设置时读取当前跟踪范围，不做微信目录扫描。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeView, settingsSection]);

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
  const selectedCustomerProfileItems = selectedCustomerProfile ? [
    ...selectedCustomerProfile.facts
      .filter((fact) => fact.lifecycleState === "current" && fact.reviewState !== "rejected")
      .map((fact) => ({ id: fact.id, label: insightTypeLabel(fact.key), value: fact.value, updatedAt: fact.updatedAt })),
    ...Array.from(new Map(
      selectedCustomerProfile.insightCandidates
        .filter((candidate) => candidate.reviewStatus === "accepted")
        .map((candidate) => [candidate.candidateType, { id: candidate.id, label: insightTypeLabel(candidate.candidateType), value: candidate.description, updatedAt: candidate.reviewedAt || candidate.createdAt }] as const)
    ).values()),
  ].slice(0, 12) : [];
  const selectedCustomerProfileUpdatedAt = selectedCustomerProfileItems
    .map((item) => parseDateValue(item.updatedAt)?.getTime() || 0)
    .sort((left, right) => right - left)[0] || 0;
  const normalizedConversationSearch = conversationSearch.trim().toLowerCase();
  const directConversationCount = localConversations.filter((conversation) => conversation.conversationType === "direct").length;
  const groupConversationCount = localConversations.filter((conversation) => conversation.conversationType === "group").length;
  const filteredConversations = localConversations.filter((conversation) => {
    if (conversation.conversationType !== conversationKindFilter) return false;
    if (!normalizedConversationSearch) return true;
    const haystack = `${conversationTitle(conversation)} ${conversation.wechatAlias || ""} ${cleanMessagePreview(conversation.lastMessagePreview, conversation.lastMessageType)}`.toLowerCase();
    return haystack.includes(normalizedConversationSearch);
  });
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
  const aiSelectedConversation = aiConversations.find((conversation) => conversation.id === aiConversationId) || null;
  const normalizedAiSearch = aiConversationSearch.trim().toLowerCase();
  const filteredAiConversations = normalizedAiSearch
    ? aiConversations.filter((conversation) => `${conversationTitle(conversation)} ${conversation.wechatAlias || ""}`.toLowerCase().includes(normalizedAiSearch))
    : aiConversations;
  const enabledWritingRules = aiSettings ? aiSettings.writingRules.filter((rule) => aiSettings.enabledRuleIds.includes(rule.id)) : [];
  const hasEnabledEngagementTask = aiSettings?.tasks.some((task) => task.enabled && task.outputs.includes("engagement_plan")) ?? false;
  const usesMacCloneKeyCapture = hostPlatform === "macos-arm64";
  const usesWindowsCurrentWechat = hostPlatform === "windows-x64";
  const pendingInsightCount = overview
    ? overview.pendingCustomerInsightCount + overview.pendingGroupInsightCount
    : mcpWorkspace
      ? [...mcpWorkspace.insightCandidates, ...mcpWorkspace.groupInsights].filter((item) => item.reviewStatus === "pending").length
      : 0;
  const openTaskCount = customerTasks.filter((task) => !["completed", "dismissed"].includes(task.status)).length;
  const engagementReviewCount = pendingEngagementPlans.filter((plan) => plan.status === "pending_approval").length;
  const engagementQueue = engagementReadiness?.queue;
  const engagementQueuedCount = engagementQueue?.queued ?? 0;
  const engagementSendingCount = engagementQueue?.sending ?? 0;
  const engagementCompletedCount = engagementQueue?.sent ?? 0;
  const engagementNeedsReviewCount = Math.max(engagementQueue?.outcomeUnknown ?? 0, pendingDeliveryHolds.length);
  const deliveryHoldByItemId = new Map(pendingDeliveryHolds.map((item) => [item.itemId, item]));
  const accountTaskPlans = pendingEngagementPlans.filter((plan) =>
    (!taskAccountId || plan.accountId === taskAccountId) && plan.status === "paused"
  );
  const accountExecutionItems = engagementTaskItems.filter((item) => !taskAccountId || item.accountId === taskAccountId);
  const accountCustomerTasks = customerTasks.filter((task) => !taskAccountId || task.accountId === taskAccountId);
  const allTaskRows: TaskDisplayRow[] = [
    ...accountTaskPlans.map((plan): TaskDisplayRow => ({
      kind: "plan", id: plan.planId, group: "needs_action", sortAt: plan.createdAt, data: plan,
    })),
    ...accountExecutionItems.map((item): TaskDisplayRow => ({
      kind: "execution",
      id: item.itemId,
      group: item.status === "failed" || item.status === "awaiting_approval"
        ? "needs_action"
        : item.status === "queued"
          ? "queued"
          : item.status === "sending"
            ? "active"
            : item.status === "sent"
              ? "completed"
              : "ended",
      sortAt: item.scheduledAt || item.updatedAt,
      data: item,
    })),
    ...accountCustomerTasks.map((task): TaskDisplayRow => ({
      kind: "followup",
      id: task.id,
      group: task.status === "suggested" || task.status === "snoozed"
        ? "needs_action"
        : task.status === "planned"
          ? "active"
          : task.status === "completed"
            ? "completed"
            : "ended",
      sortAt: task.dueAt || task.updatedAt || task.createdAt || "",
      data: task,
    })),
  ];
  const normalizedTaskSearch = taskSearch.trim().toLowerCase();
  const visibleTaskRows = allTaskRows
    .filter((row) => taskViewFilter === "all" || row.group === taskViewFilter)
    .filter((row) => {
      if (!normalizedTaskSearch) return true;
      const text = row.kind === "plan"
        ? `${row.data.title} ${row.data.objective} ${row.data.rationale}`
        : row.kind === "execution"
          ? `${row.data.contactName} ${row.data.planTitle} ${row.data.messageText}`
          : `${row.data.contactName || ""} ${row.data.title} ${row.data.suggestedAction}`;
      return text.toLowerCase().includes(normalizedTaskSearch);
    })
    .sort((left, right) => {
      const groupOrder = { needs_action: 0, queued: 1, active: 2, completed: 3, ended: 4 };
      const byGroup = groupOrder[left.group] - groupOrder[right.group];
      if (byGroup !== 0) return byGroup;
      return (parseDateValue(right.sortAt)?.getTime() || 0) - (parseDateValue(left.sortAt)?.getTime() || 0);
    });
  const taskCounts = allTaskRows.reduce((counts, row) => {
    counts[row.group] += 1;
    return counts;
  }, { needs_action: 0, queued: 0, active: 0, completed: 0, ended: 0 });
  const hasTaskActivity = allTaskRows.length > 0;
  const trackedCustomerCount = trackingRecords.filter((record) => record.conversationType === "direct").length;
  const trackedGroupCount = trackingRecords.filter((record) => record.conversationType === "group").length;
  const filteredTrackingRecords = trackingKind === "all"
    ? trackingRecords
    : trackingRecords.filter((record) => record.conversationType === trackingKind);
  const setupCustomerCount = trackingTargets.filter((target) => target.conversationType === "direct" && trackingSelection.has(target.conversationId)).length;
  const setupGroupCount = trackingTargets.filter((target) => target.conversationType === "group" && trackingSelection.has(target.conversationId)).length;
  const normalizedTrackingTargetSearch = trackingTargetSearch.trim().toLowerCase();
  const visibleTrackingTargets = trackingTargets.filter((target) => {
    if (target.conversationType !== trackingTargetKind) return false;
    if (trackingOnlySelected && !trackingSelection.has(target.conversationId)) return false;
    const friendlyName = friendlyConversationName(target.title, target.conversationType).toLowerCase();
    return !normalizedTrackingTargetSearch || target.title.toLowerCase().includes(normalizedTrackingTargetSearch) || friendlyName.includes(normalizedTrackingTargetSearch) || (target.wechatAlias || "").toLowerCase().includes(normalizedTrackingTargetSearch);
  });
  const hadTrackedTargets = trackingTargets.some((target) => target.tracked);
  const activeWorkspaceAccount = accounts.find((account) => account.id === (overview?.activeAccountId || trackingAccountId)) || accounts.find((account) => !account.archivedAt) || accounts[0] || null;
  const trackingSetupAccount = accounts.find((account) => account.id === trackingAccountId) || activeWorkspaceAccount;
  const todayReportEntries = dailyReportEntries.filter(({ workspace }) =>
    workspace.analysisRuns.some((run) => isTodayValue(run.startedAt))
    || workspace.summaries.some((summary) => isTodayValue(summary.createdAt))
    || workspace.insightCandidates.some((candidate) => isTodayValue(candidate.createdAt))
    || workspace.groupInsights.some((candidate) => isTodayValue(candidate.createdAt))
    || workspace.strategies.some((strategy) => isTodayValue(strategy.createdAt))
  );
  const todayCustomerReports = todayReportEntries.filter((entry) => entry.record.conversationType === "direct");
  const todayGroupReports = todayReportEntries.filter((entry) => entry.record.conversationType === "group");
  const todayInsightCount = todayReportEntries.reduce((count, { workspace }) => count
    + workspace.insightCandidates.filter((candidate) => isTodayValue(candidate.createdAt)).length
    + workspace.groupInsights.filter((candidate) => isTodayValue(candidate.createdAt)).length, 0);
  const todayStrategies = Array.from(new Map(todayReportEntries.flatMap(({ workspace }) =>
    workspace.strategies.filter((strategy) => isTodayValue(strategy.createdAt)).map((strategy) => [strategy.id, strategy] as const)
  )).values());
  const todayDateLabel = new Intl.DateTimeFormat("zh-CN", { month: "long", day: "numeric", weekday: "long" }).format(new Date());

  return (
    <div className={sidebarCollapsed ? "app-shell sidebar-collapsed" : "app-shell"}>
      <aside className="sidebar">
        <div className="sidebar-brand-row">
          <div className="brand">
            <div className="brand-mark">w</div>
            <div>
              <div className="brand-name">wxflow</div>
              <div className="brand-caption">本机客户工作台</div>
            </div>
          </div>
          <button
            type="button"
            className="sidebar-toggle"
            aria-label={sidebarCollapsed ? "展开侧边栏" : "收起侧边栏"}
            aria-expanded={!sidebarCollapsed}
            title={sidebarCollapsed ? "展开侧边栏" : "收起侧边栏"}
            onClick={() => setSidebarCollapsed((collapsed) => !collapsed)}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              {sidebarCollapsed ? <path d="m9 6 6 6-6 6" /> : <path d="m15 6-6 6 6 6" />}
            </svg>
          </button>
        </div>

        <nav className="sidenav" aria-label="工作台导航">
          {NAV_ITEMS.map((item) => {
            const isActive = activeView === item.id || (item.id === "tasks" && activeView === "engagement");
            return <button
              key={item.id}
              type="button"
              className={`${isActive ? "nav-item active" : "nav-item"}${item.id === "engine" ? " nav-utility" : ""}`}
              aria-current={isActive ? "page" : undefined}
              aria-label={item.label}
              title={item.label}
              onClick={() => setActiveView(item.id)}
            >
              <ViewIcon name={item.id} />
              <span>{item.label}</span>
              {item.id === "customers" && trackedCustomerCount > 0 && (
                <em className="nav-count">{trackedCustomerCount}</em>
              )}
              {item.id === "groups" && trackedGroupCount > 0 && (
                <em className="nav-count">{trackedGroupCount}</em>
              )}
              {item.id === "ai" && pendingInsightCount > 0 && (
                <em className="nav-badge">{pendingInsightCount}</em>
              )}
              {item.id === "tasks" && openTaskCount + engagementReviewCount + engagementQueuedCount + engagementSendingCount + engagementNeedsReviewCount > 0 && (
                <em className="nav-count">{openTaskCount + engagementReviewCount + engagementQueuedCount + engagementSendingCount + engagementNeedsReviewCount}</em>
              )}
            </button>;
          })}
        </nav>

        <div className="sidebar-foot">
          <span className="local-pill">
            <i className={status?.state === "running" ? "pill-dot" : "pill-dot pending"} aria-hidden="true" />
            本地模式
          </span>
          <button type="button" className="sidebar-setup" title="引导配置" aria-label="引导配置" onClick={() => { setOnboardingStep(0); window.scrollTo({ top: 0 }); }}>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <circle cx="12" cy="12" r="3" />
              <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5h.1a1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
            </svg>
            <span>引导配置</span>
          </button>
        </div>
      </aside>

      <main className="content">
        <div className="view" hidden={activeView !== "overview"}>
          <header className="page-title-row overview-title">
            <h1>工作台</h1>
            {activeWorkspaceAccount && (
              <span className="workspace-account-line">
                {friendlyAccountName(activeWorkspaceAccount.displayName, activeWorkspaceAccount.sourceAccountId)}
                <i aria-hidden="true">·</i>
                {overview?.lastSyncAt ? `同步于 ${formatRelativeTime(overview.lastSyncAt)}` : "尚未同步"}
              </span>
            )}
          </header>
          {overviewError && <p className="error-text">{humanizeRuntimeError(overviewError)}</p>}
          {!hasWorkspaceData && (
            <section className="empty-data-card">
              <div className="empty-data-icon" aria-hidden="true">
                <svg width="34" height="34" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
                  <path d="M21 12a8.5 8.5 0 0 1-12.6 7.4L3 21l1.6-5.2A8.5 8.5 0 1 1 21 12Z" />
                  <path d="M8.5 11.5h7M8.5 15h4.5" />
                </svg>
              </div>
              <div className="empty-data-copy">
                <h2>先连接一个微信账号</h2>
                <p>连接微信后即可查看会话和选择跟踪对象。</p>
                <div className="empty-data-actions">
                  <button type="button" className="primary-cta" onClick={() => setActiveView("engine")}>打开设置</button>
                </div>
              </div>
            </section>
          )}
          {hasWorkspaceData && (
            <>
              <section className="tracking-account-summary" aria-label="当前微信账号">
                <span className={`conversation-avatar tone-${conversationTone(activeWorkspaceAccount?.id || "wechat")}`}>
                  {Array.from(friendlyAccountName(activeWorkspaceAccount?.displayName, activeWorkspaceAccount?.sourceAccountId))[0]?.toUpperCase() || "微"}
                </span>
                <div className="tracking-account-copy">
                  <strong>{friendlyAccountName(activeWorkspaceAccount?.displayName, activeWorkspaceAccount?.sourceAccountId)}</strong>
                  <small>最近同步：{overview?.lastSyncAt ? formatFullDateTime(overview.lastSyncAt) : "尚未同步"}</small>
                </div>
                <dl className="tracking-account-counts">
                  <div><dt>跟踪客户</dt><dd>{trackedCustomerCount}</dd></div>
                  <div><dt>跟踪群聊</dt><dd>{trackedGroupCount}</dd></div>
                </dl>
                <button type="button" onClick={() => activeWorkspaceAccount && void openTrackingSetup(activeWorkspaceAccount.id)}>
                  {trackingRecords.length ? "管理跟踪对象" : "选择跟踪对象"}
                </button>
              </section>

              <section className="workspace-panel priority-work-panel">
                <div className="section-heading">
                  <h2>待办</h2>
                </div>
                {pendingInsightCount + engagementReviewCount + openTaskCount + pendingDeliveryHolds.length > 0 ? <div className="priority-work-list">
                  {pendingInsightCount > 0 && <button type="button" onClick={() => setActiveView("ai")}><span><strong>审核分析报告</strong></span><em className="attention-count">{pendingInsightCount}</em></button>}
                  {engagementReviewCount > 0 && <button type="button" onClick={() => setActiveView("tasks")}><span><strong>审核策略</strong></span><em className="attention-count">{engagementReviewCount}</em></button>}
                  {openTaskCount > 0 && <button type="button" onClick={() => setActiveView("tasks")}><span><strong>处理人工提醒</strong></span><em className="attention-count">{openTaskCount}</em></button>}
                  {pendingDeliveryHolds.length > 0 && (
                    <button type="button" onClick={() => setActiveView("engagement")}>
                      <span><strong>核对任务结果</strong></span>
                      <em className="attention-count">{pendingDeliveryHolds.length}</em>
                    </button>
                  )}
                </div> : <p className="panel-empty">暂无待办</p>}
              </section>

              <section className="workspace-panel tracking-activity-panel">
                <div className="section-heading">
                  <h2>最近动态</h2>
                  <button type="button" onClick={() => setActiveView("tasks")}>查看全部</button>
                </div>
                {trackingRecordsLoading && trackingRecords.length === 0 ? (
                  <p className="panel-empty">正在读取跟踪对象状态…</p>
                ) : trackingRecords.length > 0 ? (
                  <div className="tracking-record-list compact">
                    {trackingRecords.slice(0, 6).map((record) => (
                      <article className="tracking-record-row" key={record.conversationId}>
                        <ConversationAvatar id={record.conversationId} title={friendlyConversationName(record.title, record.conversationType)} conversationType={record.conversationType} avatarUrl={record.avatarUrl} />
                        <div className="tracking-record-copy">
                          <div><strong>{friendlyConversationName(record.title, record.conversationType)}</strong><em>{record.conversationType === "group" ? "群聊" : "客户"}</em><time>{formatRelativeTime(record.lastMessageAt)}</time></div>
                          <p>{record.latestSummary || record.lastMessagePreview || "等待新的聊天记录"}</p>
                        </div>
                        <div className="tracking-record-signals">
                          {record.pendingInsightCount > 0 && <span>{record.pendingInsightCount} 条待审核</span>}
                          {record.openTaskCount > 0 && <span>{record.openTaskCount} 项跟进</span>}
                          {!record.pendingInsightCount && !record.openTaskCount && <small>{record.lastAnalysisStatus ? `最近外部 AI 报告：${analysisStatusLabel(record.lastAnalysisStatus)}` : "暂无外部 AI 报告"}</small>}
                        </div>
                        <button type="button" onClick={() => openConversation(record.accountId, record.conversationId, record.conversationType)}>查看</button>
                      </article>
                    ))}
                  </div>
                ) : (
                  <div className="tracking-empty">
                    <strong>还没有跟踪对象</strong>
                    <button type="button" className="primary-cta" onClick={() => activeWorkspaceAccount && void openTrackingSetup(activeWorkspaceAccount.id)}>开始选择</button>
                  </div>
                )}
              </section>
            </>
          )}
        </div>

        <div className="view analysis-view" hidden={activeView !== "ai"}>
          <header className="page-title-row daily-report-title">
            <div>
              <h1>今日分析报告</h1>
              <time>{todayDateLabel}</time>
            </div>
            <div className="page-actions">
              {accounts.length > 1 && <select aria-label="微信账号" value={aiAccountId} onChange={(event) => void loadDailyReport(event.target.value)}>{accounts.map((account) => <option key={account.id} value={account.id}>{friendlyAccountName(account.displayName, account.sourceAccountId)}</option>)}</select>}
              <button type="button" disabled={!aiAccountId || dailyReportLoading} onClick={() => void loadDailyReport(aiAccountId)}>{dailyReportLoading ? "读取中…" : "刷新"}</button>
              <button type="button" className="primary-cta" disabled={!aiAccountId || aiSettingsLoading || !aiSettings?.enabledTaskIds.length} onClick={() => void copyDailyAnalysisTask()}>{aiCopied === "daily-analysis" ? "任务已复制" : "复制今日分析任务"}</button>
            </div>
          </header>

          {aiError && <p className="error-text">{humanizeRuntimeError(aiError)}</p>}
          {aiNotice && <p className="import-success">{aiNotice}</p>}

          {dailyReportLoading && dailyReportEntries.length === 0 ? (
            <section className="analysis-report-empty"><p>正在读取今日报告…</p></section>
          ) : !dailyReport ? (
            <section className="analysis-report-empty"><h2>今天还没有分析报告</h2><p>复制上方任务交给已连接 MCP 的外部 AI。AI 完成诊断并写回后，报告才会出现在这里。</p></section>
          ) : (
            <article className="analysis-report-sheet daily-report-sheet">
              <header className="daily-report-command">
                <div>
                  <span className={dailyReport.status === "published" ? "report-state published" : "report-state"}>{dailyReport.status === "published" ? "已发布" : "草稿"}</span>
                  <p>{todayCustomerReports.length} 位客户 · {todayGroupReports.length} 个群聊 · {todayInsightCount} 条画像与洞察{todayStrategies.length ? ` · ${todayStrategies.length} 个策略` : ""}</p>
                  {dailyReportUpdatedAt && <time>更新于 {dailyReportUpdatedAt.toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" })}</time>}
                </div>
                <div className="report-primary-actions">
                  {dailyReport.status === "draft" && !dailyReportEditing && <button type="button" disabled={dailyReportSaving} onClick={() => { setDailyReportDraft(dailyReport.contentMarkdown); setDailyReportEditing(true); }}>修改报告</button>}
                  {dailyReport.status === "draft" && dailyReportEditing && <button type="button" disabled={dailyReportSaving} onClick={() => { setDailyReportDraft(dailyReport.contentMarkdown); setDailyReportEditing(false); }}>取消</button>}
                  {dailyReport.status === "draft" && dailyReportEditing && <button type="button" disabled={dailyReportSaving || !dailyReportDraft.trim()} onClick={() => void saveDailyReport()}>{dailyReportSaving ? "保存中…" : "保存草稿"}</button>}
                  {dailyReport.status === "draft" && <button type="button" className="primary-cta" disabled={dailyReportSaving} onClick={() => void publishDailyReport()}>{dailyReportSaving ? "处理中…" : "确认发布"}</button>}
                </div>
              </header>
              {dailyReportEditing ? (
                <textarea className="daily-report-editor" aria-label="报告正文" value={dailyReportDraft} onChange={(event) => setDailyReportDraft(event.target.value)} />
              ) : (
                <ReportMarkdown content={dailyReport.contentMarkdown} />
              )}

              <details className="report-evidence">
                <summary>查看分析依据</summary>
                {[...todayCustomerReports, ...todayGroupReports].map(({ record, workspace }) => {
                  const isGroup = record.conversationType === "group";
                  const candidates = (isGroup ? workspace.groupInsights : workspace.insightCandidates).filter((item) => isTodayValue(item.createdAt));
                  return <section key={record.conversationId}>
                    <header><strong>{friendlyConversationName(record.title, isGroup ? "group" : "direct")}</strong><button type="button" onClick={() => openConversation(record.accountId, record.conversationId, isGroup ? "group" : "direct")}>查看会话</button></header>
                    {candidates.map((candidate) => <details key={candidate.id}><summary>{insightTypeLabel(candidate.candidateType)}：{candidate.description}</summary><ul className="evidence-list">{candidate.evidence.map((evidence) => <li key={candidate.id + evidence.messageId + evidence.role}><p>{evidence.excerpt || "非文本消息"}</p><small>{formatFullDateTime(evidence.createdAt)}</small></li>)}</ul></details>)}
                  </section>;
                })}
              </details>
            </article>
          )}
        </div>
        <div className="view" hidden={activeView !== "engagement"}>
          <header className="page-title-row">
            <h1>策略审核</h1>
          </header>
          <section id="engagement" className="status-panel engagement-panel">
            <div className="section-heading">
              <div><h2>审核队列</h2></div>
              <span className="connection-state">{engagementReviewCount} 项待审核 · {engagementNotifications.length} 条通知</span>
            </div>

            {engagementNotice && <p className="import-success">{engagementNotice}</p>}

            <div className="automation-panel send-preflight-panel">
              <div className="automation-panel-head">
                <div>
                  <h3>发送就绪预检</h3>
                  <p className="muted compact">按本机当前状态逐项核对自动化环境、控件校准与回执门控；预检只读，不会输入内容或发送消息。</p>
                </div>
                <span className={sendPreflight?.sendAllowed ? "status-pill ok" : "status-pill warn"}>
                  {sendPreflight ? (sendPreflight.sendAllowed ? "允许发送" : "发送保持关闭") : "尚未预检"}
                </span>
              </div>
              <div className="engagement-actions">
                <button type="button" disabled={engagementBusy} onClick={() => void runSendPreflight()}>
                  {engagementBusy ? "正在预检…" : (sendPreflight ? "重新预检" : "运行发送就绪预检")}
                </button>
                {sendPreflight && (
                  <button type="button" disabled={engagementBusy} onClick={() => setSendPreflight(null)}>清除结果</button>
                )}
              </div>
              {sendPreflight && (
                <>
                  <div className="status-chip-row">
                    <span className="status-chip"><i className={sendPreflight.automation.accessibilityPermission ? "chip-indicator ok" : "chip-indicator warn"} />辅助功能权限：{sendPreflight.automation.accessibilityPermission ? "已授权" : "未授权"}</span>
                    <span className="status-chip"><i className={sendPreflight.automation.wechatProcessDetected ? "chip-indicator ok" : "chip-indicator warn"} />微信进程：{sendPreflight.automation.wechatProcessDetected ? "已检测到" : "未检测到"}</span>
                    <span className="status-chip"><i className={sendPreflight.selector.calibrationReady ? "chip-indicator ok" : "chip-indicator warn"} />控件校准：{sendPreflight.selector.calibrationReady ? "唯一匹配" : (sendPreflight.selector.hasProfile ? "未通过" : "无配置")}</span>
                    <span className="status-chip"><i className={sendPreflight.selector.boundPid !== null ? "chip-indicator ok" : "chip-indicator warn"} />运行时绑定：{sendPreflight.selector.boundPid !== null ? `PID ${sendPreflight.selector.boundPid}` : "未绑定"}</span>
                    <span className="status-chip"><i className={sendPreflight.transport?.calibrated ? "chip-indicator ok" : "chip-indicator warn"} />发送适配器：{sendPreflight.transport ? (sendPreflight.transport.calibrated ? "校准通过" : "未校准") : "当前平台不适用"}</span>
                    <span className="status-chip"><i className={sendPreflight.transport?.receiptVerified ? "chip-indicator ok" : "chip-indicator warn"} />可验证回执：{sendPreflight.transport?.receiptVerified ? "已建立" : "未建立"}</span>
                    <span className="status-chip"><i className={sendPreflight.delivery.dispatchEnabled ? "chip-indicator ok" : "chip-indicator warn"} />后台执行器：{sendPreflight.delivery.dispatchEnabled ? "已启动" : "未运行"}</span>
                    <span className="status-chip"><i className={sendPreflight.delivery.automaticSendReady ? "chip-indicator ok" : "chip-indicator warn"} />自动发送能力：{sendPreflight.delivery.automaticSendReady ? "已登记" : "未登记"}</span>
                  </div>
                  <p className="automation-reason">{sendPreflight.reason}</p>
                  {sendPreflight.transport?.reason && (
                    <p className="automation-reason">适配器：{sendPreflight.transport.reason}</p>
                  )}
                  {sendPreflight.selector.calibrationError && (
                    <p className="automation-reason">校准错误：{sendPreflight.selector.calibrationError}</p>
                  )}
                  {Object.keys(sendPreflight.selector.matchCounts ?? {}).length > 0 && (
                    <details className="tree-details">
                      <summary>查看选择器匹配数量（{Object.keys(sendPreflight.selector.matchCounts ?? {}).length} 项）</summary>
                      <div className="status-chip-row">
                        {Object.entries(sendPreflight.selector.matchCounts ?? {}).map(([name, count]) => (
                          <span className="status-chip" key={name}>
                            <i className={count === 1 ? "chip-indicator ok" : "chip-indicator warn"} />{name}：{count}
                          </span>
                        ))}
                      </div>
                    </details>
                  )}
                  <p className="automation-note">预检仅供诊断；开放发送仍需控件唯一匹配、账号与收件人身份校验、真实发送回执路径全部建立。</p>
                </>
              )}
            </div>

            <div className="automation-panel">
              <div className="automation-panel-head">
                <div>
                  <h3>客户沉默分析与打招呼</h3>
                  <p className="muted compact">按最后沟通时间排序，挑出许久没联系的客户；标记"要互动"后可逐个预演或真实发送一次打招呼。默认预演，真实发送需二次确认。</p>
                </div>
                <span className="status-pill warn">每日上限 30 · 间隔 5–30 秒</span>
              </div>
              <div className="engagement-actions">
                <button type="button" disabled={engagementBusy} onClick={() => void loadSilenceCandidates()}>
                  {engagementBusy ? "加载中…" : "刷新沉默客户"}
                </button>
                <label className="silence-filter">
                  距上次沟通 ≥
                  <input type="number" min={1} max={365} value={silenceMinDays}
                    onChange={(e) => setSilenceMinDays(Math.max(1, Number(e.target.value) || 1))} />
                  天
                </label>
              </div>
              {silenceCandidates.length === 0 && (
                <p className="muted compact">暂无数据。先同步客户消息，再点击"刷新沉默客户"。</p>
              )}
              {silenceCandidates.length > 0 && (
                <div className="silence-list">
                  {silenceCandidates.slice(0, 50).map((candidate) => (
                    <div className="silence-row" key={candidate.contactId}>
                      <div className="silence-row-main">
                        <strong>{candidate.remark || candidate.displayName}</strong>
                        <small>
                          {candidate.silentDays === null
                            ? "从未沟通过"
                            : `已 ${candidate.silentDays} 天未沟通`}
                          {candidate.lastOutgoingAt ? ` · 上次发出 ${candidate.lastOutgoingAt}` : ""}
                        </small>
                      </div>
                      <div className="silence-row-actions">
                        <label className="silence-toggle" title="标记后进入互动候选">
                          <input type="checkbox" checked={candidate.intentEnabled}
                            disabled={engagementBusy}
                            onChange={() => void toggleEngagementIntent(candidate)} />
                          要互动
                        </label>
                        <button type="button" disabled={engagementBusy || !candidate.conversationId}
                          onClick={() => void sendGreeting(candidate, true)}>预演</button>
                        <button type="button" disabled={engagementBusy || !candidate.conversationId}
                          onClick={() => void sendGreeting(candidate, false)}>发送</button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
              {greetingOutcome && (
                <div className={`greeting-outcome ${greetingOutcome.receiptSignal || ""}`}>
                  <strong>{greetingOutcome.ok ? "完成" : "未发送/需核对"}</strong>
                  <span>{greetingOutcome.reason}</span>
                  {greetingOutcome.evidence.length > 0 && (
                    <small>{greetingOutcome.evidence.join("；")}</small>
                  )}
                </div>
              )}
              <p className="automation-note">OCR 执行层：{ocrInspection ? (ocrInspection.ok ? "就绪" : "不可用") : "尚未检测（点上方『运行发送就绪预检』）"}。发送前会自动检查活跃时段、每日上限与联系人冷却期；结果不确定时隔离待人工核对，不会自动重试。</p>
            </div>

            <details className="advanced-diagnostics">
              <summary>高级诊断与发送通道状态</summary>
            {wechatAutomationReadiness && (
              <div className="automation-panel">
                <div className="automation-panel-head">
                  <div>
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
                <p className="automation-note">当前平台：{engagementReadiness.hostPlatform}。{engagementReadiness.dispatchEnabled ? "后台执行器已启动，但未登记可验证回执的微信发送通道时，队列不会被执行。" : "发送执行器未运行；不会把排队状态误报为发送成功。"}</p>
              </div>
            )}

            </details>

            {pendingDeliveryHolds.length > 0 && (
              <section className="engagement-section delivery-holds-section">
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

            {engagementError && <p className="error-text">{humanizeRuntimeError(engagementError)}</p>}

            {engagementNotifications.length > 0 && (
              <section className="engagement-section notification-section">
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

            <section className="engagement-section strategy-review-section">
              <div className="engagement-section-head">
                <h3>策略批次</h3>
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
                  <span className="inline-empty-icon" aria-hidden="true">无</span>
                  <div>
                    <strong>目前没有互动策略</strong>
                    <p>分析生成的策略会随今日报告一起确认，确认前不会进入执行队列。</p>
                  </div>
                  <button type="button" onClick={() => setActiveView("customers")}>查看客户会话</button>
                </div>
              )}
            </section>

            {engagementPreview && (
              <section className="engagement-preview">
                <div className="engagement-section-head">
                  <div>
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
                {engagementPreview.status === "pending_approval" && <p className="muted compact">此策略随今日报告整体确认，不能在这里单独批准。</p>}
              </section>
            )}
          </section>
        </div>

        <div className="view task-view" hidden={activeView !== "tasks"}>
          <header className="page-title-row">
            <h1>任务</h1>
            <div className="page-actions">
              <button type="button" disabled={tasksLoading} onClick={() => void loadCustomerTasks()}>{tasksLoading ? "刷新中…" : "刷新"}</button>
            </div>
          </header>

          <div className="task-manager-toolbar">
            <div className="task-filter-tabs" role="tablist" aria-label="任务状态">
              <button type="button" role="tab" aria-selected={taskViewFilter === "all"} className={taskViewFilter === "all" ? "active" : ""} onClick={() => setTaskViewFilter("all")}>全部 <span>{allTaskRows.length}</span></button>
              <button type="button" role="tab" aria-selected={taskViewFilter === "needs_action"} className={taskViewFilter === "needs_action" ? "active" : ""} onClick={() => setTaskViewFilter("needs_action")}>待处理 <span>{taskCounts.needs_action}</span></button>
              <button type="button" role="tab" aria-selected={taskViewFilter === "queued"} className={taskViewFilter === "queued" ? "active" : ""} onClick={() => setTaskViewFilter("queued")}>待执行 <span>{taskCounts.queued}</span></button>
              <button type="button" role="tab" aria-selected={taskViewFilter === "active"} className={taskViewFilter === "active" ? "active" : ""} onClick={() => setTaskViewFilter("active")}>执行中 <span>{taskCounts.active}</span></button>
              <button type="button" role="tab" aria-selected={taskViewFilter === "completed"} className={taskViewFilter === "completed" ? "active" : ""} onClick={() => setTaskViewFilter("completed")}>已完成 <span>{taskCounts.completed}</span></button>
              <button type="button" role="tab" aria-selected={taskViewFilter === "ended"} className={taskViewFilter === "ended" ? "active" : ""} onClick={() => setTaskViewFilter("ended")}>已结束 <span>{taskCounts.ended}</span></button>
            </div>
            <div className="task-toolbar-spacer" />
            <input className="task-search" type="search" aria-label="搜索任务" placeholder="搜索客户或任务" value={taskSearch} onChange={(event) => setTaskSearch(event.target.value)} />
            <select aria-label="微信账号" value={taskAccountId} onChange={(event) => { const value = event.target.value; setTaskAccountId(value); void loadCustomerTasks(value, ""); }}>
              <option value="">全部账号</option>
              {accounts.map((account) => <option key={account.id} value={account.id}>{friendlyAccountName(account.displayName, account.sourceAccountId)}</option>)}
            </select>
          </div>

          {tasksLoading && !hasTaskActivity ? (
            <section className="task-page-empty"><p>正在读取任务…</p></section>
          ) : !hasTaskActivity ? (
            <section className="task-page-empty">
              <h2>暂无任务</h2>
            </section>
          ) : (
            <section className="task-unified-list" aria-label="任务列表">
              <div className="task-list-heading" aria-hidden="true"><span>任务</span><span>状态</span><span>操作</span></div>
              {visibleTaskRows.map((row) => {
                if (row.kind === "plan") {
                  const plan = row.data;
                  return (
                    <article className="task-unified-row" key={`plan-${row.id}`}>
                    <span className="task-kind">已暂停策略</span>
                      <div className="task-unified-main">
                        <strong>{plan.title}</strong>
                        <p>{plan.objective}</p>
                        <small>{plan.recipientCount.toLocaleString("zh-CN")} 位客户 · {formatRelativeTime(plan.createdAt)}</small>
                      </div>
                      <span className="status-pill">已暂停</span>
                      <div className="task-row-actions">
                        <button type="button" onClick={() => void openEngagementPreview(plan.planId)}>查看</button>
                        {plan.status === "paused" && <button type="button" disabled={engagementBusy} onClick={() => void controlEngagementPlan(plan.planId, "resume")}>恢复</button>}
                      </div>
                    </article>
                  );
                }
                if (row.kind === "execution") {
                  const item = row.data;
                  const hold = deliveryHoldByItemId.get(item.itemId);
                  return (
                    <article className="task-unified-row" key={`execution-${row.id}`}>
                      <span className="task-kind automatic">自动执行</span>
                      <div className="task-unified-main">
                        <strong>{item.contactName}</strong>
                        <p>{item.messageText}</p>
                        <small>{item.planTitle} · {item.scheduledAt ? `计划 ${formatFullDateTime(item.scheduledAt)}` : formatRelativeTime(item.updatedAt)}</small>
                        {item.lastError && <small className="task-row-error">{item.lastError}</small>}
                      </div>
                      <span className={`status-pill ${item.status === "sent" ? "ok" : item.status === "failed" ? "warn" : ""}`}>{executionStatusLabel(item.status, Boolean(hold))}</span>
                      <div className="task-row-actions">
                        <button type="button" onClick={() => openConversation(item.accountId, item.conversationId, "direct")}>会话</button>
                        {hold?.resolution === "pending" && <button type="button" className="primary-cta" disabled={engagementBusy} onClick={() => void reconcileDeliveryHold(item.itemId, "sent")}>已发送</button>}
                        {hold?.resolution === "pending" && <button type="button" disabled={engagementBusy} onClick={() => void reconcileDeliveryHold(item.itemId, "not_sent")}>未发送</button>}
                        {hold?.resolution === "reconciled_not_sent" && <button type="button" className="primary-cta" disabled={engagementBusy} onClick={() => void retryReconciledDelivery(item.itemId)}>重新执行</button>}
                      </div>
                    </article>
                  );
                }
                const task = row.data;
                return (
                  <article className="task-unified-row" key={`followup-${row.id}`}>
                    <span className="task-kind secondary">人工跟进</span>
                    <div className="task-unified-main">
                      <strong>{task.title}</strong>
                      <p>{task.contactName || "客户"} · {task.suggestedAction}</p>
                      <small>{task.dueAt ? `截止 ${formatFullDateTime(task.dueAt)}` : formatRelativeTime(task.updatedAt || task.createdAt)}</small>
                    </div>
                    <span className="status-pill">{taskStatusLabel(task.status)}</span>
                    <div className="task-row-actions">
                      {task.conversationId && <button type="button" onClick={() => openConversation(task.accountId || "", task.conversationId || "", "direct")}>会话</button>}
                      {(task.status === "suggested" || task.status === "snoozed") && <button type="button" className="primary-cta" disabled={taskUpdatingId === task.id} onClick={() => void updateCustomerTask(task.id, "planned")}>开始</button>}
                      {task.status === "planned" && <button type="button" className="primary-cta" disabled={taskUpdatingId === task.id} onClick={() => void updateCustomerTask(task.id, "completed")}>完成</button>}
                      {task.status === "planned" && <button type="button" disabled={taskUpdatingId === task.id} onClick={() => void updateCustomerTask(task.id, "snoozed")}>稍后</button>}
                      {!(["completed", "dismissed"].includes(task.status)) && <button type="button" className="quiet-action" disabled={taskUpdatingId === task.id} onClick={() => void updateCustomerTask(task.id, "dismissed")}>忽略</button>}
                    </div>
                  </article>
                );
              })}
              {visibleTaskRows.length === 0 && <div className="task-filter-empty">没有符合条件的任务</div>}
            </section>
          )}
          {!engagementReadiness?.automaticSendReady && accountExecutionItems.some((item) => item.status === "queued") && (
            <p className="task-queue-warning">自动执行尚未接通，已批准任务会保留在待执行状态。</p>
          )}
          {tasksError && <p className="error-text">{humanizeRuntimeError(tasksError)}</p>}

          {engagementPreview && activeView === "tasks" && (
            <div className="task-detail-backdrop" role="presentation" onMouseDown={(event) => { if (event.target === event.currentTarget) setEngagementPreview(null); }}>
              <section className="task-detail-panel" role="dialog" aria-modal="true" aria-label="策略审核">
                <header className="task-detail-header">
                  <div><span>策略审核</span><h2>{engagementPreview.title}</h2></div>
                  <button type="button" aria-label="关闭" onClick={() => setEngagementPreview(null)}>关闭</button>
                </header>
                <div className="task-detail-body">
                  <dl className="task-detail-summary">
                    <div><dt>目标</dt><dd>{engagementPreview.objective}</dd></div>
                    <div><dt>依据</dt><dd>{engagementPreview.rationale}</dd></div>
                    <div><dt>范围</dt><dd>{engagementPreview.recipientCount.toLocaleString("zh-CN")} 位客户</dd></div>
                    <div><dt>执行节奏</dt><dd>每天最多 {engagementPreview.maxPerDay} 条，每小时最多 {engagementPreview.maxPerHour} 条</dd></div>
                  </dl>
                  <div className="task-preview-toolbar">
                    <strong>执行内容</strong>
                    <input aria-label="筛选客户" placeholder="筛选客户" value={engagementRecipientQuery} onChange={(event) => setEngagementRecipientQuery(event.target.value)} />
                    <button type="button" disabled={engagementBusy} onClick={() => void openEngagementPreview(engagementPreview.planId, 0)}>筛选</button>
                  </div>
                  <div className="task-preview-list">
                    {engagementPreview.items.map((item) => (
                      <article key={item.itemId}>
                        <div><strong>{item.recipientName}</strong><small>{item.rationale}</small></div>
                        <p>{item.messageText}</p>
                      </article>
                    ))}
                    {engagementPreview.items.length === 0 && <div className="task-filter-empty">没有符合条件的客户</div>}
                  </div>
                </div>
                <footer className="task-detail-footer">
                  <span>{engagementPreview.totalMatching.toLocaleString("zh-CN")} 条</span>
                  <div>
                    {engagementPreview.status === "pending_approval" && <span>此策略随今日报告整体确认。</span>}
                  </div>
                </footer>
              </section>
            </div>
          )}
        </div>

        <div className="view customer-view" hidden={activeView !== "customers" && activeView !== "groups"}>
          <header className="page-title-row customer-title-row">
            <h1>{activeView === "groups" ? "群聊" : "客户"}</h1>
            <div className="page-actions">
              <button type="button" onClick={() => activeWorkspaceAccount && void openTrackingSetup(activeWorkspaceAccount.id)}>管理跟踪对象</button>
            </div>
          </header>
          <section id="timeline" className="status-panel timeline-panel customer-timeline">
            <div className="timeline-controls inbox-toolbar">
              <label>
                <span>微信账号</span>
                <select value={selectedLocalAccountId} onChange={(event) => void loadLocalConversations(event.target.value)}>
                  <option value="">选择本地账号</option>
                  {accounts.map((account) => (
                    <option key={account.id} value={account.id}>
                      {friendlyAccountName(account.displayName, account.sourceAccountId) + " · " + (account.archivedAt ? "已归档 · " : "") + account.sourceType}
                    </option>
                  ))}
                </select>
              </label>
              <label className="inbox-search-field">
                <span>搜索</span>
                <input type="search" placeholder={conversationKindFilter === "group" ? "群聊名称或消息" : "客户名称、微信号或消息"} value={conversationSearch} onChange={(event) => setConversationSearch(event.target.value)} />
              </label>
              <button type="button" disabled={!selectedLocalAccountId || timelineLoading} onClick={() => void loadLocalConversations(selectedLocalAccountId, selectedLocalConversationId || undefined)}>
                {timelineLoading ? "读取中…" : "刷新会话"}
              </button>
            </div>
            {timelineError && <p className="error-text">{humanizeRuntimeError(timelineError)}</p>}
            {!selectedLocalAccountId && (
              <div className="inline-empty-state">
                <span className="inline-empty-icon" aria-hidden="true">···</span>
                <div>
                  <strong>选择一个微信账号开始查看</strong>
                  <p>{accounts.length ? "从上方选择账号，聊天列表会自动加载最新消息。" : "当前还没有已连接账号，请先到设置完成连接。"}</p>
                </div>
                {!accounts.length && <button type="button" onClick={() => setActiveView("engine")}>打开设置</button>}
              </div>
            )}
            {selectedLocalAccountId && (
              <div className="inbox-layout">
                <aside className="conversation-sidebar" aria-label="会话列表">
                  <div className="conversation-list-meta">
                    <span>{conversationSearch ? `匹配 ${filteredConversations.length}` : `共 ${conversationKindFilter === "direct" ? directConversationCount : groupConversationCount} 个`}</span>
                    <small title={selectedAccount?.sourceAccountId || ""}>{selectedAccount ? friendlyAccountName(selectedAccount.displayName, selectedAccount.sourceAccountId) : ""}</small>
                  </div>
                  {conversationsLoading ? (
                    <div className="conversation-skeletons" aria-label="正在读取会话">
                      {[0, 1, 2, 3, 4].map((item) => <span key={item} />)}
                    </div>
                  ) : localConversations.length === 0 ? (
                    <div className="conversation-empty">
                      <strong>该账号暂时没有聊天记录</strong>
                      <p>在设置中连接并同步微信后，聊天会按最近活跃时间显示在这里。</p>
                      <button type="button" onClick={() => setActiveView("engine")}>打开设置</button>
                    </div>
                  ) : filteredConversations.length === 0 ? (
                    <div className="conversation-empty">
                      <strong>{conversationSearch ? "没有匹配的聊天" : conversationKindFilter === "direct" ? "还没有客户单聊" : "还没有群聊"}</strong>
                      <p>{conversationSearch ? "换个关键词试试，或清除搜索查看全部。" : conversationKindFilter === "direct" ? "连接并同步微信后，单聊客户会显示在这里。" : "连接并同步微信后，群聊会显示在这里。"}</p>
                      {conversationSearch && <button type="button" onClick={() => setConversationSearch("")}>清除搜索</button>}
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
                            <ConversationAvatar id={conversation.id} title={title} conversationType={conversation.conversationType} avatarUrl={conversation.avatarUrl} />
                            <span className="conversation-item-main">
                              <span className="conversation-item-top">
                                <strong>{title}</strong>
                                <time title={formatFullDateTime(conversation.lastMessageAt)}>{formatRelativeTime(conversation.lastMessageAt)}</time>
                              </span>
                              <span className="conversation-item-bottom">
                                <span className="conversation-preview">
                                  {conversation.wechatAlias ? `微信号 ${conversation.wechatAlias} · ` : ""}
                                  {conversation.lastMessageDirection === "outgoing" ? "我：" : ""}
                                  {cleanMessagePreview(conversation.lastMessagePreview, conversation.lastMessageType)}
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
                        <ConversationAvatar id={selectedConversation.id} title={conversationTitle(selectedConversation)} conversationType={selectedConversation.conversationType} avatarUrl={selectedConversation.avatarUrl} />
                        <div className="conversation-thread-title">
                          <strong>{conversationTitle(selectedConversation)}</strong>
                          <span>
                            {selectedConversation.conversationType === "group" ? "群聊" : selectedConversation.conversationType === "direct" ? "单聊" : selectedConversation.conversationType}
                            <i aria-hidden="true">·</i>
                            {selectedConversation.wechatAlias ? `微信号 ${selectedConversation.wechatAlias}` : `共 ${formatCompactCount(selectedConversation.messageCount)} 条消息`}
                            {selectedConversation.wechatAlias && <><i aria-hidden="true">·</i>共 {formatCompactCount(selectedConversation.messageCount)} 条消息</>}
                            <i aria-hidden="true">·</i>
                            最近 {formatRelativeTime(selectedConversation.lastMessageAt)}
                          </span>
                        </div>
                        <span className="connection-state">本地只读</span>
                      </header>
                      {selectedConversation.conversationType === "direct" && (
                        <section className="customer-profile-panel" aria-label="客户画像">
                          <header>
                            <h2>客户画像</h2>
                            {selectedCustomerProfileUpdatedAt > 0 && <time>更新于 {formatFullDateTime(new Date(selectedCustomerProfileUpdatedAt).toISOString())}</time>}
                          </header>
                          {selectedCustomerProfileLoading ? (
                            <p>正在读取画像…</p>
                          ) : selectedCustomerProfileItems.length > 0 ? (
                            <dl>
                              {selectedCustomerProfileItems.map((item) => <div key={item.id}><dt>{item.label}</dt><dd>{item.value}</dd></div>)}
                            </dl>
                          ) : (
                            <p>尚未形成画像。外部 AI 完成有证据的诊断、并随今日报告发布后才会显示。</p>
                          )}
                        </section>
                      )}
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
                              const presentation = parseMessagePresentation(message.contentText, message.messageType);
                              return (
                                <article className={`timeline-message ${mood}`.trim()} key={message.id}>
                                  <div className="timeline-message-heading">
                                    <strong>{message.senderName || (message.direction === "outgoing" ? "我方账号" : "发送者未知")}</strong>
                                    <span>{messageDirectionLabel(message.direction)} · {messageTypeLabel(message.messageType)}</span>
                                    <time title={formatFullDateTime(message.createdAt)}>{formatClockTime(message.createdAt)}</time>
                                  </div>
                                  <MessageContent presentation={presentation} hasAttachment={message.attachments.length > 0} />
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
          <header className="page-title-row">
            <h1>设置</h1>
            {settingsSection === "wechat" && <span className={encryptedDatabaseKeysReady ? "status-pill ok" : "status-pill warn"}>{encryptedDatabaseKeysReady ? "密钥已就绪" : "等待密钥"}</span>}
          </header>

          <nav className="settings-tabs" aria-label="设置分类">
            <button type="button" className={settingsSection === "wechat" ? "active" : ""} onClick={() => setSettingsSection("wechat")}>微信账号</button>
            <button type="button" className={settingsSection === "ai" ? "active" : ""} onClick={() => setSettingsSection("ai")}>AI 任务</button>
            <button type="button" className={settingsSection === "notifications" ? "active" : ""} onClick={() => setSettingsSection("notifications")}>通知</button>
            <button type="button" className={settingsSection === "advanced" ? "active" : ""} onClick={() => setSettingsSection("advanced")}>高级</button>
          </nav>

          <section className="work-panel settings-ai-panel" hidden={settingsSection !== "ai"}>
            <div className="panel-title-row">
              <div>
                <h2>AI 分析任务</h2>
                <p>选择要诊断的内容。已连接的外部 AI 会通过 MCP 读取配置，并把有依据的下一步写入任务。</p>
              </div>
              <span className="connection-state">外部 AI 执行</span>
            </div>
            {aiSettingsLoading ? (
              <p className="panel-empty">正在读取分析任务设置…</p>
            ) : (
              <>
                <div className="analysis-task-scope">
                  <div>
                    <span>分析对象</span>
                    <strong>{trackedCustomerCount} 位客户 · {trackedGroupCount} 个群聊</strong>
                    <small>只分析用户明确选择的跟踪对象。</small>
                  </div>
                  <button type="button" disabled={!activeWorkspaceAccount} onClick={() => activeWorkspaceAccount && void openTrackingSetup(activeWorkspaceAccount.id)}>管理跟踪对象</button>
                </div>

                <div className="analysis-task-list" aria-label="分析任务">
                  {(aiSettings?.tasks || []).map((task) => {
                    const outputLabels: Record<string, string> = { customer_profile: "更新画像", conversation_summary: "会话摘要", followup_task: "建立跟进任务", engagement_plan: "生成发送任务", group_insight: "群聊洞察" };
                    return <article className={task.enabled ? "analysis-task-row is-enabled" : "analysis-task-row"} key={task.id}>
                      <label>
                        <input type="checkbox" checked={task.enabled} disabled={aiSettingsSaving} onChange={() => void toggleAnalysisTask(task.id)} />
                        <span>
                          <strong>{task.name}</strong>
                          <small>{task.instruction}</small>
                        </span>
                      </label>
                      <div className="analysis-task-result">
                        <span>{task.targetKind === "direct" ? "客户" : "群聊"}</span>
                        <p>{task.outputs.map((output) => outputLabels[output] || output).join(" · ")}</p>
                        <small>{task.scheduleMode === "daily" ? `每天 ${task.preferredLocalTime}` : "手动运行"}</small>
                      </div>
                      <div className="task-row-actions">
                        <button type="button" onClick={() => setAnalysisTaskEditor({ ...task, outputs: [...task.outputs] })}>编辑</button>
                        <button type="button" className="quiet-action" disabled={aiSettingsSaving} onClick={() => void removeAnalysisTask(task.id)}>删除</button>
                      </div>
                    </article>;
                  })}
                </div>
                <div className="analysis-task-actions"><button type="button" className="primary-cta" disabled={aiSettingsSaving || (aiSettings?.tasks.length || 0) >= 20} onClick={createAnalysisTask}>新建分析任务</button></div>

                {analysisTaskEditor && (
                  <section className="analysis-task-editor" aria-label="编辑分析任务">
                    <header><h3>{aiSettings?.tasks.some((task) => task.id === analysisTaskEditor.id) ? "编辑任务" : "新建任务"}</h3><button type="button" onClick={() => setAnalysisTaskEditor(null)}>取消</button></header>
                    <div className="analysis-task-editor-grid">
                      <label><span>任务名称</span><input value={analysisTaskEditor.name} maxLength={60} onChange={(event) => setAnalysisTaskEditor({ ...analysisTaskEditor, name: event.target.value })} /></label>
                      <label><span>分析对象</span><select value={analysisTaskEditor.targetKind} onChange={(event) => { const targetKind = event.target.value as UserAnalysisTask["targetKind"]; setAnalysisTaskEditor({ ...analysisTaskEditor, targetKind, outputs: targetKind === "group" ? ["group_insight"] : ["customer_profile"] }); }}><option value="direct">跟踪客户</option><option value="group">跟踪群聊</option></select></label>
                      <label className="wide"><span>分析内容</span><textarea value={analysisTaskEditor.instruction} maxLength={2000} rows={3} onChange={(event) => setAnalysisTaskEditor({ ...analysisTaskEditor, instruction: event.target.value })} /></label>
                      <label><span>消息范围</span><select value={analysisTaskEditor.analysisWindow} onChange={(event) => setAnalysisTaskEditor({ ...analysisTaskEditor, analysisWindow: event.target.value as AnalysisWindow })}><option value="since_last_run">上次分析后的新消息</option><option value="last_24_hours">最近 24 小时</option><option value="last_7_days">最近 7 天</option></select></label>
                      <label><span>运行方式</span><select value={analysisTaskEditor.scheduleMode} onChange={(event) => { const scheduleMode = event.target.value as UserAnalysisTask["scheduleMode"]; setAnalysisTaskEditor({ ...analysisTaskEditor, scheduleMode, preferredLocalTime: scheduleMode === "daily" ? (analysisTaskEditor.preferredLocalTime || "09:00") : null }); }}><option value="daily">每天</option><option value="manual">手动</option></select></label>
                      {analysisTaskEditor.scheduleMode === "daily" && <label><span>运行时间</span><input type="time" value={analysisTaskEditor.preferredLocalTime || "09:00"} onChange={(event) => setAnalysisTaskEditor({ ...analysisTaskEditor, preferredLocalTime: event.target.value })} /></label>}
                    </div>
                    <fieldset className="analysis-task-outputs"><legend>分析后执行</legend>
                      {(analysisTaskEditor.targetKind === "direct" ? [["customer_profile", "更新客户画像"], ["conversation_summary", "保存会话摘要"], ["followup_task", "建立跟进任务"], ["engagement_plan", "生成待发送任务"]] : [["group_insight", "保存群聊洞察"], ["conversation_summary", "保存群聊摘要"]]).map(([value, label]) => <label key={value}><input type="checkbox" checked={analysisTaskEditor.outputs.includes(value)} onChange={(event) => { const outputs = event.target.checked ? [...analysisTaskEditor.outputs, value] : analysisTaskEditor.outputs.filter((item) => item !== value); setAnalysisTaskEditor({ ...analysisTaskEditor, outputs }); }} />{label}</label>)}
                    </fieldset>
                    {analysisTaskEditor.outputs.includes("engagement_plan") && <p className="muted compact">消息会先进入今日报告；用户整体确认后，再由本地执行器按时间发送。</p>}
                    <div className="analysis-task-actions"><button type="button" className="primary-cta" disabled={aiSettingsSaving || !analysisTaskEditor.name.trim() || !analysisTaskEditor.instruction.trim() || analysisTaskEditor.outputs.length === 0} onClick={() => void saveAnalysisTaskEditor()}>保存任务</button></div>
                  </section>
                )}

                <section className="analysis-output-flow" aria-label="诊断结果流向">
                  <h3>诊断后如何安排</h3>
                  <dl>
                    <div><dt>完整诊断</dt><dd>汇总成今日报告，发布后更新客户画像和群聊洞察。</dd></div>
                    <div><dt>明确下一步</dt><dd>直接建立跟进任务，带上对象、依据和建议动作。</dd></div>
                    <div><dt>需要发消息</dt><dd>生成发送任务，随今日报告整体确认后自动进入执行队列。</dd></div>
                  </dl>
                </section>

                {hasEnabledEngagementTask && <details className="writing-rules-settings">
                  <summary><span><strong>回复与策略的写作规则</strong><small>只影响回复草稿，不参与画像诊断</small></span><em>{enabledWritingRules.length} 条启用</em></summary>
                  <div className="writing-rules-head">
                    <p>仅在 AI 生成回复或互动策略时使用。诊断结论仍必须来自消息证据。</p>
                    <label className="skill-import">
                      导入规则
                      <input type="file" accept=".md,.markdown,.txt,text/markdown,text/plain" onChange={(event) => void handleAiSkillFile(event)} />
                    </label>
                  </div>
                  <div className="skill-list">
                    {(aiSettings?.writingRules || []).map((skill) => {
                      const enabled = aiSettings?.enabledRuleIds.includes(skill.id) ?? false;
                      return (
                        <article className={enabled ? "skill-row is-enabled" : "skill-row"} key={skill.id}>
                          <label>
                            <input type="checkbox" checked={enabled} disabled={aiSettingsSaving} onChange={() => void toggleAiSkill(skill.id)} />
                            <span><strong>{skill.name}</strong><small>{skill.description}</small></span>
                          </label>
                          <div>{!skill.builtin && <button type="button" disabled={aiSettingsSaving} onClick={() => void removeCustomAiSkill(skill.id)}>移除</button>}</div>
                        </article>
                      );
                    })}
                  </div>
                </details>}
              </>
            )}
            {aiSkillError && <p className="error-text">{humanizeRuntimeError(aiSkillError)}</p>}
            {aiSkillNotice && <p className="import-success">{aiSkillNotice}</p>}
            {aiSettingsError && <p className="error-text">{humanizeRuntimeError(aiSettingsError)}</p>}
            {connection && (
              <details id="mcp" className="settings-mcp-block">
                <summary><span><strong>MCP 连接</strong><small>外部 AI 用此地址连接 wxflow</small></span><em>仅本机</em></summary>
                <div className="connection-field"><span>Endpoint</span><code>{connection.endpoint}</code></div>
                <div className="connection-field token-field">
                  <span>访问 Token</span>
                  <code>{tokenVisible ? connection.token : "••••••••••••••••"}</code>
                  <div className="token-actions">
                    <button type="button" onClick={() => setTokenVisible((visible) => !visible)}>{tokenVisible ? "隐藏 Token" : "显示 Token"}</button>
                    <button type="button" onClick={copyToken}>复制 Token</button>
                    <button type="button" onClick={() => void copyAiText(JSON.stringify({ mcpServers: { wxflow: { type: "http", url: connection.endpoint, headers: { Authorization: "Bearer " + connection.token } } } }, null, 2), "mcp-config")}>{aiCopied === "mcp-config" ? "配置已复制" : "复制客户端配置"}</button>
                  </div>
                </div>
              </details>
            )}
          </section>

          <section className="work-panel report-notification-settings" hidden={settingsSection !== "notifications"}>
            <div className="panel-title-row">
              <div><h2>报告通知</h2></div>
            </div>
            {!reportNotificationSettings ? (
              <p className="panel-empty">{accounts.length ? "正在读取通知设置…" : "请先连接微信账号。"}</p>
            ) : (
              <div className="notification-settings-form">
                <label>
                  <span>微信账号</span>
                  <select value={reportNotificationSettings.accountId} onChange={(event) => void loadReportNotificationSettings(event.target.value)}>
                    {accounts.map((account) => <option key={account.id} value={account.id}>{friendlyAccountName(account.displayName, account.sourceAccountId)}</option>)}
                  </select>
                </label>
                <label className="notification-toggle-row">
                  <span><strong>启用远程通知</strong><small>外部 AI 完成日报、以及日报发布后发送。</small></span>
                  <input type="checkbox" checked={reportNotificationSettings.enabled} onChange={(event) => setReportNotificationSettings({ ...reportNotificationSettings, enabled: event.target.checked })} />
                </label>
                <label>
                  <span>通知渠道</span>
                  <select value={reportNotificationSettings.channel} onChange={(event) => setReportNotificationSettings({ ...reportNotificationSettings, channel: event.target.value as ReportNotificationSettings["channel"] })}>
                    <option value="generic">通用 Webhook</option>
                    <option value="feishu">飞书群机器人</option>
                    <option value="dingtalk">钉钉群机器人</option>
                    <option value="wecom">企业微信群机器人</option>
                  </select>
                </label>
                <label>
                  <span>Webhook 地址</span>
                  <input type="url" placeholder="https://…" value={reportNotificationSettings.webhookUrl} onChange={(event) => setReportNotificationSettings({ ...reportNotificationSettings, webhookUrl: event.target.value })} />
                </label>
                <label className="notification-toggle-row">
                  <span><strong>通知中包含报告全文</strong><small>默认只发送状态和摘要；客户内容不会外传。</small></span>
                  <input type="checkbox" checked={reportNotificationSettings.includeContent} onChange={(event) => setReportNotificationSettings({ ...reportNotificationSettings, includeContent: event.target.checked })} />
                </label>
                <div className="notification-settings-actions">
                  <button type="button" className="primary-cta" disabled={reportNotificationSaving} onClick={() => void saveReportNotificationSettings()}>{reportNotificationSaving ? "保存中…" : "保存"}</button>
                </div>
              </div>
            )}
            {reportNotificationNotice && <p className="import-success">{reportNotificationNotice}</p>}
            {reportNotificationError && <p className="error-text">{humanizeRuntimeError(reportNotificationError)}</p>}
          </section>

          <details className="engine-utilities" open hidden={settingsSection !== "advanced"}>
            <summary>本机工具</summary>
            <div className="panel-grid engine-utility-grid">
              <section id="runtime" className="status-panel">
                <div className="section-heading">
                  <div><h2>本地服务</h2></div>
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
                ) : <p className="muted">正在读取本地服务状态…</p>}
              </section>

              {connection && (
                <section id="mcp" className="connection-panel">
                  <div className="section-heading">
                    <div><h2>本地 MCP 连接</h2></div>
                    <span className="connection-state">仅本机</span>
                  </div>
                  <div className="connection-field"><span>Endpoint</span><code>{connection.endpoint}</code></div>
                  <div className="connection-field token-field">
                    <span>访问 Token</span>
                    <code>{tokenVisible ? connection.token : "••••••••••••••••"}</code>
                    <div className="token-actions">
                      <button type="button" onClick={() => setTokenVisible((visible) => !visible)}>{tokenVisible ? "隐藏 Token" : "显示 Token"}</button>
                      <button type="button" onClick={copyToken}>复制 Token</button>
                      <button type="button" onClick={() => void copyAiText(JSON.stringify({ mcpServers: { wxflow: { type: "http", url: connection.endpoint, headers: { Authorization: "Bearer " + connection.token } } } }, null, 2), "mcp-config")}>{aiCopied === "mcp-config" ? "配置已复制" : "复制客户端配置"}</button>
                    </div>
                  </div>
                </section>
              )}
            </div>
            <section id="import" className="import-panel compact-import-panel">
              <div className="section-heading">
                <div><h2>导入 JSON Bundle</h2></div>
                <label className={importing ? "import-button disabled" : "import-button"}>
                  {importing ? "正在导入…" : "选择 JSON 文件"}
                  <input type="file" accept=".json,application/json" disabled={importing} onChange={handleImport} />
                </label>
              </div>
              <p className="import-description">校验 wxflow JSON Bundle v1 后写入本机 SQLite，不上传也不修改微信原始数据。</p>
              {importMessage && <p className="import-success">{importMessage}</p>}
              {importError && <p className="error-text">{importError}</p>}
            </section>
          </details>

          <section id="native" className="status-panel providers-panel" hidden={settingsSection !== "wechat"}>
            <div className="section-heading">
              <div><h2>微信账号</h2></div>
              <div className="source-actions">
                <button type="button" disabled={discovering} onClick={scanWechatData}>
                  {discovering ? "扫描中…" : usesWindowsCurrentWechat ? "扫描当前微信" : "重新扫描"}
                </button>
                {usesMacCloneKeyCapture && (
                  <button type="button" disabled={cloningKey || capturingKey || encryptedDatabaseKeysReady} onClick={() => void captureWechatDatabaseKeyViaClone()}>
                    {cloningKey ? "自动捕获流程进行中…" : encryptedDatabaseKeysReady ? savedDatabaseKeyCount > 0 ? "本机密钥已加载，无需重新登录" : "数据库密钥已就绪" : "首次捕获并保存密钥"}
                  </button>
                )}
              </div>
            </div>
            {usesMacCloneKeyCapture ? (
              <>
                <p className="import-description">密钥保存后会在后续启动时自动加载，无需重复登录。</p>
                <details className="key-capture-details" open={cloningKey}>
                  <summary>密钥捕获详情</summary>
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
                        const marker = status === "done" ? "已" : status === "failed" ? "!" : String(index + 1);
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
                      仅首次捕获或密钥失效时需要完全退出微信（⌘Q）。自动点击需要 macOS 辅助功能授权。
                    </p>
                  </div>
                  <div className="key-clone-legacy">
                    <span>手动捕获</span>
                    <button type="button" disabled={capturingKey || cloningKey} onClick={() => void captureWechatDatabaseKey()}>
                      {capturingKey ? "等待管理员授权并捕获密钥…" : "管理员授权捕获"}
                    </button>
                  </div>
                </details>
              </>
            ) : usesWindowsCurrentWechat ? (
              <div className="platform-scan-note">
                <strong>直接读取当前官方微信</strong>
                <p>只扫描当前用户的微信数据目录，不启动副本、不重签微信，也不要求重新登录。</p>
                <small>已保存密钥会先校验并直接复用；只有首次使用或密钥失效时，才会在你点击后只读扫描当前微信进程。</small>
                <button type="button" disabled={capturingKey || encryptedDatabaseKeysReady} onClick={() => void captureWechatDatabaseKey()}>
                  {capturingKey ? "正在读取并校验密钥…" : encryptedDatabaseKeysReady ? savedDatabaseKeyCount > 0 ? "本机密钥已加载" : "数据库密钥已就绪" : "获取并保存数据库密钥"}
                </button>
              </div>
            ) : hostPlatform ? (
              <p className="import-description">当前平台只扫描已有微信数据，不会启动临时微信副本。</p>
            ) : (
              <p className="import-description">正在识别当前平台…</p>
            )}
            <details className="native-diagnostics">
              <summary>诊断</summary>
              <div className="native-diagnostic-actions">
                <button type="button" disabled={checkingKeyReadiness} onClick={() => void checkKeyAcquisitionReadiness()}>{checkingKeyReadiness ? "检测中…" : "检测密钥环境"}</button>
                <button type="button" disabled={runningDoctor} onClick={() => void runWechatDoctor()}>{runningDoctor ? "诊断中…" : "生成诊断报告"}</button>
              </div>
            </details>
            {keyCaptureError && <p className="error-text">{keyCaptureError}</p>}
            {keyCaptureResult && (
              <div className="schema-report">
                <strong>已捕获并通过数据库校验 · 账号 {keyCaptureResult.verifiedAccountId}</strong>
                <small>
                  目标 {keyCaptureResult.targetKind} · {keyCaptureResult.targetModule} @ {keyCaptureResult.targetAddress} · PID {keyCaptureResult.pid} · 耗时 {keyCaptureResult.elapsedMs} ms
                </small>
                <small>
                  已用 {keyCaptureResult.verifiedDatabase} 校验成功（共发现 {keyCaptureResult.encryptedDatabaseCount} 个加密或未知格式数据库）；已将密钥候选填充到该账号的加密数据库输入框，请点击「同步聊天与联系人」完成导入。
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
            {discoveryError && <p className="error-text">{humanizeRuntimeError(discoveryError)}</p>}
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
            {nativeAccounts.length === 0 ? (
              <p className="muted">未发现微信账号</p>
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
                        disabled={nativeImporting !== null || nativeContactImporting !== null}
                        onClick={() => void importNativeWechatAccount(account)}
                      >
                        {nativeImporting === account.accountPath ? "正在同步聊天与联系人…" : "同步聊天与联系人"}
                      </button>
                      {nativeImportErrors[account.accountPath] && <small className="error-text">{nativeImportErrors[account.accountPath]}</small>}
                      <button
                        type="button"
                        disabled={nativeContactImporting !== null}
                        onClick={() => void importNativeWechatContacts(account)}
                      >
                        {nativeContactImporting === account.accountPath ? "正在同步联系人…" : "仅重新同步联系人资料"}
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

        {trackingSetupOpen && (
          <div className="tracking-setup-backdrop" role="presentation">
            <section className="tracking-setup" role="dialog" aria-modal="true" aria-labelledby="tracking-setup-title">
              <header className="tracking-setup-head">
                <div>
                  <span>{friendlyAccountName(trackingSetupAccount?.displayName, trackingSetupAccount?.sourceAccountId)}</span>
                  <h1 id="tracking-setup-title">选择要持续跟踪的对象</h1>
                  <p>只选真正需要关注的客户和群聊。后续分析会形成画像、群聊洞察和策略草稿，全部由你审核。</p>
                </div>
                <button type="button" className="tracking-setup-close" aria-label="稍后设置" onClick={() => setTrackingSetupOpen(false)}>×</button>
              </header>

              <div className="tracking-setup-tabs" role="tablist" aria-label="跟踪对象类型">
                <button type="button" role="tab" aria-selected={trackingTargetKind === "direct"} className={trackingTargetKind === "direct" ? "active" : ""} onClick={() => setTrackingTargetKind("direct")}>客户 <span>{trackingTargets.filter((target) => target.conversationType === "direct").length}</span></button>
                <button type="button" role="tab" aria-selected={trackingTargetKind === "group"} className={trackingTargetKind === "group" ? "active" : ""} onClick={() => setTrackingTargetKind("group")}>群聊 <span>{trackingTargets.filter((target) => target.conversationType === "group").length}</span></button>
              </div>

              <div className="tracking-target-toolbar">
                <label className="tracking-target-search">
                  <span>查找{trackingTargetKind === "direct" ? "客户" : "群聊"}</span>
                  <input type="search" value={trackingTargetSearch} onChange={(event) => setTrackingTargetSearch(event.target.value)} placeholder={trackingTargetKind === "direct" ? "输入备注或昵称" : "输入群聊名称"} />
                </label>
                <label className="tracking-selected-filter">
                  <input type="checkbox" checked={trackingOnlySelected} onChange={(event) => setTrackingOnlySelected(event.target.checked)} />
                  只看已选
                </label>
              </div>

              {trackingError && <p className="error-text tracking-setup-error">{trackingError}</p>}
              <div className="tracking-target-list">
                {visibleTrackingTargets.length > 0 ? visibleTrackingTargets.map((target) => (
                  <label className="tracking-target-row" key={target.conversationId}>
                    <input type="checkbox" checked={trackingSelection.has(target.conversationId)} onChange={() => toggleTrackingTarget(target.conversationId)} />
                    <ConversationAvatar id={target.conversationId} title={friendlyConversationName(target.title, target.conversationType)} conversationType={target.conversationType} avatarUrl={target.avatarUrl} />
                    <span className="tracking-target-copy">
                      <strong>{friendlyConversationName(target.title, target.conversationType)}</strong>
                      <small>{target.wechatAlias ? `微信号 ${target.wechatAlias} · ` : ""}{formatCompactCount(target.messageCount)} 条消息 · 最近活跃 {formatRelativeTime(target.lastMessageAt)}</small>
                    </span>
                    <em>{trackingSelection.has(target.conversationId) ? "已选择" : ""}</em>
                  </label>
                )) : (
                  <div className="tracking-target-empty">
                    <strong>{trackingOnlySelected ? "当前分类还没有已选对象" : trackingTargetSearch ? "没有匹配结果" : trackingTargetKind === "direct" ? "没有可选客户" : "没有可选群聊"}</strong>
                    <p>{trackingOnlySelected ? "关闭“只看已选”继续选择。" : trackingTargetSearch ? "换个关键词试试。" : "连接并同步相应聊天记录后，再回来选择。"}</p>
                    {trackingOnlySelected ? <button type="button" onClick={() => setTrackingOnlySelected(false)}>查看全部</button> : trackingTargetSearch ? <button type="button" onClick={() => setTrackingTargetSearch("")}>清除搜索</button> : <button type="button" onClick={() => { setTrackingSetupOpen(false); setActiveView("engine"); }}>打开设置</button>}
                  </div>
                )}
              </div>

              <footer className="tracking-setup-footer">
                <div><strong>已选 {trackingSelection.size} 个</strong><span>{setupCustomerCount} 位客户 · {setupGroupCount} 个群聊</span></div>
                <div>
                  <button type="button" onClick={() => setTrackingSetupOpen(false)}>稍后设置</button>
                  <button type="button" className="primary-cta" disabled={trackingSaving || (!hadTrackedTargets && trackingSelection.size === 0)} onClick={() => void saveTrackingSelection()}>{trackingSaving ? "保存中…" : hadTrackedTargets ? "保存设置" : "开始跟踪"}</button>
                </div>
              </footer>
            </section>
          </div>
        )}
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
