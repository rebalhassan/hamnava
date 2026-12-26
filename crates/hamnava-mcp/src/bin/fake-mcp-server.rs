//! Real subprocess fixture for transport tests, never shipped by default.
use serde_json::json;
use std::io::{BufRead, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::var("FAKE_MODE").unwrap_or_default();
    if mode == "crash" {
        eprintln!("Error: boom {}", std::env::var("TOKEN").unwrap_or_default());
        std::process::exit(1);
    }
    if mode == "banner" {
        println!("Starting server... (not JSON)");
    }
    for line in std::io::stdin().lock().lines() {
        let message: serde_json::Value = serde_json::from_str(&line?)?;
        let Some(id) = message.get("id") else {
            continue;
        };
        if mode == "huge_line" {
            println!("{}", "x".repeat(1_048_577));
            std::io::stdout().flush()?;
            continue;
        }
        let method = message["method"].as_str().unwrap_or_default();
        let result = match method {
            "initialize" => {
                let version = match mode.as_str() {
                    "old_protocol" => "2024-11-05",
                    "future_protocol" => "2099-01-01",
                    _ => "2025-06-18",
                };
                json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}})
            }
            "tools/list" => {
                json!({"tools":[{"name":"echo","description":"Echo text","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]})
            }
            "tools/call" if mode == "hang_on_call" => continue,
            "tools/call" => {
                json!({"content":[{"type":"text","text":message["params"]["arguments"]["text"].as_str().unwrap_or("hi")}],"isError":mode == "tool_error"})
            }
            _ => json!({}),
        };
        println!("{}", json!({"jsonrpc":"2.0","id":id,"result":result}));
        std::io::stdout().flush()?;
    }
    Ok(())
}
