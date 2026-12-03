use crate::app::*;
use std::{
    os::windows::process::CommandExt,
    ptr::null,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Com::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
pub fn execute(spec: &AppSpec, action: &str, request: Option<&str>) -> ActionResult {
    let id = format!(
        "{:032x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut args = format!("--manage {action} --operation {id}");
    if spec.custom_name {
        args.push_str(&format!(" --service-name {}", spec.name));
    }
    if let Some(request) = request {
        args.push_str(&format!(" --request {request}"));
    }
    let result: Result<(), String> = if crate::privilege::is_elevated() {
        let mut command = std::process::Command::new(&spec.exe);
        command.args(["--manage", action, "--operation", &id]);
        if spec.custom_name {
            command.args(["--service-name", &spec.name]);
        }
        if let Some(request) = request {
            command.args(["--request", request]);
        }
        command
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else {
        unsafe {
            let initialized = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0;
            let verb = wide("runas");
            let exe = wide(&spec.exe);
            let params = wide(&args);
            let cwd = wide(&spec.dir);
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of_val(&info) as u32;
            info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
            info.lpVerb = verb.as_ptr();
            info.lpFile = exe.as_ptr();
            info.lpParameters = params.as_ptr();
            info.lpDirectory = cwd.as_ptr();
            info.nShow = SW_HIDE;
            let result = if ShellExecuteExW(&mut info) == 0 {
                Err(win_error("Service management elevation"))
            } else {
                let wait = WaitForSingleObject(info.hProcess, 120000);
                CloseHandle(info.hProcess);
                if wait == WAIT_TIMEOUT {
                    Err("Service operation is still running; check status and Log".into())
                } else {
                    Ok(())
                }
            };
            if initialized {
                CoUninitialize();
            }
            result
        }
    };
    if let Err(message) = result {
        return ActionResult { ok: false, message };
    }
    let reply = std::fs::read(spec.operation_file(&id))
        .ok()
        .and_then(|s| serde_json::from_slice::<ActionResult>(&s).ok());
    if let Some(reply) = reply {
        let _ = std::fs::remove_file(spec.operation_file(&id));
        reply
    } else {
        ActionResult {
            ok: false,
            message: "Management helper returned no result".into(),
        }
    }
}
