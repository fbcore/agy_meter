//! Fast Windows logon autostart via native Task Scheduler COM (no PowerShell spawn).
//! Falls back to HKCU\Run if Task Scheduler registration is blocked by policy.

pub const RUN_REG_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_REG_NAME: &str = "agy_meter";
pub const TASK_NAME: &str = "agy_meter";

/// Return (exe_path, arguments, working_dir) for the current executable.
pub fn resolve_autostart_command() -> (String, String, String) {
    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("agy_meter.exe"));
    let work_dir = exe
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    (exe.to_string_lossy().to_string(), String::new(), work_dir)
}

#[cfg(windows)]
mod win_impl {
    use windows::core::{Interface, BSTR, PCWSTR, VARIANT};
    use windows::Win32::Foundation::VARIANT_BOOL;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
    };
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ILogonTrigger, ITaskService, TaskScheduler, TASK_ACTION_EXEC,
        TASK_CREATE_OR_UPDATE, TASK_INSTANCES_IGNORE_NEW, TASK_LOGON_INTERACTIVE_TOKEN,
        TASK_RUNLEVEL_LUA, TASK_TRIGGER_LOGON,
    };

    use super::{RUN_REG_KEY, RUN_REG_NAME, TASK_NAME};

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn current_user_id() -> String {
        let user = std::env::var("USERNAME").unwrap_or_default();
        if let Ok(domain) = std::env::var("USERDOMAIN") {
            if !domain.is_empty() && !user.is_empty() {
                return format!("{domain}\\{user}");
            }
        }
        user
    }

    pub fn has_registry_run() -> bool {
        let key_w = to_wide(RUN_REG_KEY);
        let name_w = to_wide(RUN_REG_NAME);
        let mut hkey = HKEY::default();
        unsafe {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(key_w.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_err()
            {
                return false;
            }
            let exists = RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                None,
                None,
                None,
            )
            .is_ok();
            let _ = RegCloseKey(hkey);
            exists
        }
    }

    pub fn set_registry_run(enabled: bool, exe_path: &str, arguments: &str) -> bool {
        let key_w = to_wide(RUN_REG_KEY);
        let name_w = to_wide(RUN_REG_NAME);
        let mut hkey = HKEY::default();
        unsafe {
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(key_w.as_ptr()),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
            .is_err()
            {
                return false;
            }
            let ok = if enabled {
                let cmd = if arguments.trim().is_empty() {
                    format!("\"{exe_path}\"")
                } else {
                    format!("\"{exe_path}\" {arguments}")
                };
                let data_w = to_wide(&cmd);
                let bytes = std::slice::from_raw_parts(
                    data_w.as_ptr() as *const u8,
                    data_w.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), 0, REG_SZ, Some(bytes)).is_ok()
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(name_w.as_ptr()));
                true
            };
            let _ = RegCloseKey(hkey);
            ok
        }
    }

    struct ComGuard(bool);
    impl ComGuard {
        fn init() -> Self {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
                Self(hr.is_ok())
            }
        }
    }
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    pub fn set_scheduled_task(
        enabled: bool,
        exe_path: &str,
        arguments: &str,
        working_dir: &str,
    ) -> Result<(), String> {
        let _com = ComGuard::init();
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("CoCreateInstance TaskScheduler: {e}"))?;
            service
                .Connect(
                    &VARIANT::default(),
                    &VARIANT::default(),
                    &VARIANT::default(),
                    &VARIANT::default(),
                )
                .map_err(|e| format!("ITaskService::Connect: {e}"))?;

            let root = service
                .GetFolder(&BSTR::from("\\"))
                .map_err(|e| format!("GetFolder: {e}"))?;

            if !enabled {
                let _ = root.DeleteTask(&BSTR::from(TASK_NAME), 0);
                return Ok(());
            }

            let task = service
                .NewTask(0)
                .map_err(|e| format!("NewTask: {e}"))?;

            let reg_info = task
                .RegistrationInfo()
                .map_err(|e| format!("RegistrationInfo: {e}"))?;
            let _ = reg_info.SetDescription(&BSTR::from(
                "agy_meter - Google Antigravity quota widget",
            ));

            let user_id = current_user_id();
            let principal = task.Principal().map_err(|e| format!("Principal: {e}"))?;
            if !user_id.is_empty() {
                let _ = principal.SetUserId(&BSTR::from(user_id.as_str()));
            }
            principal
                .SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)
                .map_err(|e| format!("SetLogonType: {e}"))?;
            principal
                .SetRunLevel(TASK_RUNLEVEL_LUA)
                .map_err(|e| format!("SetRunLevel: {e}"))?;

            let triggers = task.Triggers().map_err(|e| format!("Triggers: {e}"))?;
            let trigger = triggers
                .Create(TASK_TRIGGER_LOGON)
                .map_err(|e| format!("Create LogonTrigger: {e}"))?;
            let logon_trig: ILogonTrigger = trigger
                .cast()
                .map_err(|e| format!("cast ILogonTrigger: {e}"))?;
            let _ = logon_trig.SetId(&BSTR::from("LogonTrigger"));
            let _ = logon_trig.SetEnabled(VARIANT_BOOL(-1));
            if !user_id.is_empty() {
                let _ = logon_trig.SetUserId(&BSTR::from(user_id.as_str()));
            }

            let settings = task.Settings().map_err(|e| format!("Settings: {e}"))?;
            let _ = settings.SetEnabled(VARIANT_BOOL(-1));
            let _ = settings.SetDisallowStartIfOnBatteries(VARIANT_BOOL(0));
            let _ = settings.SetStopIfGoingOnBatteries(VARIANT_BOOL(0));
            let _ = settings.SetExecutionTimeLimit(&BSTR::from("PT0S"));
            let _ = settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW);
            let _ = settings.SetPriority(5);
            let _ = settings.SetStartWhenAvailable(VARIANT_BOOL(-1));

            let actions = task.Actions().map_err(|e| format!("Actions: {e}"))?;
            let action = actions
                .Create(TASK_ACTION_EXEC)
                .map_err(|e| format!("Create ExecAction: {e}"))?;
            let exec: IExecAction = action
                .cast()
                .map_err(|e| format!("cast IExecAction: {e}"))?;
            exec.SetPath(&BSTR::from(exe_path))
                .map_err(|e| format!("SetPath: {e}"))?;
            if !arguments.trim().is_empty() {
                let _ = exec.SetArguments(&BSTR::from(arguments));
            }
            if !working_dir.trim().is_empty() {
                let _ = exec.SetWorkingDirectory(&BSTR::from(working_dir));
            }

            root.RegisterTaskDefinition(
                &BSTR::from(TASK_NAME),
                &task,
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::default(),
                &VARIANT::default(),
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::default(),
            )
            .map_err(|e| format!("RegisterTaskDefinition: {e}"))?;
        }
        Ok(())
    }

    pub struct TaskQueryInfo {
        pub enabled: bool,
        pub path: String,
        pub arguments: String,
        pub timelimit: String,
    }

    pub fn query_scheduled_task() -> Option<TaskQueryInfo> {
        let _com = ComGuard::init();
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).ok()?;
            service
                .Connect(
                    &VARIANT::default(),
                    &VARIANT::default(),
                    &VARIANT::default(),
                    &VARIANT::default(),
                )
                .ok()?;
            let root = service.GetFolder(&BSTR::from("\\")).ok()?;
            let task = root.GetTask(&BSTR::from(TASK_NAME)).ok()?;
            let enabled = task.Enabled().ok().map(|b| b.0 != 0).unwrap_or(false);
            let def = task.Definition().ok()?;
            let settings = def.Settings().ok()?;
            let mut timelimit_b = BSTR::new();
            let timelimit = if settings.ExecutionTimeLimit(&mut timelimit_b).is_ok() {
                timelimit_b.to_string()
            } else {
                String::new()
            };
            let actions = def.Actions().ok()?;
            let action = actions.get_Item(1).ok()?;
            let exec: IExecAction = action.cast().ok()?;
            let mut path_b = BSTR::new();
            let path = if exec.Path(&mut path_b).is_ok() {
                path_b.to_string()
            } else {
                String::new()
            };
            let mut args_b = BSTR::new();
            let arguments = if exec.Arguments(&mut args_b).is_ok() {
                args_b.to_string()
            } else {
                String::new()
            };
            Some(TaskQueryInfo {
                enabled,
                path,
                arguments,
                timelimit,
            })
        }
    }
}

