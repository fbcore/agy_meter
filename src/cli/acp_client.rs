//! Persistent single-process JSON-RPC client for `agy acp`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde_json::{json, Value};

use crate::cli::parser::{
    parse_acp_usage_markdown, parse_cli_usage_json, parse_email_from_acp_log,
};
use crate::config::{get_empty_cwd, get_log_dir};
use crate::storage::models::BucketReading;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const WARMUP_PROMPT_TEXT: &str = "Reply with only ok. Do not call tools.";

#[derive(Debug, Clone)]
pub struct AcpSessionMetadata {
    pub session_id: String,
    pub email: Option<String>,
    pub tier_id: Option<String>,
    pub tier_name: Option<String>,
    pub available_models: Vec<String>,
    pub config_options: Vec<Value>,
}

type PendingSlot = Arc<(Mutex<Option<Value>>, Condvar)>;

struct SharedState {
    pending: HashMap<i64, PendingSlot>,
    active_chunks: HashMap<String, Vec<String>>,
    latest_config_options: HashMap<String, Vec<Value>>,
}

pub struct PersistentAcpClient {
    cwd: String,
    proc: Option<Child>,
    stdin: Option<Arc<Mutex<ChildStdin>>>,
    shared: Arc<Mutex<SharedState>>,
    next_id: i64,
    log_path: Option<PathBuf>,
    pub meter_session_id: Option<String>,
    pub available_models: Vec<String>,
    pub tier_id: Option<String>,
    pub tier_name: Option<String>,
    pub email: Option<String>,
    pub restart_count: u64,
    pub poll_count: u64,
}

impl PersistentAcpClient {
    pub fn new() -> Self {
        let cwd = get_empty_cwd().to_string_lossy().to_string();
        Self {
            cwd,
            proc: None,
            stdin: None,
            shared: Arc::new(Mutex::new(SharedState {
                pending: HashMap::new(),
                active_chunks: HashMap::new(),
                latest_config_options: HashMap::new(),
            })),
            next_id: 1,
            log_path: None,
            meter_session_id: None,
            available_models: Vec::new(),
            tier_id: None,
            tier_name: None,
            email: None,
            restart_count: 0,
            poll_count: 0,
        }
    }

    pub fn pid(&mut self) -> Option<u32> {
        let proc = self.proc.as_mut()?;
        if let Ok(Some(_)) = proc.try_wait() {
            return None;
        }
        Some(proc.id())
    }

    pub fn is_running(&mut self) -> bool {
        self.pid().is_some()
    }

    fn spawn_process(&mut self) -> Result<(), String> {
        let log_dir = get_log_dir();
        let now = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos() % 100_000)
            .unwrap_or(0);
        let log_path = log_dir.join(format!("acp-{now}-{suffix}.log"));

