//! `byron mcp`: the action registry served over the Model Context Protocol
//! (JSON-RPC 2.0, one message per line, on stdin and stdout).
//!
//! The server has no actions of its own. `tools/list` is the registry, and
//! `tools/call` is [`actions::call`], so an agent gets exactly what the
//! palette and the command line get, under the scope the session was
//! started with. Nothing but JSON-RPC messages is ever written to the
//! output; diagnostics go to the caller as tool results, never as stray
//! text.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::actions::{self, AgentSession};

/// The protocol revision this server speaks when the client does not name
/// one it can match.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

fn tool_list() -> Value {
    let tools: Vec<Value> = actions::registry()
        .iter()
        .map(|a| {
            json!({
                "name": a.name,
                "title": a.title,
                "description": format!("{} (journey {})", a.description, a.journey),
                "inputSchema": actions::input_schema(a),
                "annotations": {
                    "readOnlyHint": !a.writes,
                    "idempotentHint": true,
                    "destructiveHint": false,
                },
            })
        })
        .collect();
    json!({ "tools": tools })
}

fn instructions(session: &AgentSession) -> String {
    let scope = match actions::bound_text(session) {
        Some(bound) => format!(
            "This session sees the story only up to {bound}. No tool returns anything later, and the project cannot be changed from it."
        ),
        None => "This is an Author session: it sees everything and may change the project.".to_string(),
    };
    format!(
        "Byron keeps a serial story's canon and prose. {scope} Tools that change something take `dry_run`: use it first. \
         A failed call says what to do next."
    )
}

/// Handle one request. `None` means the message was a notification and gets
/// no reply.
pub fn handle(session: &AgentSession, message: &Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    // A message without an id is a notification: never answered.
    let id = id?;
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "byron", "version": env!("CARGO_PKG_VERSION") },
            "instructions": instructions(session),
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(tool_list()),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            Ok(match actions::call(session, name, &arguments) {
                Ok(value) => json!({
                    "content": [{ "type": "text", "text": value.to_string() }],
                    "structuredContent": value,
                    "isError": false,
                }),
                // A failed action is a tool result the agent can read and
                // act on, not a protocol error.
                Err(error) => json!({
                    "content": [{ "type": "text", "text": error.to_string() }],
                    "structuredContent": { "error": error.message, "next": error.next },
                    "isError": true,
                }),
            })
        }
        other => Err(json!({
            "code": -32601,
            "message": format!("Unknown method `{other}`. This server answers initialize, ping, tools/list and tools/call."),
        })),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    })
}

/// Serve until the input ends. Each input line is one JSON-RPC message and
/// each reply is one output line. A line that is not JSON gets a parse
/// error reply, as the protocol requires; nothing else is ever written.
pub fn serve(
    session: &AgentSession,
    input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(session, &message),
            Err(error) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("That line is not JSON: {error}. Send one JSON-RPC message per line.") },
            })),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}
