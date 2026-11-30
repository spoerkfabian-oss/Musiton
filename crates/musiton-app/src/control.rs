//! Talking to a running Musiton through its control port (localhost, token-protected):
//! where the port is announced, and sending one command. Used by `musiton --remote`, the
//! MCP server (`musiton-mcp`, `musiton --mcp`) and tests.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How long a client waits for Musiton to answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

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
pub fn send(mut request: Value) -> anyhow::Result<Value> {
    let file = endpoint_file().ok_or_else(|| anyhow::anyhow!("no data folder"))?;
    let endpoint: Endpoint = serde_json::from_slice(&std::fs::read(&file).map_err(|e| {
        anyhow::anyhow!(
            "Musiton is not running with AI control: start Musiton and turn on Options → \
             Settings → \"Allow an AI assistant to edit the song\" ({}: {e})",
            file.display()
        )
    })?)?;
    request
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("the command must be a JSON object"))?
        .insert("token".into(), Value::String(endpoint.token));
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, endpoint.port)).map_err(|e| {
        anyhow::anyhow!("Musiton is not running or its control port is closed ({e})")
    })?;
    stream.set_read_timeout(Some(ANSWER_TIMEOUT))?;
    writeln!(stream, "{request}")?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    Ok(serde_json::from_str(&answer)?)
}