        // Prune older acp logs keeping latest 5
        if let Ok(entries) = std::fs::read_dir(&log_dir) {
            let mut logs: Vec<(SystemTime, PathBuf)> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("acp-") && n.ends_with(".log"))
                })
                .map(|p| {
                    let mt = std::fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .unwrap_or(UNIX_EPOCH);
                    (mt, p)
                })
                .collect();
            logs.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, old) in logs.into_iter().skip(5) {
                let _ = std::fs::remove_file(old);
            }
        }

        {
            let mut st = self.shared.lock().unwrap();
            st.pending.clear();
            st.active_chunks.clear();
            st.latest_config_options.clear();
        }
        self.meter_session_id = None;

        let mut cmd = Command::new("agy");
        cmd.args([
            "acp",
            "--include-default-customizations=false",
            "--log-file",
            &log_path.to_string_lossy(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn agy acp: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Missing ACP stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Missing ACP stdout".to_string())?;

        let stdin_arc = Arc::new(Mutex::new(stdin));
        let reader_stdin = Arc::clone(&stdin_arc);
        let reader_shared = Arc::clone(&self.shared);

        std::thread::Builder::new()
            .name("acp-reader".to_string())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    let Ok(raw) = line else {
                        break;
                    };
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    Self::dispatch_message(&reader_shared, &reader_stdin, msg);
                }
                let mut st = reader_shared.lock().unwrap();
                for (_, slot) in st.pending.drain() {
                    let (lock, cv) = &*slot;
                    let mut guard = lock.lock().unwrap();
                    if guard.is_none() {
                        *guard = Some(json!({
                            "error": {"code": -32099, "message": "ACP process exited"}
                        }));
                    }
                    cv.notify_all();
                }
            })
            .map_err(|e| format!("Failed to start ACP reader thread: {e}"))?;

        self.log_path = Some(log_path);
        self.stdin = Some(stdin_arc);
        self.proc = Some(child);
        Ok(())
    }

    fn write_json_raw(stdin: &Arc<Mutex<ChildStdin>>, payload: &Value) -> Result<(), String> {
        let mut encoded = serde_json::to_string(payload)
            .map_err(|e| format!("JSON encode error: {e}"))?;
        encoded.push('\n');
        let mut guard = stdin.lock().unwrap();
        guard
            .write_all(encoded.as_bytes())
            .and_then(|_| guard.flush())
            .map_err(|e| format!("Failed writing to ACP stdin: {e}"))
    }

    fn dispatch_message(
        shared: &Arc<Mutex<SharedState>>,
        stdin: &Arc<Mutex<ChildStdin>>,
        msg: Value,
    ) {
        let has_method = msg.get("method").and_then(|m| m.as_str()).is_some();
        let has_id = msg.get("id").is_some();

        // Server -> client request: always cancel tool permissions
        if has_method && has_id {
            let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
            let id = msg.get("id").cloned().unwrap_or(Value::Null);
            let reply = if method.contains("permission") {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {"outcome": {"outcome": "cancelled"}}
                })
            } else {
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("Method not supported by agy_meter: {method}")}
                })
            };
            let _ = Self::write_json_raw(stdin, &reply);
            return;
        }

        // Notification
        if has_method && !has_id {
            if msg.get("method").and_then(|m| m.as_str()) == Some("session/update") {
                if let Some(params) = msg.get("params") {
                    let sid = params
                        .get("sessionId")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some(update) = params.get("update") {
                        match update.get("sessionUpdate").and_then(|s| s.as_str()) {
                            Some("agent_message_chunk") => {
                                if let Some(content) = update.get("content") {
                                    if content.get("type").and_then(|t| t.as_str()) == Some("text")
                                    {
                                        let text = content
                                            .get("text")
                                            .and_then(|t| t.as_str())
                                            .unwrap_or("")
                                            .to_string();
                                        let mut st = shared.lock().unwrap();
                                        st.active_chunks.entry(sid).or_default().push(text);
                                    }
                                }
                            }
                            Some("config_option_update") => {
                                if let Some(opts) =
                                    update.get("configOptions").and_then(|o| o.as_array())
                                {
                                    let mut st = shared.lock().unwrap();
                                    st.latest_config_options.insert(sid, opts.clone());
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            return;
        }

        // Response
        if let Some(req_id) = msg.get("id").and_then(|i| i.as_i64()) {
            let slot = {
                let mut st = shared.lock().unwrap();
                st.pending.remove(&req_id)
            };
            if let Some(slot) = slot {
                let (lock, cv) = &*slot;
                let mut guard = lock.lock().unwrap();
                *guard = Some(msg);
                cv.notify_all();
            }
        }
    }

    fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let stdin = self
            .stdin
            .clone()
            .ok_or_else(|| "ACP process is not running".to_string())?;
        let req_id = self.next_id;
        self.next_id += 1;

        let slot: PendingSlot = Arc::new((Mutex::new(None), Condvar::new()));
        {
            let mut st = self.shared.lock().unwrap();
            st.pending.insert(req_id, Arc::clone(&slot));
        }

        let payload = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params,
        });
        if let Err(err) = Self::write_json_raw(&stdin, &payload) {
            self.shared.lock().unwrap().pending.remove(&req_id);
            return Err(err);
        }

        let deadline = Instant::now() + timeout;
        let (lock, cv) = &*slot;
        let mut guard = lock.lock().unwrap();
        while guard.is_none() {
            let now = Instant::now();
            if now >= deadline {
                drop(guard);
                self.shared.lock().unwrap().pending.remove(&req_id);
                return Err(format!(
                    "ACP request '{method}' timed out after {}s",
                    timeout.as_secs()
                ));
            }
            let (g, _res) = cv.wait_timeout(guard, deadline - now).unwrap();
            guard = g;
        }
        let msg = guard.take().unwrap_or(Value::Null);
        if let Some(err) = msg.get("error") {
            let err_msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| err.to_string());
            return Err(format!("ACP error on '{method}': {err_msg}"));
        }
        Ok(msg.get("result").cloned().unwrap_or(json!({})))
    }

    fn read_email_from_log(&self) -> Option<String> {
        let path = self.log_path.as_ref()?;
        let text = std::fs::read_to_string(path).ok()?;
        parse_email_from_acp_log(&text)
    }

    fn parse_session_meta(result: &Value) -> AcpSessionMetadata {
        let sid = result
            .get("sessionId")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        let tier = result
            .get("_meta")
            .and_then(|m| m.get("antigravity"))
            .and_then(|a| a.get("tier"));
        let tier_id = tier
            .and_then(|t| t.get("id"))
            .and_then(|s| s.as_str())
            .map(|s| s.to_string());
        let tier_name = tier
            .and_then(|t| t.get("name"))
            .and_then(|s| s.as_str())
            .map(|s| s.to_string());
        let avail = result
            .get("models")
            .and_then(|m| m.get("availableModels"))
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m.get("modelId").and_then(|s| s.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let cfg_opts = result
            .get("configOptions")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        AcpSessionMetadata {
            session_id: sid,
            email: None,
            tier_id,
            tier_name,
            available_models: avail,
            config_options: cfg_opts,
        }
    }

    fn open_or_resume_session(&mut self, saved_session_id: Option<&str>) -> Result<Value, String> {
        if let Some(sid) = saved_session_id.filter(|s| !s.is_empty()) {
            if let Ok(res) = self.call(
                "session/resume",
                json!({
                    "sessionId": sid,
                    "cwd": self.cwd,
                    "mcpServers": []
                }),
                Duration::from_secs(35),
            ) {
                return Ok(res);
            }
        }
        self.call(
            "session/new",
            json!({
                "cwd": self.cwd,
                "mcpServers": []
            }),
            Duration::from_secs(45),
        )
    }

    pub fn ensure_started(
        &mut self,
        saved_meter_session_id: Option<&str>,
    ) -> Result<AcpSessionMetadata, String> {
        if !self.is_running() {
            self.spawn_process()?;
            self.call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {},
                    "clientInfo": {"name": "agy-meter", "version": env!("CARGO_PKG_VERSION")}
                }),
                Duration::from_secs(25),
            )?;
        }

        if let Some(sid) = self.meter_session_id.clone() {
            return Ok(AcpSessionMetadata {
                session_id: sid,
                email: self.email.clone(),
                tier_id: self.tier_id.clone(),
                tier_name: self.tier_name.clone(),
                available_models: self.available_models.clone(),
                config_options: Vec::new(),
            });
        }

        let result = self.open_or_resume_session(saved_meter_session_id)?;
        let mut meta = Self::parse_session_meta(&result);
        if meta.session_id.is_empty() {
            return Err("ACP did not return a sessionId".to_string());
        }
        self.meter_session_id = Some(meta.session_id.clone());
        self.tier_id = meta.tier_id.clone();
        self.tier_name = meta.tier_name.clone();
        self.available_models = meta.available_models.clone();
        if !meta.config_options.is_empty() {
            self.shared
                .lock()
                .unwrap()
                .latest_config_options
                .insert(meta.session_id.clone(), meta.config_options.clone());
        }
        self.email = self.read_email_from_log();
        meta.email = self.email.clone();
        Ok(meta)
    }

    pub fn switch_meter_session(
        &mut self,
        saved_session_id: Option<&str>,
    ) -> Result<AcpSessionMetadata, String> {
        if !self.is_running() {
            return Err("ACP process is not running".to_string());
        }
        let result = self.open_or_resume_session(saved_session_id)?;
        let mut meta = Self::parse_session_meta(&result);
        if meta.session_id.is_empty() {
            return Err("ACP did not return a sessionId".to_string());
        }
        self.meter_session_id = Some(meta.session_id.clone());
        if meta.tier_id.is_some() {
            self.tier_id = meta.tier_id.clone();
        }
        if meta.tier_name.is_some() {
            self.tier_name = meta.tier_name.clone();
        }
        if !meta.available_models.is_empty() {
            self.available_models = meta.available_models.clone();
        }
        if !meta.config_options.is_empty() {
            self.shared
                .lock()
                .unwrap()
                .latest_config_options
                .insert(meta.session_id.clone(), meta.config_options.clone());
        }
        if let Some(em) = self.read_email_from_log() {
            self.email = Some(em);
        }
        meta.email = self.email.clone();
        meta.tier_id = self.tier_id.clone();
        meta.tier_name = self.tier_name.clone();
        meta.available_models = self.available_models.clone();
        Ok(meta)
    }

    fn run_prompt(&mut self, session_id: &str, text: &str, timeout: Duration) -> Result<String, String> {
        {
            let mut st = self.shared.lock().unwrap();
            st.active_chunks.insert(session_id.to_string(), Vec::new());
        }
        let res = self.call(
            "session/prompt",
            json!({
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": text}]
            }),
            timeout,
        );
        let chunks = self
            .shared
            .lock()
            .unwrap()
            .active_chunks
            .remove(session_id)
            .unwrap_or_default();
        res?;
        Ok(chunks.join(""))
    }

    pub fn fetch_usage(
        &mut self,
        saved_meter_session_id: Option<&str>,
    ) -> Result<Vec<BucketReading>, String> {
        for attempt in 0..2 {
            let outcome = (|| -> Result<Vec<BucketReading>, String> {
                let meta = self.ensure_started(saved_meter_session_id)?;
                let md = self.run_prompt(&meta.session_id, "/usage", Duration::from_secs(30))?;
                self.poll_count += 1;
                let readings = parse_acp_usage_markdown(&md);
                if readings.is_empty() {
                    let preview: String = md.chars().take(200).collect();
                    return Err(format!("Unparseable /usage response: {preview:?}"));
                }
                Ok(readings)
            })();
            match outcome {
                Ok(r) => return Ok(r),
                Err(_) if attempt == 0 => {
                    self.restart();
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(Vec::new())
    }

    fn select_model_option(&mut self, session_id: &str, desired_model: &str, desired_effort: &str) -> String {
        let cfg_opts = self
            .shared
            .lock()
            .unwrap()
            .latest_config_options
            .get(session_id)
            .cloned()
            .unwrap_or_default();

        let mut chosen_model = desired_model.to_string();
        for opt in &cfg_opts {
            let id = opt.get("id").and_then(|s| s.as_str()).unwrap_or("");
            let values: Vec<String> = opt
                .get("options")
                .and_then(|o| o.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.get("value").and_then(|s| s.as_str()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();

            if id == "model" {
                if !values.is_empty() && !values.iter().any(|v| v == desired_model) {
                    let family = if desired_model.to_lowercase().contains("claude") {
                        "claude"
                    } else {
                        "gemini"
                    };
                    chosen_model = values
                        .iter()
                        .find(|v| v.to_lowercase().contains(family))
                        .cloned()
                        .unwrap_or_else(|| values[0].clone());
                }
                let _ = self.call(
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": "model",
                        "value": chosen_model,
                    }),
                    Duration::from_secs(15),
                );
            } else if id == "thought_level" && !desired_effort.is_empty() {
                let effort = if values.iter().any(|v| v == desired_effort) {
                    desired_effort.to_string()
                } else {
                    values
                        .first()
                        .cloned()
                        .unwrap_or_else(|| desired_effort.to_string())
                };
                let _ = self.call(
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": "thought_level",
                        "value": effort,
                    }),
                    Duration::from_secs(15),
                );
            }
        }
        chosen_model
    }

    pub fn send_warmup_prompt(
        &mut self,
        warmup_session_id: Option<&str>,
        model_id: &str,
        thought_level: &str,
    ) -> Result<(String, String, bool, String), String> {
        if !self.is_running() {
            return Err("ACP process is not running".to_string());
        }
        let result = self.open_or_resume_session(warmup_session_id)?;
        let meta = Self::parse_session_meta(&result);
        if meta.session_id.is_empty() {
            return Err("Could not obtain warmup sessionId".to_string());
        }
        if !meta.config_options.is_empty() {
            self.shared
                .lock()
                .unwrap()
                .latest_config_options
                .insert(meta.session_id.clone(), meta.config_options.clone());
        }
        let model_used = self.select_model_option(&meta.session_id, model_id, thought_level);
        match self.run_prompt(&meta.session_id, WARMUP_PROMPT_TEXT, Duration::from_secs(45)) {
            Ok(reply) => {
                let detail: String = reply.trim().chars().take(200).collect();
                Ok((meta.session_id, model_used, true, detail))
            }
            Err(err) => Ok((meta.session_id, model_used, false, err)),
        }
    }

    pub fn restart(&mut self) {
        self.close();
        self.restart_count += 1;
    }

    pub fn close(&mut self) {
        self.meter_session_id = None;
        self.stdin.take();
        if let Some(mut proc) = self.proc.take() {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(1200) {
                if let Ok(Some(_)) = proc.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = proc.kill();
            let _ = proc.wait();
        }
    }
}

impl Drop for PersistentAcpClient {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn fetch_usage_json_once() -> Result<Vec<BucketReading>, String> {
    let mut cmd = Command::new("agy");
    cmd.args(["usage", "--json"]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run agy usage --json: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "agy usage --json failed ({:?}): {}",
            out.status.code(),
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(parse_cli_usage_json(&stdout))
}

pub fn run_account_switch_flow() -> (bool, String) {
    let mut logout = Command::new("agy");
    logout.arg("logout");
    #[cfg(windows)]
    logout.creation_flags(CREATE_NO_WINDOW);
    if let Err(e) = logout.output() {
        return (false, format!("Logout failed: {e}"));
    }

    let mut login = Command::new("agy");
    login.arg("login");
    #[cfg(windows)]
    login.creation_flags(CREATE_NO_WINDOW);
    match login.output() {
        Ok(out) => {
            if out.status.success() {
                let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
                (true, if msg.is_empty() { "Signed in".to_string() } else { msg })
            } else {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let out_s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let detail = if !err.is_empty() {
                    err
                } else if !out_s.is_empty() {
                    out_s
                } else {
                    format!("exit {:?}", out.status.code())
                };
                (false, detail)
            }
        }
        Err(e) => (false, format!("Login error: {e}")),
    }
}
