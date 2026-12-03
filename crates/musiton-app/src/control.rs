//! Talking to a running Musiton through its control port (localhost, token-protected):
//! where the port is announced, and sending one command. Used by `musiton --remote`, the
//! MCP server (`musiton-mcp`, `musiton --mcp`) and tests.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How long `musiton --remote` waits for Musiton to answer (tests may open big songs).
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
/// How long the MCP server waits: an assistant must not hang when Musiton is busy or gone.
pub const MCP_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest wait a client may ask for (the `within` of a command).
pub const MAX_WITHIN: Duration = Duration::from_secs(1800);

/// How long the MCP server waits for `cmd`: renders and sample imports take as long as they
/// take, everything else answers at once.
pub fn timeout_for(cmd: &Value) -> Duration {
    match cmd.get("cmd").and_then(Value::as_str) {
        Some("render") => render_timeout(cmd),
        Some("set_samples") => {
            let n = cmd
                .get("zones")
                .and_then(Value::as_array)
                .map_or(1, Vec::len);
            Duration::from_secs((30 + 10 * n as u64).min(600))
        }
        _ => MCP_TIMEOUT,
    }
}

/// How long the MCP server waits for a `render`: a minute plus 15 s per bar when the range
/// is given (an offline render is much faster than that), 10 minutes for a whole song of
/// unknown length. Renders queued behind another export wait inside this time too.
pub fn render_timeout(cmd: &Value) -> Duration {
    let bar = |k: &str| cmd.get(k).and_then(Value::as_f64).filter(|b| b.is_finite());
    let secs = match (bar("from_bar").or(Some(1.0)), bar("to_bar")) {
        (Some(from), Some(to)) if to > from => 60.0 + 15.0 * (to - from),
        _ => 600.0,
    };
    Duration::from_secs_f64(secs.min(MAX_WITHIN.as_secs_f64()))
}

/// Where the running app can be reached.
#[derive(Debug, Serialize, Deserialize)]
pub struct Endpoint {
    /// Port on localhost.
    pub port: u16,
    /// Secret every command must carry.
    pub token: String,
}

/// The file in which the running app announces its port and token.
pub fn endpoint_file() -> Option<PathBuf> {
    crate::settings::Settings::data_dir().map(|d| d.join("remote.json"))
}

/// Sends one command (a JSON object) to the running Musiton and returns its answer.
pub fn send(request: Value) -> anyhow::Result<Value> {
    send_within(request, ANSWER_TIMEOUT)
}

/// [`send`], giving up after `timeout` (for connecting, and again for the answer).
pub fn send_within(request: Value, timeout: Duration) -> anyhow::Result<Value> {
    let file = endpoint_file().ok_or_else(|| anyhow::anyhow!("no data folder"))?;
    let endpoint: Endpoint = serde_json::from_slice(&std::fs::read(&file).map_err(|e| {
        anyhow::anyhow!(
            "Musiton is not running with AI control: start Musiton and turn on Options → \
             Settings → \"Allow an AI assistant to edit the song\" ({}: {e})",
            file.display()
        )
    })?)
    .map_err(|e| anyhow::anyhow!("{} is damaged ({e}); restart Musiton", file.display()))?;
    send_to(&endpoint, request, timeout)
}

/// Sends `request` to the app at `endpoint`, waiting at most `timeout` per step.
pub fn send_to(
    endpoint: &Endpoint,
    mut request: Value,
    timeout: Duration,
) -> anyhow::Result<Value> {
    let port = endpoint.port;
    let unreachable = |e: std::io::Error| {
        let why = match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                format!("no answer within {} s", timeout.as_secs_f32())
            }
            std::io::ErrorKind::ConnectionRefused => {
                "nothing listens there (Musiton was closed, or remote.json is from an earlier run)"
                    .to_owned()
            }
            _ => e.to_string(),
        };
        anyhow::anyhow!("Musiton not reachable on port {port}: {why}")
    };
    request
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("the command must be a JSON object"))?
        .insert("token".into(), Value::String(endpoint.token.clone()));
    if let Some(fields) = request.as_object_mut() {
        fields.insert("within".into(), timeout.as_secs_f64().into());
    }
    let addr = (Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(unreachable)?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(unreachable)?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(unreachable)?;
    writeln!(stream, "{request}").map_err(unreachable)?;
    let mut answer = String::new();
    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|e| match e.kind() {
            // Connected, so Musiton runs; it drops the command once we stopped waiting.
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => anyhow::anyhow!(
                "Musiton (port {port}) is busy and did not answer within {} s; a command it \
                 had not started is dropped, one already running may still finish: check \
                 get_state / get_song before repeating it",
                timeout.as_secs_f32()
            ),
            _ => unreachable(e),
        })?;
    if answer.trim().is_empty() {
        anyhow::bail!(
            "Musiton not reachable on port {port}: the connection closed without an answer"
        );
    }
    Ok(serde_json::from_str(&answer)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    #[test]
    fn long_commands_get_a_longer_mcp_timeout() {
        let t = |v: Value| timeout_for(&v).as_secs();
        assert_eq!(t(serde_json::json!({"cmd": "state"})), 5);
        // A range of 8 bars: three minutes; a whole song: ten minutes.
        let range = serde_json::json!({"cmd": "render", "from_bar": 25, "to_bar": 33});
        assert_eq!(t(range), 180);
        assert_eq!(t(serde_json::json!({"cmd": "render"})), 600);
        let huge = serde_json::json!({"cmd": "render", "from_bar": 1, "to_bar": 100_000});
        assert!(t(huge) <= 1800);
        assert_eq!(
            t(serde_json::json!({"cmd": "set_samples", "zones": [1, 2, 3]})),
            60
        );
    }

    #[test]
    fn a_silent_app_gives_an_error_instead_of_hanging() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let endpoint = Endpoint {
            port: listener.local_addr().unwrap().port(),
            token: "t".into(),
        };
        // Accepts the connection but never answers.
        let keep = std::thread::spawn(move || listener.accept().map(|(s, _)| s));
        let begin = Instant::now();
        let err = send_to(
            &endpoint,
            serde_json::json!({"cmd": "state"}),
            Duration::from_millis(300),
        )
        .unwrap_err()
        .to_string();
        assert!(
            begin.elapsed() < Duration::from_secs(3),
            "{:?}",
            begin.elapsed()
        );
        assert!(err.contains(&format!("port {}", endpoint.port)), "{err}");
        assert!(err.contains("before repeating"), "{err}");
        drop(keep);
    }

    #[test]
    fn a_closed_port_gives_an_error() {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let endpoint = Endpoint {
            port,
            token: "t".into(),
        };
        let err = send_to(
            &endpoint,
            serde_json::json!({"cmd": "state"}),
            Duration::from_secs(1),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(&format!("port {port}")), "{err}");
    }
}
