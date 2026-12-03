//! Services live in Session 0. Launch only the notification UI in each logged-on
//! user's desktop; all service operations still use the existing elevation path.
//! https://learn.microsoft.com/windows/win32/services/interactive-services
use crate::{app::*, security};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::SYNCHRONIZE,
    System::{Environment::*, Registry::*, RemoteDesktop::*, Threading::*},
};
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
fn value_name(spec: &AppSpec) -> String {
    format!(
        "VncDesktopSuite.ServerTray.{}",
        security::fingerprint(spec.name.to_ascii_lowercase().as_bytes())
    )
}
pub fn command(spec: &AppSpec) -> String {
    format!(
        "\"{}\" --tray{}{}",
        spec.exe.display(),
        if spec.custom_name {
            format!(" --service-name {}", spec.name)
        } else {
            String::new()
        },
        if spec.custom_name && spec.config["TrayDiagnostics"].as_bool() == Some(true) {
            " --tray-probe"
        } else {
            ""
        }
    )
}
pub fn register(spec: &AppSpec) -> Result<(), String> {
    unsafe {
        let mut key = null_mut();
        let result = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            wide(RUN).as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            null(),
            &mut key,
            null_mut(),
        );
        if result != ERROR_SUCCESS {
            return Err(format!("Register tray logon: Win32 {result}"));
        }
        let command = wide(command(spec));
        let result = RegSetValueExW(
            key,
            wide(value_name(spec)).as_ptr(),
            0,
            REG_SZ,
            command.as_ptr() as _,
            (command.len() * 2) as u32,
        );
        RegCloseKey(key);
        if result != ERROR_SUCCESS {
            return Err(format!("Save tray logon: Win32 {result}"));
        }
        Ok(())
    }
}
pub fn unregister(spec: &AppSpec) -> Result<(), String> {
    unsafe {
        let mut key = null_mut();
        let result = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            wide(RUN).as_ptr(),
            0,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            &mut key,
        );
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if result != ERROR_SUCCESS {
            return Err(format!("Open tray logon: Win32 {result}"));
        }
        let result = RegDeleteValueW(key, wide(value_name(spec)).as_ptr());
        RegCloseKey(key);
        if result != ERROR_SUCCESS && result != ERROR_FILE_NOT_FOUND {
            return Err(format!("Remove tray logon: Win32 {result}"));
        }
        Ok(())
    }
}
/// A live marker is owned by the user-session UI, never by the service.
/// Global events can be opened from Session 0; the session ID separates users.
fn presence_name(spec: &AppSpec, session: u32) -> String {
    format!(
        "Global\\VncDesktopSuite.Tray.{}.{}",
        security::fingerprint(spec.name.to_ascii_lowercase().as_bytes()),
        session
    )
}
pub struct Presence(HANDLE);
impl Presence {
    pub fn publish(spec: &AppSpec) -> Result<Self, String> {
        unsafe {
            let mut session = 0;
            if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) == 0 {
                return Err(win_error("Read tray session"));
            }
            let event = CreateEventW(null(), 1, 1, wide(presence_name(spec, session)).as_ptr());
            if event.is_null() {
                return Err(win_error("Publish tray presence"));
            }
            Ok(Self(event))
        }
    }
}
impl Drop for Presence {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn present(spec: &AppSpec, session: u32) -> bool {
    unsafe {
        let event = OpenEventW(SYNCHRONIZE, 0, wide(presence_name(spec, session)).as_ptr());
        if event.is_null() {
            return false;
        }
        CloseHandle(event);
        true
    }
}
struct Child(HANDLE);
impl Child {
    fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
#[derive(Default)]
struct Slot {
    child: Option<Child>,
    retry_at: u64,
}
impl Slot {
    fn needs_launch(&self, now: u64, present: bool) -> bool {
        !present && !self.child.as_ref().is_some_and(|p| p.running()) && now >= self.retry_at
    }
}
pub struct Supervisor {
    sessions: std::collections::HashMap<u32, Slot>,
    started: std::time::Instant,
    next_scan: u64,
}
impl Supervisor {
    pub fn new() -> Self {
        Self {
            sessions: Default::default(),
            started: std::time::Instant::now(),
            next_scan: 0,
        }
    }
    pub fn tick(&mut self, spec: &AppSpec) {
        let now = self.started.elapsed().as_secs();
        if now < self.next_scan {
            return;
        }
        self.next_scan = now + 5;
        unsafe {
            let mut sessions = null_mut();
            let mut count = 0;
            if WTSEnumerateSessionsW(null_mut(), 0, 1, &mut sessions, &mut count) == 0 {
                // Enumeration errors are retried; do not interrupt VNC transport.
                if now % 60 < 5 {
                    spec.log(&win_error("Enumerate tray sessions"));
                }
                return;
            }
            let mut current = std::collections::HashSet::new();
            for session in std::slice::from_raw_parts(sessions, count as usize) {
                if session.SessionId == 0
                    || (session.State != WTSActive && session.State != WTSDisconnected)
                {
                    continue;
                }
                current.insert(session.SessionId);
                let slot = self.sessions.entry(session.SessionId).or_default();
                if let Some(child) = slot.child.as_ref() {
                    if !child.running() {
                        let mut code = 0;
                        if GetExitCodeProcess(child.0, &mut code) != 0 && code != 0 {
                            spec.log(&format!(
                                "Tray helper in session {} exited with code {code}; retrying",
                                session.SessionId
                            ));
                        }
                        slot.child = None;
                    }
                }
                let alive = present(spec, session.SessionId);
                if !slot.needs_launch(now, alive) {
                    continue;
                }
                slot.child = None;
                match launch(spec, session.SessionId) {
                    Ok(child) => {
                        slot.child = Some(child);
                        slot.retry_at = now + 5;
                    }
                    Err(error) => {
                        slot.retry_at = now + 15;
                        spec.log(&format!(
                            "Tray session {} will retry: {error}",
                            session.SessionId
                        ));
                    }
                }
            }
            WTSFreeMemory(sessions as _);
            self.sessions.retain(|session, _| current.contains(session));
        }
    }
}
unsafe fn launch(spec: &AppSpec, session: u32) -> Result<Child, String> {
    let mut token = null_mut();
    if WTSQueryUserToken(session, &mut token) == 0 {
        return Err(win_error("Query tray user token"));
    }
    let mut environment = null_mut();
    if CreateEnvironmentBlock(&mut environment, token, 0) == 0 {
        let error = win_error("Create tray environment");
        CloseHandle(token);
        return Err(error);
    }
    let mut desktop = wide("winsta0\\default");
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: desktop.as_mut_ptr(),
        ..std::mem::zeroed()
    };
    let mut process: PROCESS_INFORMATION = std::mem::zeroed();
    let mut command = wide(command(spec));
    let result = CreateProcessAsUserW(
        token,
        wide(&spec.exe).as_ptr(),
        command.as_mut_ptr(),
        null(),
        null(),
        0,
        CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
        environment,
        wide(&spec.dir).as_ptr(),
        &startup,
        &mut process,
    );
    let error = if result == 0 {
        Some(win_error("Launch tray in user session"))
    } else {
        None
    };
    DestroyEnvironmentBlock(environment);
    CloseHandle(token);
    if let Some(error) = error {
        return Err(error);
    }
    CloseHandle(process.hThread);
    Ok(Child(process.hProcess))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logon_command_quotes_the_executable_and_preserves_service_identity() {
        let mut spec = AppSpec {
            exe: std::path::PathBuf::from("C:/Portable Server/VncServer.exe"),
            dir: "C:/Portable Server".into(),
            role: "S".into(),
            name: "FixtureServer".into(),
            title: "VNC Server".into(),
            custom_name: true,
            config: serde_json::json!({}),
        };
        assert_eq!(
            command(&spec),
            "\"C:/Portable Server/VncServer.exe\" --tray --service-name FixtureServer"
        );
        assert_ne!(value_name(&spec), {
            let mut other = spec.clone();
            other.name = "OtherServer".into();
            value_name(&other)
        });
        spec.custom_name = false;
        assert_eq!(
            command(&spec),
            "\"C:/Portable Server/VncServer.exe\" --tray"
        );
    }
    #[test]
    fn presence_lives_only_as_long_as_the_ui_and_retry_waits_for_readiness() {
        let spec = AppSpec {
            exe: "C:/unused.exe".into(),
            dir: "C:/".into(),
            role: "S".into(),
            name: format!("TrayPresenceFixture{}", security::random_key()),
            title: "VNC Server".into(),
            custom_name: true,
            config: serde_json::json!({}),
        };
        let mut session = 0;
        assert_ne!(
            unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) },
            0
        );
        assert!(!present(&spec, session));
        let marker = Presence::publish(&spec).unwrap();
        assert!(present(&spec, session));
        assert_ne!(
            presence_name(&spec, session),
            presence_name(&spec, session + 1)
        );
        drop(marker);
        assert!(!present(&spec, session));
        let mut slot = Slot {
            child: None,
            retry_at: 15,
        };
        assert!(!slot.needs_launch(14, false)); // Login token not ready yet.
        assert!(slot.needs_launch(15, false));
        assert!(!slot.needs_launch(16, true)); // A manually opened UI owns it.
        unsafe {
            let handle = CreateEventW(null(), 1, 0, null());
            assert!(!handle.is_null());
            slot.child = Some(Child(handle));
            assert!(!slot.needs_launch(20, false)); // Spawned child still starts.
            SetEvent(handle);
            assert!(slot.needs_launch(20, false)); // Old login/child exited.
        }
    }
}
