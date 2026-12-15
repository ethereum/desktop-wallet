use std::{
    io::{ErrorKind, Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use alloy_primitives::{B256, Bytes, FixedBytes, hex};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{P256Point, WedgieKeys};

/// The PQ Safe Signer versions this code was tested with.
const SUPPORTED_APPS: &[&str] = &["pqsafe-21"];
const BAUD_RATE: u32 = 115_200;
const READ_POLL: Duration = Duration::from_millis(200);
const HELLO_TIMEOUT: Duration = Duration::from_secs(3);
/// The port drops once about a second after the wedgie powers up.
const OPEN_ATTEMPTS: u32 = 3;
const OPEN_RETRY: Duration = Duration::from_secs(1);

pub(super) trait Port: Read + Write + Send {}

/// A wedgie on USB, running a supported PQ Safe Signer.
pub struct WedgieDevice {
    port: Arc<Mutex<Box<dyn Port>>>,
    next_id: AtomicU64,
    hello: Hello,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Hello {
    pub app: Option<String>,
    pub pq: Option<String>,
    pub pq_scheme: Option<String>,
    pub pq_count: Option<u64>,
    pub pq_curve: Option<P256Point>,
}

/// One answer, with the `@sig` pieces that came before it.
pub(super) struct Answer {
    pub message: Value,
    pub signature: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum WedgieError {
    #[error("no wedgie running PQ Safe Signer found on USB")]
    NotFound,
    #[error("the wedgie runs {0}; supported: {SUPPORTED_APPS:?}")]
    UnsupportedApp(String),
    #[error("the wedgie has no post-quantum and chip key pair yet; make them in PQ Safe Signer")]
    NoKeys,
    #[error("declined on the wedgie")]
    Refused,
    #[error("the wedgie did not answer within {0:?}")]
    Timeout(Duration),
    #[error("the wedgie says: {0}")]
    Device(String),
    #[error("unexpected answer from the wedgie: {0}")]
    Protocol(String),
    #[error("USB: {0}")]
    Io(#[from] std::io::Error),
    #[error("USB: {0}")]
    Serial(#[from] serialport::Error),
}

impl<T: Read + Write + Send> Port for T {}

impl WedgieDevice {
    /// Finds a wedgie running a supported PQ Safe Signer on USB.
    ///
    /// # Errors
    /// [`WedgieError::NotFound`] if no port answers as one, or
    /// [`WedgieError::UnsupportedApp`] if the only wedgie found runs another app or version.
    pub async fn connect() -> Result<Self, WedgieError> {
        tokio::task::spawn_blocking(Self::connect_blocking)
            .await
            .map_err(|error| WedgieError::Protocol(error.to_string()))?
    }

    fn connect_blocking() -> Result<Self, WedgieError> {
        let mut other_app = None;
        for attempt in 0..OPEN_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(OPEN_RETRY);
            }
            for path in candidate_ports() {
                let Ok(port) = serialport::new(&path, BAUD_RATE).timeout(READ_POLL).open() else {
                    continue;
                };
                let Ok(device) = Self::from_port(Box::new(port)) else {
                    continue;
                };
                match device.hello.app.as_deref() {
                    Some(app) if SUPPORTED_APPS.contains(&app) => return Ok(device),
                    Some(app) => other_app = Some(app.to_owned()),
                    None => {}
                }
            }
        }
        Err(other_app.map_or(WedgieError::NotFound, WedgieError::UnsupportedApp))
    }

    pub(super) fn from_port(port: Box<dyn Port>) -> Result<Self, WedgieError> {
        let port = Arc::new(Mutex::new(port));
        let answer = exchange(&port, &json!({"id": 1, "type": "hello"}), 1, HELLO_TIMEOUT)?;
        let hello = serde_json::from_value(answer.message)
            .map_err(|error| WedgieError::Protocol(error.to_string()))?;
        Ok(Self {
            port,
            next_id: AtomicU64::new(2),
            hello,
        })
    }

    #[must_use]
    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    /// The device's two public keys.
    ///
    /// # Errors
    /// [`WedgieError::NoKeys`] if either key is not made yet, or [`WedgieError::Protocol`] if
    /// the post-quantum key is not leanSPHINCS.
    pub fn keys(&self) -> Result<WedgieKeys, WedgieError> {
        if self.hello.pq_scheme.as_deref() != Some("leansphincs") {
            return Err(WedgieError::Protocol(format!(
                "post-quantum scheme {:?}",
                self.hello.pq_scheme
            )));
        }
        let (Some(pq), Some(curve)) = (&self.hello.pq, self.hello.pq_curve) else {
            return Err(WedgieError::NoKeys);
        };
        Ok(WedgieKeys {
            pq: parse_pq(pq)?,
            curve,
        })
    }

    /// Sends `request` with a fresh `id` and waits up to `timeout` for its answer.
    pub(super) async fn request(
        &self,
        mut request: Value,
        timeout: Duration,
    ) -> Result<Answer, WedgieError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        request["id"] = json!(id);
        let port = self.port.clone();
        let answer = tokio::task::spawn_blocking(move || exchange(&port, &request, id, timeout))
            .await
            .map_err(|error| WedgieError::Protocol(error.to_string()))??;
        match answer.message["type"].as_str() {
            Some("refused") => Err(WedgieError::Refused),
            Some("error") => Err(WedgieError::Device(
                answer.message["error"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_owned(),
            )),
            _ => Ok(answer),
        }
    }
}

pub(super) fn parse_pq(text: &str) -> Result<FixedBytes<36>, WedgieError> {
    text.parse()
        .map_err(|_| WedgieError::Protocol(format!("post-quantum key {text:?}")))
}

pub(super) fn parse_hex(value: &Value, field: &str) -> Result<Bytes, WedgieError> {
    value[field]
        .as_str()
        .and_then(|text| hex::decode(text).ok())
        .map(Bytes::from)
        .ok_or_else(|| WedgieError::Protocol(format!("field {field}")))
}

pub(super) fn parse_word(value: &Value, field: &str) -> Result<B256, WedgieError> {
    value[field]
        .as_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| WedgieError::Protocol(format!("field {field}")))
}

fn candidate_ports() -> Vec<String> {
    let prefixes: &[&str] = if cfg!(target_os = "macos") {
        &["cu.usbmodem"]
    } else {
        &["ttyACM"]
    };
    let Ok(entries) = std::fs::read_dir("/dev") else {
        return Vec::new();
    };
    let mut paths: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| prefixes.iter().any(|prefix| name.starts_with(prefix)))
        .map(|name| format!("/dev/{name}"))
        .collect();
    paths.sort();
    paths
}

/// Writes `request` as one line and reads lines until the answer carrying `id`, or an `error`
/// with no `id`. Other lines are the app's logs.
fn exchange(
    port: &Mutex<Box<dyn Port>>,
    request: &Value,
    id: u64,
    timeout: Duration,
) -> Result<Answer, WedgieError> {
    let mut port = port
        .lock()
        .map_err(|_| WedgieError::Protocol("an earlier exchange panicked".into()))?;
    let mut line = request.to_string().into_bytes();
    line.push(b'\n');
    port.write_all(&line)?;
    port.flush()?;

    let deadline = Instant::now() + timeout;
    let mut pending = Vec::new();
    let mut signature = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if let Some(piece) = line.strip_prefix("@sig ") {
                let piece = piece.trim_matches('"');
                signature.extend(
                    hex::decode(piece)
                        .map_err(|_| WedgieError::Protocol("signature piece".into()))?,
                );
            } else if line.starts_with('{') {
                let Ok(message) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let ours = message["id"].as_u64() == Some(id);
                let stray_error = message["id"].is_null() && message["type"] == "error";
                if ours || stray_error {
                    return Ok(Answer { message, signature });
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(WedgieError::Timeout(timeout));
        }
        match port.read(&mut chunk) {
            Ok(read) => pending.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::TimedOut => {}
            Err(error) => return Err(error.into()),
        }
    }
}
