import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "./styles.css";

type ServiceStatus = {
  state: string;
  mode: string;
  database: string;
  mcp: string;
  mcpEndpoint: string | null;
};

type McpConnectionInfo = {
  endpoint: string;
  token: string;
};

export default function App() {
  const [status, setStatus] = useState<ServiceStatus | null>(null);
  const [connection, setConnection] = useState<McpConnectionInfo | null>(null);
  const [tokenVisible, setTokenVisible] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    Promise.all([
      invoke<ServiceStatus>("get_service_status"),
      invoke<McpConnectionInfo>("get_mcp_connection_info"),
    ])
      .then(([nextStatus, nextConnection]) => {
        setStatus(nextStatus);
        setConnection(nextConnection);
      })
      .catch((reason: unknown) => {
        setError(reason instanceof Error ? reason.message : String(reason));
      });
  }, []);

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

      <section className="next-step">
        <div className="next-icon">01</div>
        <div>
          <h3>连接微信数据源</h3>
          <p>数据适配器尚未接入。确认平台能力后，再启用安全、可追溯的本地读取。</p>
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
