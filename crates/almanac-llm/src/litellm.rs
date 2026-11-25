//! The fallback provider: Grok on Acme LiteLLM, OpenAI-compatible (PLAN §1.7, API-NOTES §3).
//! Its address and key are read from the user's opencode config on every call and never copied:
//! `provider.<name>.options` holds `baseURL` and `apiKey`, which is usually a `{file:…}` or `{env:…}`
//! reference.

use std::path::Path;
use std::time::Duration;

use almanac_core::paths::Paths;
use serde_json::{json, Value};

#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url: String,
    key: String,
}

impl std::fmt::Debug for Endpoint {
    /// The key never reaches a log, not even through `{:?}`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("base_url", &self.base_url)
            .field("key", &"‹hidden›")
            .finish()
    }
}

impl Endpoint {
    /// For tests and for a base URL that needs no key rewrite.
    pub fn new(base_url: &str, key: &str) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            key: key.to_string(),
        }
    }
}

/// Reads `opencode.json` and resolves the provider's endpoint. Errors say what to fix.
pub fn resolve(opencode_json: &Path, provider: &str, paths: &Paths) -> Result<Endpoint, String> {
    let text = std::fs::read_to_string(opencode_json)
        .map_err(|e| format!("{}: {e}", opencode_json.display()))?;
    let cfg: Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} isn't JSON: {e}", opencode_json.display()))?;
    let opts = &cfg["provider"][provider]["options"];
    let base = opts["baseURL"]
        .as_str()
        .ok_or_else(|| format!("no provider \"{provider}\" with a baseURL in opencode's config"))?;
    let key = opts["apiKey"]
        .as_str()
        .ok_or_else(|| format!("provider \"{provider}\" has no apiKey in opencode's config"))?;
    Ok(Endpoint::new(base, &resolve_secret(key, paths)?))
}

/// Whether opencode's config names this provider at all (it may have no endpoint of its own).
pub fn provider_exists(opencode_json: &Path, provider: &str) -> bool {
    std::fs::read_to_string(opencode_json)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|c| c["provider"][provider].is_object())
}

/// `{file:~/x}` → the file's trimmed contents, `{env:NAME}` → the variable, anything else literally.
fn resolve_secret(raw: &str, paths: &Paths) -> Result<String, String> {
    let inner = raw.strip_prefix('{').and_then(|r| r.strip_suffix('}'));
    let secret = match inner.and_then(|i| i.split_once(':')) {
        Some(("file", p)) => std::fs::read_to_string(paths.expand(p.trim()))
            .map_err(|e| format!("can't read the LiteLLM key file: {e}"))?,
        Some(("env", name)) => {
            std::env::var(name.trim()).map_err(|_| format!("${} isn't set", name.trim()))?
        }
        _ => raw.to_string(),
    };
    let secret = secret.trim().to_string();
    if secret.is_empty() {
        return Err("the LiteLLM key is empty".into());
    }
    Ok(secret)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub value: Value,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub duration_ms: i64,
}

/// `POST {base}/chat/completions` with a strict JSON schema; if the proxy refuses `json_schema`
/// (HTTP 400) the same request is made as `json_object` with the schema in the prompt. The caller
/// validates the result either way.
pub fn call(
    ep: &Endpoint,
    model: &str,
    system: &str,
    input: &str,
    schema: &Value,
    timeout: Duration,
) -> Result<Reply, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let started = std::time::Instant::now();
    let url = format!("{}/chat/completions", ep.base_url);
    let strict =
        json!({"type":"json_schema","json_schema":{"name":"answer","schema":schema,"strict":true}});
    let mut resp = send(&client, &url, ep, model, system, input, strict)?;
    if resp.0 == 400 {
        let system = format!(
            "{system}\n\nAnswer with one JSON object that matches this JSON Schema:\n{schema}"
        );
        resp = send(
            &client,
            &url,
            ep,
            model,
            &system,
            input,
            json!({"type":"json_object"}),
        )?;
    }
    let (status, body) = resp;
    if status != 200 {
        let detail = body["error"]["message"].as_str().unwrap_or("");
        return Err(format!("LiteLLM answered {status}: {detail}"));
    }
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .ok_or("LiteLLM returned no message content")?;
    let value: Value = serde_json::from_str(strip_fence(content))
        .map_err(|e| format!("LiteLLM's answer isn't JSON: {e}"))?;
    let tokens = |k: &str| body["usage"][k].as_i64().unwrap_or(0);
    Ok(Reply {
        value,
        input_tokens: tokens("prompt_tokens"),
        output_tokens: tokens("completion_tokens"),
        duration_ms: started.elapsed().as_millis() as i64,
    })
}