/// Enable or disable Windows logon autostart.
pub fn set_windows_autostart(enabled: bool) -> &'static str {
    #[cfg(windows)]
    {
        if enabled {
            let (exe_path, arguments, working_dir) = resolve_autostart_command();
            if win_impl::set_scheduled_task(true, &exe_path, &arguments, &working_dir).is_ok() {
                // Remove legacy HKCU\Run entry to avoid slow duplicate launch.
                win_impl::set_registry_run(false, "", "");
                return "task_scheduler";
            }
            if win_impl::set_registry_run(true, &exe_path, &arguments) {
                return "registry";
            }
            return "error";
        }
        let _ = win_impl::set_scheduled_task(false, "", "", "");
        win_impl::set_registry_run(false, "", "");
        "disabled"
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        "unsupported"
    }
}

/// Ensure enabled autostart uses an up-to-date Scheduled Task matching this executable.
pub fn sync_windows_autostart_if_enabled(enabled: bool) -> Option<&'static str> {
    #[cfg(windows)]
    {
        if !enabled {
            return None;
        }
        let (exe_path, arguments, _work_dir) = resolve_autostart_command();
        let legacy_exists = win_impl::has_registry_run();
        if let Some(info) = win_impl::query_scheduled_task() {
            let path_ok = info.path.trim().eq_ignore_ascii_case(exe_path.trim());
            let args_ok = info.arguments.trim().eq_ignore_ascii_case(arguments.trim());
            let limit_ok = info.timelimit.eq_ignore_ascii_case("PT0S");
            if info.enabled && path_ok && args_ok && limit_ok {
                if legacy_exists {
                    win_impl::set_registry_run(false, "", "");
                }
                return Some("task_scheduler");
            }
        }
        Some(set_windows_autostart(true))
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        None
    }
}

#[cfg(windows)]
pub fn query_autostart_debug() -> Option<(bool, String, String, String)> {
    win_impl::query_scheduled_task().map(|i| (i.enabled, i.path, i.arguments, i.timelimit))
}
