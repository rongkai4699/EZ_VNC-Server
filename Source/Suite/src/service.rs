use crate::{
    app::*,
    connection_notifications::{Notice, Publisher},
};
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicIsize, AtomicU32, Ordering},
        OnceLock,
    },
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Services::*, Threading::*},
};
static SPEC: OnceLock<AppSpec> = OnceLock::new();
static STATUS: AtomicIsize = AtomicIsize::new(0);
static STOP: AtomicIsize = AtomicIsize::new(0);
static STATE: AtomicU32 = AtomicU32::new(SERVICE_START_PENDING);
static CHECKPOINT: AtomicU32 = AtomicU32::new(1);
fn report(state: u32, win32: u32, specific: u32) {
    STATE.store(state, Ordering::SeqCst);
    let pending = state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING;
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: win32,
        dwServiceSpecificExitCode: specific,
        dwCheckPoint: if pending {
            CHECKPOINT.fetch_add(1, Ordering::SeqCst)
        } else {
            0
        },
        dwWaitHint: if pending { 45000 } else { 0 },
    };
    let handle = STATUS.load(Ordering::SeqCst) as SERVICE_STATUS_HANDLE;
    if !handle.is_null() {
        unsafe {
            SetServiceStatus(handle, &status);
        }
    }
}
unsafe extern "system" fn control(
    code: u32,
    _event: u32,
    _data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report(SERVICE_STOP_PENDING, 0, 0);
            let h = STOP.load(Ordering::SeqCst) as HANDLE;
            if !h.is_null() {
                SetEvent(h);
            }
            0
        }
        SERVICE_CONTROL_INTERROGATE => 0,
        _ => 120,
    }
}
pub fn dispatch(spec: AppSpec) -> Result<(), String> {
    let name = wide(&spec.name);
    SPEC.set(spec).map_err(|_| "Service already initialized")?;
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_ptr() as *mut u16,
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: null_mut(),
            lpServiceProc: None,
        },
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(win_error("連接 Windows Service 管理員失敗"));
    }
    Ok(())
}
unsafe extern "system" fn service_main(_argc: u32, _argv: *mut *mut u16) {
    let spec = SPEC.get().unwrap();
    let event = CreateEventW(null(), 1, 0, null());
    if event.is_null() {
        spec.log(&win_error("CreateEvent"));
        return;
    }
    STOP.store(event as isize, Ordering::SeqCst);
    let status =
        RegisterServiceCtrlHandlerExW(wide(&spec.name).as_ptr(), Some(control), null_mut());
    if status.is_null() {
        CloseHandle(event);
        spec.log(&win_error("註冊服務控制處理器失敗"));
        return;
    }
    STATUS.store(status as isize, Ordering::SeqCst);
    report(SERVICE_START_PENDING, 0, 0);
    spec.log("VNC Suite 0.4.26 desktop/audio transport starting");
    spec.save_runtime("starting", "正在檢查設定與啟動程序", Vec::new());
    let result = run(spec, event);
    match result {
        Ok(()) => {
            spec.save_runtime("stopped", "服務與所有受管程序已停止", Vec::new());
            spec.log("服務已停止");
            report(SERVICE_STOPPED, 0, 0)
        }
        Err(error) => {
            if WaitForSingleObject(event, 0) != WAIT_TIMEOUT {
                spec.save_runtime("stopped", "啟動已取消，受管程序已清理", Vec::new());
                report(SERVICE_STOPPED, 0, 0)
            } else {
                spec.log(&format!("服務失敗：{error}"));
                spec.save_runtime("error", &error, Vec::new());
                report(SERVICE_STOPPED, 1066, 1)
            }
        }
    }
    STOP.store(0, Ordering::SeqCst);
    CloseHandle(event);
}
fn run(spec: &AppSpec, stop: HANDLE) -> Result<(), String> {
    let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = stopping.clone();
    let audio_spec = spec.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut notices = match Publisher::new() {
        Ok(publisher) => Some(publisher),
        Err(error) => {
            spec.log(&error);
            None
        }
    };
    let (events, receiver) = std::sync::mpsc::sync_channel(64);
    let events = notices.is_some().then_some(events);
    let worker = std::thread::spawn(move || crate::rfb::suite(audio_spec, flag, false, tx, events));
    match rx.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            stopping.store(true, Ordering::SeqCst);
            let _ = worker.join();
            return Err(error);
        }
        Err(error) => {
            stopping.store(true, Ordering::SeqCst);
            let _ = worker.join();
            return Err(error.to_string());
        }
    }
    report(SERVICE_RUNNING, 0, 0);
    if let Err(error) = crate::tray_bootstrap::register(spec) {
        spec.log(&error);
    }
    let mut tray = crate::tray_bootstrap::Supervisor::new();
    tray.tick(spec);
    loop {
        if unsafe { WaitForSingleObject(stop, 500) } != WAIT_TIMEOUT || worker.is_finished() {
            break;
        }
        if let Some(publisher) = &mut notices {
            let mut language = None;
            for event in receiver.try_iter() {
                let language = *language.get_or_insert_with(|| crate::language::load(&spec.dir));
                publisher.publish(Notice { event, language });
            }
        }
        tray.tick(spec);
    }
    report(SERVICE_STOP_PENDING, 0, 0);
    stopping.store(true, Ordering::SeqCst);
    worker
        .join()
        .map_err(|_| "Audio worker panicked".to_string())?
}