fn send(
    client: &reqwest::blocking::Client,
    url: &str,
    ep: &Endpoint,
    model: &str,
    system: &str,
    input: &str,
    response_format: Value,
) -> Result<(u16, Value), String> {
    let body = json!({
        "model": model,
        "messages": [{"role":"system","content":system},{"role":"user","content":input}],
        "response_format": response_format,
    });
    let resp = client
        .post(url)
        .bearer_auth(&ep.key)
        .json(&body)
        .send()
        .map_err(|e| format!("LiteLLM: {}", e.without_url()))?;
    let status = resp.status().as_u16();
    let text = resp
        .text()
        .map_err(|e| format!("LiteLLM: {}", e.without_url()))?;
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// Some models wrap JSON in a Markdown fence even when asked not to.
fn strip_fence(s: &str) -> &str {
    let t = s.trim();
    let Some(rest) = t.strip_prefix("```") else {
        return t;
    };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    rest.trim().strip_suffix("```").unwrap_or(rest).trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_never_shows_in_debug_output() {
        let ep = Endpoint::new("http://x/v1/", "sk-super-secret");
        assert_eq!(ep.base_url, "http://x/v1");
        assert!(!format!("{ep:?}").contains("secret"));
    }

    #[test]
    fn opencodes_file_and_env_references_resolve_and_a_tilde_expands() {
        let dir = std::env::temp_dir().join(format!("almanac-litellm-{}", std::process::id()));
        let paths = Paths::under(&dir);
        std::fs::create_dir_all(paths.home.join(".config/opencode")).unwrap();
        std::fs::write(
            paths.home.join(".config/opencode/litellm.key"),
            "sk-from-file\n",
        )
        .unwrap();
        let cfg = dir.join("opencode.json");
        std::fs::write(
            &cfg,
            r#"{"provider":{"acme-litellm":{"options":{
               "apiKey":"{file:~/.config/opencode/litellm.key}","baseURL":"https://litellm.example/v1"}},
               "other":{"options":{"apiKey":"{env:ALMANAC_TEST_NOPE}","baseURL":"https://o/v1"}},
               "lit":{"options":{"apiKey":"plain","baseURL":"https://l/v1"}}}}"#,
        )
        .unwrap();
        let ep = resolve(&cfg, "acme-litellm", &paths).unwrap();
        assert_eq!(
            (ep.base_url.as_str(), ep.key.as_str()),
            ("https://litellm.example/v1", "sk-from-file")
        );
        assert!(resolve(&cfg, "other", &paths)
            .unwrap_err()
            .contains("ALMANAC_TEST_NOPE"));
        assert_eq!(resolve(&cfg, "lit", &paths).unwrap().key, "plain");
        assert!(resolve(&cfg, "missing", &paths)
            .unwrap_err()
            .contains("missing"));
        // The key is read at call time: a rotated key file is picked up without a restart.
        std::fs::write(
            paths.home.join(".config/opencode/litellm.key"),
            "sk-rotated",
        )
        .unwrap();
        assert_eq!(
            resolve(&cfg, "acme-litellm", &paths).unwrap().key,
            "sk-rotated"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fenced_json_is_unwrapped() {
        assert_eq!(strip_fence("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(strip_fence("{\"a\":1}"), "{\"a\":1}");
    }
}
