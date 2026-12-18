//! Owned child-process transport for provider sidecars.
//! Callers must resolve executables from adapter-owned bundled resources.
use std::{path::Path, process::Stdio, time::Duration};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{io::{AsyncBufRead, AsyncWriteExt, BufReader}, process::{Child, ChildStdin, ChildStdout, Command}, sync::Mutex, time::timeout};
use uuid::Uuid;

const VERSION: u32 = 1;
const MAX_FRAME: usize = 1024 * 1024;
const START_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    protocol_version: u32,
    request_id: &'a str,
    instance_id: &'a str,
    operation: &'a str,
    payload: Value,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    protocol_version: u32,
    request_id: String,
    instance_id: String,
    result: Option<Value>,
    error: Option<RemoteError>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteError { code: Option<String>, message: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hello {
    protocol_version: u32,
    provider_type: String,
    instance_id: String,
    process_id: u32,
    provider_version: String,
    supported_operations: Vec<String>,
    #[allow(dead_code)]
    capabilities: Value,
}

#[derive(Debug, thiserror::Error)]
pub enum SidecarError {
    #[error("sidecar I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("sidecar protocol error: {0}")]
    Protocol(String),
    #[error("sidecar timeout: {0}")]
    Timeout(&'static str),
    #[error("sidecar closed its output")]
    Closed,
    #[error("provider error ({code}): {message}")]
    Remote { code: String, message: String },
}

pub(crate) struct SidecarProcess {
    instance_id: String,
    provider_type: String,
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    stdout: Mutex<BufReader<ChildStdout>>,
    _stderr_drain: tokio::task::JoinHandle<()>,
    operations: Vec<String>,
    io_lock: Mutex<()>,
    _hello: Hello,
}

impl SidecarProcess {
    /// The executable path must come from the adapter's bundled-resource resolver,
    /// never from config_json, command arguments supplied by the frontend, or a shell.
    pub(crate) async fn spawn(executable: &Path, args: &[String], provider_type: &str, instance_id: &str) -> Result<Self, SidecarError> {
        let mut child = Command::new(executable)
            .args(args)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .kill_on_drop(true).spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| SidecarError::Protocol("stdin pipe unavailable".into()))?;
        let stdout = child.stdout.take().ok_or_else(|| SidecarError::Protocol("stdout pipe unavailable".into()))?;
        let mut stderr = child.stderr.take().ok_or_else(|| SidecarError::Protocol("stderr pipe unavailable".into()))?;
        let stderr_drain = tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buffer = [0_u8; 4096];
            loop {
                match stderr.read(&mut buffer).await { Ok(0) | Err(_) => break, Ok(_) => {} }
            }
        });
        let mut process = Self {
            instance_id: instance_id.to_owned(), provider_type: provider_type.to_owned(),
            child: Mutex::new(child), stdin: Mutex::new(Some(stdin)),
            stdout: Mutex::new(BufReader::new(stdout)), _stderr_drain: stderr_drain,
            operations: Vec::new(),
            io_lock: Mutex::new(()),
            _hello: Hello { protocol_version: 0, provider_type: String::new(), instance_id: String::new(),
                process_id: 0, provider_version: String::new(), supported_operations: Vec::new(), capabilities: Value::Null },
        };
        let hello_value = timeout(START_TIMEOUT, process.request_inner("provider.hello", Value::Null))
            .await.map_err(|_| SidecarError::Timeout("startup/hello"))??;
        let hello: Hello = serde_json::from_value(hello_value)
            .map_err(|e| SidecarError::Protocol(format!("invalid hello payload: {e}")))?;
        if hello.protocol_version != VERSION || hello.provider_type != process.provider_type
            || hello.instance_id != process.instance_id || hello.process_id == 0
            || hello.provider_version.trim().is_empty() {
            let _ = process.terminate().await;
            return Err(SidecarError::Protocol("hello identity, version, or process metadata invalid".into()));
        }
        process.operations = hello.supported_operations.clone();
        process._hello = hello;
        Ok(process)
    }

    pub(crate) fn supported_operations(&self) -> &[String] { &self.operations }

    pub(crate) async fn request(&self, operation: &str, payload: Value) -> Result<Value, SidecarError> {
        if operation != "provider.hello" && !self.operations.iter().any(|item| item == operation) {
            return Err(SidecarError::Protocol(format!("operation not advertised: {operation}")));
        }
        timeout(REQUEST_TIMEOUT, self.request_inner(operation, payload))
            .await.map_err(|_| SidecarError::Timeout("request"))?
    }

    pub(crate) async fn health_check(&self) -> Result<Value, SidecarError> {
        timeout(Duration::from_secs(5), self.request_inner("health.check", Value::Null))
            .await.map_err(|_| SidecarError::Timeout("health check"))?
    }

    async fn request_inner(&self, operation: &str, payload: Value) -> Result<Value, SidecarError> {
        let _serial = self.io_lock.lock().await;
        let request_id = Uuid::new_v4().to_string();
        let request = Request { protocol_version: VERSION, request_id: &request_id,
            instance_id: &self.instance_id, operation, payload };
        let mut frame = serde_json::to_vec(&request).map_err(|e| SidecarError::Protocol(e.to_string()))?;
        if frame.len() > MAX_FRAME { return Err(SidecarError::Protocol("outbound frame exceeds 1 MiB".into())); }
        frame.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin.as_mut().ok_or(SidecarError::Closed)?.write_all(&frame).await?;
        stdin.as_mut().ok_or(SidecarError::Closed)?.flush().await?;
        drop(stdin);
        // The stdout mutex serializes requests: one in-flight request per provider instance.
        let mut stdout = self.stdout.lock().await;
        let bytes = read_bounded_line(&mut *stdout).await?;
        let response: Response = serde_json::from_slice(&bytes)
            .map_err(|e| SidecarError::Protocol(format!("malformed response JSON: {e}")))?;
        if response.protocol_version != VERSION || response.request_id != request_id
            || response.instance_id != self.instance_id {
            return Err(SidecarError::Protocol("response identity mismatch or unsolicited response".into()));
        }
        match (response.result, response.error) {
            (Some(value), None) => Ok(value),
            (None, Some(error)) => Err(SidecarError::Remote {
                code: error.code.unwrap_or_else(|| "provider_error".into()), message: error.message }),
            _ => Err(SidecarError::Protocol("response must contain exactly one of result or error".into())),
        }
    }

    pub(crate) async fn shutdown(&self) -> Result<(), SidecarError> {
        let _ = timeout(STOP_TIMEOUT, self.request_inner("provider.shutdown", Value::Null))
            .await.map_err(|_| SidecarError::Timeout("shutdown acknowledgement"))??;
        self.terminate().await
    }

    async fn terminate(&self) -> Result<(), SidecarError> {
        self.stdin.lock().await.take();
        let mut child = self.child.lock().await;
        match timeout(STOP_TIMEOUT, child.wait()).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(SidecarError::Io(error)),
            Err(_) => { child.start_kill()?; let _ = child.wait().await; Ok(()) }
        }
    }
}

async fn read_bounded_line<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Vec<u8>, SidecarError> {
    use tokio::io::AsyncBufReadExt;
    let mut frame = Vec::with_capacity(1024);
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() { return Err(SidecarError::Closed); }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let count = newline.map(|index| index + 1).unwrap_or(available.len());
        if frame.len() + count > MAX_FRAME {
            return Err(SidecarError::Protocol("inbound frame exceeds 1 MiB".into()));
        }
        frame.extend_from_slice(&available[..count]);
        reader.consume(count);
        if newline.is_some() {
            if frame.last() == Some(&b'\n') { frame.pop(); }
            if frame.last() == Some(&b'\r') { frame.pop(); }
            return Ok(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn reads_json_line() {
        let mut reader = BufReader::new(&b"{\"ok\":true}\n"[..]);
        assert_eq!(read_bounded_line(&mut reader).await.unwrap(), br#"{"ok":true}"#);
    }
    #[tokio::test]
    async fn rejects_oversized_frame() {
        let input = vec![b'x'; MAX_FRAME + 1];
        let mut reader = BufReader::new(&input[..]);
        assert!(matches!(read_bounded_line(&mut reader).await, Err(SidecarError::Protocol(_))));
    }
}
