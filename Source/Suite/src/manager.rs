use crate::app::*;
use serde::Serialize;
use std::{
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::GetLastError, System::Services::*};
struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn manager(access: u32) -> Result<Sc, String> {
    let h = unsafe { OpenSCManagerW(null(), null(), access) };
    if h.is_null() {
        Err(win_error("開啟服務管理員失敗"))
    } else {
        Ok(Sc(h))
    }
}
fn open(scm: &Sc, name: &str, access: u32) -> Result<Option<Sc>, String> {
    let h = unsafe { OpenServiceW(scm.0, wide(name).as_ptr(), access) };
    if h.is_null() {
        if unsafe { GetLastError() } == 1060 {
            Ok(None)
        } else {
            Err(win_error("開啟服務失敗"))
        }
    } else {
        Ok(Some(Sc(h)))
    }
}
fn query(service: &Sc) -> Result<SERVICE_STATUS_PROCESS, String> {
    let mut status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut bytes = 0;
    let ok = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            &mut status as *mut _ as *mut u8,
            std::mem::size_of_val(&status) as u32,
            &mut bytes,
        )
    };
    if ok == 0 {
        Err(win_error("讀取服務狀態失敗"))
    } else {
        Ok(status)
    }
}
fn registered_config(service: &Sc) -> Result<(String, u32, u32), String> {
    let mut needed = 0;
    unsafe {
        QueryServiceConfigW(service.0, null_mut(), 0, &mut needed);
    }
    if needed == 0 {
        return Err(win_error("讀取服務啟動路徑失敗"));
    }
    let mut memory = vec![
        0usize;
        (needed as usize + std::mem::size_of::<usize>() - 1)
            / std::mem::size_of::<usize>()
    ];
    let ptr = memory.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
    if unsafe { QueryServiceConfigW(service.0, ptr, needed, &mut needed) } == 0 {
        return Err(win_error("讀取服務設定失敗"));
    }
    unsafe {
        let p = (*ptr).lpBinaryPathName;
        if p.is_null() {
            return Ok((String::new(), (*ptr).dwStartType, (*ptr).dwErrorControl));
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        Ok((
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len)),
            (*ptr).dwStartType,
            (*ptr).dwErrorControl,
        ))
    }
}
pub fn same_command(actual: &str, expected: &str) -> bool {
    actual.trim().eq_ignore_ascii_case(expected.trim())
}
#[derive(Serialize)]
pub struct Snapshot {
    pub installed: bool,
    pub state: u32,
    pub state_text: String,
    pub pid: u32,
    pub registered_path: String,
    pub expected_path: String,
    pub path_correct: bool,
    pub start_type: u32,
    pub auto_start: bool,
}
pub fn state_text(state: u32) -> String {
    match state {
        SERVICE_STOPPED => "已停止",
        SERVICE_START_PENDING => "啟動中",
        SERVICE_STOP_PENDING => "停止中",
        SERVICE_RUNNING => "執行中",
        SERVICE_PAUSED => "已暫停",
        _ => "狀態變更中",
    }
    .into()
}
pub fn inspect(spec: &AppSpec) -> Result<Snapshot, String> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let expected = spec.command();
    if let Some(service) = open(
        &scm,
        &spec.name,
        SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG,
    )? {
        let status = query(&service)?;
        let (actual, start_type, _) = registered_config(&service)?;
        Ok(Snapshot {
            installed: true,
            start_type,
            auto_start: start_type == SERVICE_AUTO_START,
            state: status.dwCurrentState,
            state_text: state_text(status.dwCurrentState),
            pid: status.dwProcessId,
            path_correct: same_command(&actual, &expected),
            registered_path: actual,
            expected_path: expected,
        })
    } else {
        Ok(Snapshot {
            installed: false,
            start_type: 0,
            auto_start: false,
            state: 0,
            state_text: "尚未註冊".into(),
            pid: 0,
            registered_path: String::new(),
            expected_path: expected,
            path_correct: false,
        })
    }
}
fn wait_state(service: &Sc, desired: u32, seconds: u64) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let s = query(service)?;
        if s.dwCurrentState == desired {
            return Ok(());
        }
        if desired == SERVICE_RUNNING && s.dwCurrentState == SERVICE_STOPPED {
            return Err(format!(
                "服務啟動後停止，Win32={}，服務代碼={}；請查看 Logs/service.log 與 runtime.json",
                s.dwWin32ExitCode, s.dwServiceSpecificExitCode
            ));
        }
        if Instant::now() > deadline {
            return Err(format!(
                "等待服務{}逾時，目前{}",
                state_text(desired),
                state_text(s.dwCurrentState)
            ));
        }
        thread::sleep(Duration::from_millis(200));
    }
}
fn stop(service: &Sc) -> Result<(), String> {
    let state = query(service)?.dwCurrentState;
    if state == SERVICE_STOPPED {
        return Ok(());
    }
    if state != SERVICE_STOP_PENDING {
        let mut status = unsafe { std::mem::zeroed() };
        if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0
            && unsafe { GetLastError() } != 1062
        {
            return Err(win_error("停止服務失敗"));
        }
    }
    wait_state(service, SERVICE_STOPPED, 35)
}

