use crate::{
    app::*,
    connection_notifications::Cursor,
    elevation,
    language::{self, t},
    manager, manager_style as style, native_ui as ui, server_addresses, server_control as control,
    server_tray,
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Services::*,
    UI::{Controls::*, HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
};
const START: usize = 101;
const DELETE: usize = 102;
const LOG: usize = 103;
const ABOUT: usize = 104;
const DONE: u32 = WM_APP + 1;
const TITLE: &str = "EZ_VNC-Server";
struct Form {
    hwnd: HWND,
    tray: server_tray::Tray,
    notices: Cursor,
    taskbar_created: u32,
    hidden: bool,
    installed_manager: bool,
    installed_tray: bool,
    active: bool,
    seen_active: bool,
    startup_deadline: std::time::Instant,
    probe: bool,
    notices_sent: [u64; 2],
    spec: AppSpec,
    font: HFONT,
    title_font: HFONT,
    dpi: u32,
    background: HBRUSH,
    input: HBRUSH,
    ip: HWND,
    ip_ticks: u8,
    status_color: COLORREF,
    status: HWND,
    port: HWND,
    password: HWND,
    audio_port: HWND,
    start: HWND,
    delete: HWND,
    log: HWND,
    field_labels: [HWND; 3],
    language_selector: HWND,
    about: HWND,
    running: bool,
    busy: bool,
}
impl Form {
    fn new(spec: AppSpec, dpi: u32) -> Box<Self> {
        Box::new(Self {
            hwnd: null_mut(),
            tray: server_tray::Tray::new(null_mut()),
            notices: Cursor::default(),
            taskbar_created: 0,
            hidden: false,
            installed_manager: false,
            installed_tray: false,
            active: false,
            seen_active: false,
            startup_deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
            probe: false,
            notices_sent: [0; 2],
            spec,
            dpi,
            font: null_mut(),
            title_font: null_mut(),
            background: null_mut(),
            input: null_mut(),
            ip: null_mut(),
            ip_ticks: 0,
            status_color: 0x008080ef,
            status: null_mut(),
            port: null_mut(),
            password: null_mut(),
            audio_port: null_mut(),
            start: null_mut(),
            delete: null_mut(),
            log: null_mut(),
            field_labels: [null_mut(); 3],
            language_selector: null_mut(),
            about: null_mut(),
            running: false,
            busy: false,
        })
    }
}
unsafe fn show_manager(form: &mut Form) {
    if form.installed_tray {
        let service = form.spec.custom_name.then_some(form.spec.name.as_str());
        if let Err(error) = crate::installed::open_manager(&form.spec.exe, service) {
            ui::message(TITLE, &error);
        }
        return;
    }
    form.hidden = false;
    ShowWindow(
        form.hwnd,
        if IsIconic(form.hwnd) != 0 {
            SW_RESTORE
        } else {
            SW_SHOW
        },
    );
    SetForegroundWindow(form.hwnd);
    probe(form);
}
unsafe fn probe(form: &Form) {
    if form.probe {
        let folder = form.spec.dir.join("Logs");
        let _ = std::fs::create_dir_all(&folder);
        let value = serde_json::json!({"window":form.hwnd as usize, "visible":IsWindowVisible(form.hwnd)!=0,
            "icon":form.tray.present(), "active":form.active, "pid":std::process::id(),
            "login_notices":form.notices_sent[0], "disconnect_notices":form.notices_sent[1]});
        let _ = std::fs::write(folder.join("tray-probe.json"), value.to_string());
    }
}
unsafe fn finish_hidden(form: &Form) {
    if form.hidden
        && !form.busy
        && !form.active
        && (form.seen_active || std::time::Instant::now() >= form.startup_deadline)
    {
        DestroyWindow(form.hwnd);
    }
}
impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            for object in [self.font, self.title_font, self.background, self.input] {
                if !object.is_null() {
                    DeleteObject(object);
                }
            }
        }
    }
}
unsafe fn refresh_ip(form: &Form) {
    let value = server_addresses::display(&form.spec.config);
    if ui::value(form.ip) != value {
        ui::set(form.ip, &value);
    }
}
fn field_labels() -> [&'static str; 3] {
    [
        t("VNC 埠", "VNC port"),
        t("密碼", "Password"),
        t("音訊埠", "Audio port"),
    ]
}

