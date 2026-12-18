import { useEffect, useState, type ChangeEvent, type FormEvent } from "react";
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

type WeFlowSyncResult = {
  provider: ProviderInstance;
  report: SyncReport;
};

type ProviderPlatform = "windows-x64" | "macos-intel" | "macos-arm64" | "any";
type ProviderInstance = {
  id: string;
  sourceType: string;
  displayName: string;
  platform: ProviderPlatform;
  lifecycleState: string;
  enabled: boolean;
  configJson: string;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
  lastStartedAt: string | null;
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
  const [providers, setProviders] = useState<ProviderInstance[]>([]);
  const [providerType, setProviderType] = useState("weflow-cli");
  const [weflowEndpoint, setWeFlowEndpoint] = useState("http://127.0.0.1:18108");
  const [weflowAccountId, setWeFlowAccountId] = useState("");
  const [weflowTokens, setWeFlowTokens] = useState<Record<string, string>>({});
  const [providerName, setProviderName] = useState("");
  const [providerPlatform, setProviderPlatform] = useState<ProviderPlatform>("any");
  const [providerBusy, setProviderBusy] = useState(false);
  const [providerError, setProviderError] = useState<string | null>(null);
  const [providerMessage, setProviderMessage] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([
      invoke<ServiceStatus>("get_service_status"),
      invoke<McpConnectionInfo>("get_mcp_connection_info"),
      invoke<AccountSummary[]>("list_accounts"),
      invoke<ProviderInstance[]>("list_provider_instances"),
      invoke<ProviderPlatform>("get_host_platform"),
    ])
      .then(([nextStatus, nextConnection, nextAccounts, nextProviders, hostPlatform]) => {
        setStatus(nextStatus);
        setConnection(nextConnection);
        setAccounts(nextAccounts);
        setProviders(nextProviders);
        setProviderPlatform(hostPlatform);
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
      setProviders(await invoke<ProviderInstance[]>("list_provider_instances"));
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

  const createProvider = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setProviderBusy(true);
    setProviderError(null);
    setProviderMessage(null);
    try {
      await invoke<ProviderInstance>("create_provider_instance", {
        sourceType: providerType.trim(),
        displayName: providerName.trim(),
        platform: providerPlatform,
        configJson: providerType.trim() === "weflow-cli"
          ? JSON.stringify({ endpoint: weflowEndpoint.trim(), account_id: weflowAccountId.trim() })
          : "{}",
      });
      setProviders(await invoke<ProviderInstance[]>("list_provider_instances"));
      setProviderName("");
      setProviderMessage(providerType.trim() === "weflow-cli"
        ? "WeFlow 实例配置已保存。填入该实例的本地 API Token 后即可执行只读同步。"
        : "数据源实例配置已保存；该类型目前仅登记配置，尚未接入运行时。");
    } catch (reason) {
      setProviderError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setProviderBusy(false);
    }
  };

  const toggleProvider = async (provider: ProviderInstance) => {
    setProviderBusy(true);
    setProviderError(null);
    setProviderMessage(null);
    try {
      await invoke<ProviderInstance>("set_provider_instance_enabled", {
        sourceType: provider.sourceType,
        id: provider.id,
        enabled: !provider.enabled,
      });
      setProviders(await invoke<ProviderInstance[]>("list_provider_instances"));
      setProviderMessage("实例启用状态已更新。");
    } catch (reason) {
      setProviderError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setProviderBusy(false);
    }
  };


  const syncWeFlow = async (provider: ProviderInstance) => {
    const apiToken = (weflowTokens[provider.id] || "").trim();
    if (!apiToken) {
      setProviderError("请先输入该 WeFlow 实例的 API Token。");
      return;
    }
    setProviderBusy(true);
    setProviderError(null);
    setProviderMessage(null);
    try {
      const result = await invoke<WeFlowSyncResult>("sync_weflow_provider", {
        sourceInstanceId: provider.id,
        apiToken,
      });
      setProviders(await invoke<ProviderInstance[]>("list_provider_instances"));
      setAccounts(await invoke<AccountSummary[]>("list_accounts"));
      const report = result.report;
      setProviderMessage(`WeFlow 同步完成：${report.accountsSucceeded}/${report.accountsSeen} 个账号成功，${report.accountsFailed} 个失败；${report.contactsSeen} 位联系人、${report.conversationsSeen} 个会话、${report.messagesSeen} 条消息。`);
    } catch (reason) {
      setProviderError(reason instanceof Error ? reason.message : String(reason));
      setProviders(await invoke<ProviderInstance[]>("list_provider_instances"));
    } finally {
      setProviderBusy(false);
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
          <div><p className="eyebrow">SOURCE PROVIDERS</p><h2>数据源实例</h2></div>
          <span className="connection-state">{providers.length} 个实例</span>
        </div>
        <p className="import-description">
          WeFlow CLI 实例可连接本机只读 API 并同步消息；每个微信账号建议使用独立 WeFlow profile 和端口。其他 Provider 目前仍只登记配置。
        </p>
        <form className="provider-form" onSubmit={createProvider}>
          <label>
            <span>数据源类型</span>
            <input value={providerType} onChange={(event) => setProviderType(event.target.value)} required maxLength={64} placeholder="例如 wxauto" />
          </label>
          <label>
            <span>实例名称</span>
            <input value={providerName} onChange={(event) => setProviderName(event.target.value)} required maxLength={100} placeholder="例如 微信工作号" />
          </label>
          {providerType.trim() === "weflow-cli" && (
            <>
              <label>
                <span>WeFlow API 地址</span>
                <input value={weflowEndpoint} onChange={(event) => setWeFlowEndpoint(event.target.value)} required placeholder="http://127.0.0.1:18108" />
              </label>
              <label>
                <span>微信 wxid</span>
                <input value={weflowAccountId} onChange={(event) => setWeFlowAccountId(event.target.value)} required placeholder="wxid_..." />
              </label>
              <p className="muted">先在 WeFlow CLI 启动本地 API：weflow serve --api-only --host 127.0.0.1 --port 18108 --api-token …。Token 只在本次运行中使用，不写入 wxflow 数据库。</p>
            </>
          )}
          <label>
            <span>目标平台</span>
            <select value={providerPlatform} onChange={(event) => setProviderPlatform(event.target.value as ProviderPlatform)}>
              <option value="windows-x64">Windows x64</option>
              <option value="macos-intel">macOS Intel</option>
              <option value="macos-arm64">macOS Apple Silicon</option>
              <option value="any">跨平台 / 文件导入</option>
            </select>
          </label>
          <button type="submit" disabled={providerBusy || !providerType.trim() || !providerName.trim() || (providerType.trim() === "weflow-cli" && (!weflowEndpoint.trim() || !weflowAccountId.trim()))}>
            {providerBusy ? "处理中…" : "添加数据源实例"}
          </button>
        </form>
        {providerMessage && <p className="import-success">{providerMessage}</p>}
        {providerError && <p className="error-text">{providerError}</p>}
        {providers.length === 0 ? (
          <p className="muted">尚未登记独立数据源实例。导入历史账号时也会自动建立对应的 legacy 实例记录。</p>
        ) : (
          <div className="provider-list">
            {providers.map((provider) => (
              <article className="provider-row" key={provider.sourceType + "/" + provider.id}>
                <div className="provider-main">
                  <strong>{provider.displayName}</strong>
                  <span>{provider.sourceType} · {provider.platform} · {provider.id}</span>
                  {provider.lastError && <small className="error-text">{provider.lastError}</small>}
                  {provider.sourceType === "weflow-cli" && (
                    <input
                      type="password"
                      aria-label={provider.displayName + " WeFlow API Token"}
                      placeholder="输入本地 WeFlow API Token（仅保存在当前界面内存）"
                      value={weflowTokens[provider.id] || ""}
                      onChange={(event) => setWeFlowTokens((current) => ({ ...current, [provider.id]: event.target.value }))}
                    />
                  )}
                </div>
                <div className="provider-meta">
                  <span className={provider.enabled ? "provider-enabled" : "provider-disabled"}>{provider.enabled ? "已启用" : "已禁用"}</span>
                  <span>{provider.lifecycleState}</span>
                  {provider.sourceType === "weflow-cli" && (
                    <button type="button" disabled={providerBusy || !provider.enabled || !(weflowTokens[provider.id] || "").trim()} onClick={() => syncWeFlow(provider)}>
                      {providerBusy ? "同步中…" : "只读同步"}
                    </button>
                  )}
                  <button type="button" disabled={providerBusy} onClick={() => toggleProvider(provider)}>
                    {provider.enabled ? "禁用配置" : "启用配置"}
                  </button>
                </div>
              </article>
            ))}
          </div>
        )}
      </section>

      <section className="next-step">
        <div className="next-icon">01</div>
        <div>
          <h3>连接微信数据源</h3>
          <p>WeFlow CLI 本地只读 API 已有适配器；需在本机先启动 WeFlow 服务。Windows wxauto 独立 Provider 仍待接入。</p>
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