/// A port owned by an independent service must be released through SCM.
pub struct PortService {
    handle: Sc,
    pub name: String,
    pid: u32,
}
impl PortService {
    pub fn stop(self) -> Result<(), String> {
        let state = query(&self.handle)?;
        if state.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }
        if state.dwProcessId != self.pid {
            return Err(format!("服務 {} 的程序已變更。", self.name));
        }
        stop(&self.handle)
    }
}
pub fn port_service(pid: u32) -> Result<Option<PortService>, String> {
    use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
    let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut memory = vec![0usize; 256 * 1024 / std::mem::size_of::<usize>()];
    let mut resume = 0;
    let mut found = None;
    loop {
        let (mut needed, mut count) = (0, 0);
        let previous = resume;
        let ok = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                memory.as_mut_ptr().cast(),
                std::mem::size_of_val(&*memory) as u32,
                &mut needed,
                &mut count,
                &mut resume,
                null(),
            )
        };
        if ok == 0 && (unsafe { GetLastError() } != ERROR_MORE_DATA || previous == resume) {
            return Err(win_error("辨識通訊埠所屬的服務失敗"));
        }
        let services = unsafe {
            std::slice::from_raw_parts(
                memory.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            )
        };
        for entry in services
            .iter()
            .filter(|entry| entry.ServiceStatusProcess.dwProcessId == pid)
        {
            let status = entry.ServiceStatusProcess;
            if found.is_some()
                || status.dwServiceType & SERVICE_WIN32_SHARE_PROCESS != 0
                || status.dwServiceFlags & SERVICE_RUNS_IN_SYSTEM_PROCESS != 0
            {
                return Err(format!("PID {pid} 是共用或受保護的 Windows 服務程序。"));
            }
            let name = unsafe {
                let mut len = 0;
                while *entry.lpServiceName.add(len) != 0 {
                    len += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(entry.lpServiceName, len))
            };
            found = Some(name);
        }
        if ok != 0 {
            break;
        }
    }
    let Some(name) = found else {
        return Ok(None);
    };
    let handle = open(
        &scm,
        &name,
        SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG | SERVICE_STOP,
    )?
    .ok_or_else(|| format!("服務 {name} 已變更，請重新啟動 VNC。"))?;
    let (_, _, severity) = registered_config(&handle)?;
    if severity >= SERVICE_ERROR_SEVERE || query(&handle)?.dwProcessId != pid {
        return Err(format!("服務 {name} 是關鍵服務，或所屬程序已變更。"));
    }
    Ok(Some(PortService { handle, name, pid }))
}
pub fn perform(spec: &AppSpec, action: &str) -> Result<String, String> {
    if !matches!(action, "start" | "stop" | "delete") {
        return Err("Unknown service action".into());
    }
    let scm = manager(
        SC_MANAGER_CONNECT
            | if action == "start" {
                SC_MANAGER_CREATE_SERVICE
            } else {
                0
            },
    )?;
    let access = SERVICE_QUERY_CONFIG
        | SERVICE_QUERY_STATUS
        | SERVICE_START
        | SERVICE_STOP
        | SERVICE_CHANGE_CONFIG
        | 0x00010000;
    let existing = open(&scm, &spec.name, access)?;
    if action == "start" {
        spec.validate_files()?;
        let expected = spec.command();
        let mut notes = Vec::new();
        let service = if let Some(service) = existing {
            let (actual, _, _) = registered_config(&service)?;
            if !same_command(&actual, &expected) {
                stop(&service)?;
                notes.push("已停止舊路徑服務並修正啟動路徑");
            }
            if unsafe {
                ChangeServiceConfigW(
                    service.0,
                    SERVICE_NO_CHANGE,
                    SERVICE_AUTO_START,
                    SERVICE_NO_CHANGE,
                    wide(&expected).as_ptr(),
                    null(),
                    null_mut(),
                    null(),
                    null(),
                    null(),
                    wide(&spec.title).as_ptr(),
                )
            } == 0
            {
                return Err(win_error("修正服務設定失敗"));
            }
            service
        } else {
            let h = unsafe {
                CreateServiceW(
                    scm.0,
                    wide(&spec.name).as_ptr(),
                    wide(&spec.title).as_ptr(),
                    access,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    wide(&expected).as_ptr(),
                    null(),
                    null_mut(),
                    null(),
                    null(),
                    null(),
                )
            };
            if h.is_null() {
                return Err(win_error("註冊服務失敗"));
            }
            notes.push("已註冊服務");
            Sc(h)
        };
        let state = query(&service)?.dwCurrentState;
        if state == SERVICE_RUNNING {
            notes.push("服務已在執行");
        } else {
            if state == SERVICE_STOP_PENDING {
                wait_state(&service, SERVICE_STOPPED, 35)?;
            }
            if state != SERVICE_START_PENDING
                && unsafe { StartServiceW(service.0, 0, null()) } == 0
                && unsafe { GetLastError() } != 1056
            {
                return Err(win_error("啟動服務失敗"));
            }
            wait_state(&service, SERVICE_RUNNING, 40)?;
            notes.push("服務已啟動");
        }
        let message = notes.join("；");
        spec.log(&format!("管理操作 start: {message}"));
        Ok(message)
    } else if let Some(service) = existing {
        stop(&service)?;
        if action == "delete" {
            if unsafe { DeleteService(service.0) } == 0 {
                return Err(win_error("刪除服務失敗"));
            }
            drop(service);
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match open(&scm, &spec.name, SERVICE_QUERY_STATUS) {
                    Ok(None) => break,
                    Ok(Some(s)) => drop(s),
                    Err(error) => {
                        if unsafe { GetLastError() } != 1072 {
                            return Err(error);
                        }
                    }
                }
                if Instant::now() > deadline {
                    return Err("服務已停止且標記刪除，其他服務管理視窗仍持有控制代碼；關閉 services.msc 後會完成刪除".into());
                }
                thread::sleep(Duration::from_millis(200));
            }
            spec.log("管理操作 delete: 服務已停止並刪除");
            Ok("服務已停止並刪除".into())
        } else {
            spec.log("管理操作 stop: 服務與受管程序已停止");
            Ok("服務與受管程序已停止".into())
        }
    } else {
        Ok("服務尚未註冊".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_comparison_preserves_arguments() {
        assert!(same_command(
            " \"C:\\VNC\\Start.exe\" --service ",
            "\"c:\\vnc\\start.exe\" --service"
        ));
        assert!(!same_command(
            "\"C:\\old\\Start.exe\" --service",
            "\"C:\\new\\Start.exe\" --service"
        ));
        assert!(!same_command(
            "\"C:\\VNC\\Start.exe\"",
            "\"C:\\VNC\\Start.exe\" --service"
        ));
    }
}

pub fn set_auto(spec: &AppSpec, automatic: bool) -> Result<(), String> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    if let Some(service) = open(&scm, &spec.name, SERVICE_CHANGE_CONFIG)? {
        if unsafe {
            ChangeServiceConfigW(
                service.0,
                SERVICE_NO_CHANGE,
                if automatic {
                    SERVICE_AUTO_START
                } else {
                    SERVICE_DEMAND_START
                },
                SERVICE_NO_CHANGE,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        } == 0
        {
            return Err(win_error("Set startup type"));
        }
    }
    Ok(())
}