unsafe fn create_controls(hwnd: HWND, f: &mut Form) {
    let px = |n| style::px(n, f.dpi);
    f.font = ui::font_named(px(16), false, "Microsoft JhengHei UI");
    f.title_font = ui::font_named(px(24), true, "Microsoft JhengHei UI");
    f.background = CreateSolidBrush(style::BACKGROUND);
    f.input = CreateSolidBrush(style::INPUT);
    style::window(hwnd);
    let white = 0x00ffffffu32;
    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, 36, &white as *const _ as _, 4);
    f.status = ui::control(
        hwnd,
        "STATIC",
        "",
        0,
        px(20),
        px(18),
        px(190),
        px(34),
        0,
        f.title_font,
    );
    f.language_selector = ui::control(
        hwnd,
        "COMBOBOX",
        "",
        WS_TABSTOP | CBS_DROPDOWNLIST as u32,
        px(214),
        px(18),
        px(120),
        px(120),
        language::SELECTOR_ID,
        f.font,
    );
    language::initialize_selector(f.language_selector);
    f.about = ui::control(
        hwnd,
        "BUTTON",
        t("關於", "About"),
        WS_TABSTOP,
        px(342),
        px(18),
        px(78),
        px(32),
        ABOUT,
        f.font,
    );
    ui::control(
        hwnd,
        "STATIC",
        "IP",
        0,
        px(20),
        px(70),
        px(100),
        px(28),
        0,
        f.font,
    );
    f.ip = ui::control(
        hwnd,
        "EDIT",
        "",
        WS_BORDER
            | WS_TABSTOP
            | WS_VSCROLL
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32,
        px(128),
        px(64),
        px(292),
        px(54),
        205,
        f.font,
    );
    let values = [
        f.spec.port("VncPort", 5900).unwrap_or(5900).to_string(),
        control::stored_password(&f.spec.config)
            .unwrap_or_else(|_| control::DEFAULT_PASSWORD.into()),
        f.spec.port("AudioPort", 5910).unwrap_or(5910).to_string(),
    ];
    for (index, (label, y)) in field_labels().into_iter().zip([126, 168, 210]).enumerate() {
        f.field_labels[index] = ui::control(
            hwnd,
            "STATIC",
            label,
            0,
            px(20),
            px(y + 5),
            px(100),
            px(28),
            0,
            f.font,
        );
        let field = ui::control(
            hwnd,
            "EDIT",
            &values[index],
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            px(128),
            px(y),
            px(292),
            px(32),
            201 + index,
            f.font,
        );
        match index {
            0 => f.port = field,
            1 => f.password = field,
            _ => f.audio_port = field,
        }
    }
    SendMessageW(f.password, EM_SETLIMITTEXT, 8, 0);
    for field in [f.ip, f.port, f.password, f.audio_port] {
        let margin = px(6) as usize;
        SendMessageW(
            field,
            EM_SETMARGINS,
            (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize,
            (margin | (margin << 16)) as isize,
        );
    }
    for (id, label, x, width) in [
        (START, t("啟動", "Start"), 20, 128),
        (DELETE, t("刪除服務", "Delete service"), 156, 128),
        (LOG, t("日誌", "Logs"), 292, 128),
    ] {
        let button = ui::control(
            hwnd,
            "BUTTON",
            label,
            WS_TABSTOP,
            px(x),
            px(262),
            px(width),
            px(34),
            id,
            f.font,
        );
        if id == START {
            f.start = button;
        } else if id == DELETE {
            f.delete = button;
        } else {
            f.log = button;
        }
    }
    style::children(hwnd);
    refresh_ip(f);
}
unsafe fn refresh(form: &mut Form) {
    let desktop = manager::inspect(&control::core(&form.spec));
    let audio = manager::inspect(&form.spec);
    if let (Ok(desktop), Ok(audio)) = (desktop, audio) {
        let d = desktop.state == SERVICE_RUNNING;
        let a = audio.state == SERVICE_RUNNING;
        form.status_color = if d && a {
            0x0099d574
        } else if d || a {
            0x0062c9ef
        } else {
            0x008080ef
        };
        form.running = d || a;
        ui::set(
            form.status,
            if d && a {
                t("● 已啟動", "● Running")
            } else if form.running {
                t("● 部分服務執行中", "● Partially running")
            } else {
                t("● 已停止", "● Stopped")
            },
        );
        ui::set(
            form.start,
            if form.running {
                t("停止", "Stop")
            } else {
                t("啟動", "Start")
            },
        );
        let pending = [desktop.state, audio.state]
            .iter()
            .any(|s| *s == SERVICE_START_PENDING || *s == SERVICE_STOP_PENDING);
        form.active =
            a || audio.state == SERVICE_START_PENDING || audio.state == SERVICE_STOP_PENDING;
        form.seen_active |= form.active;
        form.tray.sync(form.active && !form.installed_manager);
        if form.tray.present() {
            for notice in form.notices.poll(audio.pid) {
                if form.tray.connection_notice(notice) && form.probe {
                    let disconnected = notice.event == crate::rfb::ConnectionEvent::Disconnected;
                    form.notices_sent[usize::from(disconnected)] += 1;
                }
            }
        }
        ui::enable(form.start, !form.busy && !pending);
        ui::enable(
            form.delete,
            !form.busy && !pending && (desktop.installed || audio.installed),
        );
        for item in [form.port, form.password, form.audio_port] {
            ui::enable(item, !form.running && !form.busy && !pending);
        }
    } else {
        form.status_color = 0x008080ef;
        ui::set(form.status, t("狀態讀取失敗", "Status unavailable"));
    }
    InvalidateRect(form.status, null(), 1);
    probe(form);
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Form;
    if pointer.is_null() {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let f = &mut *pointer;
    if f.taskbar_created != 0 && msg == f.taskbar_created {
        f.tray.shell_restarted();
        refresh(f);
        return 0;
    }
    match msg {
        WM_CREATE => {
            f.hwnd = hwnd;
            f.tray = server_tray::Tray::new(hwnd);
            f.taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            create_controls(hwnd, f);
            refresh(f);
            SetTimer(hwnd, 1, 1000, None);
            0
        }
        WM_ERASEBKGND | WM_PRINTCLIENT => {
            let mut rect: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect);
            FillRect(w as HDC, &rect, f.background);
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN => {
            let dc = w as HDC;
            let control = l as HWND;
            let input = [f.ip, f.port, f.password, f.audio_port].contains(&control);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(
                dc,
                if control == f.status {
                    f.status_color
                } else {
                    style::TEXT
                },
            );
            SetBkColor(
                dc,
                if input {
                    style::INPUT
                } else {
                    style::BACKGROUND
                },
            );
            (if input { f.input } else { f.background }) as isize
        }
        WM_DRAWITEM => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.CtlType == ODT_BUTTON {
                style::button(
                    item.hDC,
                    &item.rcItem,
                    &ui::value(item.hwndItem),
                    f.font,
                    f.dpi,
                    item.CtlID as usize == START,
                    false,
                    item.itemState & ODS_SELECTED != 0,
                    item.itemState & ODS_FOCUS != 0,
                    item.itemState & ODS_DISABLED != 0,
                );
                return 1;
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        WM_TIMER => {
            refresh(f);
            f.ip_ticks += 1;
            if f.ip_ticks >= 5 {
                refresh_ip(f);
                f.ip_ticks = 0;
            }
            finish_hidden(f);
            0
        }
        server_tray::SHOW => {
            show_manager(f);
            0
        }
        server_tray::CALLBACK => {
            if server_tray::opens_manager(l) {
                show_manager(f);
            }
            0
        }
        WM_COMMAND => {
            let id = w & 0xffff;
            if id == language::SELECTOR_ID && (w >> 16) as u32 == CBN_SELCHANGE {
                match language::change_selection(&f.spec.dir, f.language_selector) {
                    Ok(true) => {
                        for (label, value) in f.field_labels.into_iter().zip(field_labels()) {
                            ui::set(label, value);
                        }
                        ui::set(f.delete, t("刪除服務", "Delete service"));
                        ui::set(f.log, t("日誌", "Logs"));
                        ui::set(f.about, t("關於", "About"));
                        refresh_ip(f);
                        refresh(f);
                        InvalidateRect(hwnd, null(), 1);
                    }
                    Ok(false) => {}
                    Err(error) => ui::message(
                        "VNC Server",
                        &format!(
                            "{} {error}",
                            t("無法儲存語言設定。", "Could not save the display language.")
                        ),
                    ),
                }
                return 0;
            }
            if id == ABOUT && (w >> 16) as u32 == BN_CLICKED {
                ui::show_about(hwnd, TITLE);
                return 0;
            }
            if id == LOG {
                ui::open_logs(&f.spec);
                return 0;
            }
            if f.busy || !matches!(id, START | DELETE) {
                return 0;
            }
            let action = if id == DELETE {
                "delete"
            } else if f.running {
                "stop"
            } else {
                "start"
            };
            let request = if action == "start" {
                let outcome = (|| -> Result<String, String> {
                    let port = ui::value(f.port)
                        .trim()
                        .parse::<u16>()
                        .map_err(|_| "VNC port is invalid")?;
                    let audio_port = ui::value(f.audio_port)
                        .trim()
                        .parse::<u16>()
                        .map_err(|_| "Audio port is invalid")?;
                    let settings = control::Settings {
                        vnc_port: port,
                        audio_port,
                        audio_enabled: true,
                        password: ui::value(f.password),
                        release_conflicting_ports: true,
                    };
                    if !settings.password.is_empty() {
                        control::password_hex(&settings.password)?;
                    }
                    control::make_request(&f.spec, &settings)
                })();
                match outcome {
                    Ok(id) => Some(id),
                    Err(error) => {
                        ui::message("VNC Server", &error);
                        return 0;
                    }
                }
            } else {
                None
            };
            f.busy = true;
            refresh(f);
            let spec = f.spec.clone();
            let window = hwnd as isize;
            let language = language::current();
            std::thread::spawn(move || {
                language::set_current(language);
                let result = elevation::execute(&spec, action, request.as_deref());
                if let Some(id) = request {
                    let _ = std::fs::remove_file(spec.dir.join(format!("Data/Requests/{id}.dat")));
                }
                let result = Box::into_raw(Box::new(result));
                unsafe {
                    if PostMessageW(window as HWND, DONE, 0, result as isize) == 0 {
                        drop(Box::from_raw(result));
                    }
                }
            });
            0
        }
        DONE => {
            let result = Box::from_raw(l as *mut ActionResult);
            f.busy = false;
            if let Ok(config) = read_json(&f.spec.dir.join("config.json")) {
                f.spec.config = config;
                if let Ok(password) = control::stored_password(&f.spec.config) {
                    ui::set(f.password, &password);
                }
            }
            refresh(f);
            if !result.ok {
                ui::message("VNC Server", &result.message);
            }
            finish_hidden(f);
            0
        }
        WM_CLOSE => {
            if f.busy || (f.active && !f.installed_manager) {
                f.hidden = true;
                ShowWindow(hwnd, SW_HIDE);
                probe(f);
            } else {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            f.tray.remove();
            probe(f);
            KillTimer(hwnd, 1);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}
pub fn run(spec: AppSpec) -> Result<(), String> {
    run_mode(spec, false)
}
pub fn run_tray(spec: AppSpec) -> Result<(), String> {
    run_mode(spec, true)
}
fn run_mode(spec: AppSpec, hidden: bool) -> Result<(), String> {
    let installed = crate::installed::uses_protected_directory(&spec.exe);
    let installed_manager = installed && !hidden;
    let instance_name = if installed_manager {
        format!("{}-installed-manager", spec.name)
    } else {
        spec.name.clone()
    };
    let Some(mut instance) = crate::single_instance::server(&instance_name, !hidden)? else {
        return Ok(());
    };
    // Keep this marker alive for the UI lifetime, including close-to-tray.
    // The service uses it to recognize manually opened managers too.
    let _presence = if installed_manager {
        None
    } else {
        match crate::tray_bootstrap::Presence::publish(&spec) {
            Ok(marker) => Some(marker),
            Err(error) => {
                spec.log(&error);
                None
            }
        }
    };
    unsafe {
        SetProcessDPIAware();
        ui::register("VncSuiteServer", Some(procedure))?;
        let dpi = GetDpiForSystem().max(96);
        let mut form = Form::new(spec, dpi);
        form.hidden = hidden;
        form.installed_manager = installed_manager;
        form.installed_tray = installed && hidden;
        form.probe = form.spec.custom_name && std::env::args().any(|arg| arg == "--tray-probe");
        let hwnd = ui::window(
            "VncSuiteServer",
            TITLE,
            style::px(440, dpi),
            style::px(316, dpi),
            null_mut(),
            &mut *form as *mut _ as _,
        );
        if hwnd.is_null() {
            return Err(win_error("Create Server window"));
        }
        instance.watch_restorable_window(hwnd, server_tray::SHOW);
        if hidden {
            ui::pump_hidden(hwnd);
        } else {
            ui::pump(hwnd);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ip_refresh_is_readonly_and_preserves_editable_settings() {
        unsafe {
            SetProcessDPIAware();
            let name = format!("VncServerUiFixture{}", crate::security::random_key());
            ui::register(&name, Some(procedure)).unwrap();
            for dpi in [96, 144, 192] {
                let spec = AppSpec {
                    dir: std::env::temp_dir(),
                    exe: std::env::temp_dir().join("unused-server-fixture.exe"),
                    role: "S".into(),
                    name: name.clone(),
                    title: "VNC Server".into(),
                    custom_name: true,
                    config: serde_json::json!({"Role":"S","VncListen":"192.0.2.10"}),
                };
                let mut form = Form::new(spec, dpi);
                let (width, height) = (style::px(440, dpi), style::px(316, dpi));
                let hwnd = ui::window(
                    &name,
                    "VNC Server",
                    width,
                    height,
                    null_mut(),
                    &mut *form as *mut _ as _,
                );
                assert!(!hwnd.is_null());
                assert_eq!(
                    ui::value(hwnd),
                    "VNC Server",
                    "The native window caption must be initialized"
                );
                assert_eq!(IsWindowVisible(hwnd), 0);
                assert_eq!(ui::value(form.ip), "192.0.2.10");
                assert_ne!(
                    GetWindowLongPtrW(form.ip, GWL_STYLE) & ES_READONLY as isize,
                    0
                );
                ui::set(form.port, "5999");
                ui::set(form.password, "testpass");
                form.spec.config["VncListen"] = "198.51.100.8".into();
                refresh_ip(&form);
                assert_eq!(ui::value(form.ip), "198.51.100.8");
                assert_eq!(ui::value(form.port), "5999");
                assert_eq!(ui::value(form.password), "testpass");
                assert_eq!(
                    GetWindowLongPtrW(form.password, GWL_STYLE) & ES_PASSWORD as isize,
                    0
                );
                for child in [
                    form.ip,
                    form.port,
                    form.password,
                    form.audio_port,
                    form.start,
                    form.delete,
                ] {
                    let mut rect: RECT = std::mem::zeroed();
                    GetWindowRect(child, &mut rect);
                    MapWindowPoints(null_mut(), hwnd, &mut rect as *mut _ as *mut POINT, 2);
                    assert!(
                        rect.left >= 0
                            && rect.right <= width
                            && rect.top >= 0
                            && rect.bottom <= height
                    );
                }
                if let Some(folder) = std::env::var_os("VNC_SERVER_RENDER_DIR") {
                    ui::set(form.ip, "192.0.2.10\r\n198.51.100.8");
                    ui::set(form.port, "5900");
                    ui::set(form.password, "????");
                    export(hwnd, width, height, dpi, &std::path::PathBuf::from(folder));
                }
                DestroyWindow(hwnd);
            }
        }
    }
    unsafe fn export(hwnd: HWND, width: i32, height: i32, dpi: u32, folder: &std::path::Path) {
        std::fs::create_dir_all(folder).unwrap();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: 40,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            ..std::mem::zeroed()
        };
        let mut pixels = null_mut();
        let bitmap = CreateDIBSection(
            null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut pixels,
            null_mut(),
            0,
        );
        assert!(!bitmap.is_null());
        let dc = CreateCompatibleDC(null_mut());
        let old = SelectObject(dc, bitmap);
        SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
        let mut child = GetWindow(hwnd, GW_CHILD);
        while !child.is_null() {
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(child, &mut rect);
            MapWindowPoints(null_mut(), hwnd, &mut rect as *mut _ as *mut POINT, 2);
            let saved = SaveDC(dc);
            SetViewportOrgEx(dc, rect.left, rect.top, null_mut());
            IntersectClipRect(dc, 0, 0, rect.right - rect.left, rect.bottom - rect.top);
            SendMessageW(
                child,
                WM_PRINT,
                dc as usize,
                (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
            );
            RestoreDC(dc, saved);
            child = GetWindow(child, GW_HWNDNEXT);
        }
        GdiFlush();
        let size = (width * height * 4) as u32;
        let mut bytes = Vec::new();
        bytes.extend(b"BM");
        bytes.extend((54 + size).to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend(54u32.to_le_bytes());
        bytes.extend(40u32.to_le_bytes());
        bytes.extend(width.to_le_bytes());
        bytes.extend((-height).to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(32u16.to_le_bytes());
        bytes.extend([0; 24]);
        bytes.extend(std::slice::from_raw_parts(
            pixels as *const u8,
            size as usize,
        ));
        std::fs::write(folder.join(format!("server-{dpi}.bmp")), bytes).unwrap();
        SelectObject(dc, old);
        DeleteDC(dc);
        DeleteObject(bitmap);
    }
}
