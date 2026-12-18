import { useEffect, useState, type ChangeEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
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
  lastSyncAt: string | null;
  lastSyncError: string | null;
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

export default function App() {
  const [status, setStatus] = useState<ServiceStatus | null>(null);
  const [connection, setConnection] = useState<McpConnectionInfo | null>(null);
  const [tokenVisible, setTokenVisible] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [importMessage, setImportMessage] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const [accounts, setAccounts] = useState<AccountSummary[]>([]);
  const [nativeAccounts, setNativeAccounts] = useState<WeChatAccountDiscovery[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [discoveryError, setDiscoveryError] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([
      invoke<ServiceStatus>("get_service_status"),
      invoke<McpConnectionInfo>("get_mcp_connection_info"),
      invoke<AccountSummary[]>("list_accounts"),
      invoke<WeChatAccountDiscovery[]>("discover_wechat_accounts"),
    ])
      .then(([nextStatus, nextConnection, nextAccounts, discoveredAccounts]) => {
        setStatus(nextStatus);
        setConnection(nextConnection);
        setAccounts(nextAccounts);
        setNativeAccounts(discoveredAccounts);
      })
      .catch((reason: unknown) => {
        setError(reason instanceof Error ? reason.message : String(reason));
      });
  }, []);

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

  const copyToken = async () => {
    if (!connection) return;
    try {
      await navigator.clipboard.writeText(connection.token);
    } catch {
      setError("复制失败，请手动选择并复制本地 MCP Token。");
    }
  };

  return (
    <main className="shell">
      <header className="topbar">
        <div className="brand-mark">w</div>
        <div>
          <div className="brand-name">wxflow</div>
          <div className="brand-caption">LOCAL WECHAT WORKSPACE</div>
        </div>
        <span className="local-pill">本地模式</span>
      </header>

      <section className="welcome">
        <p className="eyebrow">YOUR CONVERSATION WORKSPACE</p>
        <h1>让每段沟通，都有迹可循。</h1>
        <p className="intro">
          在本机整理会话、理解客户需求，并持续积累有证据来源的客户记忆。
        </p>
      </section>

      <section className="status-panel">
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
        <section className="connection-panel">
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
            <button type="button" onClick={() => setTokenVisible((visible) => !visible)} aria-label={tokenVisible ? "隐藏 Token" : "显示 Token"}>
              {tokenVisible ? "隐藏 Token" : "显示 Token"}
            </button>
            <button type="button" onClick={copyToken}>复制 Token</button>
          </div>
          <p className="connection-note">
            Token 保存在本机应用数据目录的 mcp.token 文件中。不要分享给其他人。
          </p>
        </section>
      )}

      <section className="import-panel">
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

      <section className="status-panel accounts-panel">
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
                  <strong>{account.displayName || account.sourceAccountId}</strong>
                  <span>{account.sourceType} · 实例 {account.sourceInstanceId} · {account.sourceAccountId}</span>
                </div>
                <span className={account.syncState === "completed" ? "account-state complete" : account.syncState === "failed" ? "account-state failed" : "account-state"}>{account.syncState}</span>
                {account.lastSyncError && <p className="error-text account-error">{account.lastSyncError}</p>}
              </article>
            ))}
          </div>
        )}
      </section>

      <section className="status-panel providers-panel">
        <div className="section-heading">
          <div><p className="eyebrow">NATIVE WECHAT ENGINE</p><h2>本机微信数据发现</h2></div>
          <button type="button" disabled={discovering} onClick={scanWechatData}>
            {discovering ? "扫描中…" : "重新扫描"}
          </button>
        </div>
        <p className="import-description">
          wxflow 正在直接识别本机微信账号目录和数据库文件。当前阶段只做文件发现与只读清点，不读取密钥、不修改微信数据。
        </p>
        {discoveryError && <p className="error-text">{discoveryError}</p>}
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
                  <small>
                    {account.databases.filter((db) => db.format === "plain_sqlite").length} 个明文 SQLite；
                    {account.databases.filter((db) => db.format === "encrypted_or_unknown").length} 个加密或未知格式；
                    {account.databases.filter((db) => db.format === "unreadable").length} 个不可读取
                  </small>
                </div>
                <div className="provider-meta">
                  <span className="provider-enabled">已发现</span>
                  <span>待接入解密引擎</span>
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
                  </div>
                ))}
              </div>
            ))}
          </details>
        )}
      </section>

      <section className="next-step">
        <div className="next-icon">01</div>
        <div>
          <h3>连接微信数据源</h3>
          <p>自研数据引擎第一阶段已开始：本机账号目录发现与数据库清点。下一阶段实现密钥获取、只读解密和表结构识别。</p>
        </div>
        <span className="coming-soon">待接入</span>
      </section>

      <footer>数据默认保存在此设备 · 无需注册 · 不会自动发送消息</footer>
    </main>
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
