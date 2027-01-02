// SPDX-License-Identifier: GPL-3.0-or-later
//! Talks to Ollama, which runs language models on a computer of ours.
#![forbid(unsafe_code)]

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::Agent;

/// Where Ollama listens on this computer.
pub const HERE: &str = "127.0.0.1:11434";
/// The model stays loaded so long after the last answer.
const KEEP: &str = "30m";
/// Most of what a model may write at once, in tokens.
const LONGEST: u32 = 220;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub role: Role,
    pub content: String,
}

impl Line {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self { role, content: content.into() }
    }
}

/// `studio`, `192.168.1.20:11434` or `http://studio:11434/`, as people type it. Empty: this computer.
pub fn address(typed: &str) -> Result<String> {
    let typed = typed.trim().trim_end_matches('/');
    ensure!(!typed.starts_with("https://"), "Ollama speaks http, not https");
    let host = typed.strip_prefix("http://").unwrap_or(typed);
    ensure!(!host.contains(['/', ' ', '@', '?', '#']), "{typed} is not the address of a computer");
    let host = if host.is_empty() { HERE } else { host };
    let port =
        host.rsplit_once(':').is_some_and(|(name, p)| p.parse::<u16>().is_ok() && (!name.contains(':') || name.ends_with(']')));
    Ok(if port { format!("http://{host}") } else { format!("http://{host}:11434") })
}

/// Whether what we send stays inside this computer.
pub fn is_here(typed: &str) -> bool {
    address(typed).is_ok_and(|a| ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().any(|h| a.starts_with(h)))
}

fn call(server: &str, path: &str, body: Option<&Value>, seconds: u64) -> Result<Value> {
    let server = address(server)?;
    let config = Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(seconds)));
    let agent: Agent = config.build().into();
    let url = format!("{server}/api/{path}");
    let sent = match body {
        Some(body) => agent.post(&url).header("content-type", "application/json").send(body.to_string()),
        None => agent.get(&url).call(),
    };
    let mut answer = sent.map_err(|e| match e {
        ureq::Error::Timeout(ureq::Timeout::Global) => anyhow::anyhow!("Ollama at {server} took longer than {seconds} seconds"),
        e => anyhow::anyhow!("Ollama can't be reached at {server}. Is it running? ({e})"),
    })?;
    let status = answer.status().as_u16();
    let text = answer.body_mut().with_config().limit(1 << 22).read_to_string().context("reading the answer of Ollama")?;
    let value = serde_json::from_str::<Value>(&text);
    if status != 200 {
        let why = value.ok().and_then(|v| Some(v.get("error")?.as_str()?.chars().take(200).collect::<String>()));
        bail!("Ollama says: {}", why.unwrap_or_else(|| format!("code {status}")));
    }
    value.with_context(|| format!("what answers at {server} is not Ollama"))
}

/// Names of the models that can hold a conversation.
pub fn models(server: &str) -> Result<Vec<String>> {
    let all = call(server, "tags", None, 15)?;
    let list = all.get("models").and_then(Value::as_array).context("what answers there is not Ollama")?;
    let names = list.iter().filter_map(|m| m.get("name")?.as_str());
    let mut names: Vec<String> = names.filter(|n| !n.contains("embed")).map(str::to_owned).collect();
    names.sort();
    Ok(names)
}

/// Loads the model, which can take half a minute, and returns the character it was given in Ollama. Empty if it has none.
pub fn load(server: &str, model: &str) -> Result<String> {
    let about = call(server, "show", Some(&json!({ "model": model })), 15)?;
    call(server, "generate", Some(&json!({ "model": model, "keep_alive": KEEP, "stream": false })), 180)?;
    Ok(about.get("system").and_then(Value::as_str).unwrap_or_default().trim().to_owned())
}

/// The next line in this conversation.
pub fn ask(server: &str, model: &str, lines: &[Line]) -> Result<String> {
    let body = json!({
        "model": model, "messages": lines, "stream": false, "keep_alive": KEEP,
        "options": { "num_predict": LONGEST },
    });
    let answer = call(server, "chat", Some(&body), 120)?;
    let text = answer.pointer("/message/content").and_then(Value::as_str).context("Ollama sent no answer")?;
    // Some models think aloud first.
    let text = text.rsplit_once("</think>").map_or(text, |(_, rest)| rest).trim();
    let cut = answer.get("done_reason").and_then(Value::as_str) == Some("length");
    let text = if cut { whole(text) } else { text };
    ensure!(!text.is_empty(), "the model had nothing to say");
    Ok(text.to_owned())
}

/// Up to the end of the last whole sentence, if there is one.
fn whole(text: &str) -> &str {
    text.rfind(['.', '!', '?']).map_or(text, |end| &text[..=end])
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    use super::*;

    /// Answers once, and returns what it was asked.
    fn server(status: &str, body: &str) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let answer = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        let asked = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
                head += &line;
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
            head + &String::from_utf8(body).unwrap()
        });
        (address, asked)
    }

    #[test]
    fn addresses_as_people_type_them() {
        for (typed, meant) in [
            ("", "http://127.0.0.1:11434"),
            (" studio ", "http://studio:11434"),
            ("http://10.0.0.5/", "http://10.0.0.5:11434"),
            ("10.0.0.5:9000", "http://10.0.0.5:9000"),
            ("[::1]", "http://[::1]:11434"),
            ("[::1]:9000", "http://[::1]:9000"),
        ] {
            assert_eq!(address(typed).unwrap(), meant);
        }
        for wrong in ["https://studio", "studio/api", "a b", "me@studio"] {
            assert!(address(wrong).is_err(), "{wrong}");
        }
        assert!(is_here("") && is_here("localhost") && !is_here("10.0.0.5") && !is_here("127.0.0.1.example.com"));
    }

    #[test]
    fn lists_models_and_reads_answers() {
        let (at, _) =
            server("200 OK", r#"{"models":[{"name":"morgan:latest"},{"name":"nomic-embed-text:latest"},{"name":"a:1b"}]}"#);
        assert_eq!(models(&at).unwrap(), ["a:1b", "morgan:latest"]);

        let (at, asked) = server(
            "200 OK",
            r#"{"message":{"role":"assistant","content":"<think>Hm.</think> Good idea. And th"},"done_reason":"length"}"#,
        );
        let lines = [Line::new(Role::System, "You are Morgan."), Line::new(Role::User, "A barn?")];
        assert_eq!(ask(&at, "morgan", &lines).unwrap(), "Good idea.");
        let asked = asked.join().unwrap();
        assert!(asked.starts_with("POST /api/chat ") && asked.contains(r#""role":"system""#), "{asked}");

        let (at, _) = server("404 Not Found", r#"{"error":"model 'gone' not found"}"#);
        assert_eq!(ask(&at, "gone", &lines).unwrap_err().to_string(), "Ollama says: model 'gone' not found");
        let (at, _) = server("200 OK", "<html>A router</html>");
        assert!(models(&at).unwrap_err().to_string().contains("not Ollama"));
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(models(&free.to_string()).unwrap_err().to_string().contains("Is it running?"));
    }
}
