//! Zero-spawn Windows Credential Manager & session-sentinel watcher for agy account switches.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::cli::parser::parse_login_status;

pub const DEFAULT_CRED_TARGET: &str = "gemini:antigravity-unified";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const SIGNED_OUT_HINTS: &[&str] = &[
    "not signed in",
    "not logged in",
    "no active",
    "signed out",
    "logged out",
];

pub fn default_session_file() -> PathBuf {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    PathBuf::from(home)
        .join(".gemini")
        .join("antigravity-unified-session")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginStatusResult {
    SignedIn(String),
    SignedOut,
    Error,
}

/// Read ONLY the LastWritten FILETIME metadata for the agy credential.
/// Never inspects or copies CredentialBlob.
pub fn read_credential_last_written(target: &str) -> Option<u64> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Security::Credentials::{
            CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
        };

        let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
        let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            let res = CredReadW(PCWSTR(wide.as_ptr()), CRED_TYPE_GENERIC, 0, &mut cred_ptr);
            if res.is_err() || cred_ptr.is_null() {
                return None;
            }
            let ft = (*cred_ptr).LastWritten;
            let val = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
            CredFree(cred_ptr as *const _);
            Some(val)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        None
    }
}

/// Read ONLY modification timestamp (nanoseconds since UNIX epoch) of the 0-byte sentinel file.
pub fn read_unified_session_mtime(path: &Path) -> Option<u128> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    modified.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos())
}

pub fn query_cli_login_status() -> LoginStatusResult {
    let mut cmd = Command::new("agy");
    cmd.args(["login", "--status"]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(out) = cmd.output() else {
        return LoginStatusResult::Error;
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let combined = format!("{stdout}\n{stderr}").trim().to_string();
    let low = combined.to_lowercase();

    if out.status.success() {
        if let Some(email) = parse_login_status(&combined) {
            return LoginStatusResult::SignedIn(email);
        }
        if SIGNED_OUT_HINTS.iter().any(|h| low.contains(h)) {
            return LoginStatusResult::SignedOut;
        }
        return LoginStatusResult::Error;
    }

    if SIGNED_OUT_HINTS.iter().any(|h| low.contains(h)) {
        return LoginStatusResult::SignedOut;
    }
    let code = out.status.code().unwrap_or(-1);
    if parse_login_status(&combined).is_none()
        && (read_credential_last_written(DEFAULT_CRED_TARGET).is_none()
            || (code == 1 && !combined.is_empty()))
    {
        return LoginStatusResult::SignedOut;
    }
    LoginStatusResult::Error
}

pub fn query_cli_login_email() -> Option<String> {
    match query_cli_login_status() {
        LoginStatusResult::SignedIn(email) => Some(email),
        _ => None,
    }
}

pub struct AccountWatcher {
    pub target: String,
    pub session_file: PathBuf,
    last_written_seen: Option<u64>,
    session_mtime_seen: Option<u128>,
    initialized: bool,
    pub current_email: Option<String>,
}

impl AccountWatcher {
    pub fn new(target: impl Into<String>, session_file: PathBuf) -> Self {
        Self {
            target: target.into(),
            session_file,
            last_written_seen: None,
            session_mtime_seen: None,
            initialized: false,
            current_email: None,
        }
    }

    pub fn new_default() -> Self {
        Self::new(DEFAULT_CRED_TARGET, default_session_file())
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub fn last_written(&self) -> Option<u64> {
        self.last_written_seen
    }

    pub fn peek_metadata(&self) -> (Option<u64>, Option<u128>) {
        (
            read_credential_last_written(&self.target),
            read_unified_session_mtime(&self.session_file),
        )
    }

    /// Zero-spawn metadata check safe for frequent timers (does not mutate seen state).
    pub fn has_external_change_signal(&self) -> (bool, bool) {
        let (lw, sess) = self.peek_metadata();
        let changed = !self.initialized
            || lw != self.last_written_seen
            || sess != self.session_mtime_seen;
        let cred_missing = cfg!(windows) && lw.is_none();
        (changed, cred_missing)
    }

    /// Advance cached LastWritten after our own ACP token refresh when session sentinel is unchanged.
    pub fn sync_metadata_after_self_op(&mut self, expected_session_mtime: Option<u128>) {
        let (lw, sess) = self.peek_metadata();
        if sess == expected_session_mtime {
            self.last_written_seen = lw;
            self.session_mtime_seen = sess;
            self.initialized = true;
        }
    }

    pub fn seed(&mut self, email: Option<String>) {
        self.current_email = email;
        let (lw, sess) = self.peek_metadata();
        self.last_written_seen = lw;
        self.session_mtime_seen = sess;
        self.initialized = true;
    }

    /// Check whether the active account changed using injectable metadata/status hooks for testing.
    pub fn check_for_change_with<FMeta, FStatus>(
        &mut self,
        force: bool,
        peek_fn: FMeta,
        status_fn: FStatus,
    ) -> (bool, Option<String>, bool)
    where
        FMeta: FnOnce() -> (Option<u64>, Option<u128>),
        FStatus: FnOnce() -> LoginStatusResult,
    {
        let (current_lw, current_sess) = peek_fn();
        let metadata_changed = !self.initialized
            || current_lw != self.last_written_seen
            || current_sess != self.session_mtime_seen;

        if !force && !metadata_changed {
            return (false, self.current_email.clone(), false);
        }

        if cfg!(windows) && current_lw.is_none() && !force {
            self.last_written_seen = None;
            self.session_mtime_seen = current_sess;
            self.initialized = true;
            let changed = self.current_email.is_some();
            self.current_email = None;
            return (changed, None, false);
        }

        match status_fn() {
            LoginStatusResult::Error => {
                // Preserve current_email and metadata so next tick retries cleanly.
                (false, self.current_email.clone(), true)
            }
            LoginStatusResult::SignedOut => {
                self.last_written_seen = current_lw;
                self.session_mtime_seen = current_sess;
                self.initialized = true;
                let changed = self.current_email.is_some();
                self.current_email = None;
                (changed, None, true)
            }
            LoginStatusResult::SignedIn(email) => {
                self.last_written_seen = current_lw;
                self.session_mtime_seen = current_sess;
                self.initialized = true;
                let changed = self.current_email.as_deref() != Some(email.as_str());
                self.current_email = Some(email.clone());
                (changed, Some(email), true)
            }
        }
    }

    pub fn check_for_change(&mut self, force: bool) -> (bool, Option<String>, bool) {
        let target = self.target.clone();
        let sess = self.session_file.clone();
        self.check_for_change_with(
            force,
            || {
                (
                    read_credential_last_written(&target),
                    read_unified_session_mtime(&sess),
                )
            },
            query_cli_login_status,
        )
    }
}
